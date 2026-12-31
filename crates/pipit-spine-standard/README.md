# pipit-spine-standard

[Pipit Spine](https://github.com/pipitry/pipit-spine) · [简体中文总览](https://github.com/pipitry/pipit-spine/blob/main/README.zh-CN.md)

Solve Spine 4.3 skeletons and generate triangles on the CPU. The host owns
files, textures and drawing. Use this crate for mutable animation tracks,
IK, transform, path, physics and slider constraints, weighted meshes,
deformation and clipping. No SDL, GPU or scene engine is required.

| Cargo feature | What it enables |
| --- | --- |
| `default = []` | All solvers and output formats. The only runtime dependency is `spine2d =0.7.0` with `binary` and `json` enabled. There are no optional features. |

## Render a first frame

```rust
use pipit_spine_standard::{Atlas, Error, Instance, Mesh, SkeletonData, SkeletonRenderer};

fn first_frame(bytes: &[u8], atlas: &str, clip: &str) -> Result<Mesh, Error> {
    let data = SkeletonData::from_skel_bytes(bytes)?;
    let mut actor = Instance::new(data);
    actor.state.set_animation(0, clip, true)?;
    let mut renderer = SkeletonRenderer::new(Atlas::parse(atlas)?.into());
    actor.step(1.0 / 60.0, &mut renderer)?;
    Ok(actor.mesh)
}
```

Use `SkeletonData::from_json_str` for JSON. Keep the instance and renderer
alive between frames. `Mesh` contains vertices, `u32` indices and batches by
atlas page and blend mode. A missing page is not page zero.

## Scale up

| Workload | API and trade-offs |
| --- | --- |
| Individually edited actors | `Instance` and `BatchSolver` preserve mutable tracks, skins and attachments. Compatible groups use four-lane SoA/SIMD; others fall back to scalar solving. |
| Independent looping actors | Create a `CompiledLoop`, pass initial phases in seconds to `ParallelSolver::new`, then call `step`. Read `geometry(i)` and `events(i)` per actor. `Output::Compact` uses `u16` indices; `Output::Dynamic` can share static UVs and indices. |
| Fixed-rate crowds | Create `CrowdRuntime::new(actors, 1.0 / 60.0, threads)` from a `Vec<Spawn>`. After each `tick()`, pair each entry in `draws()` with `mesh(draw.bucket_mesh_id)` and apply its root transform. |

Crowd sharing requires the same `Arc<CompiledLoop>` and matching `Phase::Tick`.
Continuous phases and actors with active physics run independently. Use
`root_mut` for placement and tint. Calling `edit` detaches the actor; advancing
by a non-fixed delta detaches the whole crowd. Prefer independent instances
for frequent changes.

## Verify an export

The default suite uses synthetic data. To compare binary exports against the
core renderer, put one `.skel.bytes` and its `.atlas.txt` in each subdirectory
of a local export directory. From the repository root:

```sh
unset CARGO_TARGET_DIR
export SDL_AUDIO_DRIVER=dummy
cargo test --locked -p pipit-spine-standard
PIPIT_SPINE_EXPORTS="$exports" cargo test --locked -p pipit-spine-standard --test assets
```

Set `exports` to the directory path before the second command. The optional
[C++ comparison driver](benches/compare.py) is separate from Cargo tests.

## Licensing

Original additions use **MITNC-1.0**. The Spine-derived code and runtime
integration are subject to the **Esoteric Software Spine Runtimes License
Agreement**. Every downstream user needs a valid Spine Editor License.
See [LICENSE](LICENSE) and [UPSTREAM.md](UPSTREAM.md).
