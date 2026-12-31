use anyhow::{Context, Result};
use pipit_spine_standard::*;
use serde_json::json;

#[test]
fn color_and_discrete_timelines_survive_both_decoders() -> Result<()> {
    let data = SkeletonData::from_json_str(
        r#"{
        "skeleton":{"spine":"4.3.26"},"bones":[{"name":"root"},{"name":"part","parent":"root"}],
        "slots":[{"name":"left","bone":"root","attachment":"a","dark":"000000"},{"name":"right","bone":"part"}],
        "skins":[{"name":"default","attachments":{"left":{"a":{"width":1,"height":1},"b":{"width":2,"height":3}}}}],
        "animations":{
            "rgba":{"slots":{"left":{"rgba":[{"color":"ff000080"}]}}},
            "rgb":{"slots":{"left":{"rgb":[{"color":"ff0000"}],"alpha":[{"value":0.5}]}}},
            "rgba2":{"slots":{"left":{"rgba2":[{"light":"ff0000ff","dark":"00ff00"}]}}},
            "rgb2":{"slots":{"left":{"rgb2":[{"light":"ff0000","dark":"00ff00"}]}}},
            "discrete":{"slots":{"left":{"attachment":[{"name":"b"}]}},
                "bones":{"part":{"inherit":[{"inherit":"onlyTranslation"}]}},
                "drawOrder":[{"offsets":[{"slot":"left","offset":1}]}]}
        }}"#,
    )?;
    let binary = SkeletonData::from_skel_bytes(&data.to_skel_bytes()?)?;
    for data in [data, binary] {
        for name in ["rgba", "rgb", "rgba2", "rgb2", "discrete"] {
            let mut a = Instance::new(data.clone());
            a.state.set_animation(0, name, false)?;
            a.advance(0.1)?;
            a.skeleton.update_world_transform(Physics::Pose);
            let left = &a.skeleton.slots()[0];
            if name == "discrete" {
                assert_eq!(left.applied_attachment_name(), Some("b"));
                assert_eq!(a.skeleton.draw_order(), [1, 0]);
                assert_eq!(a.skeleton.bones()[1].inherit(), Inherit::OnlyTranslation);
            } else {
                let [r, g, b, alpha] = left.applied_color();
                assert_eq!([r, g, b], [1., 0., 0.]);
                if name.ends_with('2') {
                    assert_eq!(left.applied_dark_color(), [0., 1., 0.]);
                } else {
                    assert!((alpha - 0.5).abs() < 0.003);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn open_closed_paths_and_spacing_modes() -> Result<()> {
    let mut json: serde_json::Value = serde_json::from_str(include_str!("../benches/rig.json"))?;
    for closed in [false, true] {
        for spacing in ["length", "fixed", "percent", "proportional"] {
            for rotate in ["tangent", "chain", "chainScale"] {
                let path = &mut json["skins"][0]["attachments"]["guide"]["rail"];
                path["closed"] = json!(closed);
                let c = &mut json["constraints"][2];
                c["spacingMode"] = json!(spacing);
                c["spacing"] = json!(0.2);
                c["rotateMode"] = json!(rotate);
                c["positionMode"] = json!(if closed { "fixed" } else { "percent" });
                let data = SkeletonData::from_json_str(&json.to_string())?;
                let mut s = Skeleton::new(data);
                s.update_world_transform(Physics::Update);
                let runner = s.find_bone("runner").context("runner")?;
                assert!(runner.world_x().is_finite() && runner.world_x() > 1.);
                assert!(runner.world_y().is_finite() && runner.world_rotation_x().is_finite());
            }
        }
    }
    Ok(())
}

#[test]
fn cursor_handles_stepped_and_split_axes_without_allocating() -> Result<()> {
    let data = SkeletonData::from_json_str(
        r#"{
        "skeleton":{"spine":"4.3.26"},"bones":[{"name":"root","rotation":8,"scaleX":2}],
        "animations":{"a":{"bones":{"root":{
            "rotate":[{"value":45,"curve":"stepped"},{"time":1,"value":60}],
            "translatex":[{"value":3}],"translatey":[{"value":4}],
            "scalex":[{"value":0.5}],"scaley":[{"value":2}],
            "shearx":[{"value":1}],"sheary":[{"value":2}]
        }}},"b":{"bones":{"root":{"scale":[{"x":0.5,"y":2}],"shear":[{"x":1,"y":2}]}}}}
    }"#,
    )?;
    let mut s = Skeleton::new(data.clone());
    for animation in data.animations() {
        let mut fast = LoopTrack::compile(&data, animation).context("cursor")?;
        let stats = allocation_counter::measure(|| {
            for frame in 0..200 {
                fast.apply(&mut s, frame as f32 / 60.).unwrap();
            }
        });
        assert_eq!(stats.count_total, 0);
        let b = &s.bones()[0];
        assert_eq!(
            (b.scale_x(), b.scale_y(), b.shear_x(), b.shear_y()),
            (1., 2., 1., 2.)
        );
        if animation.name() == "a" {
            assert_eq!((b.rotation(), b.x(), b.y()), (53., 3., 4.));
        }
    }
    Ok(())
}
