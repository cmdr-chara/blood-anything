<p align="center">
  <a href="#see-it-run">
    <picture>
      <source media="(prefers-reduced-motion: reduce) and (max-width: 640px)" srcset="docs/assets/heart-mobile.png">
      <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/heart.png">
      <source media="(max-width: 640px)" srcset="docs/assets/heart-mobile.gif">
      <img src="docs/assets/heart.gif" width="100%" alt="Blood Anything — port code to Blood, verify each change and compare outputs, speed and memory use.">
    </picture>
  </a>
</p>

<p align="center">
  <strong>A coding agent skill and CLI for incremental migrations to <a href="https://blood-lang.org/">Blood</a>.</strong>
</p>

<p align="center">
  <a href="#install">Install</a> · <a href="#see-it-run">Demo</a> · <a href="skills/blood-anything/references/cli.md">CLI</a> · <a href="skills/blood-anything/references/mcp.md">MCP</a> · <a href="#benchmarks">Benchmarks</a>
</p>

<p align="center">
<a href="#migration-toolkit"><img width="50%" src="docs/assets/rust.svg" alt="Port Rust modules"></a><a href="#try-a-stateful-ui"><img width="50%" src="docs/assets/ui.svg" alt="Build a UI from JSX"></a><br>
<a href="#native-bridges-and-mcp"><img width="50%" src="docs/assets/ffi.svg" alt="Generate FFI bindings"></a><a href="#workflow"><img width="50%" src="docs/assets/checks.svg" alt="Run behavior checks"></a>
</p>

## See it run

What happens to `square(7)` after a port? Both versions return **49**. Now try the other three functions in [math.rs](examples/translate/math.rs). The verifier compiles both implementations and compares 32 inputs per function.

<picture>
  <source media="(prefers-reduced-motion: reduce) and (max-width: 640px)" srcset="docs/assets/translate-mobile.png">
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/translate.png">
  <source media="(max-width: 640px)" srcset="docs/assets/translate-mobile.gif">
  <img src="docs/assets/translate.gif" width="100%" alt="Rust and Blood implementations of square. Both produce the same result for 0, 1, -1, 2 and 7.">
</picture>

With Python 3.10+, Rust, Blood and a native linker installed, run this in a fresh directory.

~~~sh
git clone https://github.com/cmdr-chara/blood-anything.git
cd blood-anything
python3 skills/blood-anything/scripts/ba.py translate examples/translate/math.rs math-port --verify
~~~

**Want to see a failure?** Run `python3 examples/translate/live.py`. The second HTTP response deliberately differs. Watch `match` turn into `mismatch` while the client keeps receiving the original response. [How HTTP shadowing works](skills/blood-anything/references/automation.md)

## Install

[Latest release](https://github.com/cmdr-chara/blood-anything/releases/latest) · [Installation folder](skills/blood-anything/)

To use the skill in your own project, set `project` below and run the block from this repository. It skips existing installations.

```sh
project=/absolute/path/to/your/project
mkdir -p "$project/.agents/skills"
test ! -e "$project/.agents/skills/blood-anything" &&
  cp -R skills/blood-anything "$project/.agents/skills/"
```

Open the project in a new agent session. Clients with other installation paths can use the same self-contained [skill folder](skills/blood-anything/). The example and tests stay in this repository.

## Ask the agent

~~~text
Use $blood-anything to find one expensive deterministic function in this project.
Show me the baseline, port the function to Blood and run both versions on the
same inputs. Keep the public API stable. Report mismatches and untested cases
before switching any callers.
~~~

Planning a larger change? Start with the [whole-app guide](skills/blood-anything/references/whole-app.md) or [build a new tool from a specification](skills/blood-anything/references/new-app.md).

## Migration toolkit

**From one function to a Rust module.** The [module example](examples/translate/module.rs) includes two value types, loops and a generic helper. Run it from the repository root in a Python 3.12 virtual environment with a fresh output directory. The optional Tree-sitter grammars let the importer parse inline modules.

~~~sh
python3 -m pip install -r skills/blood-anything/requirements-ast.txt
python3 skills/blood-anything/scripts/ba.py migrate examples/translate/module.rs module-port --bench
~~~

For sibling modules, use the [workspace guide](skills/blood-anything/references/workspace.md). Check [supported syntax and agent repair](skills/blood-anything/references/advanced.md) before scaling up.

[Blood idioms](skills/blood-anything/references/idioms.md) · [Ten-project Rust inventory](benchmarks/README.md#rust-inventory)

## Try a stateful UI

[Studio desk](examples/app/Desk.jsx) uses nested layouts, two independent counters and four actions. The [app importer](skills/blood-anything/references/app.md) generates Blood desktop widgets and a web version with Blood actions compiled to WebAssembly. Use a fresh target and the LLVM 19 setup in the guide.

~~~sh
python3 skills/blood-anything/scripts/ba.py app examples/app/Desk.jsx preview --mobile
~~~

Open `preview/web/index.html` offline. The Android and iOS folders contain WebView preview hosts. Use `--desktop` for a native desktop build. The supported JSX subset excludes arbitrary JavaScript and CSS. [App CI](https://github.com/cmdr-chara/blood-anything/actions/workflows/app.yml) compares browser behavior and checks platform builds.

## Native bridges and MCP

Generate typed bindings from a standalone Blood file or scaffold Blood functions from a Rust interface. Use the optional stdio server to make the workflow available to an MCP client.

```sh
BA=skills/blood-anything/scripts/ba.py
python3 "$BA" bridge examples/bridge/math.blood native-out --build
bash examples/bridge/run.sh
```

The example calls the same exports from Python, Rust and C. For Rust input, implement the generated Blood stubs before building. [Supported signatures and linking](skills/blood-anything/references/ffi.md)

<details>
<summary>Connect an MCP client · 39 tools, read-only by default</summary>

```sh
BA=skills/blood-anything/scripts/ba.py
python3 -m venv .venv
.venv/bin/python -m pip install -r skills/blood-anything/requirements-mcp.txt
.venv/bin/python "$BA" mcp /absolute/project
```

See [client configuration and permissions](skills/blood-anything/references/mcp.md) for all 39 tools, the migration prompt and resources.

</details>

## Workflow

Record the original behavior before writing the port. Run comparisons with **side-effect-free adapters**. The gate replays cases and tries fresh inputs, so include valid holdouts for strict input formats.

```sh
BA="$PWD/skills/blood-anything/scripts/ba.py"
project=/absolute/path/to/your/project
python3 "$BA" scan "$project"
python3 "$BA" init "$project"
# Edit .blood-anything/plan.json and build the original adapter.
python3 "$BA" record "$project" --unit parser
# Implement the Blood adapter and rebuild both programs.
python3 "$BA" diff "$project" --unit parser
python3 "$BA" bench "$project" --unit parser --runs 30
python3 "$BA" gate "$project"
```

Read [the plan schema and safety notes](skills/blood-anything/references/cli.md) before running someone else's commands. Adapters execute locally with your permissions. No project code runs during scan.

### Run an example

The [line counter](examples/line-count/) checks seven inputs against a precise rule. Count LF bytes. A final line without a newline adds zero. Run this in a disposable checkout with Bash, Python 3.10+, Rust and Blood.

~~~sh
BA="$PWD/skills/blood-anything/scripts/ba.py"
python3 "$BA" selftest
bash examples/line-count/run.sh
python3 "$BA" profile examples/line-count
python3 "$BA" fuzz examples/line-count --seed 42 --count 50
python3 "$BA" report examples/line-count
~~~

<details>
<summary>All commands grouped by task</summary>

| Task | Commands |
| --- | --- |
| Select a target | doctor, projects, scan, analyze, worth-it |
| Plan and review | init, map, cases, obligations, contract, drift |
| Plan and verify sibling Rust modules | workspace |
| Check dependencies, labels, screenshots and heap use | lab |
| Port and compare | migrate, translate, bridge, record, diff, go, gate, selftest |
| Find counterexamples | fuzz, replay, explore, shadow |
| Compare HTTP services | app-inspect, app-replay, live-http |
| Measure and share | bench, profile, hotspots, report |
| Switch callers | enable, route, disable, log, handoff |
| Connect an agent | mcp |

Read the [operating guide](skills/blood-anything/references/workflow.md) for formats, performance budgets and upgrade steps. See [test status](docs/status.md) for actual coverage. Run `bash examples/bridge/hosts.sh` with `NODE_INCLUDE` set to the Node.js header directory on Linux for all five hosts.

</details>

## Benchmarks

**When does batching help?** For `signum`, calling Blood once per value took 18.494 ns per element. Passing 20,000 values in one call brought that down to 0.389 ns per element. The result depends on the function.

| Batch of 20,000 | Rust | Blood via FFI |
| :--- | ---: | ---: |
| `signum` | 0.814 ns | 0.389 ns |
| `dynamic_lucas_number` | 2.212 ns | 3.506 ns |
| `div5` | 0.545 ns | 0.615 ns |

Median time per element over 11 rounds on Linux x86-64. Both batch implementations used the same inputs and preallocated outputs. These tiny functions tell us little about whole-app performance.

[Scalar and batch results](benchmarks/README.md#batch-comparison) · [Raw measurements](benchmarks/batch-linux-x86_64.json) · [Reproduce the run](benchmarks/external.py)

## What can I port?

The parity runner works with programs that expose a deterministic stdin/stdout adapter. [Language notes](skills/blood-anything/references/languages/index.md) cover common semantic differences in Rust, C, C++, Go, Python, Ruby, PHP, JavaScript, TypeScript, Java, Kotlin, C# and Swift. Rust has a working port example. Native bridge generation accepts a subset of Rust and Blood. Rust, C, Python, Go and Node.js consumers are tested. Other languages have guidance only.

For libraries read [FFI](skills/blood-anything/references/ffi.md). For new tools start from [a specification](skills/blood-anything/references/new-app.md). For services and graphical applications pair the replay tool with native integration tests.

## Limits

The gate checks recorded and fresh inputs. It cannot certify complete equivalence, translate arbitrary source automatically or discover every entry point. The CLI measures whole processes and individual numeric exports. Steady-state heap usage, GPU timing, network effects, file changes and interactive behavior need separate instrumentation. See [verification](skills/blood-anything/references/verification.md).

## Development

```sh
python3 -m unittest discover -s tests -v
```

[Contributing](CONTRIBUTING.md) · [Design](docs/design.md) · [Test status](docs/status.md)

This independent project uses its own implementation and file formats. It is unaffiliated with Anomaly.

---

The banner uses [Blood’s](https://blood-lang.org/) drop mark, Anton and Open Mono. [Static banner](docs/assets/heart.png) · [Static demo](docs/assets/translate.png)
