# External Rust samples

The [reproduction script](external.py) extracts the original function bodies from pinned Git objects. It translates and compiles them, checks outputs and times each export. No project build scripts run. Inspect the selected source before compiling. This is a microbenchmark of isolated functions, not a migration of either repository.

| Project | Export | Rust direct, ns/call | Blood via Rust FFI, ns/call |
| --- | --- | ---: | ---: |
| [TheAlgorithms/Rust](https://github.com/TheAlgorithms/Rust/tree/976f1cdcdab3fab85301c38b28c28e6c5c503e9a/src/math) | square_pyramidal_number | 1.75 | 18.87 |
| TheAlgorithms/Rust | dynamic_lucas_number | 2.97 | 20.80 |
| TheAlgorithms/Rust | signum | 1.64 | 20.15 |
| [imageproc](https://github.com/image-rs/imageproc/blob/f28465ed1dcf35c55f9a7ebf2b22033bed168354/src/haar.rs) | number_of_haar_features | 9.43 | 21.46 |

All 512 sampled comparisons passed on Linux x86-64. The 128 input vectors per function use seed 42, small integer values and repetitions. The signum case uses integer-valued floats. These runs do not cover the full numeric domain.

[Raw results](linux-x86_64.json) include versions and 11 paired samples of 20,000 calls after two warmup rounds. The harness alternates order and uses Rust black_box around inputs and results. The table shows medians. Rust uses -O and checked overflow and can inline calls. Blood uses a release static library with thread entry, trap checks and thread exit on every call. These very small functions favor direct calls. Do not extrapolate to native Blood performance, large batches or an application. No CPU affinity or frequency controls were applied.

## Reproduce

Use Python 3.12 with requirements-ast.txt installed, rustc, a working native Blood toolchain and Git. Run from this repository root with a fresh output filename.

~~~sh
git clone https://github.com/TheAlgorithms/Rust.git ../algorithms-rust
git clone https://github.com/image-rs/imageproc.git ../imageproc
python3 benchmarks/external.py ../algorithms-rust ../imageproc results.json
~~~
