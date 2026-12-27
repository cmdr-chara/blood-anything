# CLI contract

For standalone commands and persistent function workers, see [app convert, plan, convert and export](conversion.md).

Use [body-coverage](verification.md#coverage-of-typed-rust-bodies) to measure which typed Rust functions execute and which have direct comparisons.

Use `python3 "$BA" COMMAND PROJECT`. PROJECT is the working directory for both commands. Core commands use Python's standard library. See [workspace.md](workspace.md) for optional tools and dependencies. Run `--help` for options.

```json
{
  "units": {
    "parser": {
      "original": ["./build/reference", "--stdin"],
      "blood": ["./build/port", "--stdin"],
      "cases": [
        {"id": "valid", "stdin": "12\n"},
        {"id": "missing", "stdin": ""}
      ]
    }
  }
}
```

Commands are argv arrays, without shell expansion. Resolve paths from PROJECT and use distinct commands. Case IDs are unique per unit. Add a success case and cases that exercise error handling. Use UTF-8 stdin. To test arbitrary bytes, have both adapters decode identical base64 inputs. Outputs are captured as bytes, including whitespace.

- `scan` counts recognized source extensions and skips hidden, generated and common vendor directories. It invokes no project commands.
- `init` creates a plan, handoff and ignore rules. It refuses to overwrite an existing state directory.
- `record` runs each original twice and rejects unstable results, signals and baselines without a successful case. Use `--replace` only after reviewing a deliberate change. Preserve prior evidence separately. A failure in a later unit does not undo earlier successful recordings.
- `diff` reruns both sides. An edited original command or case set invalidates the record. The Blood command can change during migration.
- `bench` checks parity first, warms up twice and alternates process order per case. Every result is checked. The JSON report includes raw wall times, medians and nearest-rank p95. Only trust reports from a successful current invocation. Check the revision separately.
- `gate` runs diff and fresh tests across the entire nonempty plan. Read [fresh input requirements](advanced.md#regression-gate) before upgrading. It stops at the first failure. It enforces configured performance budgets. It cannot compile source, detect missing units or check file side effects.

Use `--unit NAME` with record, diff or bench. Omit it for all units. The timeout defaults to 10 seconds per direct child. Keep outputs bounded. The helper buffers output, inherits the environment and does not sandbox descendants. Base64 recordings are reversible. Never commit secrets.

For `bridge` and `bridge --build` see [native bindings](ffi.md). For `mcp` and its optional dependency see [server setup](mcp.md).

See [extended workflow](workflow.md) for profiling, policies, rollout and offline traces.

## Build a command for a plan

Use a trusted Blood package with an entry in its manifest or pass a qualified `--entry`. Choose a fresh output path. The command prints a JSON object. Copy its `blood` array into the unit in your plan and use `record`, `diff` and `bench` as above. The benchmark includes runtime startup. Its `paired_speedup` field records original time divided by Blood time for each alternating pair and the median of these ratios.

```sh
python3 "$BA" build ./port --output ./candidate
python3 "$BA" build ./port --target wasi --entry demo.main --output ./demo.wasm
```

WASI requires wasm-ld at build time and Node 22 or newer to run. Set `BLOOD_WASM_LD` to the linker path if needed. The runner uses Preview 1 with standard streams and arguments, without preopened directories or environment variables. Blood 0.0.23 supports stdio on this target. Node's WASI runner assumes trusted code.

On Windows x64, install Blood 0.0.23, Clang 16 or later, lld-link, Visual Studio Build Tools with the C++ desktop workload and the Windows SDK. Use an x64 Native Tools prompt with Python 3.10+ and Blood on PATH. Windows support in Blood is experimental.

```powershell
python $BA build .\port --target windows-x64 --output .\candidate.exe
```

On other hosts, add `--emit-ir --output ./windows-ir` in place of the executable output to inspect the LLVM modules for the MSVC target. Linking and running the executable require a Windows toolchain and host.
