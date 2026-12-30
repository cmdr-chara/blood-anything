#!/bin/sh
# Compare RegexSet results and iterator Debug snapshots with Rust.
# Usage: sh benchmarks/regexset_helpers.sh /path/to/benchclones /path/to/workdir /path/to/generated-regex
set -eu
src=$1
probe=$2
package=$3
mkdir -p "$probe/src"
cp benchmarks/regexset_oracle.rs "$probe/src/main.rs"
cat > "$probe/Cargo.toml" <<CARGO
[package]
name = "regexset-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
regex = { path = "$src/regex" }
CARGO
cargo run --offline --quiet --manifest-path "$probe/Cargo.toml" > "$probe/iterators.blood"
mkdir -p "$probe/package"
cp "$package/port.blood" "$probe/package/port.blood"
cp "$package/package.blood" "$probe/package/package.blood"
cat benchmarks/regexset_tests.append.blood >> "$probe/package/port.blood"
cat "$probe/iterators.blood" >> "$probe/package/port.blood"
db=$(mktemp -d)
trap 'rm -rf "$db"' EXIT
export BLOOD_NO_VERDICT_CACHE=1
cd "$probe/package"
blood check --json --all-errors --db "$db/check"
blood test --engine native --json --db "$db/test"
