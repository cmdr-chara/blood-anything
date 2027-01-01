# Verification and measurement

Use identical inputs, seeds, clock fixtures, locales, dependencies and reset conditions. Compare exit status and both output streams. Inspect filesystem changes, events and persisted state separately. For nondeterministic IDs, inject a deterministic source or document the exact normalization in each adapter. Keep raw samples. Test failure paths and inject a deliberate mismatch to verify the check catches it.

For approximate results predeclare absolute and relative tolerances, NaN and infinity rules. Compare arrays element by element. Validate quality before timing. A checksum alone cannot establish equivalence.

Measure release builds on the same host. Record versions, target CPU, flags, warmups, sample size, median, p95 and throughput. Alternate order. Separate cold startup, steady-state work and crossing costs. If measuring RAM, report the OS metric, peak and post-workload samples with the same live data. Include retained memory over repeated loads. CPU time does not measure energy.

For UI, distinguish state update, layout, text shaping, encoding, GPU execution and presentation. Verify the adapter and rendering path. Compare equal pixel output or report differences. Never infer rendered FPS from headless update timings. For real-time processing, report missed deadlines, tail latency, allocations and numerical error. Avoid comparing suites with different work as a single speedup.

Only recommend replacement if the measured benefit justifies the remaining cost, integration complexity and target risk.

## Replay a Blood port

Run these commands from the repository root with Blood 0.0.30, Rust and a native linker on PATH. Use trusted, self-contained packages. The verifier copies Blood sources into a temporary directory and uses a private database and `BLOOD_NO_VERDICT_CACHE=1` for each build. Native tests must actually execute. A cached verdict, an empty test run or a skipped test fails verification.

```sh
BA="$PWD/skills/blood-anything/scripts/ba.py"
python3 "$BA" translate examples/translate/math.rs math-port --verify --count 8
python3 "$BA" verify math-port
python3 "$BA" calibrate math-port
python3 "$BA" mutate math-port --limit 10 --output mutations
python3 "$BA" mutate math-port --strict
```

For a package with `verify.rs`, the verifier reads the recorded scalar inputs, compiles the Rust reference again with overflow checks, runs it twice and compares the output of direct Blood calls. Float comparisons use bit patterns. For a typed port, supply the original file with `--source FILE.rs`. Its SHA-256 must match the translation. The scalar replay runs as one native test alongside existing tests. The original translation command separately checks the FFI and optional batch bindings. Packages without a Rust harness can use their own native tests or a frozen specification.

Calibration first requires a passing replay. It alters the first expected value and requires a failed assertion. For frozen CLI examples it changes the expected exit code and both output streams, then checks that the comparator names all three fields.

Mutation testing starts with the same passing baseline. It replaces one arithmetic, comparison or logical operator or Boolean literal in a top-level Blood function body per build. It skips test blocks and generated replay code. Inspect the file, line, column, change and failures in each result.

- `detected` means an assertion, contract or CLI comparison rejected the change.
- `survived` means every test still passed. Equivalent changes can survive.
- `inconclusive` includes compilation failures, timeouts, other traps and incomplete runs.

The default limit is 20 sites in source order. Use `--limit 1..500` to change it. A run with no sites fails. `--strict` also fails on any survivor or inconclusive result. The example's clamp can survive a comparison change because both branches return the same value at equality.

## Coverage of typed Rust bodies

Run `python3 "$BA" body-coverage PORT` on a typed translation. The JSON inventory groups source functions, concrete instances and derived methods separately. Each blocker lists the direct TODOs and the callers reachable through the recorded dependencies. Impacts can overlap.

Use `--probe SYMBOL` for each generated function of interest. The command runs a baseline, then injects a failing entry assertion into a temporary copy for each requested symbol. A test counts as reaching the function when the failure points to that assertion. An empty `reached_by` means zero hits. A null value means the function has yet to be probed. Probing incurs a native rebuild per symbol.

For a standalone port translated with `--rustc --verify`, supply `--source INPUT.rs` to replay the direct scalar comparisons. To check generic bodies, concrete instances and callers independently, pass `--rust-tests PATH` to a trusted executable that runs the Rust reference and prints a JSON array. For example, a reference returning 7 could emit this direct comparison.

```json
[{"symbol":"identity","kind":"value","body":"let x = 7u32\nassert identity<u32>(move x) == 7u32"}]
```

Use generated symbols from the inventory, including the namespace for workspace functions. Each body must call that symbol. The oracle supplies the expected value and labels each observation as `value`, `bytes`, `state`, `effects`, `error` or `panic`. Supply explicit assertions except for expected traps. The verifier checks the native outcome and entry into the claimed symbol. Review oracle expressions for the intended comparison. Calling another function transitively only contributes to reachability.

### Reproduce a failed comparison

```sh
python3 "$BA" body-coverage PORT --rust-tests ./oracle --repro failures/first
cd failures/first
cat case.json
```

Choose a new directory outside the port. The first failed observation other than an expected panic triggers an isolated native replay. The verifier tries to remove unrelated declarations and files, then rechecks the same diagnostic with just that observation selected. A successful reduction still exits with a verification error. Run the command in `case.json` from the saved directory with `BLOOD_NO_VERDICT_CACHE=1`. The file records the observation, failure, Rust toolchain and Blood version. Passing comparisons leave the destination absent.

## Additional inputs

```sh
echo '[{"function":"clamp","args":[21]}]' > unseen.json
python3 "$BA" verify math-port --cases unseen.json --function clamp \
  --boundaries --threshold 10 --exhaustive -3 7 --shuffle 41
```

Supply distinct integer rows absent from the recording. Rust computes all expected values. `--function` restricts additional rows to a single export. `--exhaustive MIN MAX` takes the inclusive Cartesian product over all arguments of each selected function. The limit is 5,000 rows including the original samples. Use small ranges where every input is defined and fits the declared type.

`--boundaries` scans the reference for decimal constants next to comparison operators. Repeated `--threshold N` options provide explicit thresholds. Each probe varies one integer argument through the representable values of N−1, N and N+1, holding the others at 1. `--shuffle SEED` repeats the cases in a different order in the same replay. The report counts original, additional and reordered samples separately.

## Runtime contracts

```sh
python3 "$BA" infer math-port --output draft.json
cat draft.json
shasum -a 256 draft.json
# After review, set REVIEWED_SHA to the approved digest.
python3 "$BA" approve draft.json --sha256 "$REVIEWED_SHA" --output rules.lock
python3 "$BA" verify math-port --contracts rules.lock
```

Inference proposes observed input and result bounds for pure integer functions. Review and edit them against the intended domain before approval. Parameters are `x0`, `x1` and so on. The result is `r`. Each predicate is a single Blood expression. Approval binds the exact draft bytes to a fresh lock. The verifier checks the lock and the original observations, generates temporary wrappers with `requires` and `ensures { r => ... }`, and exercises them at runtime. Additional inputs outside approved bounds fail visibly. To change the rules, review a fresh draft and approve its digest.

## Evidence and compiler comparison

```sh
python3 "$BA" verify math-port --output evidence
python3 "$BA" verify math-port --check-report evidence
python3 "$BA" verify math-port --against /path/to/second/blood --output paired
```

`--against` runs the same sources and expected values with a second executable. Both compilers must pass and execute the same test names. Inspect the versions and binary hashes to distinguish toolchains.

`verify`, `mutate` and `calibrate` can write a fresh directory with `report.json`, `junit.xml` and `badge.svg`. Failed native runs produce reports too. To check a previous pass, repeat the same command and options with `--check-report DIR` in place of `--output DIR`. The check compares report contents, verifier scripts, sources, input digests, settings and toolchain identities. Rebuild evidence after a change. Benchmark and route fingerprints also include the verifier. Keep locks and reports under trusted revision control.

See [new programs](new-app.md) for frozen function and CLI examples.
