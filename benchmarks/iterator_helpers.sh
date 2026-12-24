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

# TupleCombination overflow is reachable only through the crate-private,
# unfused constructor. Compile the original sources as one test crate so the
# probe is inside the same crate and can name that constructor.
rm -rf "$probe/itertools-private-src"
cp -a "$src/itertools/src" "$probe/itertools-private-src"
cat >> "$probe/itertools-private-src/lib.rs" <<'RS'

#[cfg(test)]
mod tuple_private_probe {
    use crate::adaptors::Tuple2Combination;

    #[derive(Clone, Copy, Debug)]
    struct HugeCountProbe;
    impl Iterator for HugeCountProbe {
        type Item = i32;
        fn next(&mut self) -> Option<i32> { None }
        fn count(self) -> usize { usize::MAX }
    }

    #[test]
    fn tuple_count_overflow_panics() {
        let result = std::panic::catch_unwind(|| {
            let tc: Tuple2Combination<HugeCountProbe> = Tuple2Combination::from(HugeCountProbe);
            tc.count()
        });
        assert!(result.is_err());
    }
}
RS
either_rlib=$(find "$probe/target/debug" -name 'libeither-*.rlib' | head -n 1)
rustc --edition 2021 --test "$probe/itertools-private-src/lib.rs" \
    --extern either="$either_rlib" \
    --cfg 'feature="use_std"' --cfg 'feature="use_alloc"' \
    -o "$probe/itertools-private-test"
"$probe/itertools-private-test" tuple_count_overflow_panics --quiet

mkdir -p "$probe/package"
cp "$package/port.blood" "$probe/package/port.blood"
cp "$package/package.blood" "$probe/package/package.blood"
cat benchmarks/iterator_tests.append.blood >> "$probe/package/port.blood"
(cd "$probe/package" && blood test port.blood)

mkdir -p "$probe/panicpackage"
cp "$package/port.blood" "$probe/panicpackage/port.blood"
cp "$package/package.blood" "$probe/panicpackage/package.blood"
cat benchmarks/iterator_panic_tests.append.blood >> "$probe/panicpackage/port.blood"
set +e
(cd "$probe/panicpackage" && blood test 'tuple count overflow' --engine native) > "$probe/tuple-panic.out" 2>&1
panic_status=$?
set -e
if [ "$panic_status" -eq 0 ]; then
    echo "tuple count overflow did not trap" >&2
    exit 1
fi
grep -q 'blood trap:' "$probe/tuple-panic.out"
