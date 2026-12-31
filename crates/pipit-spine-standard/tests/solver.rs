use anyhow::{Context, Result};
use pipit_spine_standard::*;
use std::sync::Arc;

const RIG: &str = include_str!("../benches/rig.json");
fn atlas() -> Result<Arc<Atlas>> {
    Ok(Arc::new(Atlas::parse(include_str!(
        "../benches/rig.atlas"
    ))?))
}
fn actors(data: &Arc<SkeletonData>, count: usize) -> Result<Vec<Instance>> {
    (0..count)
        .map(|i| {
            let mut a = Instance::new(data.clone());
            let state = &mut a.state;
            a.skeleton.set_y_down(i % 2 == 1);
            a.skeleton.set_position(i as f32, -0.5 * i as f32);
            state
                .set_animation(0, "swing", true)?
                .set_track_time(state, i as f32 * 0.03);
            state
                .set_animation(1, "shift", true)?
                .set_alpha(state, 0.35);
            Ok(a)
        })
        .collect()
}
fn matrix(b: &Bone) -> [f32; 6] {
    [b.a(), b.b(), b.c(), b.d(), b.world_x(), b.world_y()]
}

#[test]
fn solver_equivalence_across_masks_tails_and_divergence() -> Result<()> {
    let atlas = atlas()?;
    for full in [true, false] {
        let mut json: serde_json::Value = serde_json::from_str(RIG)?;
        if !full {
            json["constraints"] = serde_json::json!([json["constraints"][1]]);
        }
        json["bones"][6]["inherit"] = serde_json::json!("noScale");
        json["bones"][7]["inherit"] = serde_json::json!("onlyTranslation");
        let data = SkeletonData::from_json_str(&json.to_string())?;
        let mut serial = actors(&data, 9)?;
        let mut group = actors(&data, 9)?;
        let mut solver = BatchSolver::new(&group[0].skeleton, atlas.clone());
        let mut renderer = SkeletonRenderer::new(atlas.clone());
        for frame in 0..125 {
            if frame == 30 {
                for items in [&mut group, &mut serial] {
                    items[0].skeleton.set_attachment("mask", None)?;
                }
            }
            if frame == 50 {
                for items in [&mut group, &mut serial] {
                    items[7].skeleton.bones_mut()[3].set_inherit(Inherit::OnlyTranslation);
                }
            }
            solver.step(&mut group, 1. / 60.)?;
            let world = if full {
                0
            } else if frame >= 50 {
                4
            } else {
                8
            };
            assert_eq!(
                solver.wide_counts(),
                (world, if frame >= 30 { 4 } else { 8 })
            );
            for (a, b) in serial.iter_mut().zip(&group) {
                a.step(1. / 60., &mut renderer)?;
                for (l, r) in a.skeleton.bones().iter().zip(b.skeleton.bones()) {
                    assert_eq!(
                        matrix(l),
                        matrix(r),
                        "frame {frame}, bone {}",
                        l.data_index()
                    );
                }
                assert_eq!(a.mesh, b.mesh);
            }
        }
    }
    Ok(())
}

#[test]
fn warmed_full_rig_has_no_allocations() -> Result<()> {
    let data = SkeletonData::from_json_str(RIG)?;
    let atlas = atlas()?;
    let mut group = actors(&data, 5)?;
    let mut solver = BatchSolver::new(&group[0].skeleton, atlas.clone());
    let mut single = actors(&data, 1)?.remove(0);
    let mut renderer = SkeletonRenderer::new(atlas);
    let mut step = || -> Result<()> {
        single.step(1. / 60., &mut renderer)?;
        solver.step(&mut group, 1. / 60.)?;
        Ok(())
    };
    for _ in 0..240 {
        step()?;
    }
    let stats = allocation_counter::measure(|| {
        for _ in 0..240 {
            step().unwrap();
        }
    });
    assert_eq!(stats.count_total, 0, "{stats:?}");
    assert!(!single.mesh.indices.is_empty());
    Ok(())
}

#[test]
fn binary_roundtrip_and_physics_reset() -> Result<()> {
    let json = SkeletonData::from_json_str(RIG)?;
    let bytes = json.to_skel_bytes()?;
    let data = SkeletonData::from_skel_bytes(&bytes)?;
    for n in [0, 8, bytes.len() / 2, bytes.len() - 1] {
        assert!(SkeletonData::from_skel_bytes(&bytes[..n]).is_err());
    }
    let mut a = actors(&data, 1)?.remove(0);
    let mut b = actors(&json, 1)?.remove(0);
    let mut r = SkeletonRenderer::new(atlas()?);
    let ops = a.skeleton.update_cache_items();
    assert!(
        ops.contains(&UpdateCacheItem::Ik(0))
            && ops.contains(&UpdateCacheItem::Transform(0))
            && ops.contains(&UpdateCacheItem::Path(0))
            && ops.contains(&UpdateCacheItem::Physics(0))
    );
    for _ in 0..60 {
        a.step(1. / 60., &mut r)?;
        b.step(1. / 60., &mut r)?;
        assert_eq!(a.mesh, b.mesh);
    }
    let before = a.skeleton.bones()[7].world_x();
    a.reset_physics();
    assert_ne!(before, a.skeleton.bones()[7].world_x());
    assert!((a.skeleton.bones()[7].world_x() - a.skeleton.bones()[5].world_x() - 3.).abs() < 0.001);
    Ok(())
}

#[test]
fn cursor_matches_reference_on_wrap_seek_and_bezier() -> Result<()> {
    let data = SkeletonData::from_json_str(RIG)?;
    let anim = data.find_animation("swing").context("swing")?;
    let mut direct = LoopTrack::compile(&data, anim).context("expected bone-only track")?;
    let mut a = Skeleton::new(data.clone());
    let mut b = Skeleton::new(data.clone());
    for time in (0..153)
        .map(|i| i as f32 / 60.)
        .chain([0.3, 0.8, 0.01, 1.0])
    {
        direct.apply(&mut a, time)?;
        anim.try_apply(
            &mut b,
            0.,
            time,
            true,
            None,
            1.,
            MixFrom::Setup,
            false,
            false,
            false,
        )?;
        for (l, r) in a.bones().iter().zip(b.bones()) {
            assert_eq!(l.pose(), r.pose());
        }
    }
    Ok(())
}
