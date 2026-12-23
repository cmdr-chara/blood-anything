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

**The experimental driver generated 6.88% of active function bodies across the ten [pinned libraries](../benchmarks/sources.json). It fully translated 0 of 10 libraries.** It left 6,235 bodies (93.12%) as TODOs, including callers of blocked functions. Both `itoa` and `regex` produced only TODOs for functions.

All ten partial packages passed `blood check`. The checker ignores TODO comments. **We ran zero differential comparisons on these libraries.** The 192 matching Rust/Blood samples came from six numeric exports in a separate [standalone example](../examples/translate/typed.rs).

| Library | Active bodies | Generated | Blocked | Generated share |
| --- | ---: | ---: | ---: | ---: |
| Rust | 1,337 | 146 | 1,191 | 10.92% |
| imageproc | 504 | 45 | 459 | 8.93% |
| itertools | 914 | 19 | 895 | 2.08% |
| itoa | 26 | 0 | 26 | 0.00% |
| ryu | 40 | 4 | 36 | 10.00% |
| regex | 311 | 0 | 311 | 0.00% |
| log | 81 | 5 | 76 | 6.17% |
| json | 1,009 | 15 | 994 | 1.49% |
| image | 1,441 | 75 | 1,366 | 5.20% |
| libm | 1,033 | 152 | 881 | 14.71% |
| **Total** | **6,696** | **461** | **6,235** | **6.88%** |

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
