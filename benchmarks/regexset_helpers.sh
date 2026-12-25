#!/bin/sh
# Run the RegexSet::matched_any oracle and execute the matching Blood bodies.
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
cargo run --offline --quiet --manifest-path "$probe/Cargo.toml"
mkdir -p "$probe/package"
cp "$package/port.blood" "$probe/package/port.blood"
cp "$package/package.blood" "$probe/package/package.blood"
cat benchmarks/regexset_tests.append.blood >> "$probe/package/port.blood"
(cd "$probe/package" && blood test port.blood)
