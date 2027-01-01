# pipit-spine-gpu

[Pipit Spine](https://github.com/pipitry/pipit-spine) · [简体中文总览](https://github.com/pipitry/pipit-spine/blob/main/README.zh-CN.md)

Bake Spine 4.3 binary animations once, share the resulting rig across actors,
and skin Region attachments in batches. Use a single atlas page. For weighted
meshes, deformation or constraints, choose [pipit-spine-standard](../pipit-spine-standard/README.md).

| Cargo feature | What it enables |
| --- | --- |
| `default = []` | Baking, playback, part queries and device-independent `gpu` packing. Uses `pipit-playback`; no device or SDL3 link. |
| `gpu` | Adds `gpu::submit` and re-exports its types under `gpu`. Depends on `pipit-gpu`, not a backend. |
| `sdl` | Enables `gpu`, `pipit-sdl/gpu`, compatible `sdl::*` imports and the `spine_metal` example. Requires SDL3 development files. |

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

## Submit through a device

Enable `gpu` and pass your host's `pipit_wgpu::GraphicsDevice` or
`pipit_sdl::graphics::GraphicsDevice` (SDL's `gpu` feature) to the same
`gpu::Shaders::with_pipelines` callback. The `sdl` feature is a convenience
for existing SDL users, not a second renderer. Until Engine 0.2.0 ships,
use the [workspace's Git rev](../../Cargo.toml) for all engine crates, including
`pipit-wgpu`, so the device and renderer use one copy of the GPU types.

`Shaders::with_pipelines<G: GpuDevice, R>` now takes a device type parameter. Use `with_pipelines::<_, R>` for explicit turbofish calls; type inference and existing examples are unchanged.

Keep one `gpu::RigBatch` per baked rig and device. The batch uploads immutable
tables once, updates changed inputs, then dispatches compute and draws indexed
instances in one frame. The vertex shader reads the pose buffer directly.
`Submission::poses` is for diagnostics only. The caller owns the target, atlas
and sampler. Release the batch on its original device when unloading the rig.

## Compile shaders offline

Install the matching [pipit-shaderc](https://github.com/pipitry/pipit-engine/tree/017cd2f8d7811a35a74fddf6b8592aac7cec3032/tools/pipit-shaderc) as a CLI, not
a runtime dependency. The following commands run from the repository root
with `slangc`, `spirv-val` and `spirv-cross` on `PATH`. Each package includes
SPIR-V; `--msl` adds Metal source and `--wgsl` adds WGSL. The device selects
the payload; wgpu prefers WGSL and can also use SPIR-V.

```sh
unset CARGO_TARGET_DIR
export SDL_AUDIO_DRIVER=dummy
cargo install --locked --git https://github.com/pipitry/pipit-engine \
    --rev 017cd2f8d7811a35a74fddf6b8592aac7cec3032 pipit-shaderc
src=crates/pipit-spine-gpu
out=$(mktemp -d)
bake() {
    pipit-shaderc compile "$1" "$2" "$src/$3.slang" "$out/$4.pshd" --msl --wgsl
    pipit-shaderc check "$out/$4.pshd"
}
bake compute pose_v2 shaders/spine_pose pose_v2
bake compute chain_pose_v2 shaders/spine_pose chain_pose_v2
bake vertex spine_vertex_v3 shaders/spine spine_vertex_v3
bake fragment spine shaders/spine spine
```

Pass those four packages in order to `gpu::Shaders::parse`. Inside
`GraphicsDevice::with`, use `Shaders::with_pipelines` and one `RigBatch` per
shared rig. Call `clear`, `push` and `submit` each frame, then `release` on teardown.

For the optional macOS Metal probe, keep the same shell and build two extra
stages used only for readback:

```sh
bake vertex spine_vertex_v3 examples/spine_metal/probe probe_vertex
bake fragment spine examples/spine_metal/probe probe_fragment
cargo run --locked -p pipit-spine-gpu --release --features sdl --example spine_metal -- "$out"
```

For a three-way comparison on Apple Silicon, with the same tools on `PATH`,
run `python3 scripts/spine-parity.py` (Python 3.11+). It rebuilds and checks all
six entries, runs SDL3 Metal and wgpu Metal (forced WGSL and forced SPIR-V),
and writes a report under `target/spine-parity/`. Pose and probe coordinates
must differ by less than 0.001 from the CPU and each other; rendered RGBA8
pixels must match exactly. The test host has its own temporary manifest, so
wgpu is not a build, runtime or test dependency of either workspace crate.

## Licensing

Original additions use **MITNC-1.0**. The Spine-derived code and runtime
integration are subject to the **Esoteric Software Spine Runtimes License
Agreement**. Every downstream user needs a valid Spine Editor License.
See [LICENSE](LICENSE) and [UPSTREAM.md](UPSTREAM.md).
