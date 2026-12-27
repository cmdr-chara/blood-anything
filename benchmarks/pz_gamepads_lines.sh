#!/bin/sh
# Extract the private gamecontrollerdb filtering helper unchanged from the
# pinned pz-rs checkout. The oracle drives it with real std::fs reads.
set -eu
crates=$1
out=$2
sed -n '/^fn read_db/,/^}/p' "$crates/pz-input/src/gamepads.rs" > "$out/read_db_extracted.rs"
grep -q '^fn read_db' "$out/read_db_extracted.rs"
grep -q 'text.lines().filter' "$out/read_db_extracted.rs"
