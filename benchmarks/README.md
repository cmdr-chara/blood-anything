# External Rust samples

The [reproduction script](external.py) extracts the original function bodies from pinned Git objects. It translates and compiles them, checks outputs and times each export. No project build scripts run. Inspect the selected source before compiling. This is a microbenchmark of isolated functions, not a migration of either repository.

| Project | Export | Rust direct, ns/call | Blood via Rust FFI, ns/call |
| --- | --- | ---: | ---: |
| [TheAlgorithms/Rust](https://github.com/TheAlgorithms/Rust/tree/976f1cdcdab3fab85301c38b28c28e6c5c503e9a/src/math) | square_pyramidal_number | 1.74 | 17.99 |
| TheAlgorithms/Rust | dynamic_lucas_number | 3.35 | 19.84 |
| TheAlgorithms/Rust | signum | 1.47 | 21.75 |
| [imageproc](https://github.com/image-rs/imageproc/blob/f28465ed1dcf35c55f9a7ebf2b22033bed168354/src/haar.rs) | number_of_haar_features | 7.82 | 22.10 |

All 512 sampled comparisons passed on Linux x86-64 with Blood 0.0.23. The 128 input vectors per function use seed 42, small integer values and repetitions. The signum case uses integer-valued floats. These runs do not cover the full numeric domain.

[Raw results](linux-x86_64.json) include versions and 11 paired samples of 20,000 calls after two warmup rounds. The harness alternates order and uses Rust black_box around inputs and results. The table shows medians. Rust uses -O and checked overflow and can inline calls. Blood uses a release static library with thread entry, trap checks and thread exit on every call. These very small functions favor direct calls. Do not extrapolate to native Blood performance, large batches or an application. No CPU affinity or frequency controls were applied.

## Reproduce

Use Python 3.12 with requirements-ast.txt installed, rustc, a working native Blood toolchain and Git. Run from this repository root with a fresh output filename.

~~~sh
git clone https://github.com/TheAlgorithms/Rust.git ../algorithms-rust
git clone https://github.com/image-rs/imageproc.git ../imageproc
python3 benchmarks/external.py ../algorithms-rust ../imageproc results.json
~~~

## Batch comparison

[Raw Linux x86-64 results](batch-linux-x86_64.json) cover seven exports across three projects. Each received 128 scalar comparisons. The six unary functions also checked each of those results through a shared slice, an empty batch and a rejected length mismatch. Ryu inputs include u64 extremes. The remaining small vectors use seed 42. Inputs repeat.

| Export | Rust scalar | Blood FFI scalar | Rust batch | Blood FFI batch |
| --- | ---: | ---: | ---: | ---: |
| square_pyramidal_number | 1.219 | 18.289 | 0.958 | 1.075 |
| dynamic_lucas_number | 2.818 | 20.309 | 2.725 | 4.124 |
| signum | 1.305 | 21.331 | 0.862 | 0.634 |
| number_of_haar_features | 8.526 | 23.920 | n/a | n/a |
| div5 | 0.804 | 29.533 | 0.397 | 0.401 |
| div10 | 0.741 | 18.444 | 0.397 | 0.401 |
| div100 | 0.694 | 19.065 | 0.400 | 0.385 |

All figures are median ns per element. Compare within each pair of columns. Both batch paths read the same 20,000 precomputed inputs and write a preallocated output array. Allocation is outside timing. The batch bridge enters Blood once. Scalar timing includes individual calls and input selection. The harness uses 11 measured rounds after two warmups and alternates ordering within pairs. Small gaps may be noise. The Haar export has multiple arguments and no batch wrapper.

To reproduce, clone [ryu](https://github.com/dtolnay/ryu) next to the two clones above and run the following command.

~~~sh
python3 benchmarks/external.py ../algorithms-rust ../imageproc results-new.json --ryu ../ryu
~~~

## Rust inventory

[Input commits](sources.json) · [Results and candidate paths](inventory-linux-x86_64.json)

The inventory reads regular .rs files up to 1 MiB from Git, including tests and examples. It times in-memory Tree-sitter parsing and traversal after one warmup, with three measured runs. File loading and candidate checks are excluded. Syntax errors count files marked by the parser, including possible parser limitations. Candidate counts reflect isolated top-level public functions accepted by the syntax translator with no context. These candidates have no build or correctness guarantee. All ten projects were inventoried. Only the selected functions above were benchmarked as compiled ports.

| Project | Files | Functions | Files with syntax errors | Isolated candidates | Median ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| [TheAlgorithms/Rust](https://github.com/TheAlgorithms/Rust/tree/976f1cdcdab3fab85301c38b28c28e6c5c503e9a) | 423 | 2988 | 1 | 9 | 507.75 |
| [image-rs/imageproc](https://github.com/image-rs/imageproc/tree/f28465ed1dcf35c55f9a7ebf2b22033bed168354) | 73 | 1194 | 0 | 0 | 299.81 |
| [rust-itertools/itertools](https://github.com/rust-itertools/itertools/tree/1cfc0a7e9a18dc223a61af9edcb010337df59165) | 77 | 977 | 0 | 0 | 239.99 |
| [dtolnay/itoa](https://github.com/dtolnay/itoa/tree/9339ca99a43c550b5ee36e2afe524d1c90413461) | 5 | 13 | 0 | 0 | 5.17 |
| [dtolnay/ryu](https://github.com/dtolnay/ryu/tree/75f9e707e77c89717ffb9c2a01fe2c28a016cc82) | 30 | 107 | 0 | 3 | 27.79 |
| [rust-lang/regex](https://github.com/rust-lang/regex/tree/fde4946d4a3cb367338a21493ec91ec7106a12b4) | 227 | 4342 | 0 | 0 | 1268.08 |
| [rust-lang/log](https://github.com/rust-lang/log/tree/38d4dd42bac93ebca745e1d5e935205275ae8861) | 13 | 431 | 0 | 0 | 56.97 |
| [serde-rs/json](https://github.com/serde-rs/json/tree/fb0e0849a5f39efdf2847519d762fd130ec9f290) | 73 | 1293 | 1 | 0 | 194.37 |
| [image-rs/image](https://github.com/image-rs/image/tree/e70e9fe5073f4b298a33b72993847241a8eaaca6) | 117 | 1894 | 0 | 0 | 427.98 |
| [rust-lang/libm](https://github.com/rust-lang/libm/tree/8f7436d260f000f054042545bb6e4c0d99fe35b2) | 210 | 944 | 0 | 0 | 207.31 |

To reproduce, put local clones containing the pinned objects under one directory named by repository basename, including Rust and imageproc. Run `python3 benchmarks/inventory.py ../clones inventory.json`.
