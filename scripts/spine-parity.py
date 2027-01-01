"""Rebuild the six Spine entries and run the isolated three-way Metal probe."""
import json
import os
import platform
import subprocess
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SRC = ROOT / 'crates/pipit-spine-gpu'
OUT = ROOT / 'target/spine-parity'


def manifest():
    # Match the workspace engine source, including the switch back to crates.io.
    deps = tomllib.loads((ROOT / 'Cargo.toml').read_text())['workspace']['dependencies']
    gpu = deps['pipit-gpu']
    if gpu != deps['pipit-sdl'] or gpu != deps['pipit-playback']:
        raise SystemExit('Use the same engine dependencies throughout the workspace')
    source = ', '.join(f'{k} = {json.dumps(v)}' for k, v in gpu.items())
    return f'''[workspace]
[package]
name = "spine-parity"
version = "0.0.0"
edition = "2024"
publish = false
[[bin]]
name = "spine-parity"
path = "../../crates/pipit-spine-gpu/tests/support/parity.rs"
[dependencies]
pipit-spine-gpu = {{ path = "../../crates/pipit-spine-gpu", features = ["gpu"] }}
pipit-gpu = {{ {source} }}
pipit-sdl = {{ {source}, features = ["gpu"] }}
pipit-wgpu = {{ {source} }}
bytemuck = "1"
[profile.dev]
debug = 0
'''


def compile_shaders():
    for stage, entry, source, output in [
        ('compute', 'pose_v2', 'shaders/spine_pose', 'pose_v2'),
        ('compute', 'chain_pose_v2', 'shaders/spine_pose', 'chain_pose_v2'),
        ('vertex', 'spine_vertex_v3', 'shaders/spine', 'spine_vertex_v3'),
        ('fragment', 'spine', 'shaders/spine', 'spine'),
        ('vertex', 'spine_vertex_v3', 'examples/spine_metal/probe', 'probe_vertex'),
        ('fragment', 'spine', 'examples/spine_metal/probe', 'probe_fragment'),
    ]:
        path = OUT / f'{output}.pshd'
        subprocess.run(['pipit-shaderc', 'compile', stage, entry, SRC / f'{source}.slang',
                        path, '--msl', '--wgsl'], check=True, stdout=subprocess.DEVNULL)
        checked = subprocess.check_output(['pipit-shaderc', 'check', path], text=True)
        if not all(s in checked for s in ('Wgsl pipit_main ', 'Msl pipit_main ', f'SpirV {entry} ')):
            raise SystemExit(f'{output}: missing expected shader format or entry')
        print(f'PASS compile + check {source}:{entry}', flush=True)


def main():
    if (platform.system(), platform.machine()) != ('Darwin', 'arm64'):
        raise SystemExit('Apple Silicon Metal required')
    os.environ.pop('CARGO_TARGET_DIR', None)
    os.environ['SDL_AUDIO_DRIVER'] = 'dummy'
    OUT.mkdir(parents=True, exist_ok=True)
    report = OUT / 'report.txt'
    report.unlink(missing_ok=True)
    compile_shaders()
    (OUT / 'Cargo.toml').write_text(manifest())
    result = subprocess.run(['cargo', 'run'], cwd=OUT, stdout=subprocess.PIPE, text=True)
    print(result.stdout, end='')
    result.check_returncode()
    report.write_text(result.stdout)
    print('Report:', report)


if __name__ == '__main__':
    main()
