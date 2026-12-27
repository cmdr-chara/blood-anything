# New Blood CLI

Write down the supported invocations, input encoding, output bytes, exit statuses, platform dependencies and example failures. Derive tests from the user's specification. Resolve materially ambiguous behavior before treating it as fixed.

Use `blood new NAME` in a new directory when supported by the installed version. Keep parsing and computation separate from service access. Start with one passing case, then implement the boundary cases and tests. Run `blood check`, `blood test` with real tests, and `blood build --release`. Exercise the installed executable as a process.

Without a reference implementation, run expected-output tests directly. Do not record the candidate as its own oracle or claim migration parity. When an independent executable model exists, use that as the original and document the model's limits.

## Freeze examples before implementation

Write the required rules and examples in `spec.json` before creating the package. Each CLI rule supplies at least one of exit, stdout and stderr. Each example supplies the remaining fields, its argument array and UTF-8 stdin. Every rule needs an example and every input must be unique.

```json
{
  "kind": "cli",
  "rules": {
    "greeting": {"exit": 0, "stderr": ""},
    "missing": {"exit": 2, "stdout": ""}
  },
  "examples": [
    {"rule": "greeting", "args": ["Ada"], "stdin": "", "stdout": "Hello Ada\n"},
    {"rule": "missing", "args": [], "stdin": "", "stderr": "missing name\n"}
  ]
}
```

For a function library, define ordered parameter types, result types, Blood predicates and expected results. Signed and unsigned integers of width 8, 16, 32 or 64 and Booleans are supported.

```json
{
  "namespace": "calc",
  "functions": {"twice": {"args": ["i32"], "result": "i32"}},
  "rules": {"twice": {"requires": "x0 >= 0 && x0 <= 100", "ensures": "r == x0 + x0"}},
  "examples": [
    {"function": "twice", "args": [0], "expected": 0},
    {"function": "twice", "args": [100], "expected": 200}
  ]
}
```

Review the exact document and approve the SHA-256 printed by `shasum -a 256 spec.json`. Freeze the reviewed bytes using a new file, then implement the package.

```sh
python3 "$BA" freeze spec.json --sha256 "$REVIEWED_SHA" --output spec.lock
# Write the Blood program in candidate/.
python3 "$BA" verify candidate --spec spec.lock --output evidence
python3 "$BA" calibrate candidate --spec spec.lock
python3 "$BA" mutate candidate --spec spec.lock --strict
```

The CLI replay builds a fresh executable and checks each process with the supplied arguments and stdin. Function examples run through temporary wrappers with runtime contracts. Preserve the reviewed lock when iterating on the program.
