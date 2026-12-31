use super::*;
use crate::spine::{CURVE_STEPPED, pose::Pose};
use anyhow::{Context, ensure};

// 局部线性插值相对官方曲线的允许误差；超出时在区间中点补采样。
// 位移按缩放前骨架像素，角度按度，缩放按相对值，颜色按 8 位通道。
const POSITION_TOLERANCE: f32 = 0.5;
const ANGLE_TOLERANCE: f32 = 0.5;
const SCALE_TOLERANCE: f32 = 0.005;
const COLOR_TOLERANCE: f32 = 1.0 / 255.0;
/// 误差细分的最短区间（秒），远小于 144 Hz 显示的一帧；角度连续性细分不受此限。
const MIN_INTERVAL: f32 = 1.0 / 3840.0;

/// 将原始曲线求值为共享数据表，并保留所有关键帧和不连续边界。
pub fn bake(data: &SkeletonData, settings: &BakeSettings) -> Result<BakedRig> {
    validate_bake_inputs(data, settings)?;
    let mut rig = BakedRig {
        bones: data.bones.clone(),
        slots: data.slots.clone(),
        skins: Vec::new(),
        attachments: Vec::new(),
        clips: Vec::new(),
        bone_locals: Vec::new(),
        slot_colors: Vec::new(),
        slot_dark_colors: Vec::new(),
        sample_rate: settings.sample_rate,
        bounds: [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ],
        mix_durations: Vec::new(),
    };
    bake_skins(data, &mut rig)?;
    let mut pose = Pose::from_setup(data);
    pose.update_world(data);
    append_frame(&mut rig, &pose)?;
    for animation in &data.animations {
        let clip = bake_animation_clip(data, animation, settings.sample_rate, &mut rig, &mut pose)?;
        rig.clips.push(clip);
    }
    for from in &rig.clips {
        for to in &rig.clips {
            rig.mix_durations
                .push(settings.mix.resolve(&from.name, &to.name));
        }
    }
    // 与解码共用结构校验：层级深度、角度连续性、帧范围等。
    cooked::validate(&rig, "atlas.png")?;
    rig.clips.iter_mut().for_each(BakedClip::index_frames);
    Ok(rig)
}

fn validate_bake_inputs(data: &SkeletonData, settings: &BakeSettings) -> Result<()> {
    ensure!(
        settings.sample_rate.is_finite() && settings.sample_rate > 0.0,
        "采样率必须是有限正数"
    );
    ensure!(
        !data.bones.is_empty() && data.is_topologically_sorted(),
        "骨骼必须非空并按父先于子排序"
    );
    ensure!(!data.animations.is_empty(), "骨架没有动画");
    ensure!(
        settings.mix.default_duration.is_finite() && settings.mix.default_duration >= 0.0,
        "补间时长必须是有限非负数"
    );
    for rule in &settings.mix.overrides {
        ensure!(
            rule.duration.is_finite() && rule.duration >= 0.0,
            "补间规则的时长必须是有限非负数"
        );
        ensure!(
            rule.from.is_some() || rule.to.is_some(),
            "双通配规则应使用 default_duration"
        );
        for name in [&rule.from, &rule.to].into_iter().flatten() {
            ensure!(
                data.animation(name).is_some(),
                "补间规则引用未知动画 {name:?}"
            );
        }
    }
    for slot in &data.slots {
        ensure!(
            slot.bone < data.bones.len(),
            "槽位 {:?} 引用越界骨骼",
            slot.name
        );
    }
    Ok(())
}

fn bake_skins(data: &SkeletonData, rig: &mut BakedRig) -> Result<()> {
    for skin in &data.skins {
        ensure!(
            skin.bones.iter().all(|&bone| bone < data.bones.len()),
            "皮肤 {:?} 引用越界骨骼",
            skin.name
        );
        let mut baked = BakedSkin {
            name: skin.name.clone(),
            bones: skin.bones.clone(),
            attachments: HashMap::new(),
        };
        // HashMap 迭代无序；排序保证附件编号与烘焙产物可重复。
        let mut entries: Vec<_> = skin.attachments.iter().collect();
        entries.sort_by_key(|(key, _)| *key);
        for ((slot, placeholder), attachment) in entries {
            let bone = data.slots.get(*slot).context("附件引用越界槽位")?.bone;
            baked
                .attachments
                .insert((*slot, placeholder.clone()), rig.attachments.len());
            rig.attachments.push(BakedAttachment {
                slot: *slot,
                bone,
                placeholder: placeholder.clone(),
                region: attachment.clone(),
            });
        }
        rig.skins.push(baked);
    }
    ensure!(!rig.attachments.is_empty(), "骨架没有可渲染 Region 附件");
    Ok(())
}

fn bake_animation_clip(
    data: &SkeletonData,
    animation: &Animation,
    sample_rate: f32,
    rig: &mut BakedRig,
    pose: &mut Pose,
) -> Result<BakedClip> {
    ensure!(
        animation.duration.is_finite() && animation.duration >= 0.0,
        "动画 {:?} 时长无效",
        animation.name
    );
    let frames = (animation.duration * sample_rate).ceil() as usize;
    let initial_frames = frames.checked_add(1).context("烘焙帧数溢出")?.max(2);
    let first_frame = rig.bone_locals.len() / data.bones.len();
    // GPU 运行时以 f32 传帧号，超过可精确表示范围应明确拒绝。
    ensure!(
        first_frame
            .checked_add(initial_frames)
            .is_some_and(|count| count < 1 << 24),
        "烘焙帧数超出 GPU 索引范围"
    );
    let frame_times = collect_animation_frame_times(data, animation, initial_frames)?;
    let frame_count = frame_times.len();
    ensure!(
        first_frame
            .checked_add(frame_count)
            .is_some_and(|count| count < 1 << 24),
        "烘焙帧数超出 GPU 索引范围"
    );
    for &time in &frame_times {
        pose.reset_to_setup(data);
        pose.apply_animation(data, animation, time);
        pose.update_world(data);
        append_frame(rig, pose)?;
    }
    let mut attachments = vec![Vec::new(); data.slots.len()];
    for timeline in &animation.slot_timelines {
        if let SlotTimeline::Attachment {
            slot,
            frames,
            values,
        } = timeline
        {
            attachments[*slot] = frames.iter().copied().zip(values.iter().cloned()).collect();
        }
    }
    Ok(BakedClip {
        name: animation.name.clone(),
        duration: animation.duration,
        first_frame,
        frame_count,
        frame_times,
        frame_hints: Vec::new(),
        events: animation.events.clone(),
        attachments,
        draw_order: animation.draw_order.clone(),
    })
}

fn collect_animation_frame_times(
    data: &SkeletonData,
    animation: &Animation,
    frame_count: usize,
) -> Result<Vec<f32>> {
    let mut frame_times: Vec<_> = (0..frame_count)
        .map(|frame| animation.duration * (frame as f32 / (frame_count - 1) as f32))
        .collect();
    for timeline in &animation.bone_timelines {
        let (frames, types) = match timeline {
            BoneTimeline::Rotate { curve, .. }
            | BoneTimeline::TranslateX { curve, .. }
            | BoneTimeline::TranslateY { curve, .. }
            | BoneTimeline::ScaleX { curve, .. }
            | BoneTimeline::ScaleY { curve, .. }
            | BoneTimeline::ShearX { curve, .. }
            | BoneTimeline::ShearY { curve, .. } => (&curve.frames, &curve.curve_type),
            BoneTimeline::Translate { curve, .. }
            | BoneTimeline::Scale { curve, .. }
            | BoneTimeline::Shear { curve, .. } => (&curve.frames, &curve.curve_type),
        };
        add_curve_times(&mut frame_times, frames, types);
    }
    for timeline in &animation.slot_timelines {
        let (frames, types) = match timeline {
            SlotTimeline::TwoColor { light, .. } => (&light.frames, &light.curve_type),
            SlotTimeline::Rgba { curve, .. } => (&curve.frames, &curve.curve_type),
            SlotTimeline::Rgb { curve, .. } => (&curve.frames, &curve.curve_type),
            SlotTimeline::Alpha { curve, .. } => (&curve.frames, &curve.curve_type),
            SlotTimeline::Attachment { .. } => continue,
        };
        add_curve_times(&mut frame_times, frames, types);
    }
    ensure!(
        frame_times.iter().all(|time| time.is_finite()),
        "动画 {:?} 的关键帧时间无效",
        animation.name
    );
    // 宿主可以用 duration 截短片段；范围外的原始关键帧仍参与求值，不加入采样表。
    frame_times.retain(|time| *time >= 0.0 && *time <= animation.duration);
    frame_times.sort_by(f32::total_cmp);
    frame_times.dedup();
    Ok(refine_times(data, animation, frame_times))
}

fn add_curve_times(times: &mut Vec<f32>, frames: &[f32], types: &[u8]) {
    times.extend_from_slice(frames);
    for (index, &time) in frames.iter().enumerate() {
        // 首帧之前是 setup pose；stepped 和同一时刻的多个关键帧都可能发生瞬时跳变。
        if time > 0.0
            && (index == 0 || types[index - 1] == CURVE_STEPPED || frames[index - 1] == time)
        {
            // 前一个可表示时间作为左侧姿态，保持跳变的准确时刻，也保留其他骨骼的连续运动。
            times.push(time.next_down());
        }
    }
}

/// 二分插入采样点，直到相邻姿态的角度差严格小于 180°（运行时统一按最短弧混合），
/// 且区间内的局部线性插值贴合官方曲线。只差一个 `f32` 的相邻时间之间不会插值，无需细分。
fn refine_times(data: &SkeletonData, animation: &Animation, mut times: Vec<f32>) -> Vec<f32> {
    let pose_at = |time: f32| {
        let mut pose = Pose::from_setup(data);
        pose.apply_animation(data, animation, time);
        pose
    };
    let mut poses: Vec<_> = times.iter().map(|&time| pose_at(time)).collect();
    let mut index = 0;
    while index + 1 < times.len() {
        let (left, right) = (times[index], times[index + 1]);
        let middle = left + (right - left) * 0.5;
        let (a, b) = (&poses[index], &poses[index + 1]);
        let split = middle > left
            && middle < right
            && (angle_jump(a, b)
                || right - left > MIN_INTERVAL
                    && [0.25, 0.5, 0.75].into_iter().any(|t| {
                        exceeds_tolerance(a, b, &pose_at(left + (right - left) * t), t, data.scale)
                    }));
        if split {
            times.insert(index + 1, middle);
            poses.insert(index + 1, pose_at(middle));
        } else {
            index += 1;
        }
    }
    times
}

fn angle_jump(a: &Pose, b: &Pose) -> bool {
    a.bones.iter().zip(&b.bones).any(|(a, b)| {
        [
            (a.rotation, b.rotation),
            (a.shear_x, b.shear_x),
            (a.shear_y, b.shear_y),
        ]
        .iter()
        .any(|(a, b)| (b - a).abs() >= 180.0)
    })
}

fn exceeds_tolerance(a: &Pose, b: &Pose, exact: &Pose, t: f32, scale: f32) -> bool {
    let lerp = |a: f32, b: f32| a + (b - a) * t;
    let bones = a.bones.iter().zip(&b.bones).zip(&exact.bones);
    let colors = a
        .slot_colors
        .iter()
        .chain(&a.slot_dark_colors)
        .zip(b.slot_colors.iter().chain(&b.slot_dark_colors))
        .zip(exact.slot_colors.iter().chain(&exact.slot_dark_colors));
    bones.into_iter().any(|((a, b), e)| {
        [(a.x, b.x, e.x), (a.y, b.y, e.y)]
            .iter()
            .any(|&(a, b, e)| (lerp(a, b) - e).abs() > POSITION_TOLERANCE * scale)
            || [
                (a.rotation, b.rotation, e.rotation),
                (a.shear_x, b.shear_x, e.shear_x),
                (a.shear_y, b.shear_y, e.shear_y),
            ]
            .iter()
            .any(|&(a, b, e)| angle_delta(lerp(a, b), e).abs() > ANGLE_TOLERANCE)
            || [
                (a.scale_x, b.scale_x, e.scale_x),
                (a.scale_y, b.scale_y, e.scale_y),
            ]
            .iter()
            .any(|&(a, b, e)| (lerp(a, b) - e).abs() > SCALE_TOLERANCE * e.abs().max(0.05))
    }) || colors.into_iter().any(|((a, b), e)| {
        (0..4).any(|channel| (lerp(a[channel], b[channel]) - e[channel]).abs() > COLOR_TOLERANCE)
    })
}

/// `pose` 须已求世界变换：局部属性入表，世界矩阵只用于包围盒。
fn append_frame(rig: &mut BakedRig, pose: &Pose) -> Result<()> {
    for bone in &pose.bones {
        let local = GpuBoneLocal::from_pose(bone);
        ensure!(
            bytemuck::cast_ref::<_, [f32; 7]>(&local)
                .iter()
                .chain(&[bone.a, bone.b, bone.c, bone.d, bone.world_x, bone.world_y])
                .all(|n| n.is_finite()),
            "骨骼姿态包含非有限值"
        );
        rig.bone_locals.push(local);
    }
    rig.slot_colors.extend_from_slice(&pose.slot_colors);
    rig.slot_dark_colors
        .extend_from_slice(&pose.slot_dark_colors);
    for attachment in &rig.attachments {
        let bone = &pose.bones[attachment.bone];
        for corner in attachment.region.offsets.as_chunks::<2>().0 {
            let point = [
                corner[0] * bone.a + corner[1] * bone.b + bone.world_x,
                corner[0] * bone.c + corner[1] * bone.d + bone.world_y,
            ];
            rig.bounds[0] = rig.bounds[0].min(point[0]);
            rig.bounds[1] = rig.bounds[1].min(point[1]);
            rig.bounds[2] = rig.bounds[2].max(point[0]);
            rig.bounds[3] = rig.bounds[3].max(point[1]);
        }
    }
    Ok(())
}
