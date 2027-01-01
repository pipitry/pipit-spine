unexport CARGO_TARGET_DIR
export SDL_AUDIO_DRIVER := 'dummy'

default: check test

check:
    cargo fmt --all -- --check
    cargo check --locked --workspace --all-targets
    cargo clippy --locked --workspace --all-targets

test:
    cargo test --locked --workspace
    cargo test --locked --workspace --doc

matrix:
    cargo check --locked -p pipit-spine-gpu --no-default-features --all-targets
    cargo check --locked -p pipit-spine-gpu --no-default-features --features gpu --all-targets
    cargo clippy --locked -p pipit-spine-gpu --no-default-features --features gpu --all-targets
    cargo test --locked -p pipit-spine-gpu --no-default-features --features gpu
    cargo check --locked -p pipit-spine-gpu --no-default-features --features sdl --all-targets
