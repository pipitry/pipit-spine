use super::*;

impl Spine {
    /// 取 GPU 正在使用的骨架空间矩阵；再乘实体 GlobalTransform 即为世界姿态。
    pub fn bone_matrix(&self, name: &str) -> Option<GpuBoneMatrix> {
        let bone = self.rig.bone_index(name)?;
        Some(self.bone_pose(bone))
    }

    pub fn slot_matrix(&self, name: &str) -> Option<GpuBoneMatrix> {
        let slot = self.rig.slot_index(name)?;
        Some(self.bone_pose(self.rig.slots[slot].bone))
    }

    fn bone_pose(&self, bone: usize) -> GpuBoneMatrix {
        self.rig.bone_world_tracks(bone, self.track_samples())
    }

    pub fn attachment(&self, slot: &str) -> Option<&BakedAttachment> {
        self.attachment_index(self.rig.slot_index(slot)?)
            .map(|index| &self.rig.attachments[index])
    }

    pub fn slots_for_skin(&self, name: &str) -> Result<Vec<usize>> {
        let skin = self
            .rig
            .skin(name)
            .with_context(|| format!("未知皮肤 {name:?}"))?;
        let mut slots: Vec<_> = skin.attachments.keys().map(|key| key.0).collect();
        slots.extend(
            self.rig
                .slots
                .iter()
                .enumerate()
                .filter(|(_, slot)| skin.bones.contains(&slot.bone))
                .map(|(index, _)| index),
        );
        slots.sort_unstable();
        slots.dedup();
        Ok(slots)
    }

    pub fn snapshot_slots(&self, names: &[&str]) -> Result<SpinePart> {
        let slots: Result<Vec<_>> = names
            .iter()
            .map(|name| {
                self.rig
                    .slot_index(name)
                    .with_context(|| format!("未知槽位 {name:?}"))
            })
            .collect();
        self.snapshot_slot_indices(&slots?)
    }

    /// 以皮肤确定槽位集合，截取当前实际外观（包括受损变体），不会临时换肤。
    pub fn snapshot_skin(&self, name: &str) -> Result<SpinePart> {
        self.snapshot_slot_indices(&self.slots_for_skin(name)?)
    }

    /// 截取成功后隐藏源槽位；快照完全独立于后续动画/换肤/对象池复用。
    pub fn detach_skin(&mut self, name: &str) -> Result<SpinePart> {
        let part = self.snapshot_skin(name)?;
        for quad in &part.quads {
            self.set_slot_hidden_index(quad.slot, true);
        }
        Ok(part)
    }

    /// 按槽位编号截取当前可见附件，保持绘制顺序。
    pub fn snapshot_slot_indices(&self, selected: &[usize]) -> Result<SpinePart> {
        let samples = self.track_samples();
        let mut quads = Vec::new();
        for slot in self.draw_order() {
            if !selected.contains(&slot) {
                continue;
            }
            let Some(index) = self.attachment_index(slot) else {
                continue;
            };
            let attachment = &self.rig.attachments[index];
            let bone = self.rig.bone_world_tracks(attachment.bone, samples.clone());
            let positions = std::array::from_fn(|corner| {
                bone.transform_point([
                    attachment.region.offsets[corner * 2],
                    attachment.region.offsets[corner * 2 + 1],
                ])
            });
            let uvs = std::array::from_fn(|corner| {
                [
                    attachment.region.uvs[corner * 2],
                    attachment.region.uvs[corner * 2 + 1],
                ]
            });
            let mut color = [0.0; 4];
            for sample in samples.clone() {
                let source = sample.slot_color(&self.rig, slot);
                for channel in 0..4 {
                    color[channel] += source[channel];
                }
            }
            let tint = self.slot_tint(slot);
            for (channel, value) in color.iter_mut().enumerate() {
                *value *= attachment.region.color[channel] * tint[channel];
            }
            quads.push(PartQuad {
                slot,
                attachment: attachment.region.name.clone(),
                positions,
                uvs,
                color,
            });
        }
        ensure!(!quads.is_empty(), "所选部件当前没有可见附件");
        Ok(SpinePart { quads })
    }
}
#[derive(Debug, Clone)]
pub struct PartQuad {
    pub slot: usize,
    pub attachment: String,
    /// 骨架局部空间；实体的平移、旋转、缩放、镜像由宿主保留。
    pub positions: [[f32; 2]; 4],
    pub uvs: [[f32; 2]; 4],
    pub color: [f32; 4],
}

#[derive(Debug, Clone)]
pub struct SpinePart {
    pub quads: Vec<PartQuad>,
}
