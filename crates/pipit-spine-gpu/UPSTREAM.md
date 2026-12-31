# Sources and adaptations

## Region renderer

The starting point was a source archive of
[ji233-Sun/spine-bevy-gpu](https://github.com/ji233-Sun/spine-bevy-gpu/tree/09f216817bfad872479814000531b808797798ae)
at `09f216817bfad872479814000531b808797798ae`. The atlas parser, Region
geometry and bone inheritance evaluation trace back to that project. The
scene plugins, benchmark programs and game assets are not included.

Pipit bakes multiple clips into shared tables. Each actor owns its playback
queue, events, mix state, skins and slot visibility. [Batch packing](src/packing.rs)
and the [Slang shaders](shaders/) are independent of a scene engine. The host
supplies the outer transform and textures. Only the [SDL bridge](src/sdl/)
requires a device.

## Official Spine 4.3 algorithms

Reference: [spine-cpp 4.3](https://github.com/EsotericSoftware/spine-runtimes/tree/9f7d44b725df0766b3995093cea8e7342faf9367/spine-cpp),
commit `9f7d44b725df0766b3995093cea8e7342faf9367` (also used by the upstream `spine-glfw` example).

- [curves.rs](src/spine/pose/curves.rs) ports the ten-segment Bézier approximation from `CurveTimeline.cpp`. Curves are evaluated at bake time.
- [world.rs](src/spine/pose/world.rs) adapts inheritance transforms and degeneracy thresholds from `BonePose.cpp`.
- [spine_pose.slang](shaders/spine_pose.slang) applies the corresponding transforms after shortest-arc local mixing. CPU part queries evaluate the same samples on demand.

These adaptations remain under the **Esoteric Software Spine Runtimes License
Agreement** in [LICENSE](LICENSE), not MITNC-1.0. Retain the notices in the
Rust sources and shader. This crate does not implement the full upstream
`AnimationState` rotation history or constraint solver. When updating the
ports, preserve setup-pose semantics, event payloads, stepped interpolation,
format checks and the CPU/shader contract tests.

## Original upstream notice

The following notice is retained for the pre-existing upstream code only.
It does not grant rights to the Spine-derived portions or to Pipit additions.

```text
MIT License

Copyright (c) 2026 ji233-Sun and contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
