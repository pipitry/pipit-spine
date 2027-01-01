//! Run on the SDL main thread, with the PSHD directory as argument.
use pipit_sdl::{
    Error,
    graphics::{self as g, Blend, GraphicsDevice, LoadOp, RenderTargets, pshd::Format},
};
use pipit_spine_gpu::sdl::*;
use std::{hint::black_box, sync::Arc};
#[path = "../../tests/support/metal.rs"]
mod metal;
#[path = "../../tests/support/probe.rs"]
mod probe;
use metal::{N, Samples, identity, mixed, pixels, precision, skeleton, zero_weight};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::path::PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("expected PSHD directory")?,
    );
    let load = |name| std::fs::read(dir.join(format!("{name}.pshd")));
    let shared = load("pose_v2")?;
    let chain = load("chain_pose_v2")?;
    let vertex = load("spine_vertex_v3")?;
    let fragment = load("spine")?;
    let shaders = Shaders::parse(&shared, &chain, &vertex, &fragment)?;
    assert!(Shaders::parse(&chain, &shared, &vertex, &fragment).is_err());
    let trace_v = load("probe_vertex")?;
    let trace_f = load("probe_fragment")?;
    let trace = Shaders::parse(&shared, &chain, &trace_v, &trace_f)?;
    GraphicsDevice::with(&shaders.program(), 1 << 20, |gpu| {
        assert_eq!(gpu.driver(), "metal");
        assert_eq!(gpu.format(), Format::Msl);
        println!("driver={} payload={:?}", gpu.driver(), gpu.format());
        let texture = |size, usage| g::TextureDesc {
            size,
            usage,
            format: g::TextureFormat::Rgba8Unorm,
            samples: g::SampleCount::One,
        };
        let atlas = gpu.gpu_texture(texture([1; 2], g::TextureUsage::Sampled))?;
        let _ = gpu.frame(|f| f.write_texture(atlas, &[102, 68, 34, 170]))?;
        let size = [N as u32, 1];
        let mut draw = Draw {
            size,
            blend: Blend::Premultiplied,
            atlas,
            sampler: gpu.gpu_sampler(g::Filter::Nearest, g::AddressMode::ClampToEdge)?,
            targets: RenderTargets::new(
                gpu.gpu_texture(texture(size, g::TextureUsage::Color))?,
                LoadOp::Clear([0.; 4]),
            ),
        };
        let mut samples = Samples::default();
        trace.with_pipelines(gpu, |gpu, pipes| {
            precision(gpu, pipes, &draw, 8, "pose_v2", &mut samples)?;
            precision(gpu, pipes, &draw, 65, "chain_pose_v2", &mut samples)
        })?;
        draw.size = [8, 6];
        draw.targets.color = gpu.gpu_texture(texture(draw.size, g::TextureUsage::Color))?;
        shaders.with_pipelines(gpu, |gpu, pipes| {
            let rig = skeleton(8);
            let mut batch = RigBatch::new(gpu, rig.clone())?;
            batch.push(&mixed(&rig, 0), identity(), false)?;
            let first = batch.submit(gpu, pipes, &draw)?.unwrap();
            let owners = Arc::strong_count(&rig);
            GraphicsDevice::with(&shaders.program(), 1 << 20, |other| {
                let before = other.stats();
                assert!(batch.submit(other, pipes, &draw).is_err());
                assert!(batch.release(other).is_err());
                assert_eq!(other.stats(), before);
                Ok(())
            })?;
            assert_eq!(Arc::strong_count(&rig), owners, "wrong device dropped RigBatch");
            let retry = batch.submit(gpu, pipes, &draw)?.unwrap();
            assert_eq!(retry.poses, first.poses);
            let mut bytes = vec![0; retry.poses.bytes as usize];
            gpu.read_buffer(retry.poses, &mut bytes)?;
            batch.release(gpu)?;
            assert!(gpu.read_buffer(retry.poses, &mut bytes).is_err());
            batch.release(gpu)?;
            assert!(batch.submit(gpu, pipes, &draw).is_err());
            batch.clear();
            assert!(batch.push(&mixed(&rig, 0), identity(), false).is_err());
            println!("RigBatch rejected submit/release on B; resubmitted and released on A, pose handle expired");
            zero_weight(gpu, pipes, &draw, rig)?;
            pixels(gpu, pipes, &mut draw, &mut samples)?;
            steady(gpu, pipes, &draw)
        })
    })?;
    Ok(())
}

fn steady(gpu: &mut GraphicsDevice<'_>, pipes: &Pipelines<'_>, draw: &Draw) -> Result<(), Error> {
    let rig = skeleton(8);
    let mut actors: Vec<_> = (0..64).map(|i| mixed(&rig, i)).collect();
    let mut batch = RigBatch::new(gpu, rig)?;
    let mut matrix = identity();
    matrix[0][0] = 0.08;
    matrix[1][1] = 0.2;
    matrix[3][0] = -1.25;
    let before = gpu.stats();
    let mut frame = || {
        batch.clear();
        for actor in &mut actors {
            actor.advance_with(1. / 2048., |_| {});
            batch.push(actor, matrix, false).unwrap();
        }
        let result = batch.submit(gpu, pipes, draw).unwrap().unwrap();
        assert_eq!(result.poses.bytes, 64 * 8 * 32);
    };
    frame();
    frame();
    let control = probe::measured(|| {
        black_box(Box::new(black_box(17)));
    });
    let steady = probe::measured(|| {
        for _ in 0..1000 {
            frame();
        }
    });
    println!("64 x 8 x 1000: allocations={steady} control={control}");
    assert!(control > 0);
    assert_eq!(steady, 0);
    assert_eq!(gpu.stats().submitted - before.submitted, 1002);
    assert_eq!(gpu.stats().uploads - before.uploads, 1003);
    batch.release(gpu)
}
