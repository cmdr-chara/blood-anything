#!/bin/sh
# Extract private character/entity helpers unchanged from the pinned pz-rs checkout.
set -eu
crates=$1
out=$2
mkdir -p "$out/xml_probe"
cp benchmarks/pz_char_patterns.rs "$out/xml_probe/"
out="$out/xml_probe"
sed -n '/^    fn unescape/,/^    }/p' "$crates/pz-input/src/bindings.rs" > "$out/unescape_extracted.rs"
grep -q 'fn unescape' "$out/unescape_extracted.rs"
grep -q 'starts_with("#x")' "$out/unescape_extracted.rs"
sed -n '/^pub(crate) fn exception_message/,/^}/p' "$crates/pz-scripts/src/objects/items/mod.rs" > "$out/exception_message_extracted.rs"
grep -q 'fn exception_message' "$out/exception_message_extracted.rs"
grep -q 'split_once' "$out/exception_message_extracted.rs"
