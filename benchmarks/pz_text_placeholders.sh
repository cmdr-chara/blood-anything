#!/bin/sh
# Extract the private pure placeholder scanner exercised by pz_text_placeholders.rs.
set -eu
crates=$1
out=$2
sed -n '/^fn extract_placeholders(/,/^}/p' "$crates/pz-text/src/translator.rs" > "$out/placeholders_extracted.rs"
grep -q '^fn extract_placeholders(' "$out/placeholders_extracted.rs"
