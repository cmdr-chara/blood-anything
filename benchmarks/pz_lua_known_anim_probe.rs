//! Exact `KnownAnimVars` implementation copied from pinned pz-rs
//! 1049195dbbef05fd72a2dead13ce44478d17441f
//! (`crates/pz-lua-api/src/bind_monitors.rs`).  Only the import and probe
//! helper are oracle additions; the constant, struct and Default impl are
//! unmodified source lines.

use std::collections::BTreeSet;

const DEFAULT_KNOWN_VARS: &[&str] = &[
    "aim",
    "attacktype",
    "baimatfloor",
    "battackfrombehind",
    "bdead",
    "bfalling",
    "bundervehicle",
    "canclimbdownrope",
    "collided",
    "collidetype",
    "fallonfront",
    "frombehind",
    "hashitreaction",
    "hitreaction",
    "intrees",
    "isattacking",
    "reanimatetimer",
];

struct KnownAnimVars {
    vars: BTreeSet<String>,
    dirty: bool,
}

impl Default for KnownAnimVars {
    fn default() -> Self {
        let mut vars = BTreeSet::new();
        for &v in DEFAULT_KNOWN_VARS {
            vars.insert(v.to_string());
        }
        Self { vars, dirty: true }
    }
}

pub fn default_known_vars_probe() -> (Vec<String>, bool) {
    let known = KnownAnimVars::default();
    (known.vars.iter().cloned().collect(), known.dirty)
}
