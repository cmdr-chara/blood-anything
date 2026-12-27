#!/bin/sh
# Extract the private pinned PassTarget implementation used by
# pz_pass_target.rs. Extraction happens in the oracle source directory so the
# repository does not carry another copy of the external workspace sources.
set -eu
crates=$1
out=$2

if git -C "$crates/.." rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    test "$(git -C "$crates/.." rev-parse HEAD)" = 1049195dbbef05fd72a2dead13ce44478d17441f
fi

lib=$crates/pz-gpu/src/lib.rs
state=$crates/pz-gpu/src/state.rs

{
    sed -n '/^\/\/\/ Render target kinds/,/^}/p' "$state"
    echo
    sed -n '/^\/\/\/ Where a pass draws\./,/^}/p' "$lib" | sed 's/^enum PassTarget/pub enum PassTarget/'
    echo
    sed -n '/^impl PassTarget {/,/^}/p' "$lib"
    cat <<'RS'

pub fn kind_probe(target: PassTarget) -> TargetKind {
    target.kind()
}
RS
} > "$out/pass_target_extracted.rs"

grep -q '^pub enum TargetKind' "$out/pass_target_extracted.rs"
grep -q '^pub enum PassTarget' "$out/pass_target_extracted.rs"
grep -q '^impl PassTarget' "$out/pass_target_extracted.rs"
grep -q 'PassTarget::Sky(..)' "$out/pass_target_extracted.rs"
