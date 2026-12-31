/// None 表示通配；优先级为精确 > from > to > 默认，同级先声明者优先。
#[derive(Debug, Clone)]
pub struct MixRule {
    pub from: Option<String>,
    pub to: Option<String>,
    pub duration: f32,
}

#[derive(Debug, Clone)]
pub struct MixSettings {
    pub default_duration: f32,
    pub overrides: Vec<MixRule>,
}

impl Default for MixSettings {
    fn default() -> Self {
        Self {
            default_duration: 0.1,
            overrides: Vec::new(),
        }
    }
}

impl MixSettings {
    pub(super) fn resolve(&self, from: &str, to: &str) -> f32 {
        for shape in [(true, true), (true, false), (false, true)] {
            if let Some(rule) = self.overrides.iter().find(|rule| {
                (rule.from.is_some(), rule.to.is_some()) == shape
                    && rule.from.as_deref().is_none_or(|name| name == from)
                    && rule.to.as_deref().is_none_or(|name| name == to)
            }) {
                return rule.duration;
            }
        }
        self.default_duration
    }
}

#[derive(Debug, Clone)]
pub struct BakeSettings {
    pub scale: f32,
    /// Spine 根锚点的作者坐标偏移，在烘焙前随 scale 一起缩放。
    pub origin_offset: [f32; 2],
    /// 均匀基础采样率；烘焙另按关键帧、阶跃和局部插值误差补采样。
    pub sample_rate: f32,
    pub mix: MixSettings,
}

impl Default for BakeSettings {
    fn default() -> Self {
        Self {
            scale: 1.0,
            origin_offset: [0.0; 2],
            sample_rate: 30.0,
            mix: MixSettings::default(),
        }
    }
}
