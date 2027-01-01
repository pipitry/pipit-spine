# Pipit Spine

English | [简体中文](README.zh-CN.md)

Two independent **Spine 4.3** extensions for [Pipit Engine](https://github.com/pipitry/pipit-engine).
Choose by what your skeleton needs, not just by which device will draw it.
Neither crate requires the other.

## Licensing

> [!IMPORTANT]
> **Every downstream user must hold a valid [Spine Editor License](https://esotericsoftware.com/spine-editor-license).**
> The original wrapper, GPU batching, SoA/SIMD solver and local additions use
> **MITNC-1.0 (MIT + NO CLAUDE License)**. Spine Runtimes-derived portions
> and the `spine2d`/Spine 4.3 runtime integration remain subject to the
> **Esoteric Software Spine Runtimes License Agreement**. These are not
> alternative licenses. Preserve both notices when redistributing.

This licensing boundary is why the extensions live outside the MITNC-1.0-only
Pipit Engine repository. Read the full [LICENSE](LICENSE) before integrating.

## Choose a crate

| Crate | Best fit | What your host receives |
| --- | --- | --- |
| [`pipit-spine-gpu`](crates/pipit-spine-gpu/README.md) | Real-time 2D games with Region attachments and a single atlas page | Baked clips, per-actor playback, part queries and GPU skinning batches. Optional `gpu` submits through either Pipit backend. |
| [`pipit-spine-standard`](crates/pipit-spine-standard/README.md) | Full CPU solving for rigs with meshes, deformation, clipping or constraints | CPU triangles, SoA/SIMD batching for compatible workloads and fixed-rate `CrowdRuntime` for shared poses. No graphics or SDL dependency. |

For example, use the GPU crate to snapshot a character's weapon by slot. If
its motion depends on IK or a deforming mesh, use the standard crate and pass
the resulting triangles to your renderer. Both leave textures to the host.

## Install from a Git tag

These crates are distributed as GitHub source, not on crates.io. Keep the
line you need in `Cargo.toml`:

```toml
[dependencies]
pipit-spine-gpu = { git = "https://github.com/pipitry/pipit-spine", tag = "v0.2.0" }
pipit-spine-standard = { git = "https://github.com/pipitry/pipit-spine", tag = "v0.2.0" }
```

## GPU backends in this checkout

The tag above predates the shared renderer. Use this revision for dual-backend
support. By default, `pipit_spine_gpu::gpu` packs data on the CPU without a device.

- Enable `gpu` and supply a `pipit-wgpu` device for wgpu, or a `pipit-sdl` device
  with its `gpu` feature. The renderer itself only adds `pipit-gpu`.
- Enable `sdl` for the SDL3 GPU dependency, existing `sdl::*` imports and Metal
  example. Install SDL3 development headers and libraries.

Until Engine 0.2.0 is published, use the **same Git revision** as the
[workspace](Cargo.toml) for host engine crates. Mixing registry and Git copies
would give the host and renderer incompatible GPU types.

## Test a checkout

Rustup reads the pinned Rust 1.99.1 toolchain. From the repository root:

```sh
unset CARGO_TARGET_DIR
export SDL_AUDIO_DRIVER=dummy
cargo test --locked --workspace
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for the full checks and the
[GPU guide](crates/pipit-spine-gpu/README.md) for offline shader compilation.

## Feedback

**We are not accepting external pull requests at this stage.** Please report
bugs and suggestions through [GitHub Issues](https://github.com/pipitry/pipit-spine/issues).
