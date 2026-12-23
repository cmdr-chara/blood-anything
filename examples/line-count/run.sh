#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
ba=../../skills/blood-anything/scripts/ba.py
rustc -O original.rs -o original
(cd port && blood check && blood build --release -o ../candidate)
if [[ ! -d .blood-anything ]]; then
  python3 "$ba" init .
  cp plan.json .blood-anything/plan.json
fi
cmp plan.json .blood-anything/plan.json
if [[ ! -f .blood-anything/line-count.record.json ]]; then
  python3 "$ba" record .
fi
python3 "$ba" diff .
python3 "$ba" bench . --runs 10
python3 "$ba" gate .
