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

**Blood Anything** translates small Rust functions into [Blood](https://blood-lang.org/) and checks whether both versions give the same answers. You can run it locally without AI or use it with a coding agent.

In the [Rust example](examples/translate/math.rs), `clamp` limits a number to the range 0–5. If you give it 6, both versions should return 5. You can check that before changing a single line of your app.

[Try the demo](#see-it-run) · [Install the skill](#install) · [Benchmarks](#benchmarks) · [Latest release](https://github.com/cmdr-chara/blood-anything/releases/latest)

<p align="center">
<a href="#rust-functions-and-modules"><img width="50%" src="docs/assets/rust.svg" alt="Port Rust modules"></a><a href="#user-interfaces"><img width="50%" src="docs/assets/ui.svg" alt="Build a UI from JSX"></a><br>
<a href="#calling-blood-from-another-language"><img width="50%" src="docs/assets/ffi.svg" alt="Generate FFI bindings"></a><a href="#how-do-i-check-the-results"><img width="50%" src="docs/assets/checks.svg" alt="Run behavior checks"></a>
</p>

## See it run

The demo translates four functions. Here’s what happens when both versions of `square` receive the number 7.

<picture>
  <source media="(prefers-reduced-motion: reduce) and (max-width: 640px)" srcset="docs/assets/translate-mobile.png">
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/translate.png">
  <source media="(max-width: 640px)" srcset="docs/assets/translate-mobile.gif">
  <img src="docs/assets/translate.gif" width="100%" alt="Rust and Blood implementations of square. Both produce the same result for 0, 1, -1, 2 and 7.">
</picture>

**You’ll need** Linux or macOS, Python 3.10+, Rust, [Blood](https://blood-lang.org/) and a native linker.

~~~sh
git clone https://github.com/cmdr-chara/blood-anything.git
cd blood-anything
python3 skills/blood-anything/scripts/ba.py translate \
  examples/translate/math.rs math-port --verify
~~~

Look for **`"verified_samples": 128`**. That means all four functions matched on 32 samples each. Open `math-port/port.blood` to read the generated code. Use a new output directory if you run the demo again.

## Install

If you use a coding agent, copy the [skill folder](skills/blood-anything/) into your project. From the cloned repository, replace the path below with your project’s location.

```sh
project=/absolute/path/to/your/project
mkdir -p "$project/.agents/skills"
test ! -e "$project/.agents/skills/blood-anything" &&
  cp -R skills/blood-anything "$project/.agents/skills/"
```

This skips an existing installation. If your agent looks for skills elsewhere, copy the same folder there.

### Ask the agent

Open a new session in your project and try this prompt.

> Use $blood-anything to pick one Rust function that always gives the same answer for the same input. Translate it to Blood and test both versions. Show me any differences and tell me which cases you couldn’t test. Leave the rest of the app unchanged.

[Connect an MCP client](skills/blood-anything/references/mcp.md) · [Plan a whole app migration](skills/blood-anything/references/whole-app.md)

## What can I port?

### Rust functions and modules

Start with arithmetic, comparisons and small helper functions. The [module translator](skills/blood-anything/references/advanced.md) also handles some loops, structs and enums. Code that relies on borrowing, async or external crates usually needs manual work.

[Supported Rust syntax](skills/blood-anything/references/automation.md) · [Multiple Rust files](skills/blood-anything/references/workspace.md) · [Guides for other languages](skills/blood-anything/references/languages/index.md)

### User interfaces

The [Studio desk example](examples/app/Desk.jsx) has two counters. Click a button and check that only the corresponding counter changes.

The [UI importer](skills/blood-anything/references/app.md) handles simple JSX layouts, labels, buttons and numeric state. It can build a native desktop app or a web preview. Mobile previews use a WebView. Arbitrary JavaScript and CSS need manual work.

### Calling Blood from another language

You can keep your app in Rust, Python, C, Go or Node.js and call a single Blood function. The [bridge generator](skills/blood-anything/references/ffi.md) writes the code that connects the two languages.

## How do I check the results?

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

Does switching to Blood make a function faster? In these tests, Blood was faster for `signum` and Rust was faster for the other two functions.

| Batch of 20,000 | Rust | Blood via FFI |
| :--- | ---: | ---: |
| `signum` | 0.814 ns | 0.389 ns |
| `dynamic_lucas_number` | 2.212 ns | 3.506 ns |
| `div5` | 0.545 ns | 0.615 ns |

Lower is faster. Each number is the median time per value over 11 runs on Linux x86-64. Rust called Blood once per batch of 20,000 values. Calling it once per value can cost much more.

[Compare individual calls and batches](benchmarks/README.md#batch-comparison) · [Raw results](benchmarks/batch-linux-x86_64.json)

## Further reading

- [Command reference](skills/blood-anything/references/cli.md) and [step-by-step workflow](skills/blood-anything/references/workflow.md)
- [How verification works](skills/blood-anything/references/verification.md) and [what the tests cover](docs/status.md)
- [Writing idiomatic Blood](skills/blood-anything/references/idioms.md) and [starting a new app](skills/blood-anything/references/new-app.md)

<details>
<summary>Development and contributing</summary>

```sh
python3 -m unittest discover -s tests -v
```

[Contributing](CONTRIBUTING.md) · [Design](docs/design.md) · [Test status](docs/status.md)

</details>

---

Blood Anything is an independent project unaffiliated with Anomaly.

The banner uses [Blood’s](https://blood-lang.org/) drop mark, Anton and Open Mono. [Static banner](docs/assets/heart.png) · [Static demo](docs/assets/translate.png)
