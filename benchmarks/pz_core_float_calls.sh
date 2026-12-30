#!/bin/sh
# Extract the pinned private decimal digit helper used by the differential oracle.
set -eu
crates=$1
out=$2
test "$(git -C "$crates/.." rev-parse HEAD)" = 1049195dbbef05fd72a2dead13ce44478d17441f
src="$crates/pz-core/src/debug.rs"
sed -n '/^fn decimal_digits(v: f64, single: bool) -> (Vec<u8>, i32) {$/,/^}$/p' "$src" \
  > "$out/decimal_digits_extracted.rs"
grep -q '^fn decimal_digits' "$out/decimal_digits_extracted.rs"
grep -q 'format!("{:e}", (v.abs()) as f32)' "$out/decimal_digits_extracted.rs"
grep -q 'split_once' "$out/decimal_digits_extracted.rs"
