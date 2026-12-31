# pipit-spine-gpu

[Pipit Spine](https://github.com/pipitry/pipit-spine) · [简体中文总览](https://github.com/pipitry/pipit-spine/blob/main/README.zh-CN.md)

Bake Spine 4.3 binary animations once, share the resulting rig across actors,
and skin Region attachments in batches. Use a single atlas page. For weighted
meshes, deformation or constraints, choose [pipit-spine-standard](../pipit-spine-standard/README.md).

| Cargo feature | What it enables |
| --- | --- |
| `default = []` | Baking, playback, part queries and device-independent `gpu` packing. Uses `pipit-playback 0.1.0`; no SDL3 link. |
| `sdl` | Adds `pipit-sdl 0.1.0` with its `gpu` feature, `sdl::RigBatch` and the `spine_metal` example. Requires SDL3 development files. |

## Bake and play

```rust
use pipit_spine_gpu::prelude::*;
use std::sync::Arc;

fn first_pose(bytes: &[u8], atlas: &str, clip: &str) -> anyhow::Result<Spine> {
    let rig = Arc::new(BakedRig::from_bytes(bytes, atlas, &BakeSettings::default())?);
    let mut actor = Spine::new(rig, clip, PlayMode::Loop)?;
    actor.advance_with(1.0 / 60.0, |_| {});
    Ok(actor)
}
```

This snippet uses `anyhow` for errors. Reuse the `Arc<BakedRig>` for subsequent
actors. Call `advance` to collect events or `advance_with` to handle them as
they arrive, once per step. Use `snapshot_slots` to capture a `SpinePart` without
changing the actor. For offline baking, `spine::bake::cooked::{encode, decode}`
works on bytes; the host loads files and owns atlas textures.

For a custom renderer, pack the static tables once per rig. Each frame, call
`gpu::Batch::clear`, `push` each actor sharing that rig and `finish` with the level
count from `gpu::pack_skeleton`. The result selects a dispatch size and either
shared-level (`pose_v2`) or parent-chain (`chain_pose_v2`) evaluation.

## Compile shaders offline

Install [pipit-shaderc](https://crates.io/crates/pipit-shaderc) as a CLI, not
a runtime dependency. The following commands run from the repository root
with `slangc`, `spirv-val` and `spirv-cross` on `PATH`. Each package includes
SPIR-V; `--msl` adds Metal source.

```sh
unset CARGO_TARGET_DIR
export SDL_AUDIO_DRIVER=dummy
cargo install pipit-shaderc --version 0.1.0 --locked
src=crates/pipit-spine-gpu
out=$(mktemp -d)
bake() {
    pipit-shaderc compile "$1" "$2" "$src/$3.slang" "$out/$4.pshd" --msl
    pipit-shaderc check "$out/$4.pshd"
}
bake compute pose_v2 shaders/spine_pose pose_v2
bake compute chain_pose_v2 shaders/spine_pose chain_pose_v2
bake vertex spine_vertex_v3 shaders/spine spine_vertex_v3
bake fragment spine shaders/spine spine
```

Pass those four packages in order to `sdl::Shaders::parse`. Inside
`GraphicsDevice::with`, use `Shaders::with_pipelines` and one `RigBatch` per
shared rig. Call `clear`, `push` and `submit` each frame, then `release` on teardown.

For the optional macOS Metal probe, keep the same shell and build two extra
stages used only for readback:

```sh
bake vertex spine_vertex_v3 examples/spine_metal/probe probe_vertex
bake fragment spine examples/spine_metal/probe probe_fragment
cargo run --locked -p pipit-spine-gpu --release --features sdl --example spine_metal -- "$out"
```

## Licensing

Original additions use **MITNC-1.0**. The Spine-derived code and runtime
integration are subject to the **Esoteric Software Spine Runtimes License
Agreement**. Every downstream user needs a valid Spine Editor License.
See [LICENSE](LICENSE) and [UPSTREAM.md](UPSTREAM.md).
