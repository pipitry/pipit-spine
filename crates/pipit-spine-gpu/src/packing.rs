use crate::{
    gpu::{PackedLocal, Word as Vec4, dispatch_size},
    playback::Spine,
    spine::{
        bake::{BakedRig, GpuBoneLocal, TrackSample},
        data::{BoneData, Inherit},
    },
};
use std::sync::Arc;

/// 同一材质的一帧。只保留容量，不能让上一帧的偏移进入下一帧。
#[derive(Default)]
pub struct Batch {
    rig: Option<Arc<BakedRig>>,
    data: Vec<Vec4>,
    directory: Vec<Vec4>,

    slots: Vec<SlotBlock>,
    samples: Vec<TrackSample>,
    previous: Vec<TrackSample>,
    sample_start: usize,
}

struct SlotBlock {
    key: (u64, usize, u64),
    interval: std::ops::Range<f32>,
    offset: usize,
}

impl Batch {
    pub fn clear(&mut self) {
        self.rig = None;
        self.data.clear();
        self.directory.clear();
        self.slots.clear();
        self.previous.clear();
    }

    /// 写入批次头并追加姿态目录。传入 `pack_skeleton` 返回的层数；返回 (组数, 共享层数)。
    /// 共享层数为零时使用父链入口。空批次不派发；重复调用不追加目录。
    pub fn finish(&mut self, levels: u32) -> (u32, u32) {
        let Some(rig) = &self.rig else {
            return (0, 0);
        };
        let poses = self.directory.len() as u32;
        let bones = rig.bones.len() as u32;
        let dispatch = dispatch_size(poses, bones, levels);
        if self.data[0].x == 0.0 {
            assert!(
                self.data.len() + self.directory.len() <= 1 << 24,
                "实例索引超出精确范围"
            );
            self.data[0] = Vec4::new(poses as f32, bones as f32, self.data.len() as f32, 0.0);
            self.data.extend_from_slice(&self.directory);
        }
        self.data[0].w = dispatch.1 as f32;
        dispatch
    }

    pub fn words(&self) -> &[Vec4] {
        &self.data
    }

    /// 与设备上一次有效实例前缀按位比较；设备资源丢失时由宿主强制重传。
    pub fn needs_upload(&self, previous: &[u8]) -> bool {
        previous != bytemuck::cast_slice::<Vec4, u8>(&self.data)
    }

    pub fn pose_count(&self) -> usize {
        self.directory.len()
    }

    /// 每批只允许一个共享 rig。返回实例流的 tag，finish 后须 clear 再开始下一帧。
    /// header.x/y 选择采样，|z| 选择槽位块，w 选择姿态。z < 0 表示另有染色和闪光。
    /// 批次头已占用偏移 0，槽位块的偏移始终为正。
    pub fn push(&mut self, spine: &Spine) -> u32 {
        if self.data.is_empty() {
            self.rig = Some(spine.shared_rig().clone());
            self.data.push(Vec4::ZERO);
        } else {
            assert!(
                self.data[0].x == 0.0
                    && self
                        .rig
                        .as_ref()
                        .is_some_and(|rig| Arc::ptr_eq(rig, spine.shared_rig())),
                "已封批或混用不同骨架"
            );
        }
        let base = self.data.len();
        self.samples.clear();
        self.samples.extend(spine.track_samples());
        let sample_count = self.samples.len();
        // 常见连续实例使用相同动作和相位。只在完整权重序列相等时共用 GPU 姿态。
        let new_pose = self.samples != self.previous;
        let tint = Vec4::from_array(spine.tint());
        let flash = Vec4::from_array(spine.flash());
        let secondary = spine.has_secondary_flash();
        let tint_exempt = spine.has_tint_exemption();
        // 片元着色器在强度为零时直接返回。保留 CPU 闪光色供后续重新激活。
        let colored = tint != Vec4::ONE || flash.w != 0.0 || secondary;
        let start = base
            + if secondary {
                4
            } else if colored {
                3
            } else {
                1
            };
        if new_pose {
            self.sample_start = start;
            self.directory.push(Vec4::new(base as f32, 0.0, 0.0, 0.0));
        }
        let next = start + if new_pose { sample_count } else { 0 };
        let slots = if secondary || tint_exempt {
            next
        } else {
            self.slot_offset(spine, next)
        };
        self.data.reserve(next - base);
        self.data.push(Vec4::new(
            self.sample_start as f32,
            sample_count as f32,
            if colored {
                -(slots as f32)
            } else {
                slots as f32
            },
            (self.directory.len() - 1) as f32,
        ));
        if colored {
            self.data.push(tint);
            self.data.push(flash);
            if secondary {
                self.data.push(Vec4::from_array(spine.secondary_flash()));
            }
        }
        if new_pose {
            self.data
                .extend_from_slice(bytemuck::cast_slice(&self.samples));
            std::mem::swap(&mut self.previous, &mut self.samples);
        }
        if slots == next {
            self.data.reserve(spine.rig().slots.len());
            for slot in spine.draw_order() {
                let attachment = spine.attachment_index(slot).map_or(0, |id| id + 1);
                let channel = if secondary && spine.is_secondary_flash_slot(slot) {
                    1.0
                } else {
                    0.0
                };
                let exempt = if tint_exempt && spine.is_tint_exempt_slot(slot) {
                    1.0
                } else {
                    0.0
                };
                self.data
                    .push(Vec4::new(attachment as f32, slot as f32, channel, exempt));
            }
        }
        base as u32
    }

    fn slot_offset(&mut self, spine: &Spine, next: usize) -> usize {
        let Some(key) = spine.shared_slots() else {
            return next;
        };
        if let Some(block) = self
            .slots
            .iter()
            .find(|b| b.key == key && b.interval.contains(&spine.time()))
        {
            return block.offset;
        }
        // 每个材质只索引少量常用组合，防止大量不同皮肤的查找退化为平方复杂度。
        if self.slots.len() < 16 {
            self.slots.push(SlotBlock {
                key,
                interval: spine.slot_interval(),
                offset: next,
            });
        }
        next
    }
}

/// 每帧每骨骼两个 vec4：`(x, y, rotation, shear_x)`、`(scale_x, scale_y, shear_y, 0)`。
pub fn pack_bone_locals(locals: &[GpuBoneLocal]) -> Vec<u8> {
    let mut data = Vec::with_capacity(std::mem::size_of::<PackedLocal>() * locals.len());
    for local in locals {
        for value in bytemuck::cast::<_, [f32; 8]>(PackedLocal::from(*local)) {
            data.extend_from_slice(&value.to_le_bytes());
        }
    }
    data
}

/// 父骨骼索引与继承模式，编号须与 `spine_pose.slang` 的 `INHERIT_*` 一致。
pub fn pack_skeleton(bones: &[BoneData]) -> (Vec<u32>, u32) {
    // 烘焙和解码都已保证父骨骼在前，深度含根节点且不超过 MAX_BONE_DEPTH。
    let mut packed: Vec<u32> = Vec::with_capacity(bones.len());
    let mut levels = 0;
    for bone in bones {
        let depth = bone.parent.map_or(0, |parent| (packed[parent] >> 24) + 1);
        levels = levels.max(depth + 1);
        let inherit = match bone.inherit {
            Inherit::Normal => 0,
            Inherit::OnlyTranslation => 1,
            Inherit::NoRotationOrReflection => 2,
            Inherit::NoScale => 3,
            Inherit::NoScaleOrReflection => 4,
        };
        let parent = bone.parent.map_or(0xFFFF, |parent| parent as u32);
        packed.push(parent | (inherit << 16) | (depth << 24));
    }
    (packed, levels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playback::PlayMode;
    use crate::spine::bake::{BakeSettings, bake, tests::fixture};
    use std::sync::Arc;

    #[test]
    fn packed_local_pose_is_two_vec4_in_shader_order() {
        let packed = pack_bone_locals(&[GpuBoneLocal {
            x: 1.0,
            y: 2.0,
            rotation: 3.0,
            shear_x: 4.0,
            scale_x: 5.0,
            scale_y: 6.0,
            shear_y: 7.0,
        }]);
        let values: Vec<_> = packed
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes))
            .collect();
        assert_eq!(values, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 0.0]);
    }

    #[test]
    fn skeleton_table_packs_parent_and_inherit_mode() {
        let mut data = fixture();
        let mut child = data.bones[0].clone();
        child.parent = Some(0);
        child.inherit = Inherit::NoScaleOrReflection;
        data.bones.push(child);
        assert_eq!(
            pack_skeleton(&data.bones),
            (vec![0xFFFF, (4 << 16) | (1 << 24)], 2)
        );
    }

    fn two_slots(name: &str) -> crate::spine::data::SkeletonData {
        let mut data = fixture();
        let mut front = data.slots[0].clone();
        front.name = name.into();
        data.slots.push(front);
        let region = data.skins[0].attachments[&(0, "body".into())].clone();
        data.skins[0].attachments.insert((1, "body".into()), region);
        data
    }

    #[test]
    fn slot_blocks_follow_exact_keys_and_are_independent_of_pose_and_color() {
        use crate::spine::data::SlotTimeline;
        let mut data = two_slots("front");
        data.animations[0].draw_order.push((0.5, vec![1, 0]));
        data.animations[0]
            .slot_timelines
            .push(SlotTimeline::Attachment {
                slot: 0,
                frames: vec![0.011, 0.019],
                values: vec![None, Some("body".into())],
            });
        let rig = Arc::new(bake(&data, &BakeSettings::default()).unwrap());
        let mut spine = Spine::new(rig, "walk", PlayMode::Loop).unwrap();
        let mut batch = Batch::default();
        // 乱序插入，分别检查附件切换的左右边界、同一间隔共享和绘制顺序。
        let mut push = |time| {
            spine.seek(time).unwrap();
            let base = batch.push(&spine) as usize;
            let header = batch.data[base];
            let offset = header.z.abs() as usize;
            for (i, slot) in spine.draw_order().enumerate() {
                let id = spine.attachment_index(slot).map_or(0, |id| id + 1);
                assert_eq!(
                    batch.data[offset + i],
                    Vec4::new(id as f32, slot as f32, 0.0, 0.0)
                );
            }
            header
        };
        let middle = push(0.011);
        let left = push(0.011_f32.next_down());
        assert_ne!(left.z, middle.z);
        let right = push(0.019);
        assert_ne!(right.z, middle.z);
        assert_eq!(push(0.019_f32.next_down()).z, middle.z);
        assert_ne!(push(0.5).z, right.z);
        let later = push(0.5_f32.next_down());
        assert_eq!(later.z, right.z);
        assert_ne!(later.w, right.w);

        // 同姿态不同皮肤共用骨骼，保持各自的附件和色彩。
        spine.set_skin_layers(&["default", "red"]).unwrap();
        spine.set_tint([0.4; 4]).unwrap();
        let red = batch.push(&spine) as usize;
        assert_eq!(batch.data[red].w, later.w);
        assert_ne!(batch.data[red].z.abs(), later.z.abs());
        assert_eq!(batch.data[red + 1], Vec4::splat(0.4));
        spine.set_skin_layers(&["red", "default"]).unwrap();
        let white = batch.push(&spine) as usize;
        assert_ne!(batch.data[white].z, batch.data[red].z);
        assert_ne!(
            batch.data[batch.data[white].z.abs() as usize].x,
            batch.data[batch.data[red].z.abs() as usize].x
        );
        spine.set_attachment("body", None).unwrap();
        let custom = batch.push(&spine) as usize;
        assert_eq!(batch.data[batch.data[custom].z.abs() as usize].x, 0.0);
        spine.clear_attachment_override("body").unwrap();
        spine.set_skin_layers(&["red"; 70]).unwrap();
        assert!(spine.shared_slots().is_none());
        batch.clear();
        let fresh = batch.push(&spine) as usize;
        assert_eq!(fresh, 1);
        assert_eq!(batch.data[fresh].w, 0.0);
        assert_eq!(batch.directory.len(), 1);
        assert_eq!(
            batch.data[batch.data[fresh].z.abs() as usize].x as usize,
            spine.attachment_index(0).unwrap() + 1
        );
    }

    #[test]
    fn default_color_uses_no_extra_words_even_after_a_flash() {
        let rig = Arc::new(bake(&fixture(), &BakeSettings::default()).unwrap());
        let mut spine = Spine::new(rig, "walk", PlayMode::Loop).unwrap();
        let mut batch = Batch::default();
        let first = batch.push(&spine) as usize;
        let initial = batch.data.clone();
        let header = initial[first];
        assert_eq!(header.x as usize, first + 1);
        assert!(header.z > 0.0);

        // 同姿态同槽位，不同实例独立变色。两个无色实例之间只需要一个 header。
        let plain = batch.push(&spine) as usize;
        spine.set_flash([0.2, 0.3, 0.4], 0.5).unwrap();
        let hit = batch.push(&spine) as usize;
        assert_eq!(hit, plain + 1);
        assert_eq!(batch.data[hit].z, -header.z);
        assert_eq!(batch.data[hit + 1], Vec4::ONE);
        assert_eq!(batch.data[hit + 2], Vec4::from_array(spine.flash()));
        spine.set_flash([0.2, 0.3, 0.4], 0.0).unwrap();
        let recovered = batch.push(&spine) as usize;
        assert_eq!(recovered, hit + 3);
        assert_eq!(batch.data[recovered], header);
        assert_eq!(batch.directory.len(), 1);
        batch.clear();
        batch.push(&spine);
        assert_eq!(batch.data, initial);
        assert_eq!(spine.flash(), [0.2, 0.3, 0.4, 0.0]);
    }

    #[test]
    fn gpu_instance_offsets_and_weights_match_cpu_part_query() {
        let rig = Arc::new(bake(&fixture(), &BakeSettings::default()).unwrap());
        let mut spine = Spine::new(rig.clone(), "walk", PlayMode::Loop).unwrap();
        spine.play("attack", PlayMode::Once).unwrap();
        spine.advance(0.05);
        let mut batch = Batch::default();
        spine.set_tint([0.1, 0.2, 0.3, 0.4]).unwrap();
        spine.set_flash([0.5, 0.6, 0.7], 0.8).unwrap();
        let first = batch.push(&spine) as usize;
        assert_eq!(batch.data[first + 1], Vec4::from_array(spine.tint()));
        assert_eq!(batch.data[first + 2], Vec4::from_array(spine.flash()));
        assert_eq!(
            batch.data.len(),
            4 + spine.track_samples().count() + rig.slots.len()
        );
        let second = batch.push(&spine) as usize;
        let data = &batch.data;
        assert_eq!(first, 1);
        assert_eq!(data[second], data[first]);
        assert_eq!(batch.directory.len(), 1);
        let header = data[first];
        let slot = data[header.z.abs() as usize];
        let attachment = &rig.attachments[slot.x as usize - 1];
        let point = [attachment.region.offsets[0], attachment.region.offsets[1]];
        let samples: &[TrackSample] =
            bytemuck::cast_slice(&data[header.x as usize..(header.x + header.y) as usize]);
        assert!(spine.track_samples().eq(samples.iter().copied()));
        let gpu_point = rig
            .bone_world_tracks(attachment.bone, samples.iter().copied())
            .transform_point(point);
        let snapshot = spine.snapshot_slots(&["body"]).unwrap();
        assert!((gpu_point[0] - snapshot.quads[0].positions[0][0]).abs() < 0.0001);
        spine.set_slot_hidden("body", true).unwrap();
        let hidden = batch.push(&spine) as usize;
        assert_eq!(batch.data[batch.data[hidden].z.abs() as usize].x, 0.0);
        assert_eq!(batch.directory.len(), 1);
    }

    #[test]
    fn secondary_flash_packs_independent_channel_only_while_flashing() {
        let data = two_slots("armor");
        let rig = Arc::new(bake(&data, &BakeSettings::default()).unwrap());
        let mut spine = Spine::new(rig, "walk", PlayMode::Loop).unwrap();
        spine.set_secondary_flash_slots(&[1]);

        // 未闪光时零开销，不额外占用实例词也不破坏槽位共享。
        let mut batch = Batch::default();
        let idle = batch.push(&spine) as usize;
        assert!(batch.data[idle].z > 0.0);

        // 仅次通道闪光：主体 flash 为 0，槽位 1 指向次通道 (z == 1.0)。
        spine.set_secondary_flash([1.0, 1.0, 1.0], 0.9).unwrap();
        let armor_hit = batch.push(&spine) as usize;
        let header = batch.data[armor_hit];
        assert!(header.z < 0.0);
        assert_eq!(batch.data[armor_hit + 1], Vec4::ONE);
        assert_eq!(batch.data[armor_hit + 2], Vec4::ZERO);
        assert_eq!(batch.data[armor_hit + 3], Vec4::new(1.0, 1.0, 1.0, 0.9));
        let slots = header.z.abs() as usize;
        assert_eq!(batch.data[slots].z, 0.0);
        assert_eq!(batch.data[slots + 1].z, 1.0);

        // 仅主通道闪光：次通道为 0，仍隔离槽位 1 防止防具跟着发光。
        spine.set_secondary_flash([1.0, 1.0, 1.0], 0.0).unwrap();
        spine.set_flash([0.2, 0.8, 0.3], 0.5).unwrap();
        let body_hit = batch.push(&spine) as usize;
        assert_eq!(batch.data[body_hit + 2], Vec4::new(0.2, 0.8, 0.3, 0.5));
        assert_eq!(batch.data[body_hit + 3], Vec4::new(1.0, 1.0, 1.0, 0.0));
        let slots = batch.data[body_hit].z.abs() as usize;
        assert_eq!(batch.data[slots].z, 0.0);
        assert_eq!(batch.data[slots + 1].z, 1.0);

        // 两个通道归零后恢复无色紧凑布局，读档保留防具槽位配置。
        spine.set_flash([0.2, 0.8, 0.3], 0.0).unwrap();
        let snapshot = spine.playback_snapshot();
        spine.restore_playback(&snapshot).unwrap();
        assert!(spine.has_secondary_flash_slots());
        assert_eq!(spine.flash(), [0.0; 4]);
        assert_eq!(spine.secondary_flash(), [0.0; 4]);
        let recovered = batch.push(&spine) as usize;
        assert_eq!(batch.data[recovered], batch.data[idle]);
    }

    #[test]
    fn only_nonwhite_tint_needs_private_slot_flags() {
        fn flags(batch: &Batch, offset: usize) -> [(f32, f32); 2] {
            [offset, offset + 1].map(|i| (batch.data[i].z, batch.data[i].w))
        }
        let data = two_slots("shield");
        let rig = Arc::new(bake(&data, &BakeSettings::default()).unwrap());
        let mut spine = Spine::new(rig.clone(), "walk", PlayMode::Loop).unwrap();
        spine.set_tint_exempt_slots(&[1]);
        spine.set_secondary_flash_slots(&[1]);

        let mut batch = Batch::default();
        // 默认白乘色且无闪光：零开销紧凑布局，并缓存干净的共享 SlotBlock。
        let idle = batch.push(&spine) as usize;
        assert!(batch.data[idle].z > 0.0);
        let shared_slots = batch.data[idle].z as usize;
        assert_eq!(batch.data[shared_slots].w, 0.0);
        assert_eq!(batch.data[shared_slots + 1].w, 0.0);

        // 仅透明度变化（死亡渐隐）：RGB 仍为白，复用共享 SlotBlock，不切出独立块。
        spine.set_tint([1.0, 1.0, 1.0, 0.5]).unwrap();
        let fade = batch.push(&spine) as usize;
        assert_eq!(batch.data[fade].z, -(shared_slots as f32));
        assert_eq!(spine.slot_tint(0), [1.0, 1.0, 1.0, 0.5]);
        assert_eq!(spine.slot_tint(1), [1.0, 1.0, 1.0, 0.5]);

        // 非白 RGB 乘色 + 半透明：切出独立槽位块（不污染共享块），标记槽位 1 的 w == 1.0。
        spine.set_tint([0.35, 0.65, 1.0, 0.5]).unwrap();
        assert_eq!(spine.slot_tint(0), [0.35, 0.65, 1.0, 0.5]);
        assert_eq!(spine.slot_tint(1), [1.0, 1.0, 1.0, 0.5]);
        let slowed = batch.push(&spine) as usize;
        assert!(batch.data[slowed].z < 0.0);
        let exempt_slots = batch.data[slowed].z.abs() as usize;
        assert_ne!(exempt_slots, shared_slots);
        assert_eq!(flags(&batch, exempt_slots), [(0., 0.), (0., 1.)]);

        // 同时触发护盾受击次通道闪光：z == 1.0 且 w == 1.0 独立并存。
        spine.set_secondary_flash([1.0, 1.0, 1.0], 0.9).unwrap();
        let slowed_flash = batch.push(&spine) as usize;
        let both_slots = batch.data[slowed_flash].z.abs() as usize;
        assert_eq!(batch.data[slowed_flash + 3], Vec4::new(1.0, 1.0, 1.0, 0.9));
        assert_eq!(flags(&batch, both_slots), [(0., 0.), (1., 1.)]);

        // 快照部件使用 slot_tint：普通槽位带 RGB+alpha，隔离槽位仅保留 alpha。
        let part = spine.snapshot_slot_indices(&[0, 1]).unwrap();
        assert_eq!(part.quads.len(), 2);
        assert_eq!(part.quads[0].color, [0.35, 0.65, 1.0, 0.5]);
        assert_eq!(part.quads[1].color, [1.0, 1.0, 1.0, 0.5]);

        // 随后同骨架普通着色实例仍复用干净的共享块，不被先前的隔离块污染。
        let mut plain = Spine::new(rig, "walk", PlayMode::Loop).unwrap();
        plain.set_tint([0.35, 0.65, 1.0, 1.0]).unwrap();
        let plain_base = batch.push(&plain) as usize;
        assert_eq!(batch.data[plain_base].z, -(shared_slots as f32));

        // 读档恢复保留 tint_exempt_slots，并回到零开销布局。
        let snapshot = spine.playback_snapshot();
        spine.restore_playback(&snapshot).unwrap();
        assert!(spine.has_tint_exempt_slots());
        assert!(spine.is_tint_exempt_slot(1));
        assert!(!spine.is_tint_exempt_slot(0));
        let restored = batch.push(&spine) as usize;
        assert_eq!(batch.data[restored], batch.data[idle]);
    }
}
