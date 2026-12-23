# Multi-file migration and diagnostic tools

Set BA to the absolute path of scripts/ba.py. Use a Python 3.12 virtual environment with requirements-ast.txt installed, a matching Blood compiler, a C toolchain and rustc with edition 2024. The example runs from the repository root.

~~~sh
python3 "$BA" doctor .
python3 "$BA" lab compat . --version 0.0.19
python3 "$BA" workspace examples/workspace
python3 "$BA" workspace examples/workspace --output ./verified-cache --jobs 2 --count 32 --bench
~~~

## Read the evidence

First inspect the plan. Adding --output compiles and runs local code. Use only a trusted project in an isolated environment. The planner reads up to 128 sibling .rs files of at most 1 MiB each, optionally with a lib.rs declaring public modules. Pass the src directory itself. It does not recurse. It follows direct function calls such as crate::math::twice(x). It lists cycles, missing modules, unsupported syntax and collisions. A planned unit may still fail compilation. Use a manual adapter for Cargo features, build scripts, imports, nested directories, traits, general borrowing, async or complex types.

Each unit compiles its own dependency closure. The Rust harness preserves the original function bodies and module boundaries while Blood uses a flattened namespace. Only the target unit's public exports receive direct test vectors. A dependency can appear in several packages. Link one package at a time because symbols and runtimes overlap. The command leaves the input files and callers unchanged.

Jobs run independently with a limit of eight workers. Read report.json even on a failed build. The verification percentage counts verified or cached units divided by top-level units excluding pure module indexes. A blocked or failed unit lowers the score and causes a nonzero exit on builds. A score of 100% covers those sampled exports only.

Repeat the command to reuse artifacts. Cache keys cover transitive source hashes, host, toolchain versions, scripts and options. A modified package fails its fingerprint check. A receipt records the verification seed. Use a new empty directory for independent fresh trials or after changing compiler environment variables. Keep the cache private and trusted. Compiled artifacts, Rust inputs and timings can reveal project data. The cache is local evidence and has no authentication. Avoid concurrent writers to the same cache.

## Translate and measure

~~~sh
python3 "$BA" translate examples/workspace/sizes.rs sizes-port --ast --bench
python3 "$BA" translate identity.rs checked-port --ast --verify --edges --batch
python3 "$BA" bridge interface.rs new-package --batch
~~~

The numeric boundary can use local String::new(), borrowed literal text, explicitly typed numeric Vec and std::collections::HashMap values, simple insertions, vector indexing and length expressions cast to u64. See [sizes.rs](../../../examples/workspace/sizes.rs). Private generic helpers accept one to four explicit numeric type arguments. Review inferred types, overflow and text handling. Public string and collection ABIs still need adapters.

--edges adds extreme values at the beginning of each argument stream. Floats can include signed zero, finite extremes and infinities. Use at least seven samples and only bounded workloads. A panic or timeout fails verification. Use domain-specific inputs for functions with preconditions.

--batch emits a Rust slice wrapper for each unary numeric function when its generated name is free. The caller supplies equal-length input and output buffers. One synchronous ABI call processes a nonempty slice without copying its elements across the boundary. On a trap discard the entire output. No automatic changes are made to application call sites. --bench enables these wrappers and checks results against the original. The advice in timings.json compares measured medians for this workload. Treat tiny differences as noise. Recheck on deployment hardware.

## Repair and differential testing

~~~sh
python3 "$BA" migrate trusted.rs repaired --provider codex --attempts 2 --context-limit 16384
python3 "$BA" fuzz . --unit normalize --property idempotent --count 50 --seed 42
python3 "$BA" replay . --unit normalize
~~~

Provider names are codex, claude and opencode. The selected installed CLI is invoked only after both local translators fail. It receives JSON over stdin with the entire unit, previous proposal and recent diagnostics. The context limit is a byte ceiling per request, default 32768. Oversized requests stop before transmission. Credentials, usage costs, local configuration and tool access depend on that CLI. Obtain approval for the specific destination and content before selecting a provider. Run in a disposable sandbox. A temporary working directory alone provides no isolation. The server does not activate providers. Automated tests use a local stub.

Fuzz compares both adapters and can also require identical repeated runs (deterministic), a zero exit (success) or unchanged behavior on a second pass of successful UTF-8 output (idempotent). Use the property only when it is a contract. The reducer tries up to 50 deletions retaining the same differing fields. A saved counterexample includes the property for replay. Fresh gate samples remain separate.

## Live comparison

~~~sh
python3 "$BA" live-http --listen 8090 --original 8000 --candidate 8001 --path /health --canary-every 5
~~~

Use only isolated, read-only loopback endpoints. Default shadowing stays asynchronous. Canary mode waits for both responses and permits a candidate response only on matching sampled requests. Sampling starts at the first request. Any observed candidate mismatch or error latches the proxy back to the original until restart. A busy worker serves the original. An unavailable original returns 502. This adds latency and does not transfer ownership of writes.

## Optional diagnostics

~~~sh
python3 "$BA" lab reference ../anomaly anchor --limit 5
python3 "$BA" lab ui compose View.kt labels-port
(cd labels-port && blood test)
python3 "$BA" lab mobile android DEVICE_ID before.png
python3 "$BA" lab mobile ios booted after.png
python3 "$BA" lab visual baseline.png candidate.png --tolerance 2 --fraction 0.001 --output diff.png
python3 "$BA" lab heap -- ./trusted-binary
python3 "$BA" lab heap --engine lsan -- ./trusted-binary
~~~

- Reference reads six pinned files from local Git clones named crypt, casket and bpack under the supplied directory. It returns matching declaration names and source links. See [the design examples](idioms.md) for revisions.
- Compat uses Python 3.11+ and inspects direct Cargo.toml dependencies. Suggestions need manual review. A compiler version mismatch exits unsuccessfully.
- UI extracts literal labels heuristically from react, flutter, compose or rune snippets. It emits a Blood view model and smoke test. Review comments and dynamic strings. Layout, events, accessibility, rendering and framework integration remain manual.
- Mobile captures an authorized Android screen through adb or an iOS Simulator through xcrun. Use synthetic data. Compare the same platform, viewport, font, scale and state. No mobile compilation is implied.
- Visual requires Pillow. It compares all RGBA channels on equal-size still images up to 16 megapixels. A pixel counts if its largest absolute channel difference exceeds tolerance. Exceeding the permitted fraction fails. The optional grayscale image records raw maximum differences.
- Heap runs a trusted dynamic Linux executable with an alternate allocator. It reports jemalloc requests, allocated and resident bytes at exit, including runtime costs. The thread cache is disabled. Install libjemalloc2. Use profile separately for peak RSS. The lsan engine uses a compiler-provided liblsan.so and reports detected leaks or diagnostics. A failed runtime or unsupported allocator cannot establish leak freedom. Inspect stderr before sharing reports.
