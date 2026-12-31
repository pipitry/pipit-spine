//! 离线烘焙容器：版本化元数据 + little-endian 骨骼局部属性/颜色，不保存脚本或实时骨架求值器。

use super::*;
use anyhow::{Context, ensure};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// 第 3 版增加双色暗色通道；旧版产物须重新打包。
const MAGIC: &[u8; 8] = b"BSGPU\0\0\x03";
const BONE_FLOATS: usize = 7;
const HEADER: usize = 20;
const MAX_BYTES: usize = 128 * 1024 * 1024;

#[derive(Serialize)]
struct MetadataRef<'a> {
    texture: &'a str,
    rig: &'a BakedRig,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    texture: String,
    rig: BakedRig,
}

pub fn encode(rig: &BakedRig, texture: &str) -> Result<Vec<u8>> {
    validate(rig, texture)?;
    let metadata = serde_json::to_vec(&MetadataRef { texture, rig })?;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(MAGIC);
    for length in [metadata.len(), rig.bone_locals.len(), rig.slot_colors.len()] {
        bytes.extend_from_slice(&u32::try_from(length)?.to_le_bytes());
    }
    bytes.extend_from_slice(&metadata);
    for value in bytemuck::cast_slice::<GpuBoneLocal, f32>(&rig.bone_locals)
        .iter()
        .chain(rig.slot_colors.iter().flatten())
        .chain(rig.slot_dark_colors.iter().flatten())
    {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    ensure!(bytes.len() <= MAX_BYTES, "GPU 动画超过容器容量");
    Ok(bytes)
}

pub fn decode(bytes: &[u8]) -> Result<(BakedRig, String)> {
    ensure!(
        bytes.len() >= HEADER && bytes.len() <= MAX_BYTES,
        "GPU 动画容器长度无效"
    );
    ensure!(
        &bytes[..8] == MAGIC,
        "不支持的 GPU 动画容器版本，请重新打包资源"
    );
    let lengths: Vec<_> = bytes[8..HEADER]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_le_bytes(*word) as usize)
        .collect();
    let [metadata_len, locals, colors] = lengths[..] else {
        unreachable!()
    };
    let payload_len = locals
        .checked_mul(BONE_FLOATS * 4)
        .and_then(|n| colors.checked_mul(32).and_then(|c| n.checked_add(c)))
        .and_then(|n| n.checked_add(metadata_len))
        .and_then(|n| n.checked_add(HEADER));
    ensure!(
        payload_len == Some(bytes.len()),
        "GPU 动画数据截断或存在多余字节"
    );
    let end = HEADER + metadata_len;
    let Metadata { mut rig, texture } = serde_json::from_slice(&bytes[HEADER..end])?;
    let mut values = bytes[end..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| f32::from_le_bytes(*word));
    rig.bone_locals = (0..locals)
        .map(|_| {
            bytemuck::cast(std::array::from_fn::<f32, BONE_FLOATS, _>(|_| {
                values.next().unwrap()
            }))
        })
        .collect();
    rig.slot_colors = (0..colors)
        .map(|_| std::array::from_fn(|_| values.next().unwrap()))
        .collect();
    rig.slot_dark_colors = (0..colors)
        .map(|_| std::array::from_fn(|_| values.next().unwrap()))
        .collect();
    validate(&rig, &texture)?;
    rig.clips.iter_mut().for_each(BakedClip::index_frames);
    Ok((rig, texture))
}

fn unique<'a>(names: impl Iterator<Item = &'a str>) -> bool {
    let mut seen = HashSet::new();
    names
        .into_iter()
        .all(|name| !name.is_empty() && seen.insert(name))
}

pub(crate) fn validate(rig: &BakedRig, texture: &str) -> Result<()> {
    validate_skeleton_tables(rig, texture)?;
    let frames = validate_frames_and_attachments(rig)?;
    let mut expected_frame = 1;
    for clip in &rig.clips {
        validate_clip(rig, clip, frames, expected_frame)?;
        expected_frame += clip.frame_count;
    }
    ensure!(expected_frame == frames, "GPU 动画存在未引用帧");
    ensure!(
        rig.mix_durations.len() == rig.clips.len() * rig.clips.len()
            && rig.mix_durations.iter().all(|d| d.is_finite() && *d >= 0.0),
        "补间表无效"
    );
    Ok(())
}

fn validate_skeleton_tables(rig: &BakedRig, texture: &str) -> Result<()> {
    ensure!(
        !texture.is_empty()
            && !texture.contains([':', '\\', '#'])
            && texture
                .split('/')
                .all(|part| !matches!(part, "" | "." | "..")),
        "GPU 动画纹理必须是相对路径"
    );
    let bones = rig.bones.len();
    let slots = rig.slots.len();
    ensure!(
        bones > 0 && slots > 0 && !rig.clips.is_empty() && !rig.attachments.is_empty(),
        "GPU 动画缺少骨骼、槽位、附件或片段"
    );
    ensure!(
        unique(rig.bones.iter().map(|b| b.name.as_str()))
            && unique(rig.slots.iter().map(|s| s.name.as_str()))
            && unique(rig.skins.iter().map(|s| s.name.as_str()))
            && unique(rig.clips.iter().map(|c| c.name.as_str())),
        "GPU 动画名称重复或为空"
    );
    let mut depths = Vec::with_capacity(bones);
    for (index, bone) in rig.bones.iter().enumerate() {
        ensure!(
            bone.parent
                .is_none_or(|parent| parent < index && parent < 0xffff),
            "骨骼层级必须父先于子且父索引不能占用根标记"
        );
        depths.push(bone.parent.map_or(1, |parent| depths[parent] + 1));
        ensure!(
            depths[index] <= MAX_BONE_DEPTH,
            "骨骼 {:?} 的层级深度超过 GPU 上限 {MAX_BONE_DEPTH}",
            bone.name
        );
        ensure!(
            [
                bone.x,
                bone.y,
                bone.rotation,
                bone.scale_x,
                bone.scale_y,
                bone.shear_x,
                bone.shear_y,
                bone.length
            ]
            .iter()
            .all(|n| n.is_finite()),
            "骨骼初始姿态含非有限值"
        );
    }
    for slot in &rig.slots {
        ensure!(
            slot.bone < bones
                && slot
                    .color
                    .iter()
                    .chain(&slot.dark_color)
                    .all(|n| n.is_finite()),
            "槽位数据无效"
        );
    }
    Ok(())
}

fn validate_frames_and_attachments(rig: &BakedRig) -> Result<usize> {
    let bones = rig.bones.len();
    let slots = rig.slots.len();
    ensure!(
        rig.sample_rate.is_finite() && rig.sample_rate > 0.0,
        "采样率无效"
    );
    ensure!(
        rig.bounds.iter().all(|n| n.is_finite())
            && rig.bounds[0] <= rig.bounds[2]
            && rig.bounds[1] <= rig.bounds[3],
        "GPU 动画包围盒无效"
    );
    ensure!(
        rig.bone_locals.len().is_multiple_of(bones),
        "骨骼帧长度不匹配"
    );
    let frames = rig.bone_locals.len() / bones;
    ensure!(
        frames > 1
            && frames < 1 << 24
            && rig.slot_colors.len() == frames * slots
            && rig.slot_dark_colors.len() == rig.slot_colors.len(),
        "GPU 骨骼与颜色帧数量不匹配"
    );
    ensure!(
        bytemuck::cast_slice::<GpuBoneLocal, f32>(&rig.bone_locals)
            .iter()
            .chain(rig.slot_colors.iter().flatten())
            .chain(rig.slot_dark_colors.iter().flatten())
            .all(|n| n.is_finite()),
        "GPU 帧含非有限值"
    );
    for attachment in &rig.attachments {
        ensure!(
            attachment.slot < slots && attachment.bone == rig.slots[attachment.slot].bone,
            "附件引用越界或不匹配的槽位/骨骼"
        );
        ensure!(
            attachment
                .region
                .offsets
                .iter()
                .chain(&attachment.region.uvs)
                .chain(&attachment.region.color)
                .all(|n| n.is_finite()),
            "附件几何包含非有限值"
        );
    }
    for skin in &rig.skins {
        ensure!(skin.bones.iter().all(|&b| b < bones), "皮肤引用越界骨骼");
        for ((slot, placeholder), &index) in &skin.attachments {
            let attachment = rig.attachments.get(index).context("皮肤引用越界附件")?;
            ensure!(
                *slot == attachment.slot && *placeholder == attachment.placeholder,
                "皮肤附件映射不匹配"
            );
        }
    }
    Ok(frames)
}

fn validate_clip(
    rig: &BakedRig,
    clip: &BakedClip,
    frames: usize,
    expected_frame: usize,
) -> Result<()> {
    let bones = rig.bones.len();
    let slots = rig.slots.len();
    ensure!(
        clip.duration.is_finite()
            && clip.duration >= 0.0
            && clip.frame_count > 0
            && clip.frame_count == clip.frame_times.len()
            && clip.first_frame == expected_frame
            && clip
                .first_frame
                .checked_add(clip.frame_count)
                .is_some_and(|n| n <= frames),
        "动画 {:?} 的帧范围无效",
        clip.name
    );
    ensure!(
        clip.frame_times.first() == Some(&0.0)
            && clip.frame_times.last() == Some(&clip.duration)
            && clip.frame_times.iter().all(|t| t.is_finite())
            && clip.frame_times.windows(2).all(|w| w[0] < w[1]),
        "动画 {:?} 的采样时间无效",
        clip.name
    );
    // 运行时按最短弧混合角度；只有相邻 f32 时间之间不会插值，允许跳变。
    for (index, pair) in clip.frame_times.windows(2).enumerate() {
        if pair[0].next_up() == pair[1] {
            continue;
        }
        let frame = clip.first_frame + index;
        let left = &rig.bone_locals[frame * bones..(frame + 1) * bones];
        let right = &rig.bone_locals[(frame + 1) * bones..(frame + 2) * bones];
        ensure!(
            left.iter().zip(right).all(|(a, b)| {
                [
                    b.rotation - a.rotation,
                    b.shear_x - a.shear_x,
                    b.shear_y - a.shear_y,
                ]
                .iter()
                .all(|delta| delta.abs() < 180.0)
            }),
            "动画 {:?} 在 {}s 后的相邻采样角度差不小于 180°",
            clip.name,
            pair[0]
        );
    }
    let valid_times = |times: Vec<f32>| {
        times
            .iter()
            .all(|t| t.is_finite() && *t >= 0.0 && *t <= clip.duration)
            && times.windows(2).all(|w| w[0] <= w[1])
    };
    ensure!(
        valid_times(clip.events.iter().map(|e| e.time).collect()),
        "事件时间无效"
    );
    ensure!(
        clip.events.iter().all(|e| !e.name.is_empty()
            && e.float_value.is_finite()
            && e.audio
                .as_ref()
                .is_none_or(|a| a.volume.is_finite() && a.balance.is_finite())),
        "事件载荷无效"
    );
    ensure!(clip.attachments.len() == slots, "动画附件槽位数量无效");
    for keys in &clip.attachments {
        ensure!(
            valid_times(keys.iter().map(|(t, _)| *t).collect()),
            "附件时间无效"
        );
    }
    ensure!(
        valid_times(clip.draw_order.iter().map(|(t, _)| *t).collect()),
        "绘制顺序时间无效"
    );
    for (_, order) in &clip.draw_order {
        ensure!(
            order.len() == slots
                && order.iter().all(|&s| s < slots)
                && order.iter().collect::<HashSet<_>>().len() == slots,
            "绘制顺序不是槽位排列"
        );
    }
    Ok(())
}

pub(super) mod skin_entries {
    use super::*;
    pub fn serialize<S: serde::Serializer>(
        entries: &HashMap<(usize, String), usize>,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        let mut sorted: Vec<_> = entries.iter().collect();
        sorted.sort_by_key(|(key, _)| *key);
        sorted.serialize(serializer)
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<HashMap<(usize, String), usize>, D::Error> {
        let entries = Vec::<((usize, String), usize)>::deserialize(deserializer)?;
        let count = entries.len();
        let map: HashMap<_, _> = entries.into_iter().collect();
        if map.len() != count {
            return Err(serde::de::Error::custom("重复的皮肤附件映射"));
        }
        Ok(map)
    }
}
