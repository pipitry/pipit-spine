#!/usr/bin/env python3
"""Local CPU oracle. Never time a build that has not passed every parity run."""
import argparse
import os
import platform
import statistics
import subprocess as sp
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
TMP = ROOT / 'target/spine-cpp-bench'
PIN = '9f7d44b725df0766b3995093cea8e7342faf9367'
UPSTREAM = 'https://github.com/EsotericSoftware/spine-runtimes.git'
CPP = TMP / 'oracle'
RUST = ROOT / 'target/release/examples/spine_standard_bench'
CASES = {
    'rig': (HERE / 'rig.json', HERE / 'rig.atlas', 'swing', 'shift'),
}


def run(*cmd, cwd=ROOT):
    return sp.check_output(list(map(str, cmd)), cwd=cwd, text=True).strip()


def build():
    if not TMP.exists():
        TMP.mkdir(parents=True)
        run('git', 'init', '-q', cwd=TMP)
        run('git', 'remote', 'add', 'origin', UPSTREAM, cwd=TMP)
        run('git', 'sparse-checkout', 'set', 'spine-cpp', cwd=TMP)
        run('git', 'fetch', '--filter=blob:none', '--depth=1', 'origin', PIN, cwd=TMP)
        run('git', 'checkout', '-q', '--detach', PIN, cwd=TMP)
    if (run('git', 'rev-parse', 'HEAD', cwd=TMP) != PIN or
            run('git', 'status', '--porcelain', '--', 'spine-cpp', cwd=TMP)):
        raise RuntimeError(f'expected clean spine-cpp at {PIN} in {TMP}')
    sources = sorted((TMP / 'spine-cpp/src/spine').glob('*.cpp'))
    if len(sources) != 88:
        raise RuntimeError('unexpected translation unit count')
    run('clang++', '-pthread', '-O3', '-DNDEBUG', '-std=c++17', '-Ispine-cpp/include',
        HERE / 'oracle.cpp', *sources, '-o', CPP, cwd=TMP)
    run('cargo', 'build', '--locked', '--release', '-p', 'pipit-spine-standard',
        '--example', 'spine_standard_bench')
    print(PIN, len(sources), 'translation units', platform.platform(), run('rustc', '-V'),
          run('clang++', '--version').splitlines()[0], flush=True)


def parity(label, case, count, frames, warm, mode, threads, oracle_threads):
    # Stream every sample, including warm-up. No quantization or sampling.
    cmd = [*case, count, frames]
    with sp.Popen(list(map(str, [RUST, *cmd, 'dump', mode, threads, warm])),
                  stdout=sp.PIPE, cwd=ROOT) as trace:
        try:
            result = sp.check_output(list(map(str, [CPP, *cmd, 'verify', mode,
                                                    oracle_threads, warm])),
                                     stdin=trace.stdout, text=True, cwd=ROOT)
        finally:
            trace.stdout.close()
        if trace.wait() or int(result.split()[0]) != count * (frames + warm):
            raise RuntimeError('incomplete trace')
    print('PASS', label, mode, count, threads, oracle_threads, result.strip(), flush=True)


def benchmark(label, case, count, frames, warm, mode, threads, repeats):
    paths = [(CPP, 1), (CPP, threads), (RUST, threads)]
    if mode == 'strict':
        paths.insert(2, (RUST, 1))
    totals = {p: [] for p in paths}
    triangles = set()
    for i in range(repeats):
        for exe, workers in (paths if i % 2 == 0 else paths[::-1]):
            nanos, tris = map(int, run(exe, *case, count, frames, 'time', mode,
                                      workers, warm).split())
            totals[exe, workers].append(nanos)
            triangles.add(tris)
    if len(triangles) != 1 or 0 in triangles:
        raise ValueError('final triangle mismatch')
    ns = {p: statistics.median(samples) / (count * frames) for p, samples in totals.items()}
    for path, elapsed in ns.items():
        print('RESULT', label, mode, count, frames, 'cpp' if path[0] == CPP else 'rust',
              path[1], f'{elapsed:.4f}', f'{ns[CPP, 1]/elapsed:.3f}',
              f'{ns[CPP, threads]/elapsed:.3f}', int(1e9/60/elapsed),
              'raw ns', totals[path], flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--parity-only', action='store_true')
    parser.add_argument('--repeats', type=int, default=7)
    parser.add_argument('--export', type=Path, nargs=2, metavar=('SKELETON', 'ATLAS'), required=True)
    parser.add_argument('--animation', default='idle')
    args = parser.parse_args()
    skeleton, atlas = (p.resolve(strict=True) for p in args.export)
    CASES['export'] = (skeleton, atlas, args.animation, '-')
    for var in ['CARGO_TARGET_DIR', 'RUSTFLAGS', 'CARGO_ENCODED_RUSTFLAGS']:
        os.environ.pop(var, None)
    os.environ.update(SDL_AUDIO_DRIVER='dummy',
                      CARGO_PROFILE_RELEASE_OPT_LEVEL='3', CARGO_PROFILE_RELEASE_LTO='fat',
                      CARGO_PROFILE_RELEASE_CODEGEN_UNITS='1')
    threads = os.cpu_count() or 1
    if threads < 2 or args.repeats < 1:
        parser.error('requires multiple logical cores and at least one repeat')
    build()
    # (actors, timed frames, warm frames, workload); same inputs for all backends.
    matrix = [(4096, 120, 60, 'strict'), (4096, 120, 60, 'dynamic'),
              (10000, 60, 20, 'aligned'), (10000, 60, 20, 'mixed'),
              (100000, 10, 4, 'aligned'), (100000, 10, 4, 'mixed')]
    print('PASS asset mode N Rust-T C++-T samples event-frames bone mesh pos uv AABB area relative')
    for name, inputs in CASES.items():
        for n, frames, warm, mode in matrix:
            parity(name, inputs, n, frames, warm, mode, threads, threads)
            if mode != 'dynamic':
                parity(name, inputs, n, frames, warm, mode,
                       1 if mode == 'strict' else threads, 1)
    if not args.parity_only:
        print('RESULT asset mode N frames backend threads ns/actor vs1 vsMT 60Hz-projection')
        for name, inputs in CASES.items():
            for n, frames, warm, mode in matrix:
                benchmark(name, inputs, n, frames, warm, mode, threads, args.repeats)
