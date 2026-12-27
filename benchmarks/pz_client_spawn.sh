#!/bin/sh
# Extract the private pure spawn-coordinate parser exercised by pz_client_spawn.rs.
set -eu
crates=$1
out=$2
sed -n '/^fn parse_spawn(/,/^}/p' "$crates/pz-client/src/main.rs" > "$out/parse_spawn_extracted.rs"
grep -q '^fn parse_spawn(' "$out/parse_spawn_extracted.rs"
