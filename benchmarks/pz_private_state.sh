#!/bin/sh
# Extract private pinned implementations used by pz_private_state.rs.
# The extraction happens in the oracle source directory so the repository
# does not carry another copy of the external workspace sources.
set -eu
crates=$1
out=$2

if git -C "$crates/.." rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    test "$(git -C "$crates/.." rev-parse HEAD)" = 1049195dbbef05fd72a2dead13ce44478d17441f
fi

manager=$crates/pz-popman/src/manager.rs
bind_monitors=$crates/pz-lua-api/src/bind_monitors.rs

sed 's/^use crate::/use pz_popman::/' "$manager" > "$out/popman_manager_extracted.rs"
cat >> "$out/popman_manager_extracted.rs" <<'RS'

pub fn new_manager_u32_probe() -> ZombiePopulationManager<u32> {
    ZombiePopulationManager::new(Native::new(5489))
}

pub fn pending_save_cells_probe<H: Copy + Eq>(manager: &ZombiePopulationManager<H>) -> Vec<i32> {
    manager.pending_save_cells.iter().copied().collect()
}
RS

{
    echo 'use std::collections::BTreeSet;'
    echo
    sed -n '/^const DEFAULT_KNOWN_VARS: &\[&str\] = &\[/,/^thread_local!/p' "$bind_monitors" | sed '$d'
    cat <<'RS'

pub fn default_known_vars_probe() -> (Vec<String>, bool) {
    let known = KnownAnimVars::default();
    (known.vars.iter().cloned().collect(), known.dirty)
}
RS
} > "$out/known_anim_vars_extracted.rs"

grep -q '^    pub fn request_save_cell' "$out/popman_manager_extracted.rs"
grep -q '^    pending_save_cells: BTreeSet<i32>' "$out/popman_manager_extracted.rs"
grep -q '^const DEFAULT_KNOWN_VARS' "$out/known_anim_vars_extracted.rs"
grep -q '^impl Default for KnownAnimVars' "$out/known_anim_vars_extracted.rs"
