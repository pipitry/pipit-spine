use super::*;

#[test]
fn restored_playback_keeps_release_and_completion_exactly_once() {
    let mut original = player();
    original.play("attack", PlayMode::Once).unwrap();
    original.queue("walk", PlayMode::Loop).unwrap();
    original.advance(0.2);
    let mut restored = player();
    restored
        .restore_playback(&original.playback_snapshot())
        .unwrap();
    for _ in 0..15 {
        assert_eq!(
            original.advance(0.1),
            restored.advance(0.1),
            "读档不能重发或丢失释放/完成事件"
        );
        assert_eq!(original.animation(), restored.animation());
        close(original.time(), restored.time());
    }
    original.play("attack", PlayMode::Once).unwrap();
    restored
        .restore_playback(&original.playback_snapshot())
        .unwrap();
    assert_eq!(
        original.advance(0.1),
        restored.advance(0.1),
        "尚未派发的零秒事件也要恢复"
    );
    let mut bad = restored.playback_snapshot();
    bad.animation = "unknown".into();
    let before = restored.animation().to_owned();
    assert!(restored.restore_playback(&bad).is_err());
    assert_eq!(restored.animation(), before, "坏档不能部分改写当前播放器");
}

#[test]
fn play_replacement_seek_and_reset_preserve_atomic_event_contracts() {
    let mut spine = player();
    spine.play("attack", PlayMode::Once).unwrap();
    let before = spine.clone();
    assert!(spine.play("missing", PlayMode::Loop).is_err());
    assert_eq!(spine.animation(), before.animation());
    assert_eq!(spine.pending, before.pending);
    spine.play("die", PlayMode::Once).unwrap();
    assert_eq!(
        spine.advance(0.0),
        [PlaybackEvent::Started {
            animation: "die".into()
        }]
    );
    spine.seek(0.7).unwrap();
    assert!(spine.advance(0.0).is_empty());
    spine.set_skin_layers(&["red"]).unwrap();
    spine.set_slot_hidden("body", true).unwrap();
    spine.set_attachment("body", None).unwrap();
    spine.set_tint([0.2; 4]).unwrap();
    spine.set_flash([1.0; 3], 0.8).unwrap();
    spine.queue("walk", PlayMode::Loop).unwrap();
    spine.set_paused(true);
    spine.set_speed(2.0).unwrap();
    spine.reset("walk", PlayMode::Loop).unwrap();
    assert!(spine.queue.is_empty());
    assert!(spine.attachment_overrides.is_empty());
    assert!(spine.skin_layers().is_empty());
    assert!(spine.attachment("body").is_some());
    assert_eq!(spine.tint(), [1.0; 4]);
    assert_eq!(spine.flash(), [0.0; 4]);
    assert_eq!(spine.speed(), 1.0);
    assert!(!spine.is_paused());
    assert!(!spine.is_mixing());
}
use crate::spine::{
    bake::{BakeSettings, bake, tests::fixture},
    data::SlotTimeline,
};

fn player() -> Spine {
    Spine::new(
        Arc::new(bake(&fixture(), &BakeSettings::default()).unwrap()),
        "walk",
        PlayMode::Loop,
    )
    .unwrap()
}
fn close(a: f32, b: f32) {
    assert!((a - b).abs() < 0.0001, "{a} != {b}");
}

fn rotate(bone: usize, frames: Vec<f32>, values: Vec<f32>) -> crate::spine::data::BoneTimeline {
    let keys = frames.len();
    crate::spine::data::BoneTimeline::Rotate {
        bone,
        curve: crate::spine::data::Curve1 {
            frames,
            values,
            curve_type: vec![0; keys],
            bezier: vec![[0.0; 4]; keys],
        },
    }
}

#[test]
fn interpolate_each_track_before_crossing_the_angle_cut() {
    let mut data = fixture();
    data.animations[1].bone_timelines = vec![rotate(0, vec![0.0, 1.0], vec![160.0, 200.0])];
    let rig = Arc::new(
        bake(
            &data,
            &BakeSettings {
                sample_rate: 1.0,
                ..Default::default()
            },
        )
        .unwrap(),
    );
    let mut actor = Spine::new(rig.clone(), "walk", PlayMode::Loop).unwrap();
    actor.set_layer(2, "attack", PlayMode::Loop, 0.5).unwrap();
    actor.advance(0.5);
    // 先得到 180°，折到 (-180°, 180°] 后与 0° 平分为 +90°。按端点折角则误得 0°。
    close(actor.bone_matrix("root").unwrap().c, 1.0);
    let mut mixed = Spine::new(rig, "walk", PlayMode::Loop).unwrap();
    mixed.set_mix_duration(Some(1.0)).unwrap();
    mixed.play("attack", PlayMode::Loop).unwrap();
    mixed.advance(0.5);
    assert!(mixed.track_samples().eq(actor.track_samples()));
    actor.advance(0.25);
    close(
        actor.slot_matrix("body").unwrap().c,
        (-85.0_f32).to_radians().sin(),
    );
    actor.set_layer(1, "die", PlayMode::Once, 0.25).unwrap();
    assert!(
        actor
            .track_samples()
            .map(|s| s.weight)
            .eq([0.375, 0.125, 0.5])
    );
    assert!(actor.set_layer_weight(2, f32::NAN).is_err());
    actor.set_layer_weight(2, 1.0).unwrap();
    assert_eq!(actor.track_samples().count(), 1);
    actor.set_paused(true);
    actor.advance(2.0);
    assert_eq!(actor.layer_time(2), Some(0.75));
    actor.clear_layer(2);
    assert_eq!(actor.layer_time(2), None);
    actor.reset("walk", PlayMode::Loop).unwrap();
    assert_eq!(actor.layer_time(1), None);
}

#[test]
fn microsecond_loops_bound_all_emissions_and_resume_at_the_final_phase() {
    let duration = 1e-6_f32;
    let mut actor = event_loop(duration, duration / 2.0);
    let mut other = actor.clone();
    let events = actor.advance(1.0);
    assert_eq!(events.len(), EVENT_BUDGET);
    assert!(matches!(events[0], PlaybackEvent::Started { .. }));
    assert!(matches!(
        events[4],
        PlaybackEvent::Completed { looping: true, .. }
    ));
    let mut prefix = events.into_iter();
    other.advance_with(1.0, |e| assert_eq!(Some(e), prefix.next()));
    assert!(prefix.next().is_none());
    let end = (1.0 % f64::from(duration)) as f32;
    assert_eq!(actor.time(), end);
    assert_eq!(other.time(), end);
    assert!(actor.advance(duration / 4.0).is_empty());
    assert!(
        matches!(&actor.advance(duration / 4.0)[..], [PlaybackEvent::Event { event, .. }] if event.time == duration / 2.0)
    );
    // 即使乘积在 f32 溢出，队列切换后剩余时间也不能逐圈扣减。
    other.queue("die", PlayMode::Loop).unwrap();
    other.set_speed(f32::MAX).unwrap();
    assert_eq!(other.advance(f32::MAX).len(), EVENT_BUDGET);
    assert_eq!(other.animation(), "die");
    assert!(other.time().is_finite());
}

#[test]
fn fast_rotation_keeps_size_child_orbit_and_exact_angle_between_samples() {
    let mut data = fixture();
    let mut child = data.bones[0].clone();
    child.name = "child".into();
    child.parent = Some(0);
    child.x = 2.0;
    data.bones.push(child);
    for angle in [180.0_f32, 720.0] {
        data.animations[0].bone_timelines = vec![rotate(0, vec![0.0, 1.0], vec![0.0, angle])];
        for sample_rate in [1.0, 30.0] {
            let rig = bake(
                &data,
                &BakeSettings {
                    sample_rate,
                    ..Default::default()
                },
            )
            .unwrap();
            let mut spine = Spine::new(Arc::new(rig), "walk", PlayMode::Once).unwrap();
            for time in [0.013, 0.25, 0.5, 0.751] {
                spine.seek(time).unwrap();
                let root = spine.bone_matrix("root").unwrap();
                close(root.a * root.d - root.b * root.c, 1.0);
                close(root.c, (angle * time).to_radians().sin());
                let child = spine.bone_matrix("child").unwrap();
                close(child.world_x.hypot(child.world_y), data.bones[1].x);
            }
        }
    }
}

#[test]
fn switches_and_interruptions_mix_rotation_by_shortest_arc_without_shrinking() {
    let mut data = fixture();
    data.animations[1].bone_timelines = vec![rotate(0, vec![0.0], vec![170.0])];
    data.animations[2].bone_timelines = vec![rotate(0, vec![0.0], vec![-170.0])];
    let mut spine = Spine::new(
        Arc::new(bake(&data, &BakeSettings::default()).unwrap()),
        "attack",
        PlayMode::Loop,
    )
    .unwrap();
    spine.set_mix_duration(Some(1.0)).unwrap();
    spine.play("die", PlayMode::Once).unwrap();
    spine.advance(0.5);
    assert!(spine.is_mixing());
    let matrix = spine.bone_matrix("root").unwrap();
    close(matrix.a * matrix.d - matrix.b * matrix.c, 1.0);
    // 170° 与 -170° 相距 20°，中点应在 180°，不能沿长弧经过 0°。
    close(matrix.a, -1.0);
    spine.play("walk", PlayMode::Loop).unwrap();
    let frozen = spine.bone_matrix("root").unwrap();
    assert_eq!(
        bytemuck::bytes_of(&frozen),
        bytemuck::bytes_of(&matrix),
        "打断补间必须从当前姿态继续"
    );
    spine.advance(0.5);
    let matrix = spine.bone_matrix("root").unwrap();
    close(matrix.a * matrix.d - matrix.b * matrix.c, 1.0);
    close(matrix.a, (90.0_f32).to_radians().cos());
}

#[test]
fn fixed_wall_clock_mix_is_independent_of_clip_speed_and_can_be_interrupted() {
    let mut spine = player();
    spine.set_mix_duration(Some(0.2)).unwrap();
    spine.set_speed(2.0).unwrap();
    spine.play("attack", PlayMode::Loop).unwrap();
    spine.advance(0.1);
    close(spine.bone_matrix("root").unwrap().world_x, 12.0);
    let before = spine.bone_matrix("root").unwrap().world_x;
    spine.play("die", PlayMode::Once).unwrap();
    close(spine.bone_matrix("root").unwrap().world_x, before);
    spine.advance(0.2);
    assert!(!spine.is_mixing());
    close(spine.bone_matrix("root").unwrap().world_x, 44.0);
    spine.play_immediately("walk", PlayMode::Loop).unwrap();
    close(spine.bone_matrix("root").unwrap().world_x, 0.0);
}

#[test]
fn queue_consumes_overshoot_once_completion_holds_and_pause_freezes_mix() {
    let mut spine = player();
    spine.play_immediately("attack", PlayMode::Once).unwrap();
    spine.queue("walk", PlayMode::Loop).unwrap();
    let events = spine.advance(1.25);
    assert_eq!(spine.animation(), "walk");
    close(spine.time(), 0.25);
    assert!(events.iter().any(
        |event| matches!(event, PlaybackEvent::Completed { animation, .. } if animation == "attack")
    ));
    spine.play("die", PlayMode::Once).unwrap();
    spine.set_paused(true);
    spine.advance(3.0);
    close(spine.time(), 0.0);
    assert!(spine.is_mixing());
    spine.set_paused(false);
    spine.advance(3.0);
    assert!(spine.is_complete());
    close(spine.time(), 1.0);
    assert!(spine.advance(3.0).is_empty());
}

fn event_loop(duration: f32, cue: f32) -> Spine {
    let mut data = fixture();
    data.animations[0].duration = duration;
    data.animations[0].events = [0.0, cue, duration]
        .map(|time| AnimationEvent {
            time,
            name: format!("at {time}"),
            int_value: 7,
            float_value: 2.0,
            string_value: None,
            audio: None,
        })
        .to_vec();
    Spine::new(
        Arc::new(bake(&data, &BakeSettings::default()).unwrap()),
        "walk",
        PlayMode::Loop,
    )
    .unwrap()
}

#[test]
fn snapshot_before_a_key_preserves_the_pending_window() {
    for mode in [PlayMode::Loop, PlayMode::Once] {
        let mut actor = event_loop(1.0, 0.5);
        for key in [0.5_f32, 1.0] {
            actor.play_immediately("walk", mode).unwrap();
            let before = key.next_down();
            let gap = key - before;
            actor.seek(before).unwrap();
            assert!(actor.advance(gap / 2.0).is_empty());
            assert_eq!(actor.time(), before);
            let bytes = serde_json::to_vec(&actor.playback_snapshot()).unwrap();
            let saved: PlaybackSnapshot = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(saved.time, before);
            let mut restored = actor.clone();
            restored.restore_playback(&saved).unwrap();
            assert_eq!(restored.current.time, f64::from(before));
            let events = actor.advance(gap / 2.0);
            assert!(matches!(&events[0], PlaybackEvent::Event { event, .. } if event.time == key));
            assert_eq!(restored.advance(gap), events);
            assert_eq!(restored.time(), actor.time());
        }
    }
}

#[test]
fn scaled_loop_boundaries_agree_across_steps_layers_and_mix_sources() {
    let mut actor = event_loop(1.0, 0.4);
    actor.set_speed(25.0).unwrap();
    actor.set_mix_duration(Some(1.0)).unwrap();
    actor.play("walk", PlayMode::Loop).unwrap();
    actor.set_layer(1, "walk", PlayMode::Loop, 0.0).unwrap();
    let mut split = actor.clone();
    let mut events = split.advance(0.04);
    assert_eq!(split.time(), 0.0);
    assert_eq!(split.layer_time(1), Some(0.0));
    events.extend(split.advance(0.04));
    for (dt, count) in [
        (0.04_f32.next_down(), 0),
        (0.04, 1),
        (0.04_f32.next_up(), 1),
        (0.08_f32.next_down(), 1),
        (0.08, 2),
        (0.08_f32.next_up(), 2),
    ] {
        let mut single = actor.clone();
        let actual = single.advance(dt);
        assert_eq!(
            actual
                .iter()
                .filter(|e| matches!(e, PlaybackEvent::Completed { .. }))
                .count(),
            count
        );
        assert_eq!(single.time(), (dt * 25.0) % 1.0);
        assert_eq!(single.layer_time(1), Some(single.time()));
        let MixSource::Playing(source) = &single.transition.as_ref().unwrap().source else {
            panic!()
        };
        assert_eq!(source.time, f64::from(single.time()));
        if dt == 0.08 {
            assert_eq!(actual, events);
            assert_eq!(single.time(), split.time());
            assert_eq!(single.time(), 0.0);
        }
    }
}

#[test]
fn events_cross_multiple_loops_without_missing_zero_or_end_keys() {
    let mut spine = event_loop(1.0, 0.4);
    let events = spine.advance(2.5);
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, PlaybackEvent::Event { .. }))
            .count(),
        8
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, PlaybackEvent::Completed { .. }))
            .count(),
        2
    );
    spine.seek(0.0).unwrap();
    assert!(spine.advance(0.1).is_empty());
}

#[test]
fn skin_switch_is_atomic_instance_local_and_does_not_restart_animation() {
    let mut spine = player();
    let other = spine.clone();
    spine.advance(0.4);
    spine.set_skin_layers(&["red"]).unwrap();
    close(spine.time(), 0.4);
    assert_eq!(
        spine.attachment("body").unwrap().region.color,
        [1.0, 0.0, 0.0, 1.0]
    );
    assert_eq!(other.attachment("body").unwrap().region.color, [1.0; 4]);
    assert!(spine.set_skin_layers(&["default", "typo"]).is_err());
    assert_eq!(spine.skin_layers(), ["red"]);
    spine.set_attachment("body", None).unwrap();
    spine.set_skin_layers(&[]).unwrap();
    assert!(spine.snapshot_slot_indices(&[0]).is_err());
    spine.clear_attachment_override("body").unwrap();
    assert_eq!(spine.attachment("body").unwrap().region.color, [1.0; 4]);
    assert!(spine.play("typo", PlayMode::Loop).is_err());
    close(spine.time(), 0.4);
}

#[test]
fn hidden_slots_across_word_boundaries_survive_save_and_restore() {
    let mut data = fixture();
    for i in 1..=65 {
        let mut slot = data.slots[0].clone();
        slot.name = format!("slot-{i}");
        data.slots.push(slot);
        let body = data.skins[0].attachments[&(0, "body".to_string())].clone();
        data.skins[0]
            .attachments
            .insert((i, "body".to_string()), body);
    }
    let mut spine = Spine::new(
        Arc::new(bake(&data, &BakeSettings::default()).unwrap()),
        "walk",
        PlayMode::Loop,
    )
    .unwrap();
    spine.set_slot_hidden_index(usize::MAX, true);
    let part = spine.snapshot_slot_indices(&[64, 63]).unwrap();
    assert_eq!([part.quads[0].slot, part.quads[1].slot], [63, 64]);
    spine.set_slot_hidden_index(64, true);
    assert!(spine.snapshot_slot_indices(&[64]).is_err());
    for name in ["slot-63", "body"] {
        spine.set_slot_hidden(name, true).unwrap();
    }
    let snapshot = spine.playback_snapshot();
    assert_eq!(snapshot.hidden, ["body", "slot-63", "slot-64"]);
    spine.restore_playback(&snapshot).unwrap();
    assert!(spine.attachment("slot-65").is_some());
    assert!(spine.attachment("slot-64").is_none());
    spine.set_slot_hidden("slot-64", false).unwrap();
    assert!(spine.attachment("slot-64").is_some());
    assert!(spine.attachment("slot-63").is_none());
    assert!(spine.attachment("body").is_none());
}

#[test]
fn detached_part_matches_blended_pose_and_survives_reset() {
    let mut spine = player();
    spine.play("attack", PlayMode::Once).unwrap();
    spine.advance(0.05);
    let matrix = spine.slot_matrix("body").unwrap();
    let part = spine.detach_skin("default").unwrap();
    close(part.quads[0].positions[0][0], matrix.world_x - 1.0);
    assert!(spine.attachment("body").is_none());
    assert!(spine.detach_skin("default").is_err());
    let frozen = part.quads[0].positions;
    spine.reset("walk", PlayMode::Loop).unwrap();
    assert!(spine.attachment("body").is_some());
    assert_eq!(part.quads[0].positions, frozen);
}

#[test]
fn attachment_keys_keep_exact_timing_and_persistent_overrides() {
    let mut data = fixture();
    data.animations[0]
        .slot_timelines
        .push(SlotTimeline::Attachment {
            slot: 0,
            frames: vec![0.011, 0.019],
            values: vec![None, Some("body".into())],
        });
    let mut spine = Spine::new(
        Arc::new(bake(&data, &BakeSettings::default()).unwrap()),
        "walk",
        PlayMode::Loop,
    )
    .unwrap();
    spine.seek(0.015).unwrap();
    assert!(spine.attachment("body").is_none());
    spine.set_attachment("body", Some("body")).unwrap();
    assert!(spine.attachment("body").is_some());
    spine.clear_attachment_override("body").unwrap();
    assert!(spine.attachment("body").is_none());
    spine.seek(0.02).unwrap();
    assert!(spine.attachment("body").is_some());
    spine.set_slot_hidden("body", true).unwrap();
    spine.set_skin_layers(&["red"]).unwrap();
    assert!(spine.attachment("body").is_none());
}

#[test]
fn draw_order_and_color_animation_are_shared_by_rendering_and_snapshots() {
    use crate::spine::data::{Curve1, SlotData};
    let mut data = fixture();
    data.slots.push(SlotData {
        name: "front".into(),
        ..data.slots[0].clone()
    });
    let region = data.skins[0].attachments[&(0, "body".into())].clone();
    data.skins[0].attachments.insert((1, "body".into()), region);
    data.animations[0].draw_order.push((0.5, vec![1, 0]));
    data.animations[0].slot_timelines.push(SlotTimeline::Alpha {
        slot: 0,
        curve: Curve1 {
            frames: vec![0.0, 1.0],
            values: vec![1.0, 0.0],
            curve_type: vec![0; 2],
            bezier: vec![[0.0; 4]; 2],
        },
    });
    let mut spine = Spine::new(
        Arc::new(bake(&data, &BakeSettings::default()).unwrap()),
        "walk",
        PlayMode::Once,
    )
    .unwrap();
    spine.seek(0.5).unwrap();
    assert!(spine.draw_order().eq([1, 0]));
    let part = spine.snapshot_slots(&["body", "front"]).unwrap();
    assert_eq!(
        part.quads.iter().map(|quad| quad.slot).collect::<Vec<_>>(),
        [1, 0]
    );
    close(part.quads[1].color[3], 0.5);
}

#[test]
fn event_windows_preserve_equal_times_source_order_and_seeks() {
    for times in [
        [0.0, 0.125, 0.25, 0.25, 0.875, 1.0],
        [1.0, 0.25, 0.0, 0.125, 0.875, 0.25],
    ] {
        // 烘焙器拒绝乱序数据。额外覆盖调用方直接修改公开 events 后的回退路径。
        let mut rig = bake(&fixture(), &BakeSettings::default()).unwrap();
        let clip = rig.animation_index("walk").unwrap();
        rig.clips[clip].events = times
            .iter()
            .enumerate()
            .map(|(i, &time)| AnimationEvent {
                time,
                name: format!("cue{i}"),
                int_value: i as i32,
                float_value: 0.0,
                string_value: None,
                audio: None,
            })
            .collect();
        let rig = Arc::new(rig);
        let mut actor = Spine::new(rig.clone(), "walk", PlayMode::Loop).unwrap();
        for start in [0.0, 0.125, 0.75, 0.25, 0.125_f32.next_down()] {
            actor.seek(start).unwrap();
            for step in [0.0, 0.125, 0.25, 0.5, 0.125, 0.125] {
                let before = actor.time();
                let mut actual = Vec::new();
                actor.advance_with(step, |event| actual.push(event));
                let end = actor.time();
                let events = &rig.clips[clip].events;
                let cue = |e: &AnimationEvent| PlaybackEvent::Event {
                    animation: "walk".into(),
                    event: e.clone(),
                };
                let mut expected: Vec<_> = events
                    .iter()
                    .filter(|e| e.time > before && (end < before || e.time <= end))
                    .map(cue)
                    .collect();
                if end < before {
                    expected.push(PlaybackEvent::Completed {
                        animation: "walk".into(),
                        looping: true,
                    });
                    expected.extend(events.iter().filter(|e| e.time == 0.0).map(cue));
                    expected.extend(
                        events
                            .iter()
                            .filter(|e| e.time > 0.0 && e.time <= end)
                            .map(cue),
                    );
                }
                assert_eq!(actual, expected, "{before} -> {end}");
            }
        }
    }
}
