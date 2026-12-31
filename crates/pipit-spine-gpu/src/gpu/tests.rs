use super::*;
use crate::{
    playback::PlayMode,
    spine::bake::{BakeSettings, bake, tests::fixture},
};
use std::hint::black_box;
#[path = "../../tests/support/probe.rs"]
mod probe;
use probe::measured;

fn chain_rig() -> Arc<BakedRig> {
    let mut data = fixture();
    for i in 1..8 {
        let mut bone = data.bones[0].clone();
        bone.name = format!("joint{i}");
        bone.parent = Some(i - 1);
        bone.rotation = i as f32 * 10.0;
        bone.x = 3.0;
        data.bones.push(bone);
    }
    data.slots[0].bone = 7;
    Arc::new(bake(&data, &BakeSettings::default()).unwrap())
}

#[test]
fn steady_pose_and_batch_allocations() {
    let rig = chain_rig();
    let mut actors: Vec<_> = (0..64)
        .map(|i| {
            let mut actor = Spine::new(rig.clone(), "walk", PlayMode::Loop).unwrap();
            actor.seek(i as f32 / 256.0).unwrap();
            actor.set_mix_duration(Some(1.0)).unwrap();
            actor.play("attack", PlayMode::Once).unwrap();
            actor.set_layer(1, "die", PlayMode::Loop, 0.25).unwrap();
            (actor, PoseCache::default())
        })
        .collect();
    let mut batch = Batch::default();
    let mut frame = || {
        batch.clear();
        for (actor, cache) in &mut actors {
            actor.advance_with(1.0 / 2048.0, |e| {
                black_box(e);
            });
            assert!(cache.update(actor));
            black_box(cache.poses());
            black_box(actor.bone_matrix("joint7").unwrap());
            black_box(batch.push(actor));
        }
        assert_eq!(batch.finish(8), (8, 8));
        black_box(batch.words());
    };
    frame();
    frame();
    let allocations = measured(|| {
        for _ in 0..1024 {
            frame();
        }
    });
    let control = measured(|| {
        black_box(batch.words().to_vec());
    });
    println!("64 actors x 8 bones x 1024 frames: alloc={allocations}, control={control}");
    assert!(control > 0);
    assert_eq!(allocations, 0);
}

#[test]
fn zero_weight_layer_skips_pose_and_upload() {
    let mut actor = Spine::new(chain_rig(), "walk", PlayMode::Once).unwrap();
    actor.seek(1.0).unwrap();
    let mut cache = PoseCache::default();
    let mut batch = Batch::default();
    let mut uploaded = Vec::new();
    let mut tick = |actor: &Spine| {
        let dirty = cache.update(actor);
        batch.clear();
        batch.push(actor);
        batch.finish(8);
        let upload = batch.needs_upload(&uploaded);
        if upload {
            uploaded.clear();
            uploaded.extend_from_slice(bytemuck::cast_slice(batch.words()));
        }
        (dirty, upload)
    };
    assert_eq!(tick(&actor), (true, true));
    actor.set_layer(1, "attack", PlayMode::Loop, 0.0).unwrap();
    for _ in 0..1024 {
        let before = actor.layer_time(1);
        actor.advance(1.25);
        assert_ne!(actor.layer_time(1), before);
        assert_eq!(tick(&actor), (false, false));
    }
    actor.set_flash([1., 0., 0.], 0.5).unwrap();
    assert_eq!(tick(&actor), (false, true));
    actor.set_slot_hidden("body", true).unwrap();
    assert_eq!(tick(&actor), (false, true));
    assert_eq!(tick(&actor), (false, false));
    actor.set_layer_weight(1, 0.5).unwrap();
    assert_eq!(tick(&actor), (true, true));
    actor.set_tint([0.5; 4]).unwrap();
    assert_eq!(tick(&actor), (false, true));
    println!("1024 zero-weight loops: 0 solves, 0 uploads; visible controls passed");
}

#[test]
fn collapsed_parent_does_not_poison_no_scale_children() {
    let mut rig = chain_rig();
    let data = Arc::get_mut(&mut rig).unwrap();
    data.bones[1].inherit = crate::spine::data::Inherit::NoScale;
    let attack = data.clips[1].first_frame * data.bones.len();
    data.bone_locals[attack].scale_x = -1.0;
    data.bone_locals[attack].scale_y = -1.0;
    let mut actor = Spine::new(rig, "walk", PlayMode::Once).unwrap();
    actor.set_layer(1, "attack", PlayMode::Loop, 0.5).unwrap();
    let m = actor.bone_matrix("joint1").unwrap();
    assert!((m.a - 10.0_f32.to_radians().cos()).abs() < 1e-6);
    assert!(actor.bone_matrix("joint7").unwrap().world_x.is_finite());
}

#[test]
fn packed_region_and_pose_match_detached_quad() {
    let rig = chain_rig();
    let mut actor = Spine::new(rig.clone(), "walk", PlayMode::Loop).unwrap();
    actor.set_layer(1, "attack", PlayMode::Loop, 0.4).unwrap();
    actor.advance(0.37);
    let mut cache = PoseCache::default();
    assert!(cache.update(&actor));
    let mut batch = Batch::default();
    let tag = batch.push(&actor) as usize;
    assert_eq!(batch.finish(8), (1, 8));
    let words = batch.words();
    assert_eq!(words[words[0].z as usize].x as usize, tag);
    let slot = words[words[tag].z.abs() as usize];
    let region = pack_attachments(&rig)[slot.x as usize - 1];
    let pose = cache.poses()[region.bone[0] as usize];
    let quad = &actor.snapshot_skin("default").unwrap().quads[0];
    let (vertices, indices) = region_mesh(1);
    assert_eq!(indices, [0, 2, 1, 0, 3, 2]);
    for vertex in vertices {
        let i = vertex.position[1] as usize;
        let [x, y] = region.offsets.as_chunks::<2>().0[i];
        let [a, b, c, d] = pose.linear;
        let position = [
            a * x + b * y + pose.translation[0],
            c * x + d * y + pose.translation[1],
        ];
        assert_eq!(position, quad.positions[i]);
        assert_eq!(region.uvs.as_chunks::<2>().0[i], quad.uvs[i]);
    }
}

#[test]
fn slang_interfaces_match_packed_streams() {
    let draw = include_str!("../../shaders/spine.slang");
    let compute = include_str!("../../shaders/spine_pose.slang");
    let inputs = draw
        .split_once("struct Input {")
        .unwrap()
        .1
        .split_once('}')
        .unwrap()
        .0;
    let mut offsets = Vec::new();
    let mut offset = 0;
    let fields = [
        "pos", "tint", "tex", "a", "b", "c", "d", "color", "uv", "size", "tag", "gamma", "radius",
        "extra", "style",
    ];
    for (i, field) in inputs
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .enumerate()
    {
        assert!(field.ends_with(&format!(" {} : TEXCOORD{i}", fields[i])));
        if i == 3 {
            assert_eq!(offset, size_of::<SpineVertex>());
            offset = 0;
        }
        offsets.push(offset);
        offset += match field.split_whitespace().next().unwrap() {
            "float3" => 12,
            "float4" => 16,
            "float2" => 8,
            "uint" => 4,
            t => panic!("unknown vertex type {t}"),
        };
    }
    assert_eq!(
        offsets,
        [
            0, 12, 28, 0, 16, 32, 48, 64, 80, 96, 104, 108, 112, 128, 144
        ]
    );
    assert_eq!(offset, size_of::<SpineInstance>());
    assert!(draw.contains("uint bone_count, slot_count, levels, white_slots;"));
    assert!(draw.contains("(uint(slot.x) - 1) * 6"));
    assert_eq!(compute.matches("[numthreads(64, 1, 1)]").count(), 2);
    assert!(compute.contains(&format!(
        "uint chain[{}]",
        crate::spine::bake::MAX_BONE_DEPTH
    )));
    assert!(compute.contains("poses[2 * i + 1] = float4(w.xy, 0, 0)"));
    assert!(compute.contains("bones[a] + (bones[b] - bones[a]) * key.z"));
    assert!(draw.contains("lerp(slot_colors[a], slot_colors[b], key.z) * key.w"));
}

#[test]
fn white_slot_shortcut_requires_every_light_and_dark_key() {
    let mut rig = bake(&fixture(), &BakeSettings::default()).unwrap();
    let count = rig.slot_colors.len();
    assert!(count > 1);
    for dark in [false, true] {
        rig.slot_colors.fill([1.; 4]);
        rig.slot_dark_colors.fill([0.; 4]);
        let (constant, fast) = packed_colors(&rig);
        assert!(fast);
        assert_eq!(constant, [[1.; 4], [0.; 4]]);
        let track = if dark {
            &mut rig.slot_dark_colors
        } else {
            &mut rig.slot_colors
        };
        track[count - 1][3] = 0.5;
        let (pairs, fast) = packed_colors(&rig);
        assert!(!fast);
        assert_eq!(pairs.len(), count * 2);
        assert_eq!(pairs[(count - 1) * 2 + usize::from(dark)][3], 0.5);
    }
}

#[test]
fn first_four_distinct_poses_fit_startup_buffers_and_reuse_uploads() {
    use streams::*;
    let rig = chain_rig();
    let mut actor = Spine::new(rig.clone(), "walk", PlayMode::Loop).unwrap();
    let mut batch = Batch::default();
    let [words, instances, poses] = capacities(&rig);
    let mut input = Mirror::default();
    let mut base = None;
    for count in 1..=4 {
        batch.clear();
        for i in 0..count {
            actor.seek(i as f32 * 0.125).unwrap();
            batch.push(&actor);
        }
        batch.finish(8);
        assert_eq!(batch.pose_count(), count);
        assert!(count * rig.bones.len() * size_of::<PackedPose>() <= poses);
        assert!(count * size_of::<SpineInstance>() <= instances);
        let data = bytemuck::cast_slice(batch.words());
        assert!(data.len() <= words);
        let upload = input.stage(data, words).unwrap();
        assert_eq!(upload.as_ptr(), *base.get_or_insert(upload.as_ptr()));
        assert_eq!(upload.len(), if count == 1 { words } else { data.len() });
        input.commit();
        assert!(input.stage(data, words).is_none());
    }
    // A failed write must not be cached. Retry even a shorter prefix in full.
    assert!(input.stage(&[0xff; 32], words).is_some());
    assert_eq!(input.stage(&[0; 16], words).unwrap(), vec![0; words]);
}
