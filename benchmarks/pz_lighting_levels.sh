#!/bin/sh
# Extract the private pinned lighting level helpers used by
# pz_lighting_levels.rs. Extraction happens in the oracle source directory so
# the repository does not carry another copy of the external workspace source.
set -eu
crates=$1
out=$2

if git -C "$crates/.." rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    test "$(git -C "$crates/.." rev-parse HEAD)" = 1049195dbbef05fd72a2dead13ce44478d17441f
fi

world=$crates/pz-lighting/src/world.rs
session=$crates/pz-lighting/src/session.rs

{
    sed -n '/^pub(crate) type SqId/,/^$/p' "$world" | sed '/^$/q'
    echo
    sed -n '/^pub(crate) type ChunkLevel/,/^$/p' "$world" | sed '/^$/q'
    echo
    sed -n '/^pub(crate) struct Chunk {/,/^}/p' "$world"
    echo
    sed -n '/^impl Chunk {/,/^}/p' "$world"
    echo
    sed -n '/^fn set_min_max_level/,/^}/p' "$session" \
        | sed 's/^fn set_min_max_level/pub fn set_min_max_level_oracle/'
    echo
} > "$out/lighting_levels_extracted.rs"

grep -q '^pub(crate) type SqId' "$out/lighting_levels_extracted.rs"
grep -q '^pub(crate) struct Chunk' "$out/lighting_levels_extracted.rs"
grep -q '^impl Chunk' "$out/lighting_levels_extracted.rs"
grep -q '^pub fn set_min_max_level_oracle' "$out/lighting_levels_extracted.rs"
grep -q 'freed.extend(chunk.level(z).unwrap().iter().flatten().copied());' "$out/lighting_levels_extracted.rs"
