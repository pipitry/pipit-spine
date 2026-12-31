//! 姿态求值：把 setup 姿态 + 动画时间轴解算成每骨骼的世界变换。
//!
//! 插值语义与 spine-csharp 4.3 对齐：
//! - rotate / translate / shear 是**相对 setup 的增量**（`GetRelativeValue`）
//! - scale 是**相对 setup 的乘数**（`GetScaleValue`）
//! - alpha = 1 且从 setup 混合时，上述两式退化为 `setup + value` 与 `value * setup`

use crate::spine::data::{Animation, BoneTimeline, Inherit, SkeletonData};
use curves::frame_index;

/// 单根骨骼的局部（已应用动画）与全局变换。
#[derive(Debug, Clone, Copy)]
pub struct BonePose {
    pub x: f32,
    pub y: f32,
    pub rotation: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub shear_x: f32,
    pub shear_y: f32,
    pub inherit: Inherit,
    /// 世界变换矩阵 `[a b; c d]` 与平移，列主序为 (a, b, c, d)。
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub world_x: f32,
    pub world_y: f32,
}

/// 一整套姿态。
#[derive(Debug, Clone)]
pub struct Pose {
    pub bones: Vec<BonePose>,
    pub slot_colors: Vec<[f32; 4]>,
    pub slot_dark_colors: Vec<[f32; 4]>,
    pub slot_attachments: Vec<Option<String>>,
}

impl Pose {
    /// 从骨架数据的 setup 姿态构造。
    pub fn from_setup(data: &SkeletonData) -> Self {
        let bones = data
            .bones
            .iter()
            .map(|b| BonePose {
                x: b.x,
                y: b.y,
                rotation: b.rotation,
                scale_x: b.scale_x,
                scale_y: b.scale_y,
                shear_x: b.shear_x,
                shear_y: b.shear_y,
                inherit: b.inherit,
                a: 1.0,
                b: 0.0,
                c: 0.0,
                d: 1.0,
                world_x: 0.0,
                world_y: 0.0,
            })
            .collect();
        let slot_colors = data.slots.iter().map(|s| s.color).collect();
        let slot_attachments = data.slots.iter().map(|s| s.attachment.clone()).collect();
        Self {
            bones,
            slot_colors,
            slot_dark_colors: data.slots.iter().map(|s| s.dark_color).collect(),
            slot_attachments,
        }
    }

    /// 复位到 setup 姿态。
    pub fn reset_to_setup(&mut self, data: &SkeletonData) {
        for (pose, b) in self.bones.iter_mut().zip(&data.bones) {
            pose.x = b.x;
            pose.y = b.y;
            pose.rotation = b.rotation;
            pose.scale_x = b.scale_x;
            pose.scale_y = b.scale_y;
            pose.shear_x = b.shear_x;
            pose.shear_y = b.shear_y;
            pose.inherit = b.inherit;
        }
        for (c, s) in self.slot_colors.iter_mut().zip(&data.slots) {
            *c = s.color;
        }
        for (c, s) in self.slot_dark_colors.iter_mut().zip(&data.slots) {
            *c = s.dark_color;
        }
        for (a, s) in self.slot_attachments.iter_mut().zip(&data.slots) {
            *a = s.attachment.clone();
        }
    }

    /// 应用动画到给定时间点（秒）。调用前应已复位到 setup 姿态。
    pub fn apply_animation(&mut self, data: &SkeletonData, anim: &Animation, time: f32) {
        for timeline in &anim.bone_timelines {
            // 首个关键帧之前仍是 setup pose，不能提前套用第一个动画值。
            let frames = match timeline {
                BoneTimeline::Rotate { curve, .. }
                | BoneTimeline::TranslateX { curve, .. }
                | BoneTimeline::TranslateY { curve, .. }
                | BoneTimeline::ScaleX { curve, .. }
                | BoneTimeline::ScaleY { curve, .. }
                | BoneTimeline::ShearX { curve, .. }
                | BoneTimeline::ShearY { curve, .. } => &curve.frames,
                BoneTimeline::Translate { curve, .. }
                | BoneTimeline::Scale { curve, .. }
                | BoneTimeline::Shear { curve, .. } => &curve.frames,
            };
            if frames.first().is_none_or(|first| time < *first) {
                continue;
            }
            match timeline {
                BoneTimeline::Rotate { bone, curve } => {
                    let setup = data.bones[*bone].rotation;
                    self.bones[*bone].rotation = setup + curve1_value(curve, time);
                }
                BoneTimeline::Translate { bone, curve } => {
                    let (vx, vy) = curve2_value(curve, time);
                    let setup = &data.bones[*bone];
                    self.bones[*bone].x = setup.x + vx;
                    self.bones[*bone].y = setup.y + vy;
                }
                BoneTimeline::TranslateX { bone, curve } => {
                    self.bones[*bone].x = data.bones[*bone].x + curve1_value(curve, time);
                }
                BoneTimeline::TranslateY { bone, curve } => {
                    self.bones[*bone].y = data.bones[*bone].y + curve1_value(curve, time);
                }
                BoneTimeline::Scale { bone, curve } => {
                    let (sx, sy) = curve2_value(curve, time);
                    let setup = &data.bones[*bone];
                    self.bones[*bone].scale_x = sx * setup.scale_x;
                    self.bones[*bone].scale_y = sy * setup.scale_y;
                }
                BoneTimeline::ScaleX { bone, curve } => {
                    self.bones[*bone].scale_x =
                        curve1_value(curve, time) * data.bones[*bone].scale_x;
                }
                BoneTimeline::ScaleY { bone, curve } => {
                    self.bones[*bone].scale_y =
                        curve1_value(curve, time) * data.bones[*bone].scale_y;
                }
                BoneTimeline::Shear { bone, curve } => {
                    let (vx, vy) = curve2_value(curve, time);
                    let setup = &data.bones[*bone];
                    self.bones[*bone].shear_x = setup.shear_x + vx;
                    self.bones[*bone].shear_y = setup.shear_y + vy;
                }
                BoneTimeline::ShearX { bone, curve } => {
                    self.bones[*bone].shear_x =
                        data.bones[*bone].shear_x + curve1_value(curve, time);
                }
                BoneTimeline::ShearY { bone, curve } => {
                    self.bones[*bone].shear_y =
                        data.bones[*bone].shear_y + curve1_value(curve, time);
                }
            }
        }

        for timeline in &anim.slot_timelines {
            let frames = match timeline {
                crate::spine::data::SlotTimeline::TwoColor { light, .. } => &light.frames,
                crate::spine::data::SlotTimeline::Attachment { frames, .. } => frames,
                crate::spine::data::SlotTimeline::Rgba { curve, .. } => &curve.frames,
                crate::spine::data::SlotTimeline::Rgb { curve, .. } => &curve.frames,
                crate::spine::data::SlotTimeline::Alpha { curve, .. } => &curve.frames,
            };
            if frames.first().is_none_or(|first| time < *first) {
                continue;
            }
            match timeline {
                crate::spine::data::SlotTimeline::TwoColor {
                    slot,
                    light,
                    dark,
                    alpha,
                } => {
                    let mut rgba = curve4_value(light, time);
                    if !alpha {
                        rgba[3] = self.slot_colors[*slot][3];
                    }
                    self.slot_colors[*slot] = rgba;
                    let rgb = curve3_value(dark, time);
                    self.slot_dark_colors[*slot] = [rgb[0], rgb[1], rgb[2], 1.0];
                }
                crate::spine::data::SlotTimeline::Attachment {
                    slot,
                    frames,
                    values,
                } => {
                    let idx = frame_index(frames, time);
                    self.slot_attachments[*slot] = values[idx].clone();
                }
                crate::spine::data::SlotTimeline::Rgba { slot, curve } => {
                    self.slot_colors[*slot] = curve4_value(curve, time);
                }
                crate::spine::data::SlotTimeline::Rgb { slot, curve } => {
                    let rgb = curve3_value(curve, time);
                    let alpha = self.slot_colors[*slot][3];
                    self.slot_colors[*slot] = [rgb[0], rgb[1], rgb[2], alpha];
                }
                crate::spine::data::SlotTimeline::Alpha { slot, curve } => {
                    self.slot_colors[*slot][3] = curve1_value(curve, time);
                }
            }
        }
    }
}

mod curves;
#[cfg(test)]
mod tests;
mod world;

pub(crate) use world::update_bone_world;

pub use curves::{curve1_value, curve2_value, curve3_value, curve4_value};
