use super::*;

fn set_slot_bits(bits: &mut Vec<u64>, slot_count: usize, slots: &[usize]) {
    bits.clear();
    for &index in slots {
        if index >= slot_count {
            continue;
        }
        let word = index / 64;
        if bits.len() <= word {
            bits.resize(word + 1, 0);
        }
        bits[word] |= 1u64 << (index % 64);
    }
}

fn slot_bit(bits: &[u64], index: usize) -> bool {
    bits.get(index / 64)
        .is_some_and(|word| word & (1u64 << (index % 64)) != 0)
}

impl Spine {
    pub fn skin_layers(&self) -> &[String] {
        &self.skins
    }

    pub fn tint(&self) -> [f32; 4] {
        self.tint
    }

    pub fn flash(&self) -> [f32; 4] {
        self.flash
    }

    pub fn secondary_flash(&self) -> [f32; 4] {
        self.secondary_flash
    }

    pub fn has_secondary_flash_slots(&self) -> bool {
        !self.secondary_flash_slots.is_empty()
    }

    /// 指定使用独立闪光通道的槽位编号；其余槽位仍跟随 `flash`。
    pub fn set_secondary_flash_slots(&mut self, slots: &[usize]) {
        set_slot_bits(&mut self.secondary_flash_slots, self.rig.slots.len(), slots);
    }

    pub fn has_tint_exempt_slots(&self) -> bool {
        !self.tint_exempt_slots.is_empty()
    }

    /// 指定忽略实体 RGB 乘色、仅保留整体透明度的槽位编号（如二类手持防具）。
    pub fn set_tint_exempt_slots(&mut self, slots: &[usize]) {
        set_slot_bits(&mut self.tint_exempt_slots, self.rig.slots.len(), slots);
    }

    pub fn is_tint_exempt_slot(&self, index: usize) -> bool {
        slot_bit(&self.tint_exempt_slots, index)
    }

    /// 槽位实际生效的乘色：着色隔离槽位固定使用白色 RGB，同时保留实体透明度 `tint[3]`。
    pub fn slot_tint(&self, slot: usize) -> [f32; 4] {
        if self.is_tint_exempt_slot(slot) {
            [1.0, 1.0, 1.0, self.tint[3]]
        } else {
            self.tint
        }
    }

    pub(crate) fn is_secondary_flash_slot(&self, index: usize) -> bool {
        slot_bit(&self.secondary_flash_slots, index)
    }

    pub(crate) fn has_secondary_flash(&self) -> bool {
        !self.secondary_flash_slots.is_empty()
            && (self.flash[3] != 0.0 || self.secondary_flash[3] != 0.0)
    }

    pub(crate) fn has_tint_exemption(&self) -> bool {
        !self.tint_exempt_slots.is_empty() && self.tint[..3] != [1.0; 3]
    }

    /// default 作为底层，后声明的层覆盖相同占位符；骨骼引用一并合并。
    /// 先验证全部名称，再一次性应用，拼错名称不会留下半套外观。
    pub fn set_skin_layers(&mut self, layers: &[&str]) -> Result<()> {
        // 首次创建时即使 layers 为空也要应用 default。
        if !self.resolved.is_empty() && self.skins == layers {
            return Ok(());
        }
        let selected = layers
            .iter()
            .map(|name| {
                self.rig
                    .skins
                    .iter()
                    .position(|skin| skin.name == *name)
                    .with_context(|| format!("未知皮肤 {name:?}"))
            })
            .collect::<Result<Vec<_>>>()?;
        {
            // 以皮肤数 + 1 为基数，非零数字保留层顺序和重复层。超长组合不用共享。
            let radix = self.rig.skins.len() as u64 + 1;
            self.skin_key = selected.iter().try_fold(0u64, |key, &i| {
                key.checked_mul(radix)?.checked_add(i as u64 + 1)
            });
        }
        self.resolved
            .resize_with(self.rig.slots.len(), ResolvedSlot::default);
        for slot in &mut self.resolved {
            slot.layers.clear();
            slot.default_attachment = None;
        }
        let mut active: Vec<_> = self
            .rig
            .bones
            .iter()
            .map(|bone| !bone.skin_required)
            .collect();
        for skin in self
            .rig
            .skin("default")
            .into_iter()
            .chain(selected.iter().map(|&i| &self.rig.skins[i]))
        {
            for ((slot, placeholder), &id) in &skin.attachments {
                let resolved = &mut self.resolved[*slot];
                resolved.layers.push(id);
                if self.rig.slots[*slot].attachment.as_ref() == Some(placeholder) {
                    resolved.default_attachment = Some(id);
                }
            }
            for &bone in &skin.bones {
                let mut current = Some(bone);
                while let Some(index) = current {
                    active[index] = true;
                    current = self.rig.bones[index].parent;
                }
            }
        }
        self.active_bones = active;
        self.skins = layers.iter().map(|name| (*name).to_owned()).collect();
        Ok(())
    }

    pub fn set_slot_hidden(&mut self, slot: &str, hidden: bool) -> Result<()> {
        let index = self
            .rig
            .slot_index(slot)
            .with_context(|| format!("未知槽位 {slot:?}"))?;
        self.set_slot_hidden_index(index, hidden);
        Ok(())
    }

    /// 按槽位编号设置可见性，忽略无效编号。
    pub fn set_slot_hidden_index(&mut self, index: usize, hidden: bool) {
        if index >= self.rig.slots.len() {
            return;
        }
        let word = index / 64;
        let bit = 1u64 << (index % 64);
        if hidden {
            if self.hidden.len() <= word {
                self.hidden.resize(word + 1, 0);
            }
            self.hidden[word] |= bit;
        } else if let Some(bits) = self.hidden.get_mut(word) {
            *bits &= !bit;
            while self.hidden.last() == Some(&0) {
                self.hidden.pop();
            }
        }
    }

    pub(super) fn is_hidden(&self, index: usize) -> bool {
        self.hidden
            .get(index / 64)
            .is_some_and(|bits| bits & (1u64 << (index % 64)) != 0)
    }

    /// None 持续隐藏附件；clear_attachment_override 恢复动画时间轴控制。
    pub fn set_attachment(&mut self, slot: &str, placeholder: Option<&str>) -> Result<()> {
        let index = self
            .rig
            .slot_index(slot)
            .with_context(|| format!("未知槽位 {slot:?}"))?;
        if let Some(name) = placeholder {
            ensure!(
                self.resolve(index, name).is_some(),
                "当前皮肤中没有附件 {slot:?}/{name:?}"
            );
        }
        self.attachment_overrides
            .insert(index, placeholder.map(str::to_owned));
        Ok(())
    }

    pub fn clear_attachment_override(&mut self, slot: &str) -> Result<()> {
        let index = self
            .rig
            .slot_index(slot)
            .with_context(|| format!("未知槽位 {slot:?}"))?;
        self.attachment_overrides.remove(&index);
        Ok(())
    }

    pub fn set_tint(&mut self, rgba: [f32; 4]) -> Result<()> {
        ensure!(
            rgba.iter().all(|n| n.is_finite() && *n >= 0.0),
            "颜色必须是有限非负数"
        );
        self.tint = rgba;
        Ok(())
    }

    /// rgb 为闪光颜色，strength 为 0..1；衰减时序由游戏系统驱动。
    pub fn set_flash(&mut self, rgb: [f32; 3], strength: f32) -> Result<()> {
        ensure!(
            rgb.iter().all(|n| n.is_finite() && *n >= 0.0) && strength.is_finite(),
            "闪光参数必须是有限非负颜色与有限强度"
        );
        self.flash = [rgb[0], rgb[1], rgb[2], strength.clamp(0.0, 1.0)];
        Ok(())
    }

    /// 为 `set_secondary_flash_slots` 指定的槽位设置独立闪光；与主体 `flash` 互不干扰。
    pub fn set_secondary_flash(&mut self, rgb: [f32; 3], strength: f32) -> Result<()> {
        ensure!(
            rgb.iter().all(|n| n.is_finite() && *n >= 0.0) && strength.is_finite(),
            "闪光参数必须是有限非负颜色与有限强度"
        );
        self.secondary_flash = [rgb[0], rgb[1], rgb[2], strength.clamp(0.0, 1.0)];
        Ok(())
    }

    pub(crate) fn attachment_index(&self, slot: usize) -> Option<usize> {
        let data = &self.rig.slots[slot];
        if self.is_hidden(slot) || !self.active_bones[data.bone] {
            return None;
        }
        if let Some(name) = self.attachment_overrides.get(&slot) {
            return self.resolve(slot, name.as_deref()?);
        }
        let keys = &self.rig.clips[self.current.clip].attachments[slot];
        let key = keys.partition_point(|(time, _)| *time <= self.time());
        if key == 0 {
            return self.resolved[slot].default_attachment;
        }
        self.resolve(slot, keys[key - 1].1.as_deref()?)
    }

    fn resolve(&self, slot: usize, placeholder: &str) -> Option<usize> {
        self.resolved[slot]
            .layers
            .iter()
            .rev()
            .copied()
            .find(|&id| self.rig.attachments[id].placeholder == placeholder)
    }

    pub(crate) fn draw_order(&self) -> impl Iterator<Item = usize> + '_ {
        let keys = &self.rig.clips[self.current.clip].draw_order;
        let key = keys.partition_point(|(time, _)| *time <= self.time());
        let order = key.checked_sub(1).map(|i| &keys[i].1);
        (0..self.rig.slots.len()).map(move |slot| order.map_or(slot, |slots| slots[slot]))
    }

    /// 只在同材质、同一帧内使用。自定义附件直接按当前实例解析。
    pub(crate) fn shared_slots(&self) -> Option<(u64, usize, u64)> {
        if !self.attachment_overrides.is_empty() || self.hidden.len() > 1 {
            return None;
        }
        Some((
            self.skin_key?,
            self.current.clip,
            self.hidden.first().copied().unwrap_or(0),
        ))
    }

    /// 当前前景片段中，所有槽位选择与绘制顺序都不变的半开区间。
    pub(crate) fn slot_interval(&self) -> std::ops::Range<f32> {
        let clip = &self.rig.clips[self.current.clip];
        let mut interval = 0.0..f32::INFINITY;
        fn narrow<T>(range: &mut std::ops::Range<f32>, keys: &[(f32, T)], time: f32) {
            let next = keys.partition_point(|(t, _)| *t <= time);
            if next > 0 {
                range.start = range.start.max(keys[next - 1].0);
            }
            if let Some((t, _)) = keys.get(next) {
                range.end = range.end.min(*t);
            }
        }
        narrow(&mut interval, &clip.draw_order, self.time());
        for keys in &clip.attachments {
            narrow(&mut interval, keys, self.time());
        }
        interval
    }
}
