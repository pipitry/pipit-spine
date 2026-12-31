use super::*;
use crate::spine::pose::Pose;

#[test]
fn indexed_frames_match_binary_search_around_steps_and_after_decode() {
    let mut data = fixture();
    let BoneTimeline::TranslateX { curve, .. } = &mut data.animations[0].bone_timelines[0] else {
        panic!("fixture must animate translation")
    };
    curve.frames = vec![0.0, 0.325, 0.3251, 0.3252, 1.0];
    curve.values = vec![0.0, 1.0, 3.0, -4.0, 2.0];
    curve.curve_type = vec![crate::spine::CURVE_STEPPED; 5];
    curve.bezier = vec![[0.0; 4]; 5];
    let rig = bake(&data, &BakeSettings::default()).unwrap();
    let encoded = cooked::encode(&rig, "atlas.png").unwrap();
    let (restored, _) = cooked::decode(&encoded).unwrap();
    assert_eq!(cooked::encode(&restored, "atlas.png").unwrap(), encoded);
    let mut reference = rig.clips[0].clone();
    reference.frame_hints.clear();
    for clip in [&rig.clips[0], &restored.clips[0]] {
        assert!(!clip.frame_hints.is_empty());
        for t in clip
            .frame_times
            .iter()
            .flat_map(|&t| [t.next_down(), t, t.next_up()])
            .chain((0..=4096).map(|i| i as f32 / 4096.0))
        {
            assert_eq!(clip.sample_frames(t), reference.sample_frames(t), "t={t}");
        }
    }
}

#[test]
fn two_color_preserves_setup_alpha_interpolation_and_cooked_dark_channel() {
    let mut data = fixture();
    data.slots[0].color[3] = 0.4;
    data.slots[0].dark_color = [0.1, 0.2, 0.3, 1.0];
    data.animations[0]
        .slot_timelines
        .push(SlotTimeline::TwoColor {
            slot: 0,
            light: Curve4 {
                frames: vec![0.25, 0.75],
                values: vec![[1.0; 4], [0.0; 4]],
                curve_type: vec![0; 2],
                bezier: vec![[0.0; 4]; 8],
            },
            dark: Curve3 {
                frames: vec![0.25, 0.75],
                values: vec![[0.0; 3], [1.0; 3]],
                curve_type: vec![0; 2],
                bezier: vec![[0.0; 4]; 6],
            },
            alpha: false,
        });
    let mut pose = Pose::from_setup(&data);
    pose.apply_animation(&data, &data.animations[0], 0.1);
    assert_eq!(pose.slot_dark_colors[0], data.slots[0].dark_color);
    pose.apply_animation(&data, &data.animations[0], 0.5);
    assert_eq!(
        pose.slot_colors[0],
        [0.5, 0.5, 0.5, 0.4],
        "RGB2 must preserve slot alpha"
    );
    assert_eq!(pose.slot_dark_colors[0], [0.5, 0.5, 0.5, 1.0]);
    let mut rig = bake(&data, &BakeSettings::default()).unwrap();
    let (decoded, _) = cooked::decode(&cooked::encode(&rig, "atlas.png").unwrap()).unwrap();
    assert_eq!(decoded.slot_dark_colors, rig.slot_dark_colors);
    let clip = &rig.clips[0];
    let samples = clip.sample_frames(0.5);
    let dark: f32 = samples
        .iter()
        .map(|s| rig.slot_dark_colors[s.frame][0] * s.weight)
        .sum();
    assert!((dark - 0.5).abs() < 1.0 / 255.0);
    rig.slot_dark_colors[0][0] = f32::NAN;
    assert!(cooked::encode(&rig, "atlas.png").is_err());
}

#[path = "../../../tests/support/rig.rs"]
mod rig;
pub(crate) use rig::fixture;

#[test]
fn fixed_mix_rules_are_baked_with_unity_priority() {
    let settings = BakeSettings {
        mix: MixSettings {
            default_duration: 0.1,
            overrides: vec![
                MixRule {
                    from: None,
                    to: Some("die".into()),
                    duration: 0.3,
                },
                MixRule {
                    from: Some("attack".into()),
                    to: None,
                    duration: 0.2,
                },
                MixRule {
                    from: Some("attack".into()),
                    to: Some("die".into()),
                    duration: 0.5,
                },
            ],
        },
        ..Default::default()
    };
    let rig = bake(&fixture(), &settings).unwrap();
    assert_eq!(rig.mix_duration(0, 1), Some(0.1));
    assert_eq!(rig.mix_duration(1, 0), Some(0.2));
    assert_eq!(rig.mix_duration(0, 2), Some(0.3));
    assert_eq!(rig.mix_duration(1, 2), Some(0.5));
}

#[test]
fn non_integer_duration_reaches_exact_endpoint_and_bounds_cover_motion() {
    let mut data = fixture();
    data.animations[0].duration = 0.93;
    let rig = bake(&data, &BakeSettings::default()).unwrap();
    let clip = &rig.clips[0];
    let sample = clip.sample_frames(0.93);
    assert_eq!(sample[0].frame, clip.first_frame + clip.frame_count - 1);
    assert_eq!(sample[0].weight, 1.0);
    assert!((rig.bone_world(0, &sample).world_x - 9.3).abs() < 0.0001);
    assert!(rig.bounds[2] >= 51.0);
}

#[test]
fn invalid_configuration_is_reported() {
    for rate in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        assert!(
            bake(
                &fixture(),
                &BakeSettings {
                    sample_rate: rate,
                    ..Default::default()
                }
            )
            .is_err()
        );
    }
    assert!(
        bake(
            &fixture(),
            &BakeSettings {
                mix: MixSettings {
                    default_duration: f32::NAN,
                    overrides: vec![]
                },
                ..Default::default()
            }
        )
        .is_err()
    );
}

#[test]
fn before_first_key_uses_setup_for_bones_and_slots() {
    let mut data = fixture();
    data.animations[0].bone_timelines = vec![BoneTimeline::ScaleX {
        bone: 0,
        curve: Curve1 {
            frames: vec![0.5],
            values: vec![2.0],
            curve_type: vec![0],
            bezier: vec![[0.0; 4]],
        },
    }];
    data.animations[0].slot_timelines = vec![SlotTimeline::Attachment {
        slot: 0,
        frames: vec![0.5],
        values: vec![None],
    }];
    let mut pose = Pose::from_setup(&data);
    pose.apply_animation(&data, &data.animations[0], 0.25);
    assert_eq!(pose.bones[0].scale_x, 1.0);
    assert_eq!(pose.slot_attachments[0].as_deref(), Some("body"));
}

#[test]
fn stepped_channels_keep_exact_boundaries_and_continuous_channels_keep_moving() {
    let mut data = fixture();
    // 两次阶跃都落在 2 Hz 的同一个采样区间内，不能只标记整段停止插值。
    data.animations[0]
        .bone_timelines
        .push(BoneTimeline::ScaleX {
            bone: 0,
            curve: Curve1 {
                frames: vec![0.13, 0.371, 0.41],
                values: vec![2.0, -1.0, 1.0],
                curve_type: vec![super::super::CURVE_STEPPED; 3],
                bezier: vec![[0.0; 4]; 3],
            },
        });
    data.animations[0].slot_timelines.push(SlotTimeline::Alpha {
        slot: 0,
        curve: Curve1 {
            frames: vec![0.0, 0.371, 0.41],
            values: vec![1.0, 0.25, 1.0],
            curve_type: vec![super::super::CURVE_STEPPED; 3],
            bezier: vec![[0.0; 4]; 3],
        },
    });
    let rig = bake(
        &data,
        &BakeSettings {
            sample_rate: 2.0,
            ..Default::default()
        },
    )
    .unwrap();
    for time in [
        0.0,
        0.1,
        0.13_f32.next_down(),
        0.13,
        0.2,
        0.371_f32.next_down(),
        0.371,
        0.4,
        0.41_f32.next_down(),
        0.41,
        0.8,
        1.0,
    ] {
        let samples = rig.clips[0].sample_frames(time);
        let matrix = rig.bone_world(0, &samples);
        let alpha: f32 = samples
            .iter()
            .map(|s| rig.slot_colors[s.frame][3] * s.weight)
            .sum();
        let scale = if time < 0.13 {
            1.0
        } else if time < 0.371 {
            2.0
        } else if time < 0.41 {
            -1.0
        } else {
            1.0
        };
        assert!(
            (matrix.a - scale).abs() < 0.00001,
            "scale at {time}: {}",
            matrix.a
        );
        assert!(
            (matrix.world_x - time * 10.0).abs() < 0.00001,
            "translation at {time}"
        );
        let expected_alpha = if (0.371..0.41).contains(&time) {
            0.25
        } else {
            1.0
        };
        assert!(
            (alpha - expected_alpha).abs() < 0.00001,
            "alpha at {time}: {alpha}"
        );
    }
}
#[test]
fn cooked_rig_preserves_gpu_pose_skin_and_playback() {
    use crate::prelude::{PlayMode, Spine};
    use std::sync::Arc;

    let rig = bake(&fixture(), &BakeSettings::default()).unwrap();
    let bytes = cooked::encode(&rig, "atlas.png").unwrap();
    let (decoded, texture) = cooked::decode(&bytes).unwrap();
    assert_eq!(texture, "atlas.png");
    assert_eq!(
        cooked::encode(&decoded, &texture).unwrap(),
        bytes,
        "烘焙容器必须可重复且无损"
    );
    let mut before = Spine::new(Arc::new(rig), "walk", PlayMode::Loop).unwrap();
    let mut after = Spine::new(Arc::new(decoded), "walk", PlayMode::Loop).unwrap();
    for player in [&mut before, &mut after] {
        player.set_skin_layers(&["red"]).unwrap();
        player.play("attack", PlayMode::Once).unwrap();
        player.queue("walk", PlayMode::Loop).unwrap();
    }
    for delta in [0.03, 0.1, 0.8, 0.5] {
        assert_eq!(before.advance(delta), after.advance(delta));
        let a = before.bone_matrix("root").unwrap();
        let b = after.bone_matrix("root").unwrap();
        assert_eq!(bytemuck::bytes_of(&a), bytemuck::bytes_of(&b));
        assert_eq!(
            before
                .attachment("body")
                .map(|a| (&a.placeholder, a.region.color, a.region.uvs)),
            after
                .attachment("body")
                .map(|a| (&a.placeholder, a.region.color, a.region.uvs))
        );
    }
}

#[test]
fn cooked_rig_rejects_broken_versions_lengths_and_gpu_frames() {
    let rig = bake(&fixture(), &BakeSettings::default()).unwrap();
    let bytes = cooked::encode(&rig, "atlas.png").unwrap();
    assert!(cooked::decode(&bytes[..bytes.len() - 1]).is_err());
    let mut invalid = bytes.clone();
    invalid[7] += 1;
    assert!(cooked::decode(&invalid).is_err());
    let mut invalid = bytes.clone();
    invalid.extend_from_slice(&[0]);
    assert!(cooked::decode(&invalid).is_err());
    let mut invalid = bytes;
    let end = invalid.len();
    invalid[end - 4..].copy_from_slice(&f32::NAN.to_le_bytes());
    assert!(cooked::decode(&invalid).is_err(), "损坏浮点不能上传到 GPU");
    let mut invalid = rig;
    invalid.slots[0].bone = invalid.bones.len();
    assert!(cooked::encode(&invalid, "atlas.png").is_err());
}

#[test]
fn fast_bezier_is_subdivided_until_local_interpolation_follows_curve() {
    let mut data = fixture();
    // 0.1 秒内的尖锐 ease-in 使 2 Hz 均匀采样完全漏掉曲线形状。
    data.animations[0].bone_timelines = vec![BoneTimeline::TranslateX {
        bone: 0,
        curve: Curve1 {
            frames: vec![0.0, 0.1],
            values: vec![0.0, 100.0],
            curve_type: vec![super::super::CURVE_BEZIER, 0],
            bezier: vec![[0.06, 0.0, 0.09, 40.0], [0.0; 4]],
        },
    }];
    let rig = bake(
        &data,
        &BakeSettings {
            sample_rate: 2.0,
            ..Default::default()
        },
    )
    .unwrap();
    let clip = &rig.clips[0];
    assert!(clip.frame_count > 4, "误差细分没有补采样");
    for step in 0..=200 {
        let time = step as f32 * 0.0005;
        let mut pose = Pose::from_setup(&data);
        pose.apply_animation(&data, &data.animations[0], time);
        let actual = rig.bone_world(0, &clip.sample_frames(time)).world_x;
        // 判据只检查区间四分点，探针取两倍阈值。
        assert!(
            (actual - pose.bones[0].x).abs() <= 1.0,
            "{time}s: {actual} vs {}",
            pose.bones[0].x
        );
    }
}

#[test]
fn bone_depth_beyond_gpu_limit_is_rejected() {
    let mut data = fixture();
    for index in 1..MAX_BONE_DEPTH {
        let mut bone = data.bones[0].clone();
        bone.name = format!("bone{index}");
        bone.parent = Some(index - 1);
        data.bones.push(bone);
    }
    assert!(bake(&data, &BakeSettings::default()).is_ok());
    let mut bone = data.bones[0].clone();
    bone.name = "too-deep".into();
    bone.parent = Some(MAX_BONE_DEPTH - 1);
    data.bones.push(bone);
    assert!(bake(&data, &BakeSettings::default()).is_err());
}

#[test]
fn cooked_rig_rejects_adjacent_samples_that_cannot_mix_by_shortest_arc() {
    let rig = bake(&fixture(), &BakeSettings::default()).unwrap();
    let mut invalid = rig.clone();
    let frame = invalid.clips[0].first_frame + 1;
    invalid.bone_locals[frame * invalid.bones.len()].rotation += 360.0;
    assert!(cooked::encode(&invalid, "atlas.png").is_err());
    assert!(cooked::encode(&rig, "atlas.png").is_ok());
}
