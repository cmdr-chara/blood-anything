#!/bin/sh
# Run the Rust oracle for generic iterator witnesses, then append the matching
# Blood witness tests to a generated itertools package and execute them.
# Usage: sh benchmarks/iterator_helpers.sh /path/to/benchclones /path/to/workdir /path/to/generated-itertools
set -eu
src=$1
probe=$2
package=$3
mkdir -p "$probe/src"
cp benchmarks/iterator_oracle.rs "$probe/src/main.rs"
cat > "$probe/Cargo.toml" <<CARGO
[package]
name = "iterator-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
itertools = { path = "$src/itertools" }
CARGO
cargo run --offline --quiet --manifest-path "$probe/Cargo.toml"
mkdir -p "$probe/package"
cp "$package/port.blood" "$probe/package/port.blood"
cp "$package/package.blood" "$probe/package/package.blood"
cat benchmarks/iterator_tests.append.blood >> "$probe/package/port.blood"
(cd "$probe/package" && blood test port.blood)
