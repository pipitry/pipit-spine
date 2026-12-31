//! 面向游戏的 Spine 4.3 Region 解析、CPU 播放与可选 GPU 渲染库。
//!
//! 烘焙与播放不创建窗口、相机、场景或调试 UI。见仓库的接入文档。

pub mod gpu;
mod packing;
pub mod playback;
mod pose;

#[cfg(feature = "sdl")]
pub mod sdl;
pub mod source;
pub mod spine;

pub mod prelude {
    pub use crate::playback::{PlayMode, PlaybackEvent, Spine, SpinePart};

    pub use crate::spine::bake::{BakeSettings, BakedRig, MixRule, MixSettings};
}
