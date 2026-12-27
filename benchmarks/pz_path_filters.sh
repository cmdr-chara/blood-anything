#!/bin/sh
# Extract only the private pure grandparent helper. Public constructors and
# savefile functions are linked from the real workspace crates.
set -eu
crates=$1
out=$2
sed -n '/^fn grandparent_name/,/^}/p' "$crates/pz-fs/src/mods.rs" > "$out/grandparent_extracted.rs"
grep -q '^fn grandparent_name' "$out/grandparent_extracted.rs"
