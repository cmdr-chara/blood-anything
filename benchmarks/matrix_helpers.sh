#!/bin/sh
# Run the Rust matrix oracle, then append the matching Blood tests to a
# generated TheAlgorithms/Rust package and execute them.
# Usage: sh benchmarks/matrix_helpers.sh /path/to/benchclones /path/to/workdir /path/to/generated-rust
set -eu
src=$1
probe=$2
package=$3
mkdir -p "$probe/src"
cp benchmarks/matrix_oracle.rs "$probe/src/main.rs"
cat > "$probe/Cargo.toml" <<CARGO
[package]
name = "matrix-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
the_algorithms_rust = { path = "$src/Rust" }
CARGO
cargo run --offline --quiet --manifest-path "$probe/Cargo.toml"

mkdir -p "$probe/package"
cp "$package/port.blood" "$probe/package/port.blood"
cp "$package/package.blood" "$probe/package/package.blood"
cat benchmarks/matrix_tests.append.blood >> "$probe/package/port.blood"
(cd "$probe/package" && blood test port.blood)
python3 benchmarks/body_test_coverage.py "$package/translation.json" "$probe/package/port.blood" benchmarks/matrix_coverage.txt

mkdir -p "$probe/panicpackage"
cp "$package/port.blood" "$probe/panicpackage/port.blood"
cp "$package/package.blood" "$probe/panicpackage/package.blood"
cat benchmarks/matrix_tests.append.blood >> "$probe/panicpackage/port.blood"
cat >> "$probe/panicpackage/port.blood" <<'BLOOD'
impl BaTrait_std_convert_From<u8> for i32 {
    fn from_T(move x: u8) -> i32 { x.to_i32() }
}

test "rectangular transpose panics" {
    let m = math__matrix_ops__Matrix_T__new<i32>(move [1i32, 2, 3, 4, 5, 6], 2, 3)
    let _ = math__matrix_ops__Matrix_T__transpose<i32>(m)
}

test "matrix scalar multiplication overflow" {
    let m = Matrix<u8> { data: [100u8], rows: 1u64, cols: 1u64 }
    let _ = u8_mul(3u8, m)
}

test "job zero deadline panics" {
    let _ = greedy__job_sequencing__Job_new<JobNameProbe>(move JobNameProbe { n: 5u64 }, 0u64, 1u64)
}
BLOOD
if (cd "$probe/panicpackage" && blood test 'rectangular transpose panics' --engine native --db ../transpose.db) > "$probe/transpose-panic.out" 2>&1; then
    echo "rectangular transpose did not trap" >&2
    exit 1
fi
grep -q 'blood trap: .*math__matrix_ops__Matrix_T__index' "$probe/transpose-panic.out"
grep -q 'executed=1 passed=0 failed=1' "$probe/transpose-panic.out"
set +e
(cd "$probe/panicpackage" && blood test 'matrix scalar multiplication overflow' --engine native) > "$probe/matrix-panic.out" 2>&1
panic_status=$?
set -e
if [ "$panic_status" -eq 0 ]; then
    echo "matrix scalar multiplication overflow did not trap" >&2
    exit 1
fi
grep -q 'blood trap:' "$probe/matrix-panic.out"
set +e
(cd "$probe/panicpackage" && blood test 'job zero deadline panics' --engine native) > "$probe/job-panic.out" 2>&1
job_panic_status=$?
set -e
if [ "$job_panic_status" -eq 0 ]; then
    echo "job zero deadline did not trap" >&2
    exit 1
fi
grep -q 'blood trap:' "$probe/job-panic.out"
