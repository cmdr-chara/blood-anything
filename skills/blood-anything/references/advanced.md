# Verified migration of a numeric Rust unit

Use a virtual environment and Python 3.12 for the optional grammars. The basic CLI still works without Tree-sitter. Use the same environment for MCP, which starts isolated Python processes and cannot see user-site packages.

~~~sh
python3 -m venv .venv
.venv/bin/python -m pip install -r skills/blood-anything/requirements-ast.txt
BA=skills/blood-anything/scripts/ba.py
.venv/bin/python "$BA" analyze examples/translate
.venv/bin/python "$BA" migrate examples/translate/module.rs verified-port --bench
~~~

On Windows use .venv\Scripts\python.exe for inventory and adapter checks. Native Blood compilation in this toolkit requires Linux or macOS and the matching toolchain. Install Rust with support for edition 2024.

## Syntax and coverage

Analyze uses the installed grammars for Rust, Python, JS, JSX, TypeScript, TSX and Go. Look for parser, functions, dependencies and syntax_error in the JSON. Calls are syntactic. A same-file name match is only a possible edge. Overloads, aliases, dynamic dispatch and imports require manual review. There is a per-file display limit of 40 functions, 24 calls per function and 30 imports. The fallback uses Python ast or declaration patterns.

Use translate --ast for the Tree-sitter path alone. It accepts a file or a chain of public inline Rust modules containing numeric exports. It can lower named numeric structs, unit enum variants and their match arms, field access, explicit initializers, private helpers, local mutation, while loops and exclusive integer ranges. A private helper with one to four type parameters can be specialized with explicit numeric calls such as keep::<i32>(x). The translation flattens the containing module into a single Blood namespace and preserves module paths in the Rust harness. Public signatures must remain numeric. Inference for untyped integer locals uses the common numeric signature when possible. Always compile and check the result.

See [workspace.md](workspace.md) for sibling modules and local collections. Nested external modules, traits as runtime abstractions, arbitrary generics, borrowing, async, unsafe code and general Cargo workspaces need manual adapters. Syntax translation does not establish semantic equivalence. Generated programs run as ordinary local code and can hang or have side effects. Work in a disposable environment. Verify large values, overflow, decimals, special floats, error cases and application-specific behavior separately.

## Automated attempts

Migrate tries the syntax translator then the minimal numeric translator. Each attempt builds Blood and Rust and compares the two on seeded vectors. Only a passing package is moved to the new destination. Inspect translation.json for attempts, parser, random seed and sample count. Use translate --verify --seed N with the same count and parser to reproduce the successful run. Inputs can repeat. The harness range is deliberately small. The --bench flag adds timing.rs and timings.json after parity. See the [benchmark method](../../../benchmarks/README.md) in the source repository.

An optional trusted CLI agent can propose a replacement for a file with plain public numeric signatures after both translators fail. It is never invoked by default or by the MCP server.

~~~sh
python3 "$BA" migrate math.rs output --attempts 2 --agent /absolute/path/to/adapter
~~~

The agent command comes last and runs without a shell in a temporary directory. It receives one JSON object on stdin with task, rust, previous, error and attempt. It must return raw UTF-8 Blood source beginning with namespace baport. Preserve the argument names, types and return types. Set --timeout in seconds per command. Up to five agent attempts are allowed. Use translate --implementation candidate.blood to verify a proposal directly.

The adapter and its generated source are trusted executable code. They inherit environment and filesystem access. The temporary directory is not a sandbox. An agent may transmit source, diagnostics and the previous proposal to its provider. Choose an authorized provider and isolate credentials. No agent is bundled. Tests use a local deterministic adapter to exercise rejection and repair.

## Regression gate

Gate, go, enable and handoff now require fresh differential tests. Each unit gets eight new text inputs distinct from the plan. The runner evaluates the original twice, rejects instability, and checks exit, stdout and stderr. At least one unseen input must succeed on the original. For structured formats, supply additional valid inputs in .blood-anything/NAME.holdout.json as a JSON list of up to 1,000 distinct strings. Do not repeat plan inputs. Treat holdouts as sensitive. They are separate from recordings but readable by any program running with your permissions.

Gate failure writes NAME.failure.json for replay when a fresh comparison fails. The random inputs and holdouts are outside the ordinary diff. Handoff tests the copied executable on the same fresh inputs. This catches many hardcoded answers but cannot prevent adversarial access to local files. Run only on side-effect-free adapters. Existing projects should add *.holdout.json and *.hotspots.json to their state ignore file.

## Function profiling

For an original command of the form python script.py [args], run hotspots PROJECT --unit NAME after record. The command uses cProfile on every recorded input, checks output parity and saves up to 50 project frames by self time to NAME.hotspots.json. Cumulative times include callees and overlap. Import, profiler and wrapper overhead may affect results. Native extension internals are excluded. For Rust and Blood exports use translate --bench or migrate --bench. For complete CLI processes use profile.

For `node script.js [args]`, including .cjs and .mjs files, the same command collects a V8 CPU profile per case. It verifies stdout, stderr and exit status against the recording and sums sample intervals by project file, line and function. The report gives sample counts and estimated self time in seconds. Short functions can receive zero samples. Files in node_modules and frames outside the project are excluded.
