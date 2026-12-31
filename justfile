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
    cargo check --locked -p pipit-spine-gpu --features sdl --all-targets
