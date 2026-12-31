use anyhow::{Context, Result};
use pipit_spine_standard::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
const DT: f32 = 1. / 60.;
fn program(physics: bool) -> Result<Arc<CompiledLoop>> {
    let data = SkeletonData::from_json_str(include_str!("../benches/rig.json"))?;
    let atlas = Arc::new(Atlas::parse(include_str!("../benches/rig.atlas"))?);
    let tracks = [("swing", 1.), ("shift", 0.35)]
        .into_iter()
        .map(|(name, alpha)| {
            Ok(Track {
                animation: data.find_animation(name).context("clip")?.clone(),
                alpha,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let p = CompiledLoop::new(data, atlas, tracks, None, true, physics)?;
    assert!(p.is_native());
    Ok(p)
}
fn crowd(threads: usize, measure: Measure) -> Result<CrowdRuntime> {
    let a = program(true)?;
    let b = program(false)?;
    Ok(CrowdRuntime::profiled(
        (0..64)
            .map(|i| Spawn {
                program: if i % 10 == 0 { a.clone() } else { b.clone() },
                phase: if i == 3 {
                    Phase::Continuous(0.235)
                } else {
                    Phase::Tick(i % 2)
                },
                root: Root {
                    x: i as f32,
                    ..Root::default()
                },
            })
            .collect(),
        DT,
        threads,
        measure,
    )?)
}
#[test]
fn no_shared_history_or_overrides() -> Result<()> {
    let mut c = crowd(3, |f| f())?;
    c.tick()?;
    assert_eq!(c.draws()[1].bucket_mesh_id, c.draws()[5].bucket_mesh_id);
    assert!(c.exclusive(3));
    assert!(c.exclusive(0));
    assert_ne!(c.draws()[0].bucket_mesh_id, c.draws()[10].bucket_mesh_id);
    for _ in 0..20 {
        c.tick()?;
    }
    c.edit(1)?.skeleton.bones_mut()[0].set_x(50.);
    c.tick()?;
    assert!(c.exclusive(1));
    assert!((c.skeleton(1).bones()[0].world_x() - 51.).abs() < 1e-5);
    assert!((c.skeleton(5).bones()[0].world_x() - 5.).abs() < 1e-5);
    c.set_physics(5, true)?;
    assert!(c.exclusive(5));
    c.advance(0.025)?;
    assert!((0..64).all(|i| c.exclusive(i)));
    Ok(())
}
#[test]
fn compact_dynamic_determinism() -> Result<()> {
    let phases: Vec<_> = (1..=17).map(|i| i as f32 * 0.021).collect();
    let p = program(true)?;
    let mut a = ParallelSolver::new(p.clone(), &phases, 1, Output::Compact)?;
    let mut b = ParallelSolver::new(p.clone(), &phases, 3, Output::Compact)?;
    let mut d = ParallelSolver::new(p, &phases, 2, Output::Dynamic)?;
    assert_eq!(size_of::<CompactVertex>(), 24);
    let mut m = CompactMesh::default();
    for _ in 0..90 {
        for solver in [&mut a, &mut b, &mut d] {
            solver.step(DT)?;
        }
        for i in 0..17 {
            let Geometry::Compact(x) = a.geometry(i) else {
                unreachable!()
            };
            let Geometry::Compact(y) = b.geometry(i) else {
                unreachable!()
            };
            assert_eq!(x, y);
            d.geometry(i).expand(&mut m)?;
            assert_eq!(x, &m);
        }
    }
    Ok(())
}
static CHECK: AtomicBool = AtomicBool::new(false);
static COUNT: AtomicUsize = AtomicUsize::new(0);
fn measure(f: &mut dyn FnMut()) {
    if CHECK.load(Ordering::Acquire) {
        let stat = allocation_counter::measure(f);
        COUNT.fetch_add(stat.count_total as usize, Ordering::Relaxed);
    } else {
        f()
    }
}
#[test]
fn no_allocations_in_warmed_workers_or_caller() -> Result<()> {
    let mut pool =
        ParallelSolver::profiled(program(true)?, &[0.; 16], 3, Output::Compact, measure)?;
    let mut c = crowd(3, measure)?;
    let mut update = || {
        pool.step(DT).unwrap();
        c.tick().unwrap();
    };
    for _ in 0..240 {
        update();
    }
    CHECK.store(true, Ordering::Release);
    let stats = allocation_counter::measure(|| {
        for _ in 0..240 {
            update();
        }
    });
    CHECK.store(false, Ordering::Release);
    assert_eq!(stats.count_total, 0, "{stats:?}");
    assert_eq!(COUNT.load(Ordering::Relaxed), 0);
    Ok(())
}
#[test]
fn events_across_wrap_and_detach() -> Result<()> {
    let mut c = crowd(2, |f| f())?;
    let mut n = [0; 2];
    let mut keys = [0; 2];
    for i in 0..125 {
        if i == 40 {
            c.edit(1)?;
        }
        c.tick()?;
        for (j, id) in [1, 5].into_iter().enumerate() {
            for ev in c.events(id) {
                if let AnimationStateEvent::Event(key) = &ev.event {
                    assert_eq!(key.data().name(), "beat");
                    assert_eq!(key.int_value(), 47);
                    keys[j] += 1;
                }
                if ev.track == 0 && matches!(ev.event, AnimationStateEvent::Complete) {
                    n[j] += 1;
                }
            }
        }
    }
    assert_eq!(n, [2, 2]);
    assert_eq!(keys, [3, 3]);
    Ok(())
}

#[test]
fn slider_and_ik_resume_wide_fk_after_scalar_prefix() -> Result<()> {
    let data = SkeletonData::from_json_str(
        r#"{
 "skeleton":{"spine":"4.3.26"},
 "bones":[{"name":"root"},{"name":"pointer","parent":"root","length":4},{"name":"target","parent":"root","x":3},{"name":"child","parent":"pointer","x":3}],
 "constraints":[{"type":"slider","name":"drive","animation":"guide","time":0.5},{"type":"ik","name":"point","target":"target","bones":["pointer"],"stretch":true,"scaleY":"uniform"}],
 "animations":{"play":{"bones":{"root":{"translatex":[{}, {"time":1,"value":8}]}}},"guide":{"bones":{"target":{"translatey":[{}, {"time":1,"value":8}]}}}}
 }"#,
    )?;
    let clip = data.find_animation("play").context("clip")?.clone();
    let plan = CompiledLoop::new(
        data.clone(),
        Arc::new(Atlas::parse(include_str!("../benches/rig.atlas"))?),
        vec![Track {
            animation: clip,
            alpha: 1.,
        }],
        None,
        false,
        true,
    )?;
    assert!(!plan.is_native());
    assert_eq!(plan.wide_tail(), 1);
    let mut solver = ParallelSolver::new(plan, &[0., 0.1, 0.2, 0.3], 1, Output::Compact)?;
    let mut actor = Instance::new(data);
    actor.state.set_animation(0, "play", true)?;
    for _ in 0..125 {
        solver.step(DT)?;
        actor.advance(DT)?;
        actor.skeleton.update_world_transform(Physics::Update);
        let wide = solver.skeleton(0);
        for (a, b) in actor.skeleton.bones().iter().zip(wide.bones()) {
            assert!(
                (a.world_x() - b.world_x()).abs() < 1e-5
                    && (a.world_y() - b.world_y()).abs() < 1e-5
            );
        }
    }
    Ok(())
}
