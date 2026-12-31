use super::curves::{read_curve1, read_curve2, read_curve3, read_curve4};
use super::*;

pub(super) fn read_animation(
    r: &mut Reader<'_>,
    name: String,
    scale: f32,
    slots: &[SlotData],
    event_definitions: &[AnimationEvent],
    nonessential: bool,
) -> Result<Animation> {
    // 时间轴总数，仅供上游预分配，无解析语义。
    let _timelines_capacity = r.int()?;

    let mut duration: f32 = 0.0;
    let slot_timelines = read_slot_timelines(r, &name, &mut duration)?;
    let bone_timelines = read_bone_timelines(r, &name, scale, &mut duration)?;
    skip_constraint_timelines(r, &mut duration)?;
    reject_attachment_timelines(r, &name)?;
    let draw_order = read_draw_order_timelines(r, &name, slots.len() as i32, &mut duration)?;
    let events = read_event_timelines(r, event_definitions, &mut duration)?;

    if nonessential {
        r.int32()?;
    }

    Ok(Animation {
        name,
        duration,
        bone_timelines,
        slot_timelines,
        draw_order,
        events,
    })
}

fn read_timeline_groups<T>(
    r: &mut Reader<'_>,
    name: &str,
    section: &str,
    mut read_entry: impl FnMut(&mut Reader<'_>, usize, u8, i32) -> Result<T>,
) -> Result<Vec<T>> {
    let mut timelines = Vec::new();
    let group_count = r
        .int()
        .with_context(|| format!("读取 {name:?} 的{section}时间轴组数（位置 {}）", r.pos()))?;
    for _ in 0..group_count {
        let index = r.int()? as usize;
        let timeline_count = r.int()?;
        for _ in 0..timeline_count {
            let kind = r.u8()?;
            let frame_count = r.int()?;
            timelines.push(read_entry(r, index, kind, frame_count)?);
        }
    }
    Ok(timelines)
}

fn read_slot_timelines(
    r: &mut Reader<'_>,
    name: &str,
    duration: &mut f32,
) -> Result<Vec<SlotTimeline>> {
    read_timeline_groups(r, name, "槽位", |r, slot_index, kind, frame_count| {
        match kind {
            SLOT_ATTACHMENT => {
                let mut frames = Vec::with_capacity(frame_count as usize);
                let mut values = Vec::with_capacity(frame_count as usize);
                for _ in 0..frame_count {
                    frames.push(r.float()?);
                    values.push(r.string_ref()?);
                }
                *duration = duration.max(frames.last().copied().unwrap_or(0.0));
                Ok(SlotTimeline::Attachment {
                    slot: slot_index,
                    frames,
                    values,
                })
            }
            // 除附件切换外，颜色时间轴在 frameCount 之后还有一个 bezierCount。
            SLOT_RGBA => {
                let _bezier_count = r.int()?;
                let curve = read_curve4(r, frame_count)?;
                *duration = duration.max(curve.frames.last().copied().unwrap_or(0.0));
                Ok(SlotTimeline::Rgba {
                    slot: slot_index,
                    curve,
                })
            }
            SLOT_RGB => {
                let _bezier_count = r.int()?;
                let curve = read_curve3(r, frame_count)?;
                *duration = duration.max(curve.frames.last().copied().unwrap_or(0.0));
                Ok(SlotTimeline::Rgb {
                    slot: slot_index,
                    curve,
                })
            }
            SLOT_ALPHA => {
                let _bezier_count = r.int()?;
                let curve = read_curve1(r, frame_count, 1.0)?;
                *duration = duration.max(curve.frames.last().copied().unwrap_or(0.0));
                Ok(SlotTimeline::Alpha {
                    slot: slot_index,
                    curve,
                })
            }
            SLOT_RGBA2 | SLOT_RGB2 => {
                let _bezier_count = r.int()?;
                let (light, dark) =
                    super::curves::read_two_color(r, frame_count, kind == SLOT_RGBA2)?;
                *duration = duration.max(light.frames.last().copied().unwrap_or(0.0));
                Ok(SlotTimeline::TwoColor {
                    slot: slot_index,
                    light,
                    dark,
                    alpha: kind == SLOT_RGBA2,
                })
            }
            other => bail!("未知槽位时间轴类型 {other}"),
        }
    })
}

fn read_bone_timelines(
    r: &mut Reader<'_>,
    name: &str,
    scale: f32,
    duration: &mut f32,
) -> Result<Vec<BoneTimeline>> {
    read_timeline_groups(r, name, "骨骼", |r, bone_index, kind, frame_count| {
        if kind == BONE_INHERIT {
            bail!("尚不支持动态骨骼继承时间轴");
        }
        let _bezier_count = r.int()?;
        let timeline = match kind {
            BONE_ROTATE => {
                let curve = read_curve1(r, frame_count, 1.0)?;
                *duration = duration.max(curve.frames.last().copied().unwrap_or(0.0));
                BoneTimeline::Rotate {
                    bone: bone_index,
                    curve,
                }
            }
            BONE_TRANSLATE => {
                let curve = read_curve2(r, frame_count, scale)?;
                *duration = duration.max(curve.frames.last().copied().unwrap_or(0.0));
                BoneTimeline::Translate {
                    bone: bone_index,
                    curve,
                }
            }
            BONE_TRANSLATEX => {
                let curve = read_curve1(r, frame_count, scale)?;
                *duration = duration.max(curve.frames.last().copied().unwrap_or(0.0));
                BoneTimeline::TranslateX {
                    bone: bone_index,
                    curve,
                }
            }
            BONE_TRANSLATEY => {
                let curve = read_curve1(r, frame_count, scale)?;
                *duration = duration.max(curve.frames.last().copied().unwrap_or(0.0));
                BoneTimeline::TranslateY {
                    bone: bone_index,
                    curve,
                }
            }
            BONE_SCALE => {
                let curve = read_curve2(r, frame_count, 1.0)?;
                *duration = duration.max(curve.frames.last().copied().unwrap_or(0.0));
                BoneTimeline::Scale {
                    bone: bone_index,
                    curve,
                }
            }
            BONE_SCALEX => {
                let curve = read_curve1(r, frame_count, 1.0)?;
                *duration = duration.max(curve.frames.last().copied().unwrap_or(0.0));
                BoneTimeline::ScaleX {
                    bone: bone_index,
                    curve,
                }
            }
            BONE_SCALEY => {
                let curve = read_curve1(r, frame_count, 1.0)?;
                *duration = duration.max(curve.frames.last().copied().unwrap_or(0.0));
                BoneTimeline::ScaleY {
                    bone: bone_index,
                    curve,
                }
            }
            BONE_SHEAR => {
                let curve = read_curve2(r, frame_count, 1.0)?;
                *duration = duration.max(curve.frames.last().copied().unwrap_or(0.0));
                BoneTimeline::Shear {
                    bone: bone_index,
                    curve,
                }
            }
            BONE_SHEARX | BONE_SHEARY => {
                let curve = read_curve1(r, frame_count, 1.0)?;
                *duration = duration.max(curve.frames.last().copied().unwrap_or(0.0));
                if kind == BONE_SHEARX {
                    BoneTimeline::ShearX {
                        bone: bone_index,
                        curve,
                    }
                } else {
                    BoneTimeline::ShearY {
                        bone: bone_index,
                        curve,
                    }
                }
            }
            other => bail!("未知骨骼时间轴类型 {other}"),
        };
        Ok(timeline)
    })
}

fn skip_constraint_timelines(r: &mut Reader<'_>, duration: &mut f32) -> Result<()> {
    // IK 约束时间轴。每帧都带一个 flags 字节，mix/softness 是否跟随该字节变化。
    let ik_count = r.int()?;
    for _ in 0..ik_count {
        let _index = r.int()?;
        let frame_count = r.int()?;
        let _bezier_count = r.int()?;
        let mut flags = r.u8()?;
        r.float()?; // time
        if flags & 1 != 0 && flags & 2 != 0 {
            r.float()?; // mix
        }
        if flags & 4 != 0 {
            r.float()?; // softness
        }
        for frame in 0..frame_count {
            if frame == frame_count - 1 {
                break;
            }
            flags = r.u8()?;
            r.float()?; // time2
            if flags & 1 != 0 && flags & 2 != 0 {
                r.float()?;
            }
            if flags & 4 != 0 {
                r.float()?;
            }
            if flags & 64 == 0 && flags & 128 != 0 {
                r.skip(2 * 4 * 4)?; // 两个通道的贝塞尔控制点
            }
        }
    }

    // Transform 约束时间轴：每帧 6 个通道。
    let transform_count = r.int()?;
    for _ in 0..transform_count {
        let _index = r.int()?;
        let frame_count = r.int()?;
        let _bezier_count = r.int()?;
        *duration = duration.max(skip_multi_channel(r, frame_count, 6)?);
    }

    // Path 约束时间轴：PATH_MIX 有 3 个通道，其余 1 个。
    let path_count = r.int()?;
    for _ in 0..path_count {
        let _index = r.int()?;
        let group = r.int()?;
        for _ in 0..group {
            let kind = r.u8()?;
            let frame_count = r.int()?;
            let _bezier_count = r.int()?;
            let channels = if kind == 2 { 3 } else { 1 };
            *duration = duration.max(skip_multi_channel(r, frame_count, channels)?);
        }
    }

    // Physics 时间轴。
    let physics_count = r.int()?;
    for _ in 0..physics_count {
        let _index = r.int()?;
        let group = r.int()?;
        for _ in 0..group {
            let kind = r.u8()?;
            let frame_count = r.int()?;
            if kind == 8 {
                // PHYSICS_RESET：只有时间戳。
                for _ in 0..frame_count {
                    r.float()?;
                }
                continue;
            }
            let _bezier_count = r.int()?;
            *duration = duration.max(skip_multi_channel(r, frame_count, 1)?);
        }
    }

    // Slider 时间轴。
    let slider_count = r.int()?;
    for _ in 0..slider_count {
        let _index = r.int()?;
        let group = r.int()?;
        for _ in 0..group {
            r.sbyte()?;
            let frame_count = r.int()?;
            let _bezier_count = r.int()?;
            *duration = duration.max(skip_multi_channel(r, frame_count, 1)?);
        }
    }
    Ok(())
}

fn reject_attachment_timelines(r: &mut Reader<'_>, name: &str) -> Result<()> {
    // 附件时间轴（deform / sequence）。
    let attachment_count = r
        .int()
        .with_context(|| format!("读取 {name:?} 的附件时间轴组数（位置 {}）", r.pos()))?;
    for _ in 0..attachment_count {
        r.int()?; // skin index
        let slot_group = r.int()?;
        for _ in 0..slot_group {
            r.int()?; // slot index
            let attachment_group = r.int()?;
            if attachment_group > 0 {
                let attachment_name = r.string_ref()?;
                let kind = r.u8()?;
                let _frame_count = r.int()?;
                match kind {
                    ATTACHMENT_DEFORM => {
                        bail!("Deform 时间轴暂不支持（附件 {attachment_name:?}）")
                    }
                    ATTACHMENT_SEQUENCE => bail!("尚不支持 Sequence 时间轴"),
                    other => bail!("未知附件时间轴类型 {other}"),
                }
            }
        }
    }
    Ok(())
}

fn read_draw_order_timelines(
    r: &mut Reader<'_>,
    name: &str,
    slot_count: i32,
    duration: &mut f32,
) -> Result<Vec<(f32, Vec<usize>)>> {
    let mut draw_order = Vec::new();
    let order_count = r
        .int()
        .with_context(|| format!("读取 {name:?} 的绘制顺序关键帧数（位置 {}）", r.pos()))?;
    if order_count > 0 {
        for _ in 0..order_count {
            let time = r.float()?;
            let order = read_draw_order(r, slot_count)
                .with_context(|| format!("读取 {name:?} 的绘制顺序关键帧"))?;
            *duration = duration.max(time);
            draw_order.push((time, order));
        }
    }
    // 绘制顺序 folder 时间轴（4.3）：尚不支持。
    let folder_count = r.int()?;
    if folder_count > 0 {
        bail!("尚不支持 folder 绘制顺序时间轴");
    }
    Ok(draw_order)
}

fn read_event_timelines(
    r: &mut Reader<'_>,
    event_definitions: &[AnimationEvent],
    duration: &mut f32,
) -> Result<Vec<AnimationEvent>> {
    let event_count = r.int()?;
    let mut events = Vec::new();
    for _ in 0..event_count {
        let time = r.float()?;
        *duration = duration.max(time);
        let index = r.int()? as usize;
        let mut event = event_definitions
            .get(index)
            .with_context(|| format!("事件索引越界: {index}"))?
            .clone();
        event.time = time;
        event.int_value = r.varint(false)?;
        event.float_value = r.float()?;
        event.string_value = r.string()?.or(event.string_value);
        if let Some(audio) = &mut event.audio {
            audio.volume = r.float()?;
            audio.balance = r.float()?;
        }
        events.push(event);
    }
    Ok(events)
}

/// 读取一条 `frameCount` 个关键帧、`channels` 个 float 分量的曲线，读完丢弃。
///
/// 每帧边界上的插值字节（linear / stepped / bezier）都需要消费，贝塞尔分支额外带
/// `channels` 组各 4 个控制点。
fn skip_multi_channel(r: &mut Reader<'_>, frame_count: i32, channels: i32) -> Result<f32> {
    if frame_count <= 0 {
        return Ok(0.0);
    }
    let mut time = r.float()?; // 首帧时间
    for _ in 0..channels {
        r.float()?;
    }
    for _ in 0..frame_count - 1 {
        match r.u8()? {
            CURVE_STEPPED => {}
            CURVE_BEZIER => r.skip(channels as usize * 4 * 4)?,
            _ => {}
        }
        time = r.float()?;
        for _ in 0..channels {
            r.float()?;
        }
    }
    Ok(time)
}

/// 复刻 `ReadDrawOrder`：把「变更列表」还原成 slot -> 绘制序号 的完整映射。
pub(super) fn read_draw_order(r: &mut Reader<'_>, slot_count: i32) -> Result<Vec<usize>> {
    let at = r.pos();
    let change_count = r.int()?;
    let mut draw_order = vec![usize::MAX; slot_count.max(0) as usize];
    if change_count == 0 {
        for (i, slot) in draw_order.iter_mut().enumerate() {
            *slot = i;
        }
        return Ok(draw_order);
    }

    let mut unchanged = vec![0usize; (slot_count - change_count).max(0) as usize];
    let mut original_index = 0usize;
    let mut unchanged_index = 0usize;
    for _ in 0..change_count {
        let slot_index = r.int()? as usize;
        while original_index != slot_index {
            unchanged[unchanged_index] = original_index;
            unchanged_index += 1;
            original_index += 1;
        }
        let offset = r.int()?;
        let target = usize::try_from(original_index as i64 + offset as i64)
            .ok()
            .filter(|t| *t < draw_order.len())
            .with_context(|| {
                format!("绘制顺序索引越界: {original_index} + {offset}（段起始 {at}）")
            })?;
        draw_order[target] = original_index;
        original_index += 1;
    }
    while original_index < slot_count as usize {
        unchanged[unchanged_index] = original_index;
        unchanged_index += 1;
        original_index += 1;
    }
    for i in (0..slot_count as usize).rev() {
        if draw_order[i] == usize::MAX {
            unchanged_index -= 1;
            draw_order[i] = unchanged[unchanged_index];
        }
    }
    Ok(draw_order)
}
