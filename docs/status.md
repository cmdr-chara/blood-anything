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

On the ten [pinned sources](../benchmarks/sources.json), the typed driver emitted 461 functions and marked 6,235 with TODOs. All ten partial packages passed `blood check`. The counts cover active library bodies including private functions, methods and macro expansions, excluding automatically derived implementations. The [syntax inventory](../benchmarks/README.md) scans a different population including examples, tests and inactive source. Only the standalone fixture received differential checks in this comparison.

| Library | Generated | Blocked |
| --- | ---: | ---: |
| Rust | 146 | 1,191 |
| imageproc | 45 | 459 |
| itertools | 19 | 895 |
| itoa | 0 | 26 |
| ryu | 4 | 36 |
| regex | 0 | 311 |
| log | 5 | 76 |
| json | 15 | 994 |
| image | 75 | 1,366 |
| libm | 152 | 881 |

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
