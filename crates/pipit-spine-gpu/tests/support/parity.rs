//! Standalone downstream binary, not a workspace target. Run scripts/spine-parity.py.
#[path = "metal.rs"]
mod metal;
use metal::{EPSILON, N, Samples, identity, mixed, pixels, precision, skeleton, zero_weight};
use pipit_gpu::{pshd::Format, *};
use pipit_spine_gpu::{
    gpu::{Draw, Pipelines, RigBatch, Shaders},
    prelude::*,
    spine::bake::bake,
};
use pipit_wgpu::{DeviceConfig, GraphicsDevice, ShaderPolicy};
use std::sync::Arc;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(std::env::var("SDL_AUDIO_DRIVER").as_deref(), Ok("dummy"));
    let load = |name| std::fs::read(format!("{name}.pshd"));
    let shared = load("pose_v2")?;
    let chain = load("chain_pose_v2")?;
    let vertex = load("spine_vertex_v3")?;
    let fragment = load("spine")?;
    let probe_v = load("probe_vertex")?;
    let probe_f = load("probe_fragment")?;
    let shaders = Shaders::parse(&shared, &chain, &vertex, &fragment)?;
    let probe = Shaders::parse(&shared, &chain, &probe_v, &probe_f)?;
    assert!(Shaders::parse(&shared, &chain, &fragment, &vertex).is_err());
    pipit_sdl::graphics::GraphicsDevice::with(&shaders.program(), 1 << 20, |sdl| {
        let mut wg = device(ShaderPolicy::ForceWgsl)?;
        let mut sp = device(ShaderPolicy::ForceSpirV)?;
        let msl = run(sdl, &mut wg, Format::Msl, &shaders, &probe)?;
        let wgsl = run(&mut wg, sdl, Format::Wgsl, &shaders, &probe)?;
        let spirv = run(&mut sp, &mut wg, Format::SpirV, &shaders, &probe)?;
        for (gpu, expected) in [(&wg, (12, 0)), (&sp, (0, 12))] {
            let stats = gpu.metrics();
            let actual = (stats.wgsl_pipelines, stats.spirv_pipelines);
            assert_eq!(actual, expected);
            println!(
                "{:?}: actual WGSL={} SPIR-V={}",
                gpu.format(),
                actual.0,
                actual.1
            );
        }
        compare("MSL/WGSL", &msl, &wgsl);
        compare("MSL/SPIR-V", &msl, &spirv);
        compare("WGSL/SPIR-V", &wgsl, &spirv);
        Ok(())
    })?;
    Ok(())
}

fn device(shader_policy: ShaderPolicy) -> Result<GraphicsDevice, Error> {
    let gpu = GraphicsDevice::new(DeviceConfig {
        shader_policy,
        ..Default::default()
    })?;
    println!("{shader_policy:?} {}", gpu.adapter_info().name);
    Ok(gpu)
}

fn run(
    gpu: &mut impl GpuDevice,
    other: &mut impl GpuDevice,
    format: Format,
    shaders: &Shaders<'_>,
    probe: &Shaders<'_>,
) -> Result<Samples, Error> {
    assert_eq!(gpu.driver(), "metal");
    assert_eq!(gpu.formats(), [format]);
    println!("Metal {format:?}");
    let texture = |size, usage| TextureDesc {
        size,
        usage,
        format: TextureFormat::Rgba8Unorm,
        samples: SampleCount::One,
    };
    let atlas = gpu.gpu_texture(texture([1; 2], TextureUsage::Sampled))?;
    let _ = gpu.frame(|f| f.write_texture(atlas, &[102, 68, 34, 170]))?;
    let size = [N as u32, 1];
    let mut draw = Draw {
        size,
        blend: Blend::Premultiplied,
        atlas,
        sampler: gpu.gpu_sampler(Filter::Nearest, AddressMode::ClampToEdge)?,
        targets: RenderTargets::new(
            gpu.gpu_texture(texture(size, TextureUsage::Color))?,
            LoadOp::Clear([0.; 4]),
        ),
    };
    let mut samples = Samples::default();
    probe.with_pipelines(gpu, |gpu, pipes| {
        precision(gpu, pipes, &draw, 8, "pose_v2", &mut samples)?;
        precision(gpu, pipes, &draw, 65, "chain_pose_v2", &mut samples)
    })?;
    gpu.release_texture(draw.targets.color)?;
    draw.size = [8, 6];
    draw.targets.color = gpu.gpu_texture(texture(draw.size, TextureUsage::Color))?;
    shaders.with_pipelines(gpu, |gpu, pipes| {
        ownership(gpu, other, pipes, &draw)?;
        zero_weight(gpu, pipes, &draw, skeleton(8))?;
        pixels(gpu, pipes, &mut draw, &mut samples)?;
        visibility(gpu, pipes, &draw, &mut samples)
    })?;
    gpu.release_texture(draw.targets.color)?;
    gpu.release_texture(atlas)?;
    gpu.release_sampler(draw.sampler)?;
    gpu.completed(true)?;
    Ok(samples)
}

fn ownership(
    gpu: &mut impl GpuDevice,
    other: &mut impl GpuDevice,
    pipes: &Pipelines<'_>,
    draw: &Draw,
) -> Result<(), Error> {
    let rig = skeleton(8);
    let before = gpu.stats();
    let mut batch = RigBatch::new(gpu, rig.clone())?;
    assert_eq!(gpu.stats().uploads - before.uploads, 6);
    // A valid batch on the second device must also reject the first device's pipelines.
    let mut other_batch = RigBatch::new(other, rig.clone())?;
    other_batch.push(&mixed(&rig, 0), identity(), false)?;
    let before = other.stats();
    assert_eq!(
        other_batch.submit(other, pipes, draw).err(),
        Some(Error::Graphics("foreign graphics device"))
    );
    assert_eq!(before, other.stats());
    other_batch.push(&mixed(&rig, 1), identity(), false)?;
    other_batch.release(other)?;

    let before = (gpu.stats(), other.stats());
    let foreign = Error::Graphics("foreign graphics device");
    batch.push(&mixed(&rig, 0), identity(), false)?;
    assert_eq!(batch.submit(other, pipes, draw).err(), Some(foreign));
    assert!(batch.release(other).is_err());
    assert_eq!((gpu.stats(), other.stats()), before);
    // Even sealing the directory on the failed attempt would block this push.
    batch.push(&mixed(&rig, 1), identity(), false)?;
    // Fail the draw after staging both inputs. Neither mirror may be committed.
    let invalid = Draw {
        size: [0, 0],
        ..*draw
    };
    assert!(batch.submit(gpu, pipes, &invalid).is_err());
    assert_eq!(gpu.stats().submitted, before.0.submitted);
    let first = batch.submit(gpu, pipes, draw)?.unwrap();
    assert_eq!(gpu.stats().uploads - before.0.uploads, 2);
    let before = (gpu.stats(), other.stats());
    assert!(batch.submit(other, pipes, draw).is_err());
    assert!(batch.release(other).is_err());
    assert_eq!((gpu.stats(), other.stats()), before);
    assert_eq!(batch.submit(gpu, pipes, draw)?.unwrap().poses, first.poses);
    assert_eq!(gpu.stats().uploads, before.0.uploads);
    batch.release(gpu)?;
    batch.release(gpu)?;
    assert!(batch.submit(gpu, pipes, draw).is_err());
    println!("foreign device/pipelines rejected; aborted frame retry: 2 uploads; unchanged: 0");
    Ok(())
}

fn visibility(
    gpu: &mut impl GpuDevice,
    pipes: &Pipelines<'_>,
    draw: &Draw,
    samples: &mut Samples,
) -> Result<(), Error> {
    let mut data = metal::rig::fixture();
    data.slots[0].dark_color = [0.1, 0.2, 0.3, 1.];
    let rig = Arc::new(bake(&data, &BakeSettings::default()).unwrap());
    let mut actor = Spine::new(rig.clone(), "walk", PlayMode::Loop).unwrap();
    let mut batch = RigBatch::new(gpu, rig)?;
    // Linearize lerp(dark, white, sRGB(atlas.rgb)); hiding must leave the clear color.
    for (visible, expected) in [
        (true, [114, 94, 76, 170]),
        (false, [0; 4]),
        (true, [114, 94, 76, 170]),
    ] {
        actor
            .set_attachment("body", visible.then_some("body"))
            .unwrap();
        batch.clear();
        batch.push(&actor, identity(), false)?;
        batch.submit(gpu, pipes, draw)?.unwrap();
        let mut out = [[0; 4]; 48];
        gpu.read_texture(draw.targets.color, out.as_flattened_mut())?;
        assert_eq!(out, [expected; 48]);
        samples.pixels.extend_from_slice(out.as_flattened());
    }
    println!("dark color + visible/hidden/restored 144/144");
    batch.release(gpu)
}

fn compare(pair: &str, a: &Samples, b: &Samples) {
    for (channel, left, right) in [
        ("pose", &a.poses, &b.poses),
        ("vertex", &a.vertices, &b.vertices),
    ] {
        assert!(!left.is_empty());
        assert_eq!(left.len(), right.len());
        let mut max = 0_f32;
        for (i, (x, y)) in left.iter().zip(right).enumerate() {
            let delta = (x - y).abs();
            assert!(delta < EPSILON, "{pair} {channel}[{i}]: {x} vs {y}");
            max = max.max(delta);
        }
        println!("{pair} {channel}: {} floats max_delta={max:.9}", left.len());
    }
    assert_eq!(a.poses.len(), 24 * (8 + 65) * 8 * 8);
    assert_eq!(a.vertices.len(), 24 * 2 * 4 * 2);
    assert_eq!(a.pixels.len(), 8 * 48 * 4);
    assert_eq!(a.pixels, b.pixels, "{pair} RGBA8");
    println!("{pair} RGBA8: {} bytes max_delta=0", a.pixels.len());
}
