use anyhow::{Context, Result};
use pipit_spine_standard::*;
use std::sync::Arc;

fn renderer() -> Result<SkeletonRenderer> {
    Ok(SkeletonRenderer::new(Arc::new(Atlas::parse(
        "one.png\nsize: 64,64\nfabric\nbounds: 0,0,32,32\nbadge01\nbounds: 32,0,32,32\n\ntwo.png\nsize: 32,32\nbadge02\nbounds: 0,0,32,32\n",
    )?)))
}

#[test]
fn composed_skin_linked_deform_sequence_and_hit_testing() -> Result<()> {
    let data = SkeletonData::from_json_str(
        r#"{
      "skeleton":{"spine":"4.3.26"},"bones":[{"name":"root","x":3}],
      "slots":[{"name":"art","bone":"root","attachment":"fabric","blend":"multiply"},
               {"name":"icon","bone":"root","attachment":"badge","blend":"screen"},
               {"name":"bounds","bone":"root","attachment":"box"},
               {"name":"pivot","bone":"root","attachment":"point"}],
      "skins":[{"name":"default","attachments":{
          "art":{"fabric":{"type":"mesh","uvs":[0,0,1,0,1,1],"vertices":[0,0,6,0,6,6],"triangles":[0,1,2],"hull":3}},
          "icon":{"badge":{"width":5,"height":5,"sequence":{"count":2,"start":1,"digits":2}}},
          "bounds":{"box":{"type":"boundingbox","vertexCount":4,"vertices":[0,0,0,4,4,4,4,0]}},
          "pivot":{"point":{"type":"point","x":2,"y":3,"rotation":35}}
      }},{"name":"extra","attachments":{"art":{"copy":{"type":"linkedmesh","source":"fabric","skin":"default","path":"fabric"}}}}],
      "animations":{"move":{"attachments":{"default":{
          "art":{"fabric":{"deform":[{"vertices":[2,1]}]}},
          "icon":{"badge":{"sequence":[{"mode":"loop","delay":0.1},{"time":1,"mode":"loop","delay":0.1}]}}
      }}}}}
    "#,
    )?;
    let mut composite = Skin::new("combined");
    for skin in data.skins() {
        composite.add_skin(skin)?;
    }
    let mut a = Instance::new(data);
    a.skeleton.set_custom_skin(composite.into())?;
    a.skeleton.set_attachment("art", Some("copy"))?;
    a.state.set_animation(0, "move", true)?;
    let mut r = renderer()?;
    a.step(0.15, &mut r)?;
    assert_eq!(a.mesh.batches.len(), 2);
    assert_eq!(a.mesh.batches[0].blend, BlendMode::Multiply);
    assert_eq!(a.mesh.batches[1].blend, BlendMode::Screen);
    assert_eq!(a.mesh.batches[1].page, Some(1));
    assert_eq!(a.mesh.vertices[0].pos, [5., 1.]);
    assert_eq!(a.mesh.vertices[1].uv, [0.5, 0.]);
    let mut bounds = SkeletonBounds::new();
    bounds.update(&a.skeleton, true);
    assert!(bounds.aabb_contains_point(5., 1.));
    assert_eq!(bounds.contains_point_slot(5., 1.), Some(2));
    assert!(!bounds.aabb_contains_point(-1., 0.));
    let slot = a.skeleton.find_slot("pivot").context("point slot")?;
    let Some(AttachmentData::Point(p)) = slot.applied_attachment() else {
        anyhow::bail!("missing point");
    };
    let bone = slot.bone(&a.skeleton);
    assert_eq!(p.compute_world_position(bone), [5., 3.]);
    assert!((p.compute_world_rotation(bone) - 35.).abs() < 0.001);
    a.skeleton.set_attachment("icon", None)?;
    a.step(0.1, &mut r)?;
    assert_eq!(a.mesh.batches.len(), 1);
    Ok(())
}

#[test]
fn nested_clips_restore_outer_and_then_unclipped_geometry() -> Result<()> {
    let data = SkeletonData::from_json_str(
        r#"{
      "skeleton":{"spine":"4.3.26"},"bones":[{"name":"root"}],
      "slots":[{"name":"a","bone":"root","attachment":"clip"},{"name":"b","bone":"root","attachment":"clip"},
               {"name":"first","bone":"root","attachment":"fabric"},{"name":"second","bone":"root","attachment":"fabric","blend":"screen"},
               {"name":"last","bone":"root","attachment":"fabric"}],
      "skins":[{"name":"default","attachments":{
          "a":{"clip":{"type":"clipping","end":"second","vertexCount":4,"vertices":[-3,-3,-3,3,3,3,3,-3]}},
          "b":{"clip":{"type":"clipping","end":"first","vertexCount":4,"vertices":[-1,-2,-1,2,1,2,1,-2]}},
          "first":{"fabric":{"width":10,"height":10}},"second":{"fabric":{"width":10,"height":10}},"last":{"fabric":{"width":10,"height":10}}
      }}]}"#,
    )?;
    let mut a = Instance::new(data);
    let mut r = renderer()?;
    for _ in 0..2 {
        a.step(0., &mut r)?;
        assert_eq!(a.mesh.batches.len(), 3);
        for (batch, expected) in a.mesh.batches.iter().zip([8., 36., 100.]) {
            let indices = &a.mesh.indices[batch.first_index..][..batch.index_count];
            let area: f32 = indices
                .as_chunks::<3>()
                .0
                .iter()
                .map(|tri| {
                    let [[x, y], [u, v], [s, t]] = tri.map(|i| a.mesh.vertices[i as usize].pos);
                    ((u - x) * (t - y) - (v - y) * (s - x)).abs() * 0.5
                })
                .sum();
            assert!((area - expected).abs() < 0.001, "{area} != {expected}");
        }
    }
    Ok(())
}
