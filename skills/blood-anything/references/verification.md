# Verification and measurement

Use identical inputs, seeds, clock fixtures, locales, dependencies and reset conditions. Compare exit status and both output streams. Inspect filesystem changes, events and persisted state separately. For nondeterministic IDs, inject a deterministic source or document the exact normalization in each adapter. Keep raw samples. Test failure paths and inject a deliberate mismatch to verify the check catches it.

For approximate results predeclare absolute and relative tolerances, NaN and infinity rules. Compare arrays element by element. Validate quality before timing. A checksum alone cannot establish equivalence.

Measure release builds on the same host. Record versions, target CPU, flags, warmups, sample size, median, p95 and throughput. Alternate order. Separate cold startup, steady-state work and crossing costs. If measuring RAM, report the OS metric, peak and post-workload samples with the same live data. Include retained memory over repeated loads. CPU time does not measure energy.

For UI, distinguish state update, layout, text shaping, encoding, GPU execution and presentation. Verify the adapter and rendering path. Compare equal pixel output or report differences. Never infer rendered FPS from headless update timings. For real-time processing, report missed deadlines, tail latency, allocations and numerical error. Avoid comparing suites with different work as a single speedup.

Only recommend replacement if the measured benefit justifies the remaining cost, integration complexity and target risk.
