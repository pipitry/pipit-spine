use anyhow::{Context, Result};
use pipit_spine_standard::*;
use serde_json::json;

const EVENTS: &str = r#"{
  "skeleton":{"spine":"4.3.26"},"bones":[{"name":"root"}],
  "events":{"tick":{"int":47,"string":"click"}},
  "animations":{
    "a":{"events":[{"time":0.25,"name":"tick"}],"bones":{"root":{"translatex":[{"value":2},{"value":4,"time":1}]}}},
    "b":{"bones":{"root":{"translatex":[{"value":8},{"value":12,"time":1}]}}},
    "c":{"bones":{"root":{"rotate":[{"value":10},{"value":60,"time":1}]}}}
  }}"#;

#[test]
fn command_and_step_events_and_interrupt_chain() -> Result<()> {
    let data = SkeletonData::from_json_str(EVENTS)?;
    let mut a = Instance::new(data);
    let state = &mut a.state;
    state.data_mut().set_default_mix(0.25)?;
    let mut records = Vec::new();
    let first = state.capture_events(&mut records, |state| state.set_animation(0, "a", true))?;
    for dt in [0.125, 0.125, 0.125, 0.625] {
        state.update_with_events(dt, &mut records);
        state.try_apply_with_events(&mut a.skeleton, &mut records)?;
    }
    let second = state.capture_events(&mut records, |s| s.set_animation(0, "b", false))?;
    assert_eq!(second.mixing_from(state), Some(first));
    state.update_with_events(0.1, &mut records);
    state.try_apply_with_events(&mut a.skeleton, &mut records)?;
    let x = a.skeleton.bones()[0].x();
    assert!(x > 2. && x < 8.4);
    let third = state.capture_events(&mut records, |s| s.set_animation(0, "c", false))?;
    assert_eq!(third.mixing_from(state), Some(second));
    assert_eq!(second.mixing_from(state), Some(first));
    state.capture_events(&mut records, |s| s.add_empty_animation(0, 0.2, 0.5))?;
    for _ in 0..25 {
        state.update_with_events(0.1, &mut records);
        state.try_apply_with_events(&mut a.skeleton, &mut records)?;
    }
    use AnimationStateEvent::*;
    let first_events = records
        .iter()
        .filter(|e| e.entry == first)
        .map(|e| match &e.event {
            Start => "start",
            Interrupt => "interrupt",
            End => "end",
            Dispose => "dispose",
            Complete => "complete",
            Event(ev) => {
                assert_eq!(ev.int_value(), 47);
                assert_eq!(ev.string(), "click");
                "event"
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(
        first_events,
        ["start", "event", "complete", "interrupt", "end", "dispose"]
    );
    assert!(state.track(0).is_none());
    assert!(a.skeleton.bones()[0].rotation().abs() < 0.001);
    Ok(())
}

#[test]
fn queued_playback_holds_adds_and_fades() -> Result<()> {
    let data = SkeletonData::from_json_str(EVENTS)?;
    let mut a = Instance::new(data.clone());
    let state = &mut a.state;
    state.set_animation(0, "a", false)?;
    let queued = state.add_animation(0, "b", false, 0.5)?;
    for _ in 0..7 {
        state.update(0.1);
        state.try_apply(&mut a.skeleton)?;
    }
    assert_eq!(state.track(0), Some(queued));
    state.data_mut().set_default_mix(0.3)?;
    let previous_time = queued
        .entry(state)
        .context("live outgoing entry")?
        .animation_time();
    set_holding_previous(
        state,
        0,
        data.find_animation("c").context("c")?.clone(),
        false,
    )?;
    state.update(0.15);
    state.try_apply(&mut a.skeleton)?;
    assert!((a.skeleton.bones()[0].x() - (8. + 4. * (previous_time + 0.15))).abs() < 1e-5);
    let old = a.skeleton.bones()[0].x();
    let sample = Sample {
        last_time: 0.,
        time: 0.5,
        looped: false,
        alpha: 0.5,
        blend: MixBlend::Add,
        direction: MixDirection::In,
    };
    sample.apply(
        data.find_animation("a").context("a")?,
        &mut a.skeleton,
        &mut Vec::new(),
    )?;
    assert!((a.skeleton.bones()[0].x() - old - 1.5).abs() < 0.001);
    state.set_empty_animation(0, 0.2)?;
    for _ in 0..8 {
        state.update(0.1);
        state.try_apply(&mut a.skeleton)?;
    }
    assert!(state.track(0).is_none());
    Ok(())
}

#[test]
fn slider_and_one_bone_ik_activate_in_order() -> Result<()> {
    let data = SkeletonData::from_json_str(
        r#"{
       "skeleton":{"spine":"4.3.26"},
       "bones":[{"name":"root"},{"name":"pointer","parent":"root","length":4},{"name":"target","parent":"root","x":3}],
       "constraints":[{"type":"slider","name":"drive","animation":"guide","time":0.5},
                     {"type":"ik","name":"point","target":"target","bones":["pointer"],"stretch":true,"scaleY":"uniform"}],
       "animations":{"guide":{"bones":{"target":{"translatey":[{}, {"time":1,"value":8}]}}}}
    }"#,
    )?;
    let mut s = Skeleton::new(data);
    s.update_world_transform(Physics::Update);
    assert!((s.bones()[2].world_y() - 4.).abs() < 0.001);
    assert!((s.bones()[1].a() - 0.75).abs() < 0.001);
    assert!((s.bones()[1].c() - 1.).abs() < 0.001);
    assert!((s.bones()[1].world_scale_y() - 1.25).abs() < 0.001);
    s.ik_constraints_mut()[0].set_active(false);
    s.update_world_transform(Physics::Pose);
    assert_eq!(s.bones()[1].a(), 1.);
    Ok(())
}

#[test]
fn constraint_timelines_survive_binary_roundtrip() -> Result<()> {
    let mut value: serde_json::Value = serde_json::from_str(include_str!("../benches/rig.json"))?;
    value["animations"]["vary"] = json!({
        "ik":{"reach":[{"mix":0.5,"softness":2,"bendPositive":false}]},
        "transform":{"follow":[{"mixX":0.25,"mixY":0.75}]},
        "path":{"ride":{"position":[{"value":0.25}],"spacing":[{"value":0.4}],"mix":[{"mixX":0.75,"mixY":0.25}]}},
        "physics":{"flap":{"inertia":[{"value":0.75}],"strength":[{"value":30}],"mass":[{"value":4}],"damping":[{"value":0.5}],"wind":[{"value":0.2}],"gravity":[{"value":0.1}],"mix":[{"value":0.4}],"reset":[{"time":0.05}]}}
    });
    let json = SkeletonData::from_json_str(&value.to_string())?;
    let binary = SkeletonData::from_skel_bytes(&json.to_skel_bytes()?)?;
    for data in [json, binary] {
        let mut a = Instance::new(data);
        a.state.set_animation(0, "vary", false)?;
        a.advance(0.1)?;
        let s = &mut a.skeleton;
        s.update_world_transform(Physics::Update);
        let ik = &s.ik_constraints()[0];
        assert_eq!(
            (ik.mix(), ik.softness(), ik.bend_direction()),
            (0.5, 2., -1)
        );
        let follow = &s.transform_constraints()[0];
        assert_eq!((follow.mix_x(), follow.mix_y()), (0.25, 0.75));
        let path = &s.path_constraints()[0];
        assert_eq!(
            (path.position(), path.spacing(), path.mix_x()),
            (0.25, 0.4, 0.75)
        );
        let p = &s.physics_constraints()[0];
        assert_eq!(
            [
                p.inertia(),
                p.strength(),
                p.mass_inverse(),
                p.damping(),
                p.wind(),
                p.gravity(),
            ],
            [0.75, 30., 0.25, 0.5, 0.2, 0.1]
        );
        assert!((p.mix() - 0.4).abs() < 1e-6);
    }
    Ok(())
}
