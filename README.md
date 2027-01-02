# Blood Anything (Tetanus) — Rust to Blood translator

**[Blood Anything](https://cmdr-chara.github.io/blood-anything/)** by [@cmdr-chara](https://github.com/cmdr-chara) translates Rust into readable [Blood](https://blood-lang.org/) and helps you compare the results with the original code. Also known as **Tetanus**, it includes a compiler-backed translator, CLI, coding agent skill and MCP server.

With MIR fallback enabled, Blood Anything translated and checked **6,692 of 6,692 active functions** across [ten Rust libraries](docs/status.md#typed-library-inventory). This measures translation coverage on those versions. [See the runtime tests and limits](#how-much-rust-can-it-translate).

[Try the interactive demo](https://cmdr-chara.github.io/blood-anything/#demo) · [Watch REDLINE](https://cmdr-chara.github.io/blood-anything/#redline) · [Explore the results](https://cmdr-chara.github.io/blood-anything/#results)

[Features](#features) · [Run the demo](#run-the-demo) · [Translate your code](#translate-your-code) · [Build an app with an agent](#use-a-coding-agent) · [Sponsor](https://github.com/sponsors/cmdr-chara)

<a href="docs/assets/rust-to-blood.mp4?raw=true">
  <picture>
    <source media="(prefers-reduced-motion: reduce) and (max-width: 640px)" srcset="docs/assets/translate-mobile.png">
    <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/translate.png">
    <img src="docs/assets/rust-to-blood.webp" width="100%" alt="Rust and Blood agree on 128 inputs. Changing multiplication to addition makes square(1) return 2 instead of 1. All 128 checks pass again after the fix.">
  </picture>
</a>

[Watch with sound (30 seconds)](docs/assets/rust-to-blood.mp4?raw=true) · [Film credits](docs/assets/film-credits.md)

## Features

| Capability | What it does |
| --- | --- |
| [Rust translation](#translate-your-code) | Translate functions, crates and Cargo workspaces using Rust's compiler analysis, including expanded macros and resolved types. |
| [Other languages](#convert-a-command-or-a-scalar-function) | Translate supported Python, JavaScript, TypeScript, Go, Ruby and C code; compare results through additional runtime adapters. |
| [Build new applications](skills/blood-anything/references/new-app.md) | Create Blood programs from scratch, with examples and tests defined before implementation. |
| [Verification](skills/blood-anything/references/verification.md) | Record and replay behavior, generate fresh inputs, fuzz, mutation-test, check contracts and measure function coverage. |
| [Performance](benchmarks/README.md) | Identify Python and Node.js hotspots; compare execution time, CPU and peak memory, including native boundary overhead. |
| [Native integration](skills/blood-anything/references/ffi.md) | Generate C ABI bindings for Rust, Python, Go, Node.js, Java, Kotlin and C#, including batch calls. |
| [Application migration](skills/blood-anything/references/whole-app.md) | Port CLI programs, compare local HTTP services, run shadow checks, switch callers and roll back. |
| [UI migration](skills/blood-anything/references/app.md) | Import supported stateful JSX components into a native desktop UI or a web and mobile preview with Blood-compiled actions. |
| [Agent integration](skills/blood-anything/references/mcp.md) | Use the coding skill or MCP tools to plan, translate, test and build projects, with explicit write and execution permissions. |

Build targets include native executables, WASI and Windows x64. Translation is experimental: supported syntax and runtime coverage vary by language, and HTTP replay is currently limited to read-only GET and HEAD requests.

## Run the demo

You’ll need Linux or macOS, Python 3.10+, Rust, [Blood 0.0.30](https://github.com/anomalyco/blood/releases/tag/v0.0.30) and a native linker. On Linux arm64 use Clang 18 or newer. On Apple silicon use Apple Clang 17 or newer, or upstream Clang 18 or newer.

Open a terminal in the folder containing this README.

~~~sh
python3 examples/translate/demo.py
~~~

The demo prints [four Rust functions](examples/translate/math.rs) and their Blood translations. It tries 32 inputs per function, then introduces a bug in a temporary copy.

| What the demo runs | What you’ll see |
| --- | --- |
| Generated Blood | All 128 results match Rust. |
| `square` with `x * x` changed to `x + x` | `square(1)` returns **1** in Rust and **2** in Blood. |
| Restored Blood | All 128 results match again. |

### Keep the generated code

The demo uses temporary files. Run the translator directly to save a copy you can edit.

~~~sh
python3 skills/blood-anything/scripts/ba.py translate \
  examples/translate/math.rs math-port --verify
~~~

Open `math-port/port.blood` to see the code. Look for `"verified_samples": 128` in `math-port/translation.json` to confirm the comparisons passed.

## Translate your code

For a small file of numeric functions, replace `examples/translate/math.rs` in the command above with your Rust file. Choose a fresh output folder each time.

For a **Cargo library**, use `--rustc` to read the code after Rust expands macros and checks types. Only run this on projects you trust. Cargo can run build scripts and procedural macros.

<details>
<summary>Set up Rust nightly and translate a Cargo project</summary>

Install the compiler version the translator uses.

~~~sh
rustup toolchain install nightly-2026-10-01 --profile minimal \
  --component rustc-dev,llvm-tools-preview,rustfmt
~~~

Try the [included example](examples/translate/typed.rs) first.

~~~sh
python3 skills/blood-anything/scripts/ba.py translate \
  examples/translate/typed.rs typed-port --rustc --verify
~~~

Then replace `../my-project/Cargo.toml` with the path to your library’s manifest.

~~~sh
python3 skills/blood-anything/scripts/ba.py translate \
  ../my-project/Cargo.toml my-port --rustc
~~~

Check `my-port/translation.json` for functions that still need work. The `tokens` estimate adds the Rust input and Blood output for translated functions only. It excludes TODOs, generated helpers, specializations and retries. [Supported Rust features](skills/blood-anything/references/automation.md#typed-rust-translation)

</details>

For a **Cargo workspace**, add `--workspace` to the command above and point it at the workspace manifest. [Workspace example](docs/status.md#cargo-workspace-translation)

### How much Rust can it translate?

The translator is experimental. In Cargo projects, it marks functions it can’t translate with a `TODO` pointing to the Rust source.

The ten-library run used Blood 0.0.30. The earlier pz-rs run used Blood 0.0.23. “Translated” counts active Rust function bodies that passed `blood check` on Linux x86-64 with default features.

| Project | Translated | TODOs | Native tests passed |
| --- | ---: | ---: | ---: |
| [Ten libraries](docs/status.md#typed-library-inventory) with `--rustc` | 6,538 / 6,692 (97.70%) | 154 | 2,603 / 2,603 |
| Same libraries with `--rustc --mir-fallback` | 6,692 / 6,692 (100%) | 0 | 2,670 / 2,670 |
| [pz-rs workspace](docs/status.md#cargo-workspace-translation) | 14,780 / 29,796 (49.60%) | 15,016 | 4,573 / 4,573 |

The default translator covers all active bodies in six libraries. The optional [MIR fallback](skills/blood-anything/references/automation.md#mir-fallback) translates the remaining 154 bodies into Blood using a separate representation for Rust values and references. [Native tests](benchmarks/mir) entered **all 154 MIR bodies without a caller-supplied host**. Of these, 150 require particular data layouts, generic arguments or execution conditions. The last 23 use hand-written Blood implementations for pinned Rust sources, including single-block RGB8 AVIF and a replay of a clock-dependent constructor. Each of the 23 retains the general MIR implementation as a hosted alternative.

The 100% in the table measures source bodies generated and checked. The runtime result applies to the 154 MIR entries under the [documented conditions](benchmarks/mir#supported-inputs). It excludes the 6,538 direct translations and does not measure branch coverage or equivalence on arbitrary inputs. For example, the [array tests](tests/test_mut_array_try_into.py) check both the return value and the bytes written back to the caller. Before switching, compare both versions on inputs your app uses, including empty inputs and values near a limit. [How verification works](skills/blood-anything/references/verification.md)

## Convert a command or a scalar function

The Python CLI can compile small Python, JavaScript and TypeScript commands with local imports to standalone Blood programs. Install the syntax parsers in your Python environment and supply cases to compare both programs.

~~~sh
python3 -m pip install -r skills/blood-anything/requirements-ast.txt
BA=skills/blood-anything/scripts/ba.py
python3 "$BA" app convert invoice.py invoice-port --cases inputs.json
~~~

For Ruby, Go, C or Bash functions, use `plan` to inspect the file and `convert` to compare results. Clang supplies the C syntax tree. Bash comparisons require a Blood implementation. Use `function` to compare values and streams across runtimes, `export` for a persistent numeric worker, or `activate --shadow` to check a Python or JS caller. [Examples, supported syntax and worker API](skills/blood-anything/references/conversion.md)

## Use a coding agent

The [Blood Anything skill](skills/blood-anything/SKILL.md) guides your agent through writing, testing and building Blood apps.

<details>
<summary>Install the skill in your project</summary>

From the root of this repository, set `project` to your app’s folder. These commands copy the skill into `.agents/skills` and skip existing installations.

~~~sh
project=/absolute/path/to/your/project
mkdir -p "$project/.agents/skills"
test ! -e "$project/.agents/skills/blood-anything" &&
  cp -R skills/blood-anything "$project/.agents/skills/"
~~~

If your agent uses a different skills directory, copy the [skill folder](skills/blood-anything/) there. Start a new session in your app’s folder. [Optional MCP setup](skills/blood-anything/references/mcp.md)

</details>

**Build a new app** with the Blood compiler and an empty project folder. Try this prompt.

> Use $blood-anything to build a command-line to-do app in Blood. Let me add, list and complete tasks. Save them locally. Test that completed tasks stay completed after a restart. Show me how to run it.

**Migrate an existing app** one function at a time.

> Use $blood-anything to find one Rust function that always returns the same result for the same input. Translate it to Blood, compare both versions and show me any differences or untested cases.

## More guides

- [Plan a migration](skills/blood-anything/references/whole-app.md) or [call Blood from Rust, Python, C, Go or Node.js](skills/blood-anything/references/ffi.md).
- [Start a new app](skills/blood-anything/references/new-app.md), [learn common Blood patterns](skills/blood-anything/references/idioms.md) or [import a simple JSX interface](skills/blood-anything/references/app.md).
- [Compare two local HTTP services](skills/blood-anything/references/automation.md#compare-two-running-local-services) or [benchmark Rust and Blood](benchmarks/README.md#batch-comparison).

[Command reference](skills/blood-anything/references/cli.md) · [Test results](docs/status.md) · [Latest release](https://github.com/cmdr-chara/blood-anything/releases/latest) · [Contributing](CONTRIBUTING.md)

---

Blood Anything is an independent project unaffiliated with Anomaly.
