# Test status • 0.1.0

| Area | Evidence | Limits |
| --- | --- | --- |
| CLI | 42 tests across CLI, bridges and MCP | Small trusted programs on Linux |
| Rust → Blood | Two compiled programs, seven matching inputs | Newline counting only |
| Language notes | Written guidance | Guidance alone does not provide an adapter |
| Benchmarking | Wall, CPU and peak RSS with a 32 MiB allocation regression test | Excludes internal profiling |
| Native FFI | Rust scaffold and Blood exports compiled for Rust, C, Python, Go and Node.js | Linux x86-64, scalar results and byte buffers |
| MCP | SDK client, access modes, resource discovery, generation, compilation, replay and mismatch detection | stdio with Python MCP 1.29.0 |
| Translation | Four functions, 128 generated comparisons and a separate MCP translation test | Numeric subset only |
| Live HTTP | Local GET and HEAD, mismatch, sampling, overload, candidate downtime, request rejection | Explicit loopback paths only |
| Whole apps, GUI | Playbooks | Require project-specific verification |

The CI workflow runs the Python checks without downloading Blood. Use the example script to exercise the real compiler. A passing gate says nothing about undeclared cases.
