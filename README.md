<p align="center">
  <a href="https://blood-lang.org/">
    <picture>
      <source media="(prefers-reduced-motion: reduce) and (max-width: 640px)" srcset="docs/assets/heart-mobile.png">
      <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/heart.png">
      <source media="(max-width: 640px)" srcset="docs/assets/heart-mobile.gif">
      <img src="docs/assets/heart.gif" width="100%" alt="Blood Anything — port code to Blood, verify each change and compare outputs, speed and memory use.">
    </picture>
  </a>
</p>

<p align="center">
  <strong><a href="#install">Install</a> &nbsp; / &nbsp; <a href="#see-it-run">Demo</a> &nbsp; / &nbsp; <a href="skills/blood-anything/references/cli.md">CLI</a> &nbsp; / &nbsp; <a href="skills/blood-anything/references/mcp.md">MCP</a> &nbsp; / &nbsp; <a href="skills/blood-anything/references/whole-app.md">Whole apps</a> &nbsp; / &nbsp; <a href="#limits">Limits</a></strong>
</p>

**Blood Anything** helps coding agents port software to [Blood](https://blood-lang.org/) one function at a time. Record the original behavior, compare both implementations on the same inputs, then switch callers when the results match.

[Multi-file Rust migration](skills/blood-anything/references/workspace.md) · [Batch benchmarks](benchmarks/README.md#batch-comparison) · [Ten-project inventory](benchmarks/README.md#rust-inventory)

## Try a stateful UI

[Studio desk](examples/app/Desk.jsx) uses nested layouts, two independent counters and four actions. The [app importer](skills/blood-anything/references/app.md) generates Blood desktop widgets and a web version with Blood actions compiled to WebAssembly. Use a fresh target and the LLVM 19 setup in the guide.

~~~sh
python3 skills/blood-anything/scripts/ba.py app examples/app/Desk.jsx preview --mobile
~~~

Open `preview/web/index.html` offline. The Android and iOS folders contain WebView preview hosts. Use `--desktop` for a native desktop build. The supported JSX subset excludes arbitrary JavaScript and CSS. [App CI](https://github.com/cmdr-chara/blood-anything/actions/workflows/app.yml) compares browser behavior and checks platform builds.

## See it run

Watch `square(7)` return **49** in both languages. The [example](examples/translate/math.rs) has four numeric functions. The translator compiles them and checks 32 inputs per function with `--verify`.

<picture>
  <source media="(prefers-reduced-motion: reduce) and (max-width: 640px)" srcset="docs/assets/translate-mobile.png">
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/translate.png">
  <source media="(max-width: 640px)" srcset="docs/assets/translate-mobile.gif">
  <img src="docs/assets/translate.gif" width="100%" alt="Rust and Blood implementations of square. Both produce the same result for 0, 1, -1, 2 and 7.">
</picture>

Run from the repository root with Python 3.10+, Rust, Blood and a native linker. Choose a fresh output directory.

```sh
BA=skills/blood-anything/scripts/ba.py
python3 "$BA" translate examples/translate/math.rs math-port --verify
```

For a live comparison, run `python3 examples/translate/live.py`. The demo changes the second response on purpose. Look for `match` followed by `mismatch`. The client still gets the original answer. [Read about translation and HTTP shadowing](skills/blood-anything/references/automation.md).

## Migration toolkit

For inline Rust modules, install the optional Tree-sitter grammars in a Python 3.12 virtual environment. The command below translates a module with two value types, loops and a generic helper. It checks outputs before measuring individual functions.

~~~sh
python3 -m pip install -r skills/blood-anything/requirements-ast.txt
python3 skills/blood-anything/scripts/ba.py migrate examples/translate/module.rs module-port --bench
~~~

[Blood patterns from Crypt, Casket and Bpack](skills/blood-anything/references/idioms.md) · [Supported Rust syntax and optional agent repair](skills/blood-anything/references/advanced.md) · [External benchmark results](benchmarks/README.md)

**Gate now runs fresh inputs.** Only use side-effect-free adapters. For a strict input format, add valid holdouts before enabling a port.

Start with the included Rust and Blood example. Use a disposable checkout for experiments.

~~~sh
BA="$PWD/skills/blood-anything/scripts/ba.py"
python3 "$BA" selftest
bash examples/line-count/run.sh
python3 "$BA" profile examples/line-count
python3 "$BA" fuzz examples/line-count --seed 42 --count 50
python3 "$BA" report examples/line-count
~~~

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

Read the [operating guide](skills/blood-anything/references/workflow.md) for formats, performance budgets and upgrade steps. See [test status](docs/status.md) for actual coverage. Run bash examples/bridge/hosts.sh with NODE_INCLUDE set to the Node.js header directory on Linux for all five hosts.

## Native bridges and MCP

Generate typed bindings from a standalone Blood file or scaffold Blood functions from a Rust interface. Use the optional stdio server to make the workflow available to an MCP client.

```sh
BA=skills/blood-anything/scripts/ba.py
python3 "$BA" bridge examples/bridge/math.blood native-out --build
bash examples/bridge/run.sh
```

The example calls the same exports from Python, Rust and C. For Rust input, implement the generated Blood stubs before building. [Supported signatures and linking](skills/blood-anything/references/ffi.md)

```sh
python3 -m venv .venv
.venv/bin/python -m pip install -r skills/blood-anything/requirements-mcp.txt
.venv/bin/python "$BA" mcp /absolute/project
```

Read-only tools are enabled by default. See [client configuration and permissions](skills/blood-anything/references/mcp.md) for all 39 tools, the migration prompt and resources.


## Install

From the repository root, copy the skill into a project's agent skills directory. Run this once for a new installation.

```sh
project=/absolute/path/to/your/project
mkdir -p "$project/.agents/skills"
test ! -e "$project/.agents/skills/blood-anything" &&
  cp -R skills/blood-anything "$project/.agents/skills/"
```

Open the project in a new agent session. Clients with other installation paths can use the same self-contained [skill folder](skills/blood-anything/). The example and tests stay in this repository.

## Ask the agent

> Use $blood-anything to inspect this project. Pick one deterministic function with high measured cost, port it to Blood, and compare it with the original. Keep the public API stable. Report the tests that passed and the behavior you could not verify.

> Use $blood-anything to plan a complete migration. Map platform dependencies and design a rollback before changing code.

> Use $blood-anything to build a new Blood command-line tool that counts newline bytes. Include tests for empty input and a final line without a newline.

## Run an example

The [line-count example](examples/line-count/) runs Rust and Blood executables against the same seven inputs. The contract is to count LF bytes. A trailing line without LF contributes zero.

```sh
bash examples/line-count/run.sh
```

Requires Bash, Python 3.10+, rustc and a working Blood toolchain. Exercised on Linux x86-64 with Rust 1.100.1, Blood 0.0.19 and Clang 19. The demonstration uses ten timed process pairs per case. Process launch dominates such small jobs.

## Workflow

The agent writes the port and selects the tests. The CLI runs reproducible comparisons. Use an absolute path for the helper if working outside this checkout.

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

| Command | Result |
| --- | --- |
| mcp | Start a local stdio server with explicit access modes |
| bridge | Generate Blood exports, a package and Rust, Python, Go and Node.js bindings. Build to emit a C header and libraries |
| scan | Source counts by file extension |
| init | Local case plan and handoff notes |
| record | Twice-checked reference outputs |
| diff | Fresh comparison of both programs against recordings |
| bench | Alternating runs, median, p95 and raw elapsed times |
| gate | Replay plus fresh comparisons for every unit, nonzero exit on failure |

Read [the plan schema and safety notes](skills/blood-anything/references/cli.md) before running someone else's commands. Adapters execute locally with your permissions. No project code runs during scan.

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
