---
name: blood-anything
description: Migrate a function, library, CLI, service or application to the Blood programming language. Use when asked to port code to Blood, plan a rewrite, compare a Blood implementation with an original, introduce a C ABI boundary, or build a new Blood CLI from a specification. Includes guidance for Rust, Bash, C/C++, Go, Python, JS/TS, Java/Kotlin, C#, Swift, Ruby and PHP.
---

# Blood Anything

Set `BA` to the absolute path of this skill’s `scripts/ba.py`. Use Python 3.10+. Check the compiler pin with `blood --version`, consult `blood guide` and the [Blood patterns](references/idioms.md).

## Choose the smallest runnable boundary

For feasibility questions, inspect dependencies, target platforms and measured bottlenecks. For a port, record the source revision, target, build flags and baseline commands. Keep the original runnable and generate into a fresh directory.

- **Rust** — Try `translate FILE DIR --verify` for numeric functions. For Cargo use [typed translation](references/automation.md#typed-rust-translation) with `translate --rustc --workspace Cargo.toml DIR`. See [workspace planning](references/workspace.md) and [per-function timings](references/advanced.md).
- **Python, JavaScript and TypeScript commands** — Use [app convert](references/conversion.md) with local imports and a case manifest.
- **Ruby, Go, C and Bash functions** — Inspect with `plan FILE`. Compare with `convert FILE FUNCTION DIR --cases INPUTS`. See [types and worker export](references/conversion.md#generate-a-ruby-or-go-function). Bash needs a reviewed Blood implementation and a signature.
- **Function adapters** — Use [function](references/conversion.md#compare-named-functions-over-json) for typed JSON comparisons across runtimes. Use [activate and restore](references/conversion.md#switch-a-caller-and-roll-back) to shadow or switch verified Python and JS calls.
- **React components** — Follow the [JSX guide](references/app.md) for desktop and WebAssembly targets.
- **Other boundaries** — See [whole apps](references/whole-app.md), [new programs](references/new-app.md), [FFI](references/ffi.md), [MCP](references/mcp.md) and [source languages](references/languages/index.md).

## Check the port

Review commands and build scripts before executing trusted programs. Use synthetic fixtures for sensitive data and disposable resources for side effects. Only send code to an external provider with explicit authorization.

For manual adapters, run from the project root. Initialize once and configure the [plan](references/cli.md) with deterministic inputs covering success, errors, boundaries and state changes. Replace `parser` with the unit name.

```sh
python3 "$BA" scan .
python3 "$BA" analyze .
python3 "$BA" init .
# Configure the adapters and build the original.
python3 "$BA" record . --unit parser
# Implement and build the Blood candidate.
python3 "$BA" diff . --unit parser
python3 "$BA" bench . --unit parser --runs 30
python3 "$BA" gate .
```

Run the original tests, `blood check`, relevant native tests and a release build. Compare output bytes, diagnostics, exit status and state. Isolate the smallest mismatch and preserve the baseline. Review [verification](references/verification.md) and [workflow](references/workflow.md) for holdouts, drift, budgets and rollback. Limit [live HTTP](references/automation.md#compare-two-running-local-services) to approved read-only paths. Switch routes only when requested.

Report generated and total bodies, percentage, remaining TODOs, test counts, failures, fallbacks and untested platforms. Distinguish checking from runtime evidence. Bench includes process startup. Measure hot loops in process too. For multi-session work update `.blood-anything/HANDOFF.md`.
