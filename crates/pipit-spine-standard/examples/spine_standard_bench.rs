//! CPU benchmark. Dump is a length-prefixed native-endian f32 trace.
use anyhow::{Context, Result, ensure};
use pipit_spine_standard::*;
use std::{
    collections::HashSet,
    fs,
    hint::black_box,
    io::{self, Write},
    sync::Arc,
    time::Instant,
};
const DT: f32 = 1. / 60.;
fn string(v: &mut Vec<f32>, s: &str) {
    v.push(s.len() as f32);
    v.extend(s.bytes().map(f32::from));
}
fn dump(out: &mut impl Write, s: &Skeleton, m: &CompactMesh, events: &[FrameEvent]) -> Result<()> {
    let mut v = Vec::new();
    for b in s.bones() {
        v.extend([b.a(), b.b(), b.c(), b.d(), b.world_x(), b.world_y()]);
    }
    let bones = v.len();
    for (i, slot) in s.slots().iter().enumerate() {
        if let Some(a @ AttachmentData::Mesh(_)) = slot.applied_attachment()
            && let Some(points) = a.compute_world_vertices(s, i)
        {
            v.extend(points);
        }
    }
    let points = v.len();
    for p in &m.vertices {
        v.extend(p.pos);
        v.extend(p.uv);
    }
    let vertices = v.len();
    v.extend(m.indices.iter().copied().map(f32::from));
    let indices = v.len();
    for e in events {
        v.push(e.track as f32);
        match &e.event {
            AnimationStateEvent::Complete => v.push(0.),
            AnimationStateEvent::Event(key) => {
                v.push(1.);
                string(&mut v, key.data().name());
                v.extend([key.time(), key.int_value() as f32, key.float_value()]);
                string(&mut v, key.string());
                v.extend([key.volume(), key.balance()]);
            }
            _ => anyhow::bail!("unexpected lifecycle event"),
        }
    }
    for n in [
        bones,
        points - bones,
        vertices - points,
        indices - vertices,
        v.len() - indices,
    ] {
        out.write_all(&(n as u32).to_ne_bytes())?;
    }
    for x in v {
        out.write_all(&x.to_ne_bytes())?;
    }
    Ok(())
}

enum Run {
    Strict(ParallelSolver),
    Crowd(CrowdRuntime),
}
impl Run {
    fn tick(&mut self) -> Result<()> {
        match self {
            Self::Strict(p) => p.step(DT)?,
            Self::Crowd(c) => c.tick()?,
        }
        black_box(self);
        Ok(())
    }
    fn frame(&self, i: usize, m: &mut CompactMesh) -> Result<()> {
        match self {
            Self::Strict(p) => p.geometry(i).expand(m)?,
            Self::Crowd(c) => c.expand(i, m),
        }
        Ok(())
    }
    fn trace(&self, i: usize, m: &mut CompactMesh, out: &mut impl Write) -> Result<()> {
        self.frame(i, m)?;
        match self {
            Self::Strict(p) => dump(out, &p.skeleton(i), m, p.events(i)),
            Self::Crowd(c) => dump(out, &c.skeleton(i), m, c.events(i)),
        }
    }
}
fn setup(args: &[String], n: usize, threads: usize) -> Result<Run> {
    let data = if args[1].ends_with(".json") {
        SkeletonData::from_json_str(&fs::read_to_string(&args[1])?)?
    } else {
        SkeletonData::from_skel_bytes(&fs::read(&args[1])?)?
    };
    let atlas = Arc::new(Atlas::parse(&fs::read_to_string(&args[2])?)?);
    let find = |name: &str| data.find_animation(name).cloned().context("animation");
    let base = find(&args[3])?;
    let duration = base.duration();
    let mode = &args[8];
    let program = |extra: bool, physics: bool| -> Result<_> {
        let mut tracks = vec![Track {
            animation: base.clone(),
            alpha: 1.,
        }];
        if args[4] != "-" || extra {
            tracks.push(Track {
                animation: if args[4] == "-" {
                    base.clone()
                } else {
                    find(&args[4])?
                },
                alpha: 0.35,
            });
        }
        Ok(CompiledLoop::new(
            data.clone(),
            atlas.clone(),
            tracks,
            None,
            true,
            physics,
        )?)
    };
    let phase =
        |i: usize| (((i + 1) as f64 * 0.6180339887498949).fract() * f64::from(duration)) as f32;
    let mut seen = HashSet::new();
    let strict = program(false, true)?;
    if args[7] == "dump" {
        eprintln!(
            "{} bones, native={}",
            data.bones().len(),
            strict.is_native()
        );
    }
    if mode == "aligned" || mode == "mixed" {
        let shared = program(false, false)?;
        let solo = program(true, true)?;
        let mut actors = Vec::with_capacity(n);
        for i in 0..n {
            let minority = mode == "mixed" && i % 10 == 0;
            let phase = if minority {
                let p = phase(i);
                ensure!(seen.insert(p.to_bits()));
                Phase::Continuous(p)
            } else {
                Phase::Tick(i as u32 % (duration * 60.).round() as u32)
            };
            let root = Root {
                x: (i % 320) as f32 * 0.25,
                y: (i / 320) as f32 * 0.25,
                scale_x: if i % 2 == 0 { 1. } else { -1. } * (0.75 + (i % 17) as f32 / 64.),
                scale_y: 0.75 + (i % 13) as f32 / 64.,
                tint: [0.5 + (i % 127) as f32 / 256.; 4],
            };
            actors.push(Spawn {
                program: if minority {
                    solo.clone()
                } else {
                    shared.clone()
                },
                phase,
                root,
            });
        }
        let mut c = CrowdRuntime::new(actors, DT, threads)?;
        if mode == "mixed" {
            for i in (0..n).step_by(10) {
                ensure!(c.exclusive(i));
                if args[4] == "-" {
                    let state = &mut c.edit(i)?.state;
                    state
                        .track(1)
                        .context("overlay")?
                        .set_track_time(state, phase(i) + 0.137);
                }
            }
        }
        Ok(Run::Crowd(c))
    } else {
        let phases: Vec<_> = (0..n).map(phase).collect();
        ensure!(phases.iter().all(|p| seen.insert(p.to_bits())));
        Ok(Run::Strict(ParallelSolver::new(
            strict,
            &phases,
            threads,
            if mode == "dynamic" {
                Output::Dynamic
            } else {
                Output::Compact
            },
        )?))
    }
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    ensure!(
        args.len() == 11,
        "skeleton atlas base layer count frames dump|time mode threads warm"
    );
    let n = args[5].parse()?;
    let frames: usize = args[6].parse()?;
    let warm: usize = args[10].parse()?;
    let mut run = setup(&args, n, args[9].parse()?)?;
    let mut m = CompactMesh::default();
    if args[7] == "dump" {
        let mut out = io::BufWriter::new(io::stdout().lock());
        for _ in 0..frames + warm {
            run.tick()?;
            for i in 0..n {
                run.trace(i, &mut m, &mut out)?;
            }
        }
        out.flush()?;
        return Ok(());
    }
    for _ in 0..warm {
        run.tick()?;
    }
    let start = Instant::now();
    for _ in 0..frames {
        run.tick()?;
    }
    let ns = start.elapsed().as_nanos();
    let mut triangles = 0;
    for i in 0..n {
        run.frame(i, &mut m)?;
        triangles += m.indices.len() / 3;
    }
    println!("{ns} {triangles}");
    Ok(())
}
