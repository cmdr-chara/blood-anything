#!/bin/sh
# Extract the private NumberMap value container so its take_for_gc ownership
# behavior can be populated by the Rust oracle.
set -eu
crates=$1
out=$2
{
    sed -n '/^#\[derive(Default)\]$/p' "$crates/pz-core/src/pool_statistics.rs" | head -1
    sed -n '/^pub struct NumberMap {/,/^}/p; /^impl NumberMap {/,/^}/p' "$crates/pz-core/src/pool_statistics.rs"
} > "$out/number_map_extracted.rs"
grep -q '^pub struct NumberMap {' "$out/number_map_extracted.rs"
grep -q '^#\[derive(Default)\]' "$out/number_map_extracted.rs"
