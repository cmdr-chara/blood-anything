# Design decisions

## Why subprocesses?

A command with a byte stream is easy to adapt from many runtimes. Running each case in a fresh process isolates global state and makes exit codes visible. For long-lived clients or stateful behavior, put a whole sequence in one fixture and have the adapter report the resulting state. Use an isolated temporary database for writes.

## Why keep a baseline?

The reference can change during a port. Record it twice, retain the command and input fingerprint, and run it again during verification. This catches changes that would otherwise make two incorrect implementations agree. For review, record source revisions, toolchain versions and build commands in HANDOFF.md. A plan fingerprint alone cannot identify the executable that ran.

## How to decide whether to switch

First compare correctness and the cost of the new dependencies. Then measure the workload including startup, serialization, conversion and cleanup. For a component responsible for 10% of runtime, even reducing its cost to zero can improve overall speed by at most about 1.11× if all other work stays fixed. Prefer a small reversible change when measurements are uncertain.

## Extension points

Keep runtime-specific code in adapters, unit-specific expectations in cases, and cross-cutting checks in the runner. Use the native RSS launcher for one process at a time. Platform integration stays in application-specific tests.
