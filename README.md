# Blood Anything

**Translate Rust into [Blood](https://blood-lang.org/) and check both versions on the same inputs.** The experimental translator generates editable Blood code from supported Rust functions, crates and Cargo workspaces. It marks unsupported functions with `TODO` and points to their Rust source.

<a href="docs/assets/rust-to-blood.mp4?raw=true">
  <picture>
    <source media="(prefers-reduced-motion: reduce) and (max-width: 640px)" srcset="docs/assets/translate-mobile.png">
    <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/translate.png">
    <source media="(max-width: 640px)" srcset="docs/assets/translate-mobile.gif">
    <img src="docs/assets/translate.gif" width="100%" alt="Watch the 30-second demo. Rust and Blood agree on square(-7). Changing multiplication to addition in Blood makes square(1) return 2 instead of 1.">
  </picture>
</a>

[Watch the 30-second demo](docs/assets/rust-to-blood.mp4?raw=true) · [Film credits](docs/assets/film-credits.md) · [Cargo workspaces](docs/status.md#cargo-workspace-translation) · [Build your first app](#build-your-first-app) · [Install](#install) · [Latest release](https://github.com/cmdr-chara/blood-anything/releases/latest)

## See it run

From the repository root, run this on Linux or macOS with Python 3.10+, Rust, [Blood 0.0.23](https://github.com/anomalyco/blood/releases/tag/v0.0.23) and a native linker.

~~~sh
python3 examples/translate/demo.py
~~~

The demo translates [four Rust functions](examples/translate/math.rs) and prints the generated Blood. All **128 comparisons** pass. Then it changes `x * x` to `x + x` in a temporary copy. The check catches the bug at `square(1)` — Rust returns **1** and the edited Blood returns **2**. The demo reruns the original and all 128 comparisons pass again.

## Rust translation coverage

| Linux x86-64, default features | Function bodies passing `blood check` | TODOs | Native tests passed |
| --- | ---: | ---: | ---: |
| [Ten Rust libraries](docs/status.md#typed-library-inventory) | 4,211 / 6,692 (62.93%) | 2,481 | 2,188 / 2,188 |
| [pz-rs workspace](docs/status.md#cargo-workspace-translation) | 12,865 / 29,796 (43.18%) | 16,931 | 348 / 348 |

The percentages count active Rust function bodies. Native tests exercise a subset of the generated code. [Try the typed translator](#rust-functions-and-modules) · [Migrate existing code](#migrate-existing-code)

## Build your first app

Blood Anything also includes a skill for coding agents. Describe the app you want to build in Blood, and the skill guides your agent through writing the code, testing it and building a release.

<p align="center">
  <a href="#build-your-first-app">
    <picture>
      <source media="(prefers-reduced-motion: reduce) and (max-width: 640px)" srcset="docs/assets/heart-mobile.png">
      <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/heart.png">
      <source media="(max-width: 640px)" srcset="docs/assets/heart-mobile.gif">
      <img src="docs/assets/heart.gif" width="100%" alt="Blood Anything — Build apps from scratch in Blood. Port existing code. Test every change.">
    </picture>
  </a>
</p>

Start with an empty project folder, the Blood compiler and a coding agent with the [skill installed](#install). You don’t need Rust or an existing codebase.

Try this prompt in a new agent session.

> Use $blood-anything to build a command-line to-do app in Blood from scratch. Let me add tasks, list them and mark them as done. Save them locally so they’re still there when I reopen the app. Test an empty list and an unknown task ID. Build the app and show me how to run it.

A good first test is to add a task, close the app and run it again. The task should still be there. Mark it as done and check that the change survives another restart.

For a new app, your examples define what the tests should check. See [how to describe a new program](skills/blood-anything/references/new-app.md) and [patterns for writing Blood](skills/blood-anything/references/idioms.md).

## Install

For agents that read skills from `.agents/skills`, run these commands from the folder where you want to clone this repository. Replace `project` with the path to your app.

~~~sh
git clone https://github.com/cmdr-chara/blood-anything.git
cd blood-anything
project=/absolute/path/to/your/project
mkdir -p "$project/.agents/skills"
test ! -e "$project/.agents/skills/blood-anything" &&
  cp -R skills/blood-anything "$project/.agents/skills/"
~~~

This skips existing installations. If your agent looks elsewhere, copy the [skill folder](skills/blood-anything/) into its skills directory. Open a new session in your app’s folder.

[Optional MCP setup](skills/blood-anything/references/mcp.md)

## Migrate existing code

If you already have a working program, use it as the reference. Ask your agent to start small.

> Use $blood-anything to pick one Rust function that always gives the same answer for the same input. Translate it to Blood and test both versions. Show me any differences and tell me which cases you couldn’t test. Leave the rest of the app unchanged.

<p align="center">
<a href="#rust-functions-and-modules"><img width="50%" src="docs/assets/rust.svg" alt="Port Rust modules"></a><a href="#user-interfaces"><img width="50%" src="docs/assets/ui.svg" alt="Build a UI from JSX"></a><br>
<a href="#calling-blood-from-another-language"><img width="50%" src="docs/assets/ffi.svg" alt="Generate FFI bindings"></a><a href="#how-do-i-check-the-results"><img width="50%" src="docs/assets/checks.svg" alt="Run behavior checks"></a>
</p>

[Plan a whole app migration](skills/blood-anything/references/whole-app.md) · [Compare performance](#benchmarks)

### Keep the generated code

To save the [demo](#see-it-run) output for editing, run the translator directly from the repository root.

~~~sh
python3 skills/blood-anything/scripts/ba.py translate \
  examples/translate/math.rs math-port --verify
~~~

Look for **`"verified_samples": 128`**. That means all four functions matched on 32 samples each. Open `math-port/port.blood` to read the generated code. Use a new output directory if you run the demo again.

## What can I port?

### Rust functions and modules

Coverage varies by library. With default features, `libm` reached 1,029/1,029 active source bodies. [Coverage by library](docs/status.md#typed-library-inventory)

For a Cargo workspace, add `--workspace` to link local libraries and binaries, including renamed dependencies. The generated package has a namespace per target and a separate file per Rust module. [Workspace example and coverage](docs/status.md#cargo-workspace-translation)

Use `translate --rustc` for trusted Rust files or Cargo libraries. It reads the compiler's typed, macro-expanded code, follows local calls and lowers supported borrows, iterator chains, trait methods and `Result` errors. Unsupported functions and their callers get source-located `TODO` comments. Cargo can run build scripts and procedural macros.

~~~sh
rustup toolchain install nightly-2026-10-01 --profile minimal --component rustc-dev,llvm-tools-preview,rustfmt
python3 skills/blood-anything/scripts/ba.py translate examples/translate/typed.rs typed-port --rustc --verify
~~~

The [typed example](examples/translate/typed.rs) generates 16 functions. Six numeric exports exercise macro expansion, recursion, interior mutation, trait dispatch, iteration and error recovery across 192 Rust/Blood comparisons. For small standalone inputs, the default numeric parser and [Tree-sitter mode](skills/blood-anything/references/advanced.md) work without the nightly compiler.

[Supported Rust syntax](skills/blood-anything/references/automation.md) · [Multiple Rust files](skills/blood-anything/references/workspace.md) · [Guides for other languages](skills/blood-anything/references/languages/index.md)

### User interfaces

The [Studio desk example](examples/app/Desk.jsx) has two counters. Click a button and check that only the corresponding counter changes.

The [UI importer](skills/blood-anything/references/app.md) handles simple JSX layouts, labels, buttons and numeric state. It can build a native desktop app or a web preview. Mobile previews use a WebView. Arbitrary JavaScript and CSS need manual work.

### Calling Blood from another language

You can keep your app in Rust, Python, C, Go or Node.js and call a single Blood function. The [bridge generator](skills/blood-anything/references/ffi.md) writes the code that connects the two languages.

## How do I check the results?

For a new app, write tests for the behavior you described. For a migration, compare both versions.

1. **Record** what the original program returns for inputs you care about.
2. **Compare** the Blood version against those answers. Include edge cases like empty input and values near a limit.
3. **Measure** speed and memory use with the same workload before deciding whether to switch.

Passing tests only tell you about the inputs you tried. Use code you trust and can safely run twice. For example, replaying a request that creates an order could create two orders.

<details>
<summary>Try a deliberate mismatch with two local HTTP servers</summary>

From the repository root, run the following command using the demo prerequisites.

~~~sh
python3 examples/translate/live.py
~~~

The demo changes the second server’s answer on purpose. You’ll see `match` followed by `mismatch`. The client still gets **49** both times.

[Compare your own HTTP services](skills/blood-anything/references/automation.md#compare-two-running-local-services)

</details>

## Benchmarks

With Blood 0.0.23, Blood was faster for `signum` and Rust was faster for `dynamic_lucas_number`. The `div5` timings differed by about 1%.

| Batch of 20,000 | Rust | Blood via FFI |
| :--- | ---: | ---: |
| `signum` | 0.862 ns | 0.634 ns |
| `dynamic_lucas_number` | 2.725 ns | 4.124 ns |
| `div5` | 0.397 ns | 0.401 ns |

Lower is faster. Each number is the median time per value over 11 runs on Linux x86-64. Rust called Blood once per batch of 20,000 values. Calling it once per value can cost much more.

[Compare individual calls and batches](benchmarks/README.md#batch-comparison) · [Raw results](benchmarks/batch-linux-x86_64.json)

## Further reading

- [Command reference](skills/blood-anything/references/cli.md) and [step-by-step workflow](skills/blood-anything/references/workflow.md)
- [How verification works](skills/blood-anything/references/verification.md) and [what the tests cover](docs/status.md)
- [Blood skill instructions](skills/blood-anything/SKILL.md)

<details>
<summary>Development and contributing</summary>

```sh
python3 -m unittest discover -s tests -v
```

[Contributing](CONTRIBUTING.md) · [Design](docs/design.md) · [Test status](docs/status.md)

</details>

---

Blood Anything is an independent project unaffiliated with Anomaly.

The banner uses [Blood’s](https://blood-lang.org/) drop mark, Anton and DM Mono. [Static banner](docs/assets/heart.png) · [Static demo](docs/assets/translate.png)
