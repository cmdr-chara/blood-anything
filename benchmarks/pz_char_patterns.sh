#!/bin/sh
# Extract private character/entity helpers unchanged from the pinned pz-rs checkout.
set -eu
crates=$1
out=$2
sed -n '/^fn decode_entities/,/^}/p' "$crates/pz-anim/src/xml.rs" > "$out/decode_entities_extracted.rs"
grep -q '^fn decode_entities' "$out/decode_entities_extracted.rs"
grep -q 'char::from_u32' "$out/decode_entities_extracted.rs"
sed '/^\/\/!/d' "$crates/pz-anim/src/xml.rs" > "$out/char_xml.rs"
grep -q '^struct Parser' "$out/char_xml.rs"
sed -n '/^    fn unescape/,/^    }/p' "$crates/pz-input/src/bindings.rs" > "$out/unescape_extracted.rs"
grep -q 'fn unescape' "$out/unescape_extracted.rs"
grep -q 'starts_with("#x")' "$out/unescape_extracted.rs"
sed -n '/^pub(crate) fn exception_message/,/^}/p' "$crates/pz-scripts/src/objects/items/mod.rs" > "$out/exception_message_extracted.rs"
grep -q 'fn exception_message' "$out/exception_message_extracted.rs"
grep -q 'split_once' "$out/exception_message_extracted.rs"
