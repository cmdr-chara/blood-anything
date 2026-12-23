---
name: blood-anything
description: Migrate a function, library, CLI, service or application to the Blood programming language. Use when asked to port code to Blood, plan a rewrite, compare a Blood implementation with an original, introduce a C ABI boundary, or build a new Blood CLI from a specification. Includes guidance for Rust, C/C++, Go, Python, JS/TS, Java/Kotlin, C#, Swift, Ruby and PHP.
---

# Blood Anything

Keep a working reference. Port one observable behavior at a time. Write the Blood implementation yourself. Use the bundled Python tool to exercise adapters and preserve evidence.

For MCP clients read [mcp.md](references/mcp.md). For generated native bindings use `python3 "$BA" bridge SOURCE NEW_DIRECTORY`. Read the [FFI contract](references/ffi.md) first.

Before writing Blood, consult the relevant [Blood patterns](references/idioms.md). Use Crypt for view state, Casket for validation and capability boundaries, and Bpack for parsers and diagnostics. Follow existing project conventions and test each port against its original contract.

## Choose a path

- For a feasibility question, inspect dependencies, target platforms and measured bottlenecks first. Answer without changing the project unless asked.
- For an existing function or library, choose a narrow callable boundary and follow the loop below.
- For a small stateful JSX component, read [app.md](references/app.md) and check the supported contract before generating a UI. Distinguish desktop widgets, WebAssembly and WebView previews.
- For an application, start with [whole-app.md](references/whole-app.md). For an interop boundary read [ffi.md](references/ffi.md).
- For a new program without an original, use [new-app.md](references/new-app.md).
- Read the relevant [source language notes](references/languages/index.md) and [verification guide](references/verification.md) when planning tests.

For multiple Rust files, read [workspace.md](references/workspace.md) and run workspace without --output first. Review blocked files, then verify trusted units before changing callers. Distinguish cached results, fresh comparisons and manual work. Use that guide for batch calls, memory checks, screenshot comparisons, provider limits and local source lookup. Never count an inventory or label extraction as a completed migration.

## Establish the baseline

1. Read the project's instructions and inspect the working tree. Preserve existing edits. Record source revision, target triple, build flags and the commands that currently work. Use a separate port directory and keep the original runnable.
2. Check `blood --version`, `blood guide`, and the repository's pinned version. Verify unfamiliar syntax with the installed compiler. Prefer a small compile probe before porting a dependency. If the compiler is missing, distinguish a draft from compiled work.
3. Locate this skill's directory and set `BA` to the absolute path of `scripts/ba.py`. Use Python 3.10 or newer. From the project root run:

```sh
python3 "$BA" scan .
python3 "$BA" analyze .
python3 "$BA" init .
```

Scan counts file extensions. Inspect the actual module and call graph separately. Run init only once. If state exists, read its plan and handoff. Keep the plan specific to the user's scope.

4. Edit `.blood-anything/plan.json` using [the CLI contract](references/cli.md). Use deterministic adapters that read UTF-8 stdin and expose results on stdout, diagnostics on stderr and a meaningful exit code. Choose cases for ordinary inputs, errors, boundaries and real regressions. Use synthetic data when recordings would contain secrets.
5. Inspect every command, adapter and build script before running it. The CLI runs local programs with inherited permissions. Use disposable fixtures for side effects. Do not execute untrusted plans or invoke external services with production credentials.

## Port and verify

For inline Rust modules and per-function timings, read [advanced migration](references/advanced.md). Prefer migrate with --bench in a fresh directory. Only use an external agent when the user has authorized disclosure to that specific provider. For Python adapters, run hotspots after record. Check the real call graph before treating a name match as a dependency.

For standalone Rust numeric functions, try translate with --verify before manual edits. For trusted crates, macros, borrows, traits or iterators, use the experimental [translate --rustc](references/automation.md#typed-rust-translation). Review blocked symbols and run blood check on the generated package. Lead the report with generated bodies out of total bodies, the percentage and remaining TODOs. Mark partial ports explicitly. Give type-check results and runtime comparisons separately, including zero comparisons.

For trusted, read-only local HTTP services compare approved paths using live-http. Follow [automation](references/automation.md) for limits and examples. Report skipped comparisons and candidate errors separately.

```sh
python3 "$BA" record . --unit parser
# Implement the unit and rebuild both executable adapters.
python3 "$BA" diff . --unit parser
python3 "$BA" bench . --unit parser --runs 30
python3 "$BA" gate .
```

Replace `parser` with the actual unit. The original must already be built for record. Run `blood check`, relevant Blood tests and a release build in the candidate package. Run original tests too. Do not change the baseline or remove a case to make a mismatch disappear. Isolate the smallest failing input and fix the port. Record an intentional behavior change separately.

For performance requests compare equivalent work and report setup costs. Bench includes process startup. Use an in-process harness for hot loops. Preserve raw results and identify components that still call the original.

Read [the extended workflow](references/workflow.md) for policy budgets, differential fuzzing, state sequences, RSS, offline HTTP replay and reversible routing. Check obligations and drift before release. Use enable only for a requested switch. Save a report and document the rollback command.

## Finish or hand off

Run gate against all declared units after rebuilding. It replays the baseline against both sides. It also sends fresh inputs and optional holdouts. Use only side-effect-free adapters. A pass covers sampled behavior only. Inspect unresolved dependencies, missing surfaces, retained fallbacks and platform tests. Never call a bridge a completed rewrite. Report what changed, test commands, coverage limits, measurements and rollback. For multi-session work update `.blood-anything/HANDOFF.md` before stopping.
