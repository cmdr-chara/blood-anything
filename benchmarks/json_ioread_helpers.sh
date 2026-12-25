#!/bin/sh
# Run the serde_json IoRead constructor oracle, then append the matching Blood
# witness test to a generated serde_json package and execute it.
# Usage: sh benchmarks/json_ioread_helpers.sh /path/to/benchclones /path/to/workdir /path/to/generated-json
set -eu
src=$1
probe=$2
package=$3
mkdir -p "$probe/src"
cp benchmarks/json_ioread_oracle.rs "$probe/src/main.rs"
cat > "$probe/Cargo.toml" <<CARGO
[package]
name = "json-ioread-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
serde_json = { path = "$src/json" }
serde_core = { version = "=1.0.230", default-features = false }
CARGO
cargo run --quiet --manifest-path "$probe/Cargo.toml"

mkdir -p "$probe/package"
cp "$package/port.blood" "$probe/package/port.blood"
cp "$package/package.blood" "$probe/package/package.blood"
cat benchmarks/json_ioread_tests.append.blood >> "$probe/package/port.blood"
(cd "$probe/package" && blood test port.blood)
