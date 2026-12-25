#!/bin/sh
# Run the Rust image-buffer oracle, append the matching Blood tests to a
# generated image package, execute them, and verify constructor coverage.
set -eu
src=$1
probe=$2
package=$3
mkdir -p "$probe/src"
cp benchmarks/image_buffer_oracle.rs "$probe/src/main.rs"
cat > "$probe/Cargo.toml" <<CARGO
[package]
name = "image-buffer-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
image = { path = "$src/image" }
CARGO
cp "$src/image/Cargo.lock" "$probe/Cargo.lock"
cargo run --offline --quiet --manifest-path "$probe/Cargo.toml"

mkdir -p "$probe/package"
cp "$package/port.blood" "$probe/package/port.blood"
cp "$package/package.blood" "$probe/package/package.blood"
cat benchmarks/image_buffer_tests.append.blood >> "$probe/package/port.blood"
(cd "$probe/package" && blood test port.blood)
python3 benchmarks/body_test_coverage.py "$package/translation.json" "$probe/package/port.blood" benchmarks/image_buffer_coverage.txt

mkdir -p "$probe/panicpackage"
cp "$package/port.blood" "$probe/panicpackage/port.blood"
cp "$package/package.blood" "$probe/panicpackage/package.blood"
cat benchmarks/image_buffer_panic_tests.append.blood >> "$probe/panicpackage/port.blood"
set +e
(cd "$probe/panicpackage" && blood test 'image buffer new length overflow panics' --engine native) > "$probe/image-buffer-panic.out" 2>&1
panic_status=$?
set -e
if [ "$panic_status" -eq 0 ]; then
    echo "image buffer length overflow did not trap" >&2
    exit 1
fi
grep -q 'blood trap:' "$probe/image-buffer-panic.out"
