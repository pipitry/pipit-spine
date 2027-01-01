//! 无设备依赖的 Region 蒙皮 ABI。只读表随 rig 上传一次；`Batch` 复用动态缓冲。
//!
//! ```
//! use pipit_spine_gpu::gpu::{region_mesh, SpineVertex, SpineInstance};
//! let (vertices, indices) = region_mesh(2);
//! assert_eq!(vertices[4].position, [1.0, 0.0, 0.0]);
//! assert_eq!(indices.len(), 12);
//! assert_eq!(size_of::<SpineVertex>(), 36);
//! assert_eq!(size_of::<SpineInstance>(), 160);
//! ```
use crate::{
    playback::Spine,
    spine::{
        bake::{BakedRig, GpuBoneLocal, GpuBoneMatrix},
        pose::{BonePose, update_bone_world},
    },
};
use bytemuck::{Pod, Zeroable};
use std::{mem::offset_of, sync::Arc};

#[cfg(feature = "gpu")]
pub mod submit;
#[cfg(feature = "gpu")]
pub use submit::{Draw, Pipelines, RigBatch, Shaders, Submission};

#[cfg(test)]
mod tests;

pub use crate::{
    packing::{Batch, pack_bone_locals, pack_skeleton},
    pose::dispatch_size,
    spine::bake::TrackSample,
};

#[derive(bytemuck::Pod, bytemuck::Zeroable, Debug, Clone, Copy)]
#[repr(C)]
pub struct SpineParams {
    pub bone_count: u32,
    pub slot_count: u32,
    pub levels: u32,
    pub white_slots: u32,
}

/// 对应 StructuredBuffer<float4>，包括批次头、实例头、槽位块和目录。
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
#[repr(C, align(16))]
pub struct Word {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

impl Word {
    pub const ZERO: Self = Self::splat(0.0);
    pub const ONE: Self = Self::splat(1.0);
    pub const fn new(x: f32, y: f32, z: f32, w: f32) -> Self {
        Self { x, y, z, w }
    }
    pub const fn splat(value: f32) -> Self {
        Self::new(value, value, value, value)
    }
    pub const fn from_array([x, y, z, w]: [f32; 4]) -> Self {
        Self::new(x, y, z, w)
    }
}

/// 区别于磁盘的 7 个标量，上传步长固定为两个 float4。
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct PackedLocal {
    pub position: [f32; 4],
    pub scale: [f32; 4],
}

impl From<GpuBoneLocal> for PackedLocal {
    fn from(l: GpuBoneLocal) -> Self {
        Self {
            position: [l.x, l.y, l.rotation, l.shear_x],
            scale: [l.scale_x, l.scale_y, l.shear_y, 0.0],
        }
    }
}

/// 每根骨骼的计算输出：行主序 2×2 和补齐到 float4 的平移。
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct PackedPose {
    pub linear: [f32; 4],
    pub translation: [f32; 4],
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct PackedAttachment {
    pub offsets: [f32; 8],
    pub uvs: [f32; 8],
    pub color: [f32; 4],
    pub bone: [f32; 4],
}

/// 顶点流，位置前两项存绘制序号、角点号；颜色和 UV 由附件表提供。
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct SpineVertex {
    pub position: [f32; 3],
    pub tint: [f32; 4],
    pub uv: [f32; 2],
}

/// 实例流，列主序裁剪矩阵，tag 来自 `Batch::push`。
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct SpineInstance {
    pub matrix: [[f32; 4]; 4],
    pub color: [f32; 4],
    pub uv: [f32; 4],
    pub size: [f32; 2],
    pub tag: u32,
    pub gamma: u32,
    pub radius: [f32; 4],
    pub extra: [f32; 4],
    pub style: [f32; 4],
}

macro_rules! layout {
    ($ty:ty, $size:literal, $align:literal, $($field:ident: $offset:literal),+) => {
        const _: () = {
            assert!(size_of::<$ty>() == $size && align_of::<$ty>() == $align);
            $(assert!(offset_of!($ty, $field) == $offset);)+
        };
    };
}
layout!(Word, 16, 16, x: 0, y: 4, z: 8, w: 12);
layout!(TrackSample, 16, 16, left: 0, right: 4, fraction: 8, weight: 12);
layout!(SpineParams, 16, 4, bone_count: 0, slot_count: 4, levels: 8, white_slots: 12);
layout!(GpuBoneLocal, 28, 4, x: 0, y: 4, rotation: 8, shear_x: 12, scale_x: 16, scale_y: 20, shear_y: 24);
layout!(GpuBoneMatrix, 24, 4, a: 0, b: 4, c: 8, d: 12, world_x: 16, world_y: 20);
layout!(PackedLocal, 32, 16, position: 0, scale: 16);
layout!(PackedPose, 32, 16, linear: 0, translation: 16);
layout!(PackedAttachment, 96, 16, offsets: 0, uvs: 32, color: 64, bone: 80);
layout!(SpineVertex, 36, 4, position: 0, tint: 12, uv: 28);
layout!(SpineInstance, 160, 16, matrix: 0, color: 64, uv: 80, size: 96, tag: 104, gamma: 108, radius: 112, extra: 128, style: 144);

pub fn pack_attachments(rig: &BakedRig) -> Vec<PackedAttachment> {
    rig.attachments
        .iter()
        .map(|a| PackedAttachment {
            offsets: a.region.offsets,
            uvs: a.region.uvs,
            color: a.region.color,
            bone: [a.bone as f32, 0.0, 0.0, 0.0],
        })
        .collect()
}

pub fn region_mesh(slots: usize) -> (Vec<SpineVertex>, Vec<u32>) {
    let mut vertices = Vec::with_capacity(slots * 4);
    let mut indices = Vec::with_capacity(slots * 6);
    for slot in 0..slots {
        let base = vertices.len() as u32;
        vertices.extend((0..4).map(|corner| SpineVertex {
            position: [slot as f32, corner as f32, 0.0],
            tint: [1.0; 4],
            uv: [0.0; 2],
        }));
        indices.extend([base, base + 2, base + 1, base, base + 3, base + 2]);
    }
    (vertices, indices)
}

/// 返回交错的亮色/暗色与 `white_slots`。恒白且无双色动画时只需绑定一对有效值。
pub fn packed_colors(rig: &BakedRig) -> (Vec<[f32; 4]>, bool) {
    if !rig.slot_colors.is_empty()
        && rig.slot_colors.iter().all(|c| *c == [1.0; 4])
        && rig.slot_dark_colors.iter().all(|c| *c == [0.0; 4])
    {
        return (vec![[1.0; 4], [0.0; 4]], true);
    }
    let colors = rig
        .slot_colors
        .iter()
        .zip(&rig.slot_dark_colors)
        .flat_map(|(light, dark)| [*light, *dark])
        .collect();
    (colors, false)
}

/// CPU 备用姿态缓冲。键为 rig 身份和全部有效轨记录；外观在实例缓冲中单独比较。
#[derive(Default)]
pub struct PoseCache {
    rig: Option<Arc<BakedRig>>,
    tracks: Vec<TrackSample>,
    world: Vec<BonePose>,
    poses: Vec<PackedPose>,
}

impl PoseCache {
    /// 返回 false 时未解算，不需要重新上传姿态。预热后相同规模无分配。
    pub fn update(&mut self, actor: &Spine) -> bool {
        let tracks = actor.track_samples();
        if self
            .rig
            .as_ref()
            .is_some_and(|r| Arc::ptr_eq(r, actor.shared_rig()))
            && tracks.clone().eq(self.tracks.iter().copied())
        {
            return false;
        }
        self.rig = Some(actor.shared_rig().clone());
        self.tracks.clear();
        self.tracks.extend(tracks);
        self.world.clear();
        self.poses.clear();
        let rig = actor.rig();
        for (i, bone) in rig.bones.iter().enumerate() {
            let mut local = rig.track_local(i, self.tracks.iter().copied());
            update_bone_world(&mut local, bone.parent.map(|p| &self.world[p]));
            self.world.push(local);
            self.poses.push(PackedPose {
                linear: [local.a, local.b, local.c, local.d],
                translation: [local.world_x, local.world_y, 0.0, 0.0],
            });
        }
        true
    }

    pub fn poses(&self) -> &[PackedPose] {
        &self.poses
    }
}

// Keep the same four-actor startup budget for all three dynamic streams.
// SDL requires a full write on allocation and after a failed submission.
#[cfg(any(feature = "gpu", test))]
pub(crate) mod streams {
    use super::*;
    const INITIAL: usize = 4;

    pub fn capacities(rig: &BakedRig) -> [usize; 3] {
        // Batch header, then appearance, samples, slots and a directory entry per pose.
        let words = 1 + INITIAL * (3 + 4 + rig.slots.len() + 1);
        [
            words.next_power_of_two().max(64) * size_of::<Word>(),
            INITIAL * size_of::<SpineInstance>(),
            INITIAL * rig.bones.len() * size_of::<PackedPose>(),
        ]
    }

    #[derive(Default)]
    pub struct Mirror {
        bytes: Vec<u8>,
        valid: bool,
    }

    impl Mirror {
        pub fn stage(&mut self, prefix: &[u8], capacity: usize) -> Option<&[u8]> {
            let full = !self.valid || self.bytes.len() != capacity;
            if !full && self.bytes[..prefix.len()] == *prefix {
                return None;
            }
            self.valid = false;
            if full {
                self.bytes.clear();
            }
            self.bytes.resize(capacity, 0);
            self.bytes[..prefix.len()].copy_from_slice(prefix);
            Some(&self.bytes[..if full { capacity } else { prefix.len() }])
        }

        pub fn commit(&mut self) {
            self.valid = true;
        }
    }
}
