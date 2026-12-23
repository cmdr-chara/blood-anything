# New Blood CLI

Write down the supported invocations, input encoding, output bytes, exit statuses, platform dependencies and example failures. Derive tests from the user's specification. Resolve materially ambiguous behavior before treating it as fixed.

Use `blood new NAME` in a new directory when supported by the installed version. Keep parsing and computation separate from service access. Start with one passing case, then implement the boundary cases and tests. Run `blood check`, `blood test` with real tests, and `blood build --release`. Exercise the installed executable as a process.

Without a reference implementation, run expected-output tests directly. Do not record the candidate as its own oracle or claim migration parity. When an independent executable model exists, use that as the original and document the model's limits.
