//! 共享骨骼局部姿态/槽位颜色与固定补间配置的烘焙，不含场景或游戏资产。

use super::{
    atlas, binary,
    data::*,
    pose::{BonePose, update_bone_world},
};
use anyhow::Result;
use bytemuck::{Pod, Zeroable};
use std::collections::HashMap;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, Pod, Zeroable)]
pub struct GpuBoneMatrix {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub world_x: f32,
    pub world_y: f32,
}

impl GpuBoneMatrix {
    pub fn transform_point(self, point: [f32; 2]) -> [f32; 2] {
        [
            point[0] * self.a + point[1] * self.b + self.world_x,
            point[0] * self.c + point[1] * self.d + self.world_y,
        ]
    }
}

/// 一帧一根骨骼在动画应用后、求世界变换前的局部属性，与 `BonePose` 同名字段语义一致。
/// 紧凑的 28 字节烘焙格式，不是带尾部填充的 GPU 上传格式。
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Pod, Zeroable)]
pub struct GpuBoneLocal {
    pub x: f32,
    pub y: f32,
    pub rotation: f32,
    pub shear_x: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub shear_y: f32,
}

impl GpuBoneLocal {
    pub(crate) fn from_pose(bone: &BonePose) -> Self {
        Self {
            x: bone.x,
            y: bone.y,
            rotation: bone.rotation,
            shear_x: bone.shear_x,
            scale_x: bone.scale_x,
            scale_y: bone.scale_y,
            shear_y: bone.shear_y,
        }
    }
}

/// 烘焙帧号及其混合权重；一组样本的权重之和为 1。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameWeight {
    pub frame: usize,
    pub weight: f32,
}

/// 着色器沿父链求世界变换时的固定祖先数组长度，含骨骼自身。
pub const MAX_BONE_DEPTH: usize = 16;

/// 折到 (-180°, 180°] 的最短弧角度差。
pub(crate) fn angle_delta(value: f32, reference: f32) -> f32 {
    let delta = (value - reference).rem_euclid(360.0);
    if delta > 180.0 { delta - 360.0 } else { delta }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BakedAttachment {
    pub slot: usize,
    pub bone: usize,
    pub placeholder: String,
    pub region: RegionAttachment,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BakedSkin {
    pub name: String,
    pub bones: Vec<usize>,
    /// (slot, placeholder) 到共享附件表的映射。
    #[serde(with = "cooked::skin_entries")]
    pub attachments: HashMap<(usize, String), usize>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BakedClip {
    pub name: String,
    pub duration: f32,
    pub first_frame: usize,
    pub frame_count: usize,
    /// 精确采样时间，含原始关键帧、阶跃的左极限和误差细分点，不能按帧数推导均匀时间。
    pub frame_times: Vec<f32>,
    /// 共享查找提示，只加速区间定位。烘焙和解码后生成，不改变存储格式。
    #[serde(skip)]
    frame_hints: Vec<u32>,
    pub events: Vec<AnimationEvent>,
    /// 附件和绘制顺序为离散数据，保留原始时间，避免采样误差吞掉短关键帧。
    pub(crate) attachments: Vec<Vec<(f32, Option<String>)>>,
    pub(crate) draw_order: Vec<(f32, Vec<usize>)>,
}

impl BakedClip {
    fn index_frames(&mut self) {
        if self.duration <= 0.0 || self.frame_count <= 2 {
            return;
        }
        let count = (self.frame_count * 4).min(4096);
        let mut frame = 0;
        self.frame_hints = (0..count)
            .map(|i| {
                let middle = self.duration * ((i as f32 + 0.5) / count as f32);
                while frame + 1 < self.frame_count && self.frame_times[frame + 1] <= middle {
                    frame += 1;
                }
                frame as u32
            })
            .collect();
    }

    fn frame_at(&self, time: f32) -> usize {
        if !self.frame_hints.is_empty() {
            let bin = (time / self.duration * self.frame_hints.len() as f32) as usize;
            if let Some(&candidate) = self.frame_hints.get(bin) {
                let frame = candidate as usize;
                // 同一格可能跨多个阶跃。只接受由真实关键帧时间确认的命中。
                if let Some(&[start, end]) = self.frame_times.get(frame..frame + 2)
                    && start <= time
                    && time < end
                {
                    return frame;
                }
            }
        }
        self.frame_times
            .partition_point(|&key| key <= time)
            .saturating_sub(1)
    }

    /// 在相邻时间戳内插值；阶跃边界的左极限与关键帧是相邻 `f32`，不会跨帧混合。
    pub fn sample_frames(&self, time: f32) -> [FrameWeight; 2] {
        let time = time.clamp(0.0, self.duration);
        let frame = self.frame_at(time);
        let next = (frame + 1).min(self.frame_count - 1);
        let blend = if frame != next {
            (time - self.frame_times[frame]) / (self.frame_times[next] - self.frame_times[frame])
        } else {
            0.0
        };
        [
            FrameWeight {
                frame: self.first_frame + frame,
                weight: 1.0 - blend,
            },
            FrameWeight {
                frame: self.first_frame + next,
                weight: blend,
            },
        ]
    }
}

/// 一份骨架所有动画与皮肤共享此数据；GPU 与部件查询按同一规则混合局部属性并求骨骼层级。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BakedRig {
    pub bones: Vec<BoneData>,
    pub slots: Vec<SlotData>,
    pub skins: Vec<BakedSkin>,
    pub attachments: Vec<BakedAttachment>,
    pub clips: Vec<BakedClip>,
    /// frame * bone_count + bone；第 0 帧为 setup pose。父骨骼与继承模式取自 `bones`。
    #[serde(skip)]
    pub bone_locals: Vec<GpuBoneLocal>,
    /// frame * slot_count + slot，与骨骼表帧号一致。
    #[serde(skip)]
    pub slot_colors: Vec<[f32; 4]>,
    #[serde(skip)]
    pub slot_dark_colors: Vec<[f32; 4]>,
    pub sample_rate: f32,
    /// 覆盖所有采样姿态、所有附件变体的包围盒；跨片段补间的中间姿态不额外扩展。
    pub bounds: [f32; 4],
    mix_durations: Vec<f32>,
}

impl BakedRig {
    /// 从内存构造。宿主负责线程调度与图集纹理加载。
    pub fn from_bytes(bytes: &[u8], atlas_text: &str, settings: &BakeSettings) -> Result<Self> {
        let atlas = atlas::parse(atlas_text)?;
        anyhow::ensure!(
            settings.origin_offset.iter().all(|v| v.is_finite()),
            "根锚点偏移必须有限"
        );
        let mut data = binary::parse_with_scale(bytes, &atlas, settings.scale)?;
        for bone in data.bones.iter_mut().filter(|bone| bone.parent.is_none()) {
            bone.x += settings.origin_offset[0] * settings.scale;
            bone.y += settings.origin_offset[1] * settings.scale;
        }
        bake(&data, settings)
    }

    pub fn animation_index(&self, name: &str) -> Option<usize> {
        self.clips.iter().position(|clip| clip.name == name)
    }

    pub fn bone_index(&self, name: &str) -> Option<usize> {
        self.bones.iter().position(|bone| bone.name == name)
    }

    pub fn slot_index(&self, name: &str) -> Option<usize> {
        self.slots.iter().position(|slot| slot.name == name)
    }

    pub fn skin(&self, name: &str) -> Option<&BakedSkin> {
        self.skins.iter().find(|skin| skin.name == name)
    }

    /// 仅在该皮肤的槽位唯一对应一张附件时可直接定位，无需查询动画当前的可见性。
    pub fn single_skin_attachment(&self, skin: &str, slot: &str) -> Option<&BakedAttachment> {
        let index = self.slot_index(slot)?;
        let mut matches = self
            .skin(skin)?
            .attachments
            .iter()
            .filter_map(|((s, _), &a)| (*s == index).then_some(a));
        let first = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        self.attachments.get(first)
    }

    /// 兼容逐帧权重查询。含多条时间轴时用 `bone_world_tracks` 保留轨内插值边界。
    /// 角度以第一个样本为基准按最短弧累加。
    pub fn bone_world(&self, bone: usize, samples: &[FrameWeight]) -> GpuBoneMatrix {
        self.solve_chain(bone, |index| {
            self.blend_local(
                index,
                samples.iter().map(|s| {
                    (
                        self.bone_locals[s.frame * self.bones.len() + index],
                        s.weight,
                    )
                }),
            )
        })
    }

    fn solve_chain(&self, bone: usize, local: impl Fn(usize) -> BonePose) -> GpuBoneMatrix {
        // 烘焙和 cooked 解码均已校验层级上限；阴影等逐帧骨骼查询无需分配。
        let mut chain = [0; MAX_BONE_DEPTH];
        let mut depth = 0;
        let mut next = Some(bone);
        while let Some(index) = next {
            chain[depth] = index;
            depth += 1;
            next = self.bones[index].parent;
        }
        let mut parent: Option<BonePose> = None;
        for &index in chain[..depth].iter().rev() {
            let mut pose = local(index);
            update_bone_world(&mut pose, parent.as_ref());
            parent = Some(pose);
        }
        let world = parent.expect("骨骼链至少包含自身");
        GpuBoneMatrix {
            a: world.a,
            b: world.b,
            c: world.c,
            d: world.d,
            world_x: world.world_x,
            world_y: world.world_y,
        }
    }

    pub fn mix_duration(&self, from: usize, to: usize) -> Option<f32> {
        if from >= self.clips.len() || to >= self.clips.len() {
            return None;
        }
        Some(self.mix_durations[from * self.clips.len() + to])
    }
}

mod build;
pub mod cooked;
mod settings;
mod tracks;
pub use tracks::TrackSample;
#[cfg(test)]
pub(crate) mod tests;

pub use build::bake;
pub use settings::{BakeSettings, MixRule, MixSettings};
