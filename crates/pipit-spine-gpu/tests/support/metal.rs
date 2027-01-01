//! Synthetic Metal cases shared by the SDL example and the isolated parity host.
use pipit_gpu::{Blend, Error, GpuDevice, LoadOp};
use pipit_spine_gpu::{
    gpu::{Draw, Pipelines, RigBatch},
    prelude::*,
    spine::{bake::bake, data::*},
};
use std::sync::Arc;

#[path = "rig.rs"]
pub mod rig;

#[derive(Default)]
pub struct Samples {
    pub poses: Vec<f32>,
    pub vertices: Vec<f32>,
    pub pixels: Vec<u8>,
}

pub const EPSILON: f32 = 0.001;

pub fn identity() -> [[f32; 4]; 4] {
    std::array::from_fn(|i| std::array::from_fn(|j| f32::from(i == j)))
}
pub const N: usize = 11;

pub fn zero_weight(
    gpu: &mut impl GpuDevice,
    pipes: &Pipelines<'_>,
    draw: &Draw,
    rig: Arc<BakedRig>,
) -> Result<(), Error> {
    let mut actor = Spine::new(rig.clone(), "walk", PlayMode::Once).unwrap();
    actor.seek(1.).unwrap();
    actor.set_layer(1, "attack", PlayMode::Loop, 0.).unwrap();
    let mut batch = RigBatch::new(gpu, rig)?;
    let mut submit = |actor: &Spine| -> Result<u64, Error> {
        batch.clear();
        batch.push(actor, identity(), false)?;
        let before = gpu.stats();
        assert!(batch.submit(gpu, pipes, draw)?.is_some());
        assert_eq!(gpu.stats().submitted, before.submitted + 1);
        Ok(gpu.stats().uploads - before.uploads)
    };
    assert_eq!(submit(&actor)?, 2);
    for _ in 0..300 {
        let time = actor.layer_time(1);
        actor.advance(1.125);
        assert_ne!(actor.layer_time(1), time);
        assert_eq!(submit(&actor)?, 0);
    }
    actor.set_layer_weight(1, 0.25).unwrap();
    assert_eq!(submit(&actor)?, 1);
    println!("zero-weight loop: 300 submissions, 0 uploads; reactivated: 1 upload");
    batch.release(gpu)
}

pub fn skeleton(n: usize) -> Arc<BakedRig> {
    let mut data = rig::fixture();
    for i in 1..n {
        let mut bone = data.bones[0].clone();
        bone.name = format!("joint{i}");
        bone.parent = Some((i - 1).min(14)); // hit depth 16, the baked maximum
        bone.inherit = Inherit::from_index((i % 5) as i8);
        bone.rotation = i as f32 * 8.;
        bone.shear_x = 3.;
        bone.x = 0.75;
        bone.y = -0.25;
        data.bones.push(bone);
    }
    data.slots[0].bone = n - 1;
    for (i, clip) in data.animations.iter_mut().enumerate() {
        clip.bone_timelines.push(BoneTimeline::Rotate {
            bone: 1,
            curve: Curve1 {
                frames: vec![0., 1.],
                values: vec![172. - i as f32 * 176., 202. - i as f32 * 176.],
                curve_type: vec![0; 2],
                bezier: vec![[0.; 4]; 2],
            },
        });
    }
    Arc::new(bake(&data, &BakeSettings::default()).unwrap())
}

pub fn mixed(rig: &Arc<BakedRig>, i: usize) -> Spine {
    let mut actor = Spine::new(rig.clone(), "walk", PlayMode::Loop).unwrap();
    actor.seek(0.017 + i as f32 / 256.).unwrap();
    actor.set_mix_duration(Some(1.)).unwrap();
    actor.play("attack", PlayMode::Loop).unwrap();
    actor.set_layer(1, "die", PlayMode::Loop, 0.25).unwrap();
    actor.advance(0.063);
    assert!(actor.is_mixing() && actor.track_samples().count() == 3);
    actor
}

pub fn precision(
    gpu: &mut impl GpuDevice,
    pipes: &Pipelines<'_>,
    draw: &Draw,
    n: usize,
    entry: &str,
    samples: &mut Samples,
) -> Result<(), Error> {
    let rig = skeleton(n);
    let actors: Vec<_> = (0..N).map(|i| mixed(&rig, i)).collect();
    let mut batch = RigBatch::new(gpu, rig.clone())?;
    assert!(batch.submit(gpu, pipes, draw)?.is_none());
    let mut pose_error = 0_f32;
    let mut vertex_error = 0_f32;
    let mut initial = None;
    for count in [1, 2, 3, 4, N, 3] {
        let mut poses = vec![[0f32; 8]; count * n];
        for corner in 0..4 {
            for axis in 0..2 {
                batch.clear();
                for (i, actor) in actors[..count].iter().enumerate() {
                    let mut panel = identity();
                    panel[0] = [1. / N as f32, 1., 0., corner as f32];
                    panel[1][3] = axis as f32;
                    panel[3][0] = (2 * i + 1) as f32 / N as f32 - 1.;
                    batch.push(actor, panel, false)?;
                }
                let before = gpu.stats();
                let result = batch.submit(gpu, pipes, draw)?.unwrap();
                assert_eq!(gpu.stats().downloads, before.downloads);
                assert_eq!(gpu.stats().submitted, before.submitted + 1);
                assert_eq!(result.poses.bytes as usize, count * n * 32);
                assert_eq!(result.entry, entry);
                assert_eq!(
                    result.groups,
                    if n == 8 {
                        count.div_ceil(8)
                    } else {
                        (count * n).div_ceil(64)
                    } as u32
                );
                if count == N && corner == 0 && axis == 0 {
                    assert_ne!(initial.take(), Some(result.poses.buffer));
                }
                assert_eq!(
                    result.poses.buffer,
                    *initial.get_or_insert(result.poses.buffer)
                );
                gpu.read_buffer(result.poses, bytemuck::cast_slice_mut(&mut poses))?;
                samples.poses.extend_from_slice(poses.as_flattened());
                let mut pixels = [[0; 4]; N];
                gpu.read_texture(draw.targets.color, pixels.as_flattened_mut())?;
                for (i, actor) in actors[..count].iter().enumerate() {
                    for (j, bone) in rig.bones.iter().enumerate() {
                        let m = actor.bone_matrix(&bone.name).unwrap();
                        for (a, b) in poses[i * n + j]
                            .into_iter()
                            .zip([m.a, m.b, m.c, m.d, m.world_x, m.world_y, 0., 0.])
                        {
                            assert!(
                                (a - b).abs() < EPSILON,
                                "{entry} actor {i} bone {j}: {a} vs {b}"
                            );
                            pose_error = pose_error.max((a - b).abs());
                        }
                    }
                    let p = actor
                        .attachment("body")
                        .unwrap()
                        .region
                        .offsets
                        .as_chunks::<2>()
                        .0[corner];
                    let cpu = actor.slot_matrix("body").unwrap().transform_point(p)[axis];
                    let actual = f32::from_le_bytes(pixels[i]);
                    samples.vertices.push(actual);
                    assert!(
                        (actual - cpu).abs() < EPSILON,
                        "{entry} vertex {i}/{corner}/{axis}: {actual} vs {cpu}"
                    );
                    vertex_error = vertex_error.max((actual - cpu).abs());
                }
            }
        }
    }
    println!(
        "{entry} bones={n} actors=1/2/3/4/11/3 pose_max={pose_error:.9} vertex_max={vertex_error:.9}"
    );
    batch.release(gpu)
}

pub fn pixels(
    gpu: &mut impl GpuDevice,
    pipes: &Pipelines<'_>,
    draw: &mut Draw,
    samples: &mut Samples,
) -> Result<(), Error> {
    let mut data = rig::fixture();
    data.slots[0].color[0] = 0.5;
    let rig = Arc::new(bake(&data, &BakeSettings::default()).unwrap());
    let mut actor = Spine::new(rig.clone(), "walk", PlayMode::Loop).unwrap();
    let mut batch = RigBatch::new(gpu, rig)?;
    let mut matrix = identity();
    matrix[0][0] = 0.5;
    matrix[3][0] = -0.5;
    actor.set_tint([1., 0.5, 0.5, 0.5]).unwrap();
    batch.push(&actor, matrix, false)?;
    actor.seek(0.2).unwrap(); // +2 local, same transform: right half comes only from the GPU pose
    actor.set_flash([0., 1., 0.5], 1.).unwrap();
    batch.push(&actor, matrix, false)?;
    draw.targets.load = LoadOp::Clear([150., 120., 90., 153.].map(|v| v / 255.));
    for (mode, left, right) in [
        (
            Blend::Premultiplied,
            [151, 114, 77, 187],
            [100, 148, 77, 187],
        ),
        (Blend::Straight, [117, 91, 66, 187], [100, 103, 66, 187]),
        (Blend::Add, [201, 154, 107, 181], [150, 188, 107, 181]),
        (Blend::Multiply, [30, 16, 6, 51], [0, 32, 6, 51]),
    ] {
        draw.blend = mode;
        let before = gpu.stats();
        batch.submit(gpu, pipes, draw)?.unwrap();
        assert_eq!(gpu.stats().submitted - before.submitted, 1);
        assert_eq!(
            gpu.stats().uploads - before.uploads,
            if mode == Blend::Premultiplied { 2 } else { 0 }
        );
        let mut out = [[0; 4]; 48];
        gpu.read_texture(draw.targets.color, out.as_flattened_mut())?;
        samples.pixels.extend_from_slice(out.as_flattened());
        for (i, p) in out.iter().enumerate() {
            assert_eq!(
                *p,
                if i % 8 < 4 { left } else { right },
                "{mode:?} pixel {i}"
            );
        }
        println!("{mode:?} 48/48 left={left:?} flash={right:?}");
    }
    // Change just the integer gamma attribute on an otherwise shared pose.
    batch.clear();
    actor.seek(0.).unwrap();
    actor.set_flash([0.; 3], 0.).unwrap();
    batch.push(&actor, matrix, false)?;
    matrix[3][0] = 0.5;
    batch.push(&actor, matrix, true)?;
    draw.blend = Blend::Premultiplied;
    draw.targets.load = LoadOp::Clear([0.; 4]);
    assert_eq!(batch.submit(gpu, pipes, draw)?.unwrap().poses.bytes, 32);
    let mut pixels = [[0; 4]; 48];
    gpu.read_texture(draw.targets.color, pixels.as_flattened_mut())?;
    samples.pixels.extend_from_slice(pixels.as_flattened());
    for row in pixels.as_chunks::<8>().0 {
        assert_eq!(row[..4], [[51, 34, 17, 85]; 4]);
        assert_eq!(row[4..], [[124, 102, 73, 85]; 4]);
    }
    println!("gamma=0/1 shared pose 48/48");
    batch.release(gpu)
}
