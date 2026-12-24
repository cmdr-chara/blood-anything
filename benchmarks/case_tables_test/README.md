# Unicode case tables — regeneration and exhaustive verification

`gen_tables.rs` (compile with the pinned nightly-2026-10-01: it uses the
unstable `case_ignorable`/`titlecase` features) writes up/lo/cased/ignorable
tables by mapping EVERY Unicode scalar with the toolchain's own std.
`gen_case_tables.py` turns those into the Blood helper block embedded in
`rustc/src/case_tables.rs`. `casetest.blood` is the standalone verification:
smoke cases, a 15-case final-sigma context battery, and an exhaustive hash
over all valid scalar values — run `blood test casetest.blood` here.
`oracle.rs` prints the reference lengths/hashes from the same pinned std.
