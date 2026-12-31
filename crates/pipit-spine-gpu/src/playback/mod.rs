//! 每实体播放、外观与部件访问。热路径只推进时间与采样索引，不求解骨骼。

use crate::spine::bake::{BakedAttachment, BakedRig, GpuBoneMatrix, TrackSample};
use crate::spine::data::AnimationEvent;
use anyhow::{Context, Result, ensure};
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
};

pub use pipit_playback::{PlayMode, PlaybackEvent};

#[derive(Debug, Clone)]
struct Track {
    clip: usize,
    time: f64,
    duration: f32,
    next_event: f32,
    // 在 64 位上为双精度相位腾出 4 字节；超长事件表走无索引路径。
    event_index: u32,
    ordered_events: bool,
    mode: PlayMode,
    completed: bool,
}

impl Track {
    // 读出不晚于相位的最大 f32，保证采样和读档不会越过尚未派发的键。
    fn sample_time(&self) -> f32 {
        let time = self.time as f32;
        let at_end = time > 0.0 && time == self.duration;
        if f64::from(time) > self.time
            || (at_end && (self.mode == PlayMode::Loop || !self.completed))
        {
            time.next_down()
        } else {
            time
        }
    }
}

#[derive(Debug, Clone)]
enum MixSource {
    Playing(Track),
    // 打断补间时冻结当前采样权重，避免从旧目标重新开始而产生姿态跳变。
    Frozen(Vec<TrackSample>),
}

#[derive(Debug, Clone)]
struct Transition {
    source: MixSource,
    elapsed: f32,
    duration: f32,
}

#[derive(Debug, Clone, Default)]
struct ResolvedSlot {
    layers: Vec<usize>,
    default_attachment: Option<usize>,
}

/// 每实体的播放与外观状态；启用 `render` 时可用 `SpineAssets::instance` 创建带共享渲染资源的实体。
/// Clone 只共享只读 rig，播放、皮肤、隐藏状态均独立。
#[derive(Debug, Clone)]
#[repr(C)]
pub struct Spine {
    // 把每次推进都访问的字段放在一起，普通帧无须追到 rig、队列或外观数据。
    current: Track,
    speed: f32,
    paused: bool,
    pending: Vec<PlaybackEvent>,
    transition: Option<Transition>,
    layers: Vec<mixing::Layer>,
    base_weight: f32,
    rig: Arc<BakedRig>,
    queue: VecDeque<(usize, PlayMode)>,
    mix_override: Option<f32>,
    skins: Vec<String>,
    /// 每槽位按皮肤叠放顺序保存附件编号，名称只存于共享 rig。
    resolved: Vec<ResolvedSlot>,
    skin_key: Option<u64>,
    active_bones: Vec<bool>,
    /// 大多数实例没有隐藏槽位，按需分配，每个字覆盖 64 个槽位。
    hidden: Vec<u64>,
    attachment_overrides: HashMap<usize, Option<String>>,
    tint: [f32; 4],
    flash: [f32; 4],
    secondary_flash: [f32; 4],
    /// 分离闪光通道覆盖的槽位（如防具），为空时所有槽位共用 `flash`。
    secondary_flash_slots: Vec<u64>,
    /// 忽略本体 RGB 乘色、仅保留实体整体透明度的槽位（如二类手持防具）。
    tint_exempt_slots: Vec<u64>,
}

mod appearance;
mod mixing;
mod persistence;
mod snapshot;
pub use persistence::PlaybackSnapshot;
#[cfg(test)]
mod tests;
mod track;
pub use snapshot::{PartQuad, SpinePart};
pub use track::EVENT_BUDGET;

impl Spine {
    pub fn new(rig: Arc<BakedRig>, animation: &str, mode: PlayMode) -> Result<Self> {
        let clip = rig
            .animation_index(animation)
            .with_context(|| format!("未知动画 {animation:?}"))?;
        let mut instance = Self {
            hidden: Vec::new(),
            current: Track::new(&rig, clip, mode),
            rig,
            transition: None,
            layers: Vec::new(),
            base_weight: 1.0,
            queue: VecDeque::new(),
            pending: Vec::new(),
            speed: 1.0,
            paused: false,
            mix_override: None,
            skins: Vec::new(),
            resolved: Vec::new(),
            skin_key: None,
            active_bones: Vec::new(),
            attachment_overrides: HashMap::new(),
            tint: [1.0; 4],
            flash: [0.0; 4],
            secondary_flash: [0.0; 4],
            secondary_flash_slots: Vec::new(),
            tint_exempt_slots: Vec::new(),
        };
        instance.set_skin_layers(&[])?;
        instance.emit_started();
        Ok(instance)
    }

    pub fn rig(&self) -> &BakedRig {
        &self.rig
    }

    pub(crate) fn shared_rig(&self) -> &Arc<BakedRig> {
        &self.rig
    }

    pub fn animation(&self) -> &str {
        &self.rig.clips[self.current.clip].name
    }

    pub fn time(&self) -> f32 {
        self.current.sample_time()
    }

    pub fn speed(&self) -> f32 {
        self.speed
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn is_complete(&self) -> bool {
        self.current.completed
    }

    /// 清理对象池实例的队列、事件、补间、皮肤、隐藏、附件覆盖、颜色、暂停和速度。
    pub fn reset(&mut self, animation: &str, mode: PlayMode) -> Result<()> {
        *self = Self::new(self.rig.clone(), animation, mode)?;
        Ok(())
    }
}
