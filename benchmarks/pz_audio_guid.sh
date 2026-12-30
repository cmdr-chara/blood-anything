#!/bin/sh
# Extract Guid and its pure parser from pz-audio without display/error machinery.
set -eu
crates=$1
out=$2
{
    sed -n '/^pub struct Guid(/p' "$crates/pz-audio/src/reader.rs"
    sed -n '/^impl Guid {/,/^}/p' "$crates/pz-audio/src/reader.rs"
} > "$out/guid_parse_extracted.rs"
grep -q '^pub struct Guid' "$out/guid_parse_extracted.rs"
grep -q '^    pub fn parse' "$out/guid_parse_extracted.rs"
