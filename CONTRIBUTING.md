# Contributing to Pipit Spine

**We are not accepting external pull requests at this stage.**
Use [GitHub Issues](https://github.com/pipitry/pipit-spine/issues) for bugs,
questions and feature requests.

For a bug, include the crate, tag or commit, features, OS, Rust version and
Spine export version. Describe the expected and actual result and provide
minimal reproduction steps. For rendering issues, include the backend and
SDL3 version. Use synthetic fixtures. Do not upload proprietary assets,
private paths, credentials or licensed editor files.

## Maintainer checks

Use standard Cargo and the pinned toolchain. Run these from the workspace
root with a C compiler and SDL3 development files for the SDL checks:

```sh
unset CARGO_TARGET_DIR
export SDL_AUDIO_DRIVER=dummy
cargo fmt --all -- --check
cargo check --locked --workspace --all-targets
cargo clippy --locked --workspace --all-targets
cargo test --locked --workspace
cargo test --locked --workspace --doc
cargo check --locked -p pipit-spine-gpu --no-default-features --all-targets
cargo check --locked -p pipit-spine-gpu --no-default-features --features gpu --all-targets
cargo clippy --locked -p pipit-spine-gpu --no-default-features --features gpu --all-targets
cargo test --locked -p pipit-spine-gpu --no-default-features --features gpu
cargo check --locked -p pipit-spine-gpu --no-default-features --features sdl --all-targets
cargo test --locked -p pipit-spine-gpu --features sdl
```

Run `actionlint .github/workflows/ci.yml` for CI changes. The Metal probe is
macOS-only; compiling the example does not run it. See the
[GPU guide](crates/pipit-spine-gpu/README.md) for the three-way Metal check.
Keep the [license notices](LICENSE) and both upstream records intact. See
[AGENTS.md](AGENTS.md) for crate boundaries.

## 中文说明

**当前阶段暂不接受外部 PR，欢迎通过 GitHub Issue 反馈问题与建议**。
请注明扩展包、版本、启用的特性、平台和 Spine 导出版本，并提供最小复现步骤。请使用自制测试数据，不要上传受限素材。
