Blood Anything now links Cargo workspace libraries and binaries with `translate --rustc --workspace`. The translator resolves calls using rustc identities, including renamed dependencies. It marks unsupported functions and their callers before rendering. A Blood diagnostic stops workspace publication.

## Rust translation on Blood 0.0.28

- On ten pinned libraries on Linux x86-64, 6,171 of 6,692 active function bodies passed checking (92.21%). The remaining 521 have source-located TODOs. The main fixtures passed 2,603 native tests. Those tests cover a subset of the translated code.
- The report estimates model tokens for reading Rust and writing Blood. It counts translated source functions and excludes TODOs, generated helpers, extra specializations and retries.
- Regenerate callers when upgrading. Generic bounds, mutable views, cursor results and JSON writeback changed. Some Rust operations require host services, and supported parallel loops run sequentially.

## Application comparisons

All 11 application functions of as-tree 0.12.0 translated. A hand-written Blood host connected the entry point to files and the terminal. Rust and Blood agreed on stdout, stderr and exit status across 3,948 cases after normalizing the executable path in errors.

The hexyl printer matched Rust in 20,000 cases. The driver translated 45 of 52 hexyl functions and 1,289 of 2,064 ripgrep functions. Both ports still require manual work to run as complete applications.

## Getting started

Use Blood 0.0.28, Python 3.10 or newer and Rust nightly-2026-10-01 with rustc-dev, llvm-tools-preview and rustfmt. See the [setup and examples](https://github.com/cmdr-chara/blood-anything/blob/v0.4.0-beta.1/README.md) and [verification results](https://github.com/cmdr-chara/blood-anything/blob/v0.4.0-beta.1/docs/status.md).
