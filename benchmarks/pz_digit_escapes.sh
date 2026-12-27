#!/bin/sh
# Extract the private pinned replace_digit_escapes implementation used by
# pz_digit_escapes.rs. Extraction happens in the oracle source directory so
# the repository does not carry another copy of the external workspace source.
set -eu
crates=$1
out=$2

if git -C "$crates/.." rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    test "$(git -C "$crates/.." rev-parse HEAD)" = 1049195dbbef05fd72a2dead13ce44478d17441f
fi

translator=$crates/pz-text/src/translator.rs
sed -n '/^fn replace_digit_escapes/,/^}/p' "$translator" \
    | sed 's/^fn replace_digit_escapes/pub fn replace_digit_escapes_oracle/' \
    > "$out/digit_escapes_extracted.rs"

grep -q '^pub fn replace_digit_escapes_oracle' "$out/digit_escapes_extracted.rs"
grep -q 'out.extend(&chars\[i + 2\.\.j\]);' "$out/digit_escapes_extracted.rs"
grep -q 'char::is_ascii_digit' "$out/digit_escapes_extracted.rs"
