//! 从零实现的 Spine 4.x 运行时：二进制解析、姿态求解、离线烘焙。
//!
//! 覆盖 Region 附件与骨骼/槽位动画的部分特性。Mesh、LinkedMesh 和 Deform 会报错；
//! 部分其他数据仅解析或跳过，GPU 播放能力以 README 中的支持范围为准。

pub mod atlas;
pub mod bake;
pub mod binary;
pub mod data;
pub mod pose;

/// 曲线在该帧之后为线性插值。
pub const CURVE_LINEAR: u8 = 0;
/// 曲线在该帧之后保持值不变。
pub const CURVE_STEPPED: u8 = 1;
/// 曲线在该帧之后为三次贝塞尔。
pub const CURVE_BEZIER: u8 = 2;

/// Region 四角的索引（每角占 2 个 float）。
pub const BL: usize = 0;
pub const UL: usize = 2;
pub const UR: usize = 4;
pub const BR: usize = 6;
