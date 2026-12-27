#!/bin/sh
# Extract the private pure lookup helpers exercised by pz_lookup_tables.rs.
set -eu
crates=$1
out=$2
sed -n '/^fn decompose(/,/^}/p' "$crates/pz-radio/src/media.rs" > "$out/lookup_extracted.rs"
grep -q '^fn decompose(' "$out/lookup_extracted.rs"
