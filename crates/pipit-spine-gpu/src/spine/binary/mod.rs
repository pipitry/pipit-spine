//! Spine 4.x `.skel` 二进制格式解析器。
//!
//! 布局依据 spine-csharp 4.3 `SkeletonBinary.cs`：大端序基础类型 + 7bit 变长整数 +
//! 字符串表引用。保留游戏播放所需的 Region、时间轴与事件。

use crate::spine::atlas::Atlas;
use crate::spine::data::*;
use crate::spine::{CURVE_BEZIER, CURVE_STEPPED};
use anyhow::{Context, Result, bail};

// 附件类型标志，见 SkeletonBinary.cs 的 AttachmentType。
const ATTACHMENT_REGION: u8 = 0;
const ATTACHMENT_BOUNDINGBOX: u8 = 1;
const ATTACHMENT_MESH: u8 = 2;
const ATTACHMENT_LINKEDMESH: u8 = 3;
const ATTACHMENT_PATH: u8 = 4;
const ATTACHMENT_POINT: u8 = 5;
const ATTACHMENT_CLIPPING: u8 = 6;

// 动画时间轴类型。
const SLOT_ATTACHMENT: u8 = 0;
const SLOT_RGBA: u8 = 1;
const SLOT_RGB: u8 = 2;
const SLOT_RGBA2: u8 = 3;
const SLOT_RGB2: u8 = 4;
const SLOT_ALPHA: u8 = 5;

const BONE_ROTATE: u8 = 0;
const BONE_TRANSLATE: u8 = 1;
const BONE_TRANSLATEX: u8 = 2;
const BONE_TRANSLATEY: u8 = 3;
const BONE_SCALE: u8 = 4;
const BONE_SCALEX: u8 = 5;
const BONE_SCALEY: u8 = 6;
const BONE_SHEAR: u8 = 7;
const BONE_SHEARX: u8 = 8;
const BONE_SHEARY: u8 = 9;
const BONE_INHERIT: u8 = 10;

const ATTACHMENT_DEFORM: u8 = 0;
const ATTACHMENT_SEQUENCE: u8 = 1;

mod attachments;
mod curves;
mod reader;
#[cfg(test)]
mod tests;
mod timelines;
use attachments::read_skin;
use reader::Reader;
use timelines::read_animation;

/// 解析入口。`atlas` 用于为 Region 附件计算顶点偏移与 UV。
pub fn parse(bytes: &[u8], atlas: &Atlas) -> Result<SkeletonData> {
    parse_with_scale(bytes, atlas, 1.0)
}

/// 按指定 scale 解析，示例资产使用 0.01。
pub fn parse_with_scale(bytes: &[u8], atlas: &Atlas, scale: f32) -> Result<SkeletonData> {
    if !scale.is_finite() || scale <= 0.0 {
        bail!("骨架缩放必须是有限正数");
    }
    if atlas.pages.len() != 1 {
        bail!("当前 GPU 渲染仅支持单页图集，实际 {} 页", atlas.pages.len());
    }
    let mut r = Reader::new(bytes);

    r.skip_hash()?;
    let version = r.string()?.unwrap_or_default();
    if !version.starts_with("4.3.") {
        bail!("仅支持 Spine 4.3 二进制格式，实际版本 {version:?}");
    }

    let _x = r.float()?;
    let _y = r.float()?;
    let _width = r.float()?;
    let _height = r.float()?;
    let _reference_scale = r.float()?;
    let nonessential = r.boolean()?;
    if nonessential {
        let _fps = r.float()?;
        let _images_path = r.string()?;
        let _audio_path = r.string()?;
    }

    // 字符串表。
    let string_count = r.int()?;
    let mut strings = Vec::with_capacity(string_count as usize);
    for _ in 0..string_count {
        strings.push(r.string()?);
    }
    r.strings = strings;

    let bones = read_bones(&mut r, scale, nonessential)?;
    let slots = read_slots(&mut r, bones.len(), nonessential)?;

    // 没有约束求解器时明确拒绝，避免静默烘焙错误姿态。
    let constraint_count = r.int()?;
    if constraint_count > 0 {
        bail!("当前烘焙器不支持约束（{constraint_count} 个）");
    }

    // 默认皮肤与命名皮肤。
    let mut skins: Vec<Skin> = Vec::new();
    if let Some(skin) =
        read_skin(&mut r, atlas, scale, true, &slots, nonessential).context("解析默认皮肤")?
    {
        skins.push(skin);
    }
    let skin_count = r.int()?;
    for skin_index in 0..skin_count {
        if let Some(skin) = read_skin(&mut r, atlas, scale, false, &slots, nonessential)
            .with_context(|| format!("解析第 {skin_index} 个命名皮肤"))?
        {
            skins.push(skin);
        }
    }

    let event_definitions = read_event_definitions(&mut r)?;

    // 动画。
    let animation_count = r.int()?;
    let mut animations = Vec::with_capacity(animation_count as usize);
    for _ in 0..animation_count {
        let name = r.string()?.unwrap_or_default();
        animations.push(
            read_animation(
                &mut r,
                name.clone(),
                scale,
                &slots,
                &event_definitions,
                nonessential,
            )
            .with_context(|| format!("解析动画 {name:?}"))?,
        );
    }

    Ok(SkeletonData {
        version,
        scale,
        bones,
        slots,
        skins,
        animations,
    })
}

fn read_bones(r: &mut Reader<'_>, scale: f32, nonessential: bool) -> Result<Vec<BoneData>> {
    let bone_count = r.int()?;
    let mut bones = Vec::with_capacity(bone_count as usize);
    for i in 0..bone_count {
        let name = r.string()?.unwrap_or_default();
        let parent = if i == 0 {
            None
        } else {
            Some(r.int()? as usize)
        };
        let rotation = r.float()?;
        let x = r.float()? * scale;
        let y = r.float()? * scale;
        let scale_x = r.float()?;
        let scale_y = r.float()?;
        let shear_x = r.float()?;
        let shear_y = r.float()?;
        let inherit = Inherit::from_index(r.sbyte()?);
        let length = r.float()? * scale;
        let skin_required = r.boolean()?;
        if nonessential {
            let _color = r.int32()?;
            let _icon = r.string()?;
            let _icon_size = r.float()?;
            let _icon_rotation = r.float()?;
            let _visible = r.boolean()?;
        }
        bones.push(BoneData {
            skin_required,
            name,
            parent,
            rotation,
            x,
            y,
            scale_x,
            scale_y,
            shear_x,
            shear_y,
            inherit,
            length,
        });
    }
    Ok(bones)
}

fn read_slots(r: &mut Reader<'_>, bone_count: usize, nonessential: bool) -> Result<Vec<SlotData>> {
    let slot_count = r.int()?;
    let mut slots = Vec::with_capacity(slot_count as usize);
    for i in 0..slot_count {
        let name = r.string()?.unwrap_or_default();
        let bone = r.int()? as usize;
        let color = rgba8888_to_color(r.int32()? as u32);
        let dark = r.int32()?;
        let dark_color = if dark == -1 {
            [0.0; 4]
        } else {
            let rgb = dark as u32;
            [
                ((rgb >> 16) & 255) as f32 / 255.0,
                ((rgb >> 8) & 255) as f32 / 255.0,
                (rgb & 255) as f32 / 255.0,
                1.0,
            ]
        };
        let attachment = r.string_ref()?;
        let blend_mode = r.int()?;
        if blend_mode != 0 {
            bail!("槽位 {name:?} 使用了尚不支持的混合模式 {blend_mode}");
        }
        if nonessential {
            let _visible = r.boolean()?;
        }
        if bone >= bone_count {
            bail!("槽位 {i} 引用了越界骨骼 {bone}");
        }
        slots.push(SlotData {
            name,
            bone,
            color,
            dark_color,
            attachment,
        });
    }
    Ok(slots)
}

fn read_event_definitions(r: &mut Reader<'_>) -> Result<Vec<AnimationEvent>> {
    // 事件定义为时间轴提供名称、字符串默认值与音频元数据。
    let event_count = r.int()?;
    let mut event_definitions = Vec::new();
    for _ in 0..event_count {
        let name = r.string()?.unwrap_or_default();
        let int_value = r.varint(false)?;
        let float_value = r.float()?;
        let string_value = r.string()?;
        let audio_path = r.string()?;
        let audio = if let Some(path) = audio_path {
            Some(EventAudio {
                path,
                volume: r.float()?,
                balance: r.float()?,
            })
        } else {
            None
        };
        event_definitions.push(AnimationEvent {
            time: 0.0,
            name,
            int_value,
            float_value,
            string_value,
            audio,
        });
    }
    Ok(event_definitions)
}

/// RGBA8888 位打包转成线性 [0,1] 颜色，顺序为 r,g,b,a。
fn rgba8888_to_color(raw: u32) -> [f32; 4] {
    [
        ((raw >> 24) & 0xff) as f32 / 255.0,
        ((raw >> 16) & 0xff) as f32 / 255.0,
        ((raw >> 8) & 0xff) as f32 / 255.0,
        (raw & 0xff) as f32 / 255.0,
    ]
}
