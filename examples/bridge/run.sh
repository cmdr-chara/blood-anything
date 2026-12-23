#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
ba=../../skills/blood-anything/scripts/ba.py
if [[ ! -e generated ]]; then
    python3 "$ba" bridge math.blood generated
else
    cmp math.blood generated/port.blood
fi
python3 "$ba" bridge generated --build
rustc --edition 2024 host.rs -L generated -o generated/rust-host
cc host.c generated/libba_bridge.a -lm -o generated/c-host
./generated/rust-host
./generated/c-host
python3 host.py
echo "PASS Rust, C and Python hosts"
