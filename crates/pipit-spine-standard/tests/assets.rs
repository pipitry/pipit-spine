use anyhow::{Context, Result};
use pipit_spine_standard::*;
use std::fs;

#[test]
fn local_binary_exports() -> Result<()> {
    let Some(dir) = std::env::var_os("PIPIT_SPINE_EXPORTS") else {
        return Ok(());
    };
    let mut count = 0;
    for folder in fs::read_dir(dir)? {
        let dir = folder?.path();
        if !dir.is_dir() {
            continue;
        }
        let paths = fs::read_dir(dir)?
            .map(|p| p.map(|p| p.path()))
            .collect::<Result<Vec<_>, _>>()?;
        for path in paths
            .iter()
            .filter(|p| p.to_string_lossy().ends_with(".skel.bytes"))
        {
            let atlas = paths
                .iter()
                .find(|p| p.to_string_lossy().ends_with(".atlas.txt"))
                .context("atlas missing")?;
            let atlas = Atlas::parse(&fs::read_to_string(atlas)?)?;
            let data = SkeletonData::from_skel_bytes(&fs::read(path)?)
                .with_context(|| path.display().to_string())?;
            assert!(!data.bones().is_empty());
            let mut skel = Skeleton::new(data.clone());
            let mut state = AnimationState::new(AnimationStateData::new(data.clone()));
            if let Some(a) = data.animations().first() {
                state.set_animation(0, a.name(), true)?;
            }
            state.update(0.125);
            state.try_apply(&mut skel)?;
            skel.update(0.125);
            skel.update_world_transform(Physics::Update);
            let mut reference = DrawList::new();
            core_runtime::SkeletonRenderer::new().render(&skel, Some(&atlas), &mut reference);
            let mut draws = Mesh::default();
            SkeletonRenderer::new(atlas.into()).render(&skel, &mut draws);
            assert_eq!(draws.indices, reference.indices);
            assert_eq!(draws.vertices.len(), reference.vertices.len());
            for (v, w) in draws.vertices.iter().zip(&reference.vertices) {
                for i in 0..2 {
                    assert!(
                        (v.pos[i] - w.position[i]).abs() < 0.001,
                        "{}",
                        path.display()
                    );
                    assert!((v.uv[i] - w.uv[i]).abs() < 0.00001, "{}", path.display());
                }
            }
            count += 1;
        }
    }
    assert!(count > 0);
    Ok(())
}
