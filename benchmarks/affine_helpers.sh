#!/bin/sh
# Build and run the affine-generic oracle against pinned itertools/serde_json.
# Usage: sh benchmarks/affine_helpers.sh /path/to/benchclones /path/to/workdir [itertools|json] > affine-tests.blood
set -eu
src=$1
probe=$2
mkdir -p "$probe/src"
cp benchmarks/affine_oracle.rs "$probe/src/main.rs"
cat > "$probe/Cargo.toml" <<EOF
[package]
name = "affine-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
itertools = { path = "$src/itertools" }
serde_json = { path = "$src/json" }
EOF
# The lockfile pins serde below the yanked 1.0.229 in offline environments.
if [ -f benchmarks/affine_oracle.lock ]; then
    cp benchmarks/affine_oracle.lock "$probe/Cargo.lock"
fi
cargo run --offline --quiet --manifest-path "$probe/Cargo.toml" -- "${3:-}"
