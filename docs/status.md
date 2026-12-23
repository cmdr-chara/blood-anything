# Test status

| Area | Evidence | Limits |
| --- | --- | --- |
| CLI | 65 tests across CLI, bridges, MCP and Blood examples | Small trusted programs on Linux |
| Rust → Blood | Two compiled programs, seven matching inputs | Newline counting only |
| Language notes | Written guidance | Guidance alone does not provide an adapter |
| [Blood patterns](../skills/blood-anything/references/idioms.md) | Three executable examples for list clipping, validation and parsing | Isolated tests with Blood 0.0.19 on Linux |
| Benchmarking | Wall, CPU and peak RSS with a 32 MiB allocation regression test | See also [per-export timings](../benchmarks/README.md) |
| Native FFI | Rust scaffold and Blood exports compiled for Rust, C, Python, Go and Node.js | Linux x86-64, scalar results and byte buffers |
| MCP | SDK client, access modes, resource discovery, generation, compilation, replay and mismatch detection | stdio with Python MCP 1.29.0 |
| Translation | Four functions, 128 generated comparisons and a separate MCP translation test | Numeric subset only |
| Typed Rust translation | 16 generated functions, 192 comparisons across six numeric exports, native Blood tests for mutation and error handling | macOS arm64, Python 3.12, Blood 0.0.19, rustc 1.101.0-nightly (2026-10-01 toolchain) |
| Live HTTP | Local GET and HEAD, mismatch, sampling, overload, candidate downtime, request rejection | Explicit loopback paths only |
| Flat Rust modules | Parallel builds, incremental reuse, changed dependency, edited cache and cycles | Separate packages |
| UI | React component compared across nine states at each of two viewport sizes, desktop build and pixel thresholds | One JSX fixture, no general UI equivalence |

CI targets Linux and macOS with Blood and Windows with Python-only tests. Check individual job results before claiming support. Use the example script to exercise the real compiler. A passing gate covers recorded cases and sampled challenges.

## Typed library inventory

**The experimental driver generated 12.19% of active function bodies across the ten [pinned libraries](../benchmarks/sources.json). It fully translated 0 of 10 libraries.** It left 5,880 bodies (87.81%) as TODOs, including callers of blocked functions. Both `itoa` and `regex` produced only TODOs for functions.

All ten partial packages passed `blood check`. The checker ignores TODO comments. **670 Rust/Blood comparisons passed on 168 functions across four partial Cargo packages.** The other six packages have no runtime coverage. In standalone files, six numeric exports from the [example](../examples/translate/typed.rs) passed 192 comparisons and four extracted `libm` helpers passed 256.

| Library | Active bodies | Generated | Blocked | Generated share |
| --- | ---: | ---: | ---: | ---: |
| Rust | 1,337 | 205 | 1,132 | 15.33% |
| imageproc | 504 | 66 | 438 | 13.10% |
| itertools | 914 | 42 | 872 | 4.60% |
| itoa | 26 | 0 | 26 | 0.00% |
| ryu | 40 | 6 | 34 | 15.00% |
| regex | 311 | 0 | 311 | 0.00% |
| log | 81 | 5 | 76 | 6.17% |
| json | 1,009 | 24 | 985 | 2.38% |
| image | 1,441 | 121 | 1,320 | 8.40% |
| libm | 1,033 | 347 | 686 | 33.59% |
| **Total** | **6,696** | **816** | **5,880** | **12.19%** |

Generated share is the number of emitted function bodies divided by all active bodies the driver counted. Each body counts once regardless of size. The compiler counts private functions, methods and macro expansions and excludes automatically derived implementations. The earlier [syntax inventory](../benchmarks/README.md#rust-inventory) scanned 14,183 functions including tests, examples and inactive source, so its percentage uses a different denominator.

Follow the [typed setup](../skills/blood-anything/references/automation.md#typed-rust-translation) and check out each pinned revision under `../clones/<basename>`. Review the crates before running Cargo. Dependency resolution, platform and active features can change the counts. Generic data types, escaping borrows, unsafe operations and unsupported dependency calls account for many blocked functions.

~~~sh
set -e
for name in Rust imageproc itertools itoa ryu regex log json image libm; do
    crate="../clones/$name"
    if [ "$name" = libm ]; then crate="$crate/libm"; fi
    python3 skills/blood-anything/scripts/ba.py translate "$crate/Cargo.toml" "port-$name" --rustc
    (cd "port-$name" && blood check)
done
~~~

### Runtime comparisons in Cargo packages

The [test generator](../benchmarks/typed_generics.rs) calls the pinned Rust libraries and writes assertions into the partial Blood packages generated above. The 52 tests compare 670 results. For `itertools`, they exercise `is_left`, `is_right`, `just_left` and `just_right` on all three variants of `EitherOrBoth<i32, u32>`. For `imageproc`, they compare both coordinates from `Point::new` and `Point::from(Corner)` on three inputs, including `u32::MAX`. For TheAlgorithms/Rust, they compare the full Catalan sequence and the last digit of the Fibonacci sum at six input sizes. The `libm` probe enables `unstable-public-internals` on the Rust reference to call the integer trait implementations directly. It checks 16 methods for each of ten integer types on four cases each, including signed and unsigned limits, overflow flags, checked operations and masked shifts. This benchmark runs separately from the standalone CLI verifier.

~~~sh
set -e
probe=$(mktemp -d)
mkdir "$probe/src"
cp benchmarks/typed_generics.rs "$probe/src/main.rs"
cat > "$probe/Cargo.toml" <<EOF
[package]
name = "ba-generics"
version = "0.1.0"
edition = "2024"
[dependencies]
itertools = { path = "$PWD/../clones/itertools" }
imageproc = { path = "$PWD/../clones/imageproc" }
the_algorithms_rust = { path = "$PWD/../clones/Rust" }
libm = { path = "$PWD/../clones/libm/libm", features = ["unstable-public-internals"] }
EOF
for name in itertools imageproc Rust libm; do
    cargo +nightly-2026-10-01 run --quiet --manifest-path "$probe/Cargo.toml" -- "$name" > "port-$name/generic_test.blood"
    (cd "port-$name" && blood test)
done
~~~

### Floating-point helpers

Of 42 `libm` bodies blocked directly by `from_bits`, ten now translate. Of the remaining 32, 16 encounter unsafe blocks. To reproduce the 256 bitwise comparisons, expose the four private helpers from the pinned revision as standalone exports.

~~~sh
math=../clones/libm/libm/src/math
sed -n '/^fn with_set_high_word(/,/^}/p; /^fn with_set_low_word(/,/^}/p; /^fn combine_words(/,/^}/p' "$math/mod.rs" | sed 's/^fn /pub fn /' > words.rs
sed -n '/^fn zero_low_word(/,/^}/p' "$math/k_tan.rs" | sed 's/^fn /pub fn /' >> words.rs
python3 skills/blood-anything/scripts/ba.py translate words.rs port-words --rustc --verify --edges --count 64
~~~
