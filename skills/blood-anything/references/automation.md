# Automatic translation and live HTTP

Run from the repository root with Python 3.10+, rustc, a working Blood toolchain and a native linker. Use a fresh destination.

~~~sh
BA=skills/blood-anything/scripts/ba.py
python3 "$BA" translate examples/translate/math.rs math-port --verify --count 32 --seed 42
python3 examples/translate/live.py
~~~

## Translation contract

The following describes the built-in parser. For structured Rust modules see [Tree-sitter translation](advanced.md).

The local translator parses a standalone Rust file with plain public functions and numeric arguments and results supported by the [bridge](ffi.md). It builds a Blood package with implementations in port.blood, exports, host bindings and translation.json. The parser supports decimal literals, variables, parentheses, unary minus, arithmetic, comparisons, logical operators, immutable let bindings, if/else expressions, calls to functions in the file, block results and final returns. It preserves grouping by emitting explicit parentheses. Use standalone names that are valid identifiers in both languages.

Keep modules, external dependencies, structs, slices, strings, casts, macros, recursion, loops and mutation outside this subset. Unsupported constructs can fail parsing or compilation. Syntax recognition does not type-check the input. The bridge command remains useful for manually porting richer interfaces. No external model or service is called.

Without --verify the package is an uncompiled draft. With --verify the tool builds native Blood libraries, compiles the original Rust with overflow checks, links the generated Rust bindings and executes verify.rs. For each function, generated inputs start with repeated 0, 1, -1 and 2, then use small seeded integers between -10 and 10. Unsigned inputs use absolute values. Floating results use bit equality. Duplicates are possible. A panic, trap, build failure or mismatch aborts publication. Division by zero and inputs outside the function domain can fail this check. Review the error and test application-specific boundaries separately. Include overflow, signed division, floating precision, large values and zero. Matching samples cannot prove equivalence.

The bundled demo translates and checks four functions, then compares a Rust executable with a Python host loading the Blood library through two temporary HTTP servers. It deliberately adds one to the second candidate response. Expect match then mismatch with the original result 49 in both client responses. The host stacks differ, so timings from this demo are unsuitable for language benchmarks.

## Compare two running local services

Start two trusted local servers on distinct loopback ports. Identify side-effect-free paths that can be invoked twice. Use disposable fixtures, separate state and no production credentials. Run the proxy in the foreground.

~~~sh
python3 "$BA" live-http --listen 8090 --original 8000 --candidate 8001 \
  --path /health --path /version --every 1 --workers 4 --timeout 3
~~~

From a second terminal send a request through the proxy.

~~~sh
curl -i http://127.0.0.1:8090/health
~~~

For opt-in synchronous canaries and automatic fallback see [workspace.md](workspace.md). The following describes the default mode.

The listener binds to 127.0.0.1. Use the literal IP and port in Host. Only GET and HEAD on exact approved paths are accepted. The proxy rejects queries, request bodies, authorization, cookies, Origin and upgrades. Client headers are discarded. It reads the original first and schedules a candidate request every Nth accepted request starting at one. Candidate work runs in a bounded thread pool. Busy workers cause a skipped comparison. The client receives the original status, body and selected content metadata even on candidate failure. Original transport failures produce 502. Ctrl+C ends the foreground process.

Each JSON line records a listening port or an event. Correlate by id because events can finish out of order. Outcomes include match, mismatch, busy, skipped, original_error and candidate_error. Comparison fields include status, content type, length and raw body. Logs omit paths, credentials and response bodies. Candidate latency includes local transport. Timeouts apply to socket operations. Keep log consumers draining stdout.

This is a local development tool. It buffers up to 2 MiB per response, requires identity encoding and omits most headers including redirects and cookies. It has no TLS, streaming, WebSocket, authentication or write support. It does not intercept existing traffic automatically. Do not expose it on a public interface. The server is a foreground CLI command so the operator controls its lifetime.
