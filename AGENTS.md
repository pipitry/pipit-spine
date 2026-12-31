# Pipit Spine contributor rules

**We are not accepting external pull requests at this stage.** Direct feedback
to [GitHub Issues](https://github.com/pipitry/pipit-spine/issues). 当前阶段暂不接受外部 PR，欢迎通过 GitHub Issue 反馈问题与建议。

## Development

- Use standard Cargo and the pinned toolchain. Unset `CARGO_TARGET_DIR` before
  verification. Always set `SDL_AUDIO_DRIVER=dummy` for examples, tests and
  probes. Never open a physical audio device or change system volume.
- Limit Rust files to 600 lines and functions to 140 lines. No new production
  `unwrap` or `expect`. Propagate errors or encode invariants in types.
- Keep a single committed `Cargo.lock`. Use registry versions for engine crates,
  not local paths. Run the checks in [CONTRIBUTING.md](CONTRIBUTING.md).
- Keep `pipit-spine-standard` CPU-only, including tests and build dependencies.
  No GPU, SDL, Bevy or dependency on the GPU crate. Only the GPU crate's `sdl`
  feature may enable `pipit-sdl/gpu`. Keep contract helpers under `tests/`.

## Licensing and distribution

Never remove or shorten the Esoteric Software Spine Runtimes License Agreement,
its copyright notices or source attribution. Keep both upstream records and
all three identical `LICENSE` files, including MITNC-1.0. Use `license-file`,
not an SPDX approximation. Do not commit external assets. Both crates stay
`publish = false` and ship as Git source. Do not push or tag without authorization.
