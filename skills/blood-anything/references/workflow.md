# Operating a migration

BA points to scripts/ba.py. The project root defaults to the current directory. Start with the [plan schema](cli.md). Use trusted adapters with bounded output and disposable fixtures. Commands run with your permissions.

## Choose a unit

~~~sh
python3 "$BA" doctor
python3 "$BA" projects .
python3 "$BA" analyze .
python3 "$BA" worth-it --share 0.4 --speedup 3
python3 "$BA" selftest
~~~

Doctor checks tools on PATH. Projects lists package manifests. Analyze uses Python AST and declaration patterns, prioritizing smaller files with fewer risk indicators. Risk signals include native calls, shared state, concurrency, I/O and nondeterminism. A match can come from a comment. A missing match gives no assurance. Both inventory commands show up to 100 rows. Analysis skips files above 1 MiB. Check the real call graph and profiler before picking a target.

Worth-it uses Amdahl's law. Supply a measured fraction of total runtime and the local speed factor. Estimates omit integration overhead. Selftest plants three regressions in temporary Python adapters and checks detection without a compiler.

## Record and enforce

~~~sh
python3 "$BA" init .
# Replace the example plan and build adapters before proceeding.
python3 "$BA" go . --runs 30
python3 "$BA" contract .
python3 "$BA" drift .
python3 "$BA" profile .
python3 "$BA" report . > REPORT.md
~~~

Go creates missing recordings only, checks both implementations, benchmarks and gates every unit. It stops on the first failure. Review the original before recording. Contract checks recording structure, output encoding, command and fixture identity. Drift replays only the original. Map summarizes saved state. Cases shows IDs and byte lengths. Obligations flags gaps such as missing failure cases. Report renders saved evidence, which may be stale.

Optional .blood-anything/policy.json applies to every unit. Choose thresholds from repeatable measurements on the same host.

~~~json
{"min_cases": 3, "max_median_ratio": 1.10, "max_p95_ratio": 1.30, "inputs": ["src/parser.blood"]}
~~~

Each ratio divides Blood time by original time per case. A configured ratio requires a matching bench artifact. Rerun bench after policy, binary, case, recording or listed input changes. Fingerprints include argv files present on disk. List runtime dependencies, configuration and source files explicitly. Environment changes, remote services, loaded libraries and compiler flags can escape detection. State is local and editable. Rebuild and replay before trusting evidence.

Profile requires cc on Linux or macOS. A temporary C launcher measures one execution per case and side using wait4. JSON files end in .profile.json. Wall time includes fork/exec. CPU time combines user and system time. Peak RSS is reported in bytes with null for a zero reading. Kernel accounting and shared pages affect the result. It cannot measure GPU memory, simultaneous process-tree totals, retained heap or steady-state app memory. Use repeated bench samples for latency decisions.

## Challenge assumptions

~~~sh
python3 "$BA" fuzz . --unit parser --seed 13 --count 100
python3 "$BA" replay . --unit parser
python3 "$BA" shadow . --unit parser --trace requests.jsonl
python3 "$BA" explore . --unit stack --depth 3
~~~

Fuzz mutates text cases, including empty inputs, Unicode, numerals and control characters. On a field mismatch it tries up to 50 deletions and saves the most recent counterexample in UNIT.failure.json. Replay it after fixing the port and promote it into the plan. Timeouts and crashes stop the run separately. Shadow consumes JSONL with one {"stdin":"example"} per line. Both commands compare live programs. Shared mistakes can pass.

Explore treats each case input as one operation. Adapters must accept a JSON array of operation strings on stdin, reset on each launch and return observable state or results. The command enumerates sequences by length up to the supplied depth, capped at 8 levels and 10,000 sequences. It requires successful exit and equal outputs. It cannot infer unobservable states.

## Offline HTTP fixtures

~~~json
{"request":{"method":"GET","path":"/health"},"response":{"status":200,"body":"ok"}}
~~~

Save one such object per line. Use app-inspect . --trace http.jsonl for counts and app-replay . --unit service --trace http.jsonl for checks. Each adapter receives one request object on stdin and must return the expected response object on stdout, exit zero and leave stderr empty. The runner opens no network connection. Adapters can perform I/O. Use sanitized GET or HEAD fixture paths without queries or fragments. Check headers, auth, database effects, binary payloads and writes separately.

## Select and roll back

~~~sh
python3 "$BA" enable . --unit parser
printf 'sample' | python3 "$BA" route . --unit parser
python3 "$BA" log .
python3 "$BA" disable . --unit parser
python3 "$BA" handoff . --unit parser --output ../verified-parser
~~~

Only callers invoking route observe this selection. Original is the default. Enable checks one unit and its policy. Gate the entire plan before release. Route forwards standard streams, checks the recorded fingerprint and falls back to original on stale evidence. Route adds Python startup and file hashing. Measure direct adapters separately. Disable selects the original without executing the candidate. Log shows the local history. Use one writer at a time.

Handoff requires one executable path with no arguments. It gates the unit, copies the executable into a temporary directory, runs the cases there and publishes a fresh folder with a SHA-256 receipt. System libraries, environment and absolute paths remain available. Verify portability and dependency removal on a separate machine.

## Local data

Keep recordings, traces, failure cases and reports private. Review generated files before sharing them.
