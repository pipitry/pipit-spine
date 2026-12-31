# Sources and licensing

- [spine2d 0.7.0](https://crates.io/crates/spine2d/0.7.0) is an unofficial Rust runtime. This crate pins it with only the `binary` and `json` features. It provides parsing, track state, the update cache, constraints and polygon clipping. The dependency itself retains its upstream MIT OR Apache-2.0 license.
- The behavior reference for [the optional comparison driver](benches/compare.py) is [spine-cpp 4.3](https://github.com/EsotericSoftware/spine-runtimes/tree/9f7d44b725df0766b3995093cea8e7342faf9367/spine-cpp) at `9f7d44b725df0766b3995093cea8e7342faf9367`. This is a separate reference from the one used by `spine2d`. The driver builds the pinned C++ sources in the workspace build directory. Cargo neither links nor redistributes that runtime.
- Local code provides multi-instance evaluation, SoA/SIMD kernels, CPU mesh generation, clipping stacks, batching and the fixed-step crowd scheduler. The bundled test rig is synthetic. External exports stay with the host.

The original additions are covered by MITNC-1.0. The Spine-derived portions
and the Spine 4.3 runtime integration, including integration with `spine2d`,
remain subject to the Esoteric Software Spine Runtimes License Agreement.
Keep the full [LICENSE](LICENSE) and copyright notices with redistributions.
