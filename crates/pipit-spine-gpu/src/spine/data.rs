//! Spine 4.3 骨架数据的运行时表示。
//!
//! 保留骨骼、槽位、Region 附件、皮肤、动画时间轴与事件。
//! Mesh/BoundingBox/Path/Point/Clipping 等附件在解析阶段被读取并丢弃（结构仍需正确跳过）。

use std::collections::HashMap;

/// 骨骼继承模式，对应 spine-csharp 的 `InheritEnum`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Inherit {
    Normal,
    OnlyTranslation,
    NoRotationOrReflection,
    NoScale,
    NoScaleOrReflection,
}

impl Inherit {
    pub fn from_index(i: i8) -> Self {
        match i {
            0 => Inherit::Normal,
            1 => Inherit::OnlyTranslation,
            2 => Inherit::NoRotationOrReflection,
            3 => Inherit::NoScale,
            4 => Inherit::NoScaleOrReflection,
            _ => Inherit::Normal,
        }
    }
}

/// 骨骼的 setup 姿态（动画时间轴在其上叠加）。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BoneData {
    pub name: String,
    pub parent: Option<usize>,
    pub rotation: f32,
    pub x: f32,
    pub y: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub shear_x: f32,
    pub shear_y: f32,
    pub inherit: Inherit,
    pub length: f32,
    /// 仅在所选皮肤引用该骨骼或其后代时激活。
    pub skin_required: bool,
}

/// 槽位（绘制单元）的 setup 数据。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SlotData {
    pub name: String,
    pub bone: usize,
    pub color: [f32; 4],
    /// RGB 为暗色通道，A 标记是否启用双色染色；未启用时全零。
    pub dark_color: [f32; 4],
    pub attachment: Option<String>,
}

/// Region 附件的几何定义。
///
/// 顶点与 UV 均为 8 个 float，索引常量见 [`crate::spine::BL`] 等。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RegionAttachment {
    pub name: String,
    pub path: String,
    pub color: [f32; 4],
    /// 附件局部空间的四角偏移，顺序 BL, UL, UR, BR。
    pub offsets: [f32; 8],
    /// 对应的纹理坐标，顺序与 `offsets` 一致。
    pub uvs: [f32; 8],
}

/// 一个皮肤：`(slot, placeholder) -> 附件`。
#[derive(Debug, Clone, Default)]
pub struct Skin {
    pub name: String,
    pub attachments: HashMap<(usize, String), RegionAttachment>,
    /// 皮肤激活的骨骼；即使没有附件条目，皮肤也可以控制部件可见性。
    pub bones: Vec<usize>,
}

impl Skin {
    pub fn get(&self, slot: usize, placeholder: &str) -> Option<&RegionAttachment> {
        self.attachments.get(&(slot, placeholder.to_string()))
    }
}

/// 单通道曲线（rotate / translateX / scaleX ...）。
#[derive(Debug, Clone, Default)]
pub struct Curve1 {
    pub frames: Vec<f32>,
    pub values: Vec<f32>,
    /// 每帧之后的插值方式，取值见 [`crate::spine::CURVE_STEPPED`] 等；长度与 `frames` 相同。
    pub curve_type: Vec<u8>,
    /// 贝塞尔控制点，仅当对应 `curve_type == CURVE_BEZIER` 时有效。
    pub bezier: Vec<[f32; 4]>,
}

/// 双通道曲线（translate / scale / shear）。
#[derive(Debug, Clone, Default)]
pub struct Curve2 {
    pub frames: Vec<f32>,
    pub values: Vec<[f32; 2]>,
    pub curve_type: Vec<u8>,
    pub bezier: Vec<[f32; 4]>,
}

/// 骨骼动画时间轴。
#[derive(Debug, Clone)]
pub enum BoneTimeline {
    Rotate { bone: usize, curve: Curve1 },
    Translate { bone: usize, curve: Curve2 },
    TranslateX { bone: usize, curve: Curve1 },
    TranslateY { bone: usize, curve: Curve1 },
    Scale { bone: usize, curve: Curve2 },
    ScaleX { bone: usize, curve: Curve1 },
    ScaleY { bone: usize, curve: Curve1 },
    Shear { bone: usize, curve: Curve2 },
    ShearX { bone: usize, curve: Curve1 },
    ShearY { bone: usize, curve: Curve1 },
}

/// 槽位颜色时间轴。
#[derive(Debug, Clone)]
pub enum SlotTimeline {
    TwoColor {
        slot: usize,
        light: Curve4,
        dark: Curve3,
        alpha: bool,
    },
    /// 切换附件，值为 setup 皮肤的 placeholder；`None` 表示隐藏该槽位。
    Attachment {
        slot: usize,
        frames: Vec<f32>,
        values: Vec<Option<String>>,
    },
    /// RGBA，4 通道。
    Rgba { slot: usize, curve: Curve4 },
    /// RGB，3 通道。
    Rgb { slot: usize, curve: Curve3 },
    /// Alpha，1 通道。
    Alpha { slot: usize, curve: Curve1 },
}

/// 三通道曲线（RGB）。
#[derive(Debug, Clone, Default)]
pub struct Curve3 {
    pub frames: Vec<f32>,
    pub values: Vec<[f32; 3]>,
    pub curve_type: Vec<u8>,
    pub bezier: Vec<[f32; 4]>,
}

/// 四通道曲线（RGBA）。
#[derive(Debug, Clone, Default)]
pub struct Curve4 {
    pub frames: Vec<f32>,
    pub values: Vec<[f32; 4]>,
    pub curve_type: Vec<u8>,
    pub bezier: Vec<[f32; 4]>,
}

/// 一个动画。
#[derive(Debug, Clone, Default)]
pub struct Animation {
    pub name: String,
    pub duration: f32,
    pub bone_timelines: Vec<BoneTimeline>,
    pub slot_timelines: Vec<SlotTimeline>,
    /// 绘制顺序关键帧。值为 `绘制序号 -> slot` 的完整映射。
    pub draw_order: Vec<(f32, Vec<usize>)>,
    pub events: Vec<AnimationEvent>,
}

pub use pipit_playback::{AnimationEvent, EventAudio};

impl Animation {
    pub fn find<'a>(anims: &'a [Animation], name: &str) -> Option<&'a Animation> {
        anims.iter().find(|a| a.name == name)
    }
}

/// 整份骨架数据。
#[derive(Debug, Clone)]
pub struct SkeletonData {
    pub version: String,
    /// 解析时施加的缩放（源资产为 0.01）。
    pub scale: f32,
    pub bones: Vec<BoneData>,
    pub slots: Vec<SlotData>,
    pub skins: Vec<Skin>,
    pub animations: Vec<Animation>,
}

impl SkeletonData {
    /// 按名称查找皮肤；`None` 表示使用 setup 皮肤。
    pub fn skin(&self, name: Option<&str>) -> Option<&Skin> {
        match name {
            None => None,
            Some(n) => self.skins.iter().find(|s| s.name == n),
        }
    }

    pub fn animation(&self, name: &str) -> Option<&Animation> {
        Animation::find(&self.animations, name)
    }

    /// 骨骼深度优先顺序（父先于子）。Spine 二进制本身保证父索引小于子索引，这里做一次校验。
    pub fn is_topologically_sorted(&self) -> bool {
        self.bones
            .iter()
            .enumerate()
            .all(|(i, b)| b.parent.is_none_or(|p| p < i))
    }
}
