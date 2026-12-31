//! 宿主加载器与离线工具共用的动画来源描述；不负责文件读取或资源寻址。

use crate::prelude::{BakeSettings, MixRule, MixSettings};
use serde::Deserialize;
use std::io;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RigDescriptor {
    version: u32,
    pub skeleton: String,
    pub atlas: String,
    bake: BakeDescriptor,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BakeDescriptor {
    scale: f32,
    #[serde(default)]
    origin_offset: [f32; 2],
    sample_rate: f32,
    mix: MixDescriptor,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MixDescriptor {
    default_duration: f32,
    overrides: Vec<MixOverride>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MixOverride {
    from: Option<String>,
    to: Option<String>,
    duration: f32,
}

impl RigDescriptor {
    pub fn parse(bytes: &[u8]) -> io::Result<Self> {
        let value: Self = ron::de::from_bytes(bytes).map_err(io::Error::other)?;
        if value.version != 1 {
            return Err(io::Error::other(format!(
                "unsupported unit version {}",
                value.version
            )));
        }
        for path in [&value.skeleton, &value.atlas] {
            if path.is_empty() || path.starts_with('/') || path.contains(':') || path.contains('\\')
            {
                return Err(io::Error::other(format!(
                    "expected relative asset path: {path}"
                )));
            }
        }
        let bake = &value.bake;
        if !bake.scale.is_finite()
            || !bake.origin_offset.iter().all(|value| value.is_finite())
            || bake.scale <= 0.0
            || !bake.sample_rate.is_finite()
            || bake.sample_rate <= 0.0
        {
            return Err(io::Error::other(
                "scale and sample_rate must be finite positive numbers; origin_offset must be finite",
            ));
        }
        for duration in std::iter::once(bake.mix.default_duration)
            .chain(bake.mix.overrides.iter().map(|rule| rule.duration))
        {
            if !duration.is_finite() || duration < 0.0 {
                return Err(io::Error::other(
                    "mix duration must be finite and nonnegative",
                ));
            }
        }
        Ok(value)
    }

    pub fn settings(&self) -> BakeSettings {
        BakeSettings {
            scale: self.bake.scale,
            origin_offset: self.bake.origin_offset,
            sample_rate: self.bake.sample_rate,
            mix: MixSettings {
                default_duration: self.bake.mix.default_duration,
                overrides: self
                    .bake
                    .mix
                    .overrides
                    .iter()
                    .map(|rule| MixRule {
                        from: rule.from.clone(),
                        to: rule.to.clone(),
                        duration: rule.duration,
                    })
                    .collect(),
            },
        }
    }
}
