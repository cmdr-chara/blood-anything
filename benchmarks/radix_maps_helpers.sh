#!/bin/sh
# Compare radix formatting, map updates and the PCG iterator of the generated
# TheAlgorithms package with the original modules.
# Usage: sh benchmarks/radix_maps_helpers.sh /path/to/benchclones /path/to/workdir /path/to/generated-Rust
set -eu
src=$1
probe=$2
package=$3
rm -rf "$probe"
mkdir -p "$probe/src" "$probe/package"
for module in bit_manipulation/twos_complement bit_manipulation/binary_shifts \
  conversions/octal_to_hexadecimal general/subarray_sum_equals_k \
  dynamic_programming/task_assignment compression/huffman_encoding \
  string/anagram string/isogram string/pangram math/random; do
  sed -E 's/^fn (build_frequency_map|char_count|count_letters|compute_letter_counts)/pub fn \1/' \
    "$src/Rust/src/$module.rs" > "$probe/src/$(basename "$module").rs"
done
cp benchmarks/radix_maps_oracle.rs "$probe/src/main.rs"
printf '[package]\nname = "radix-maps"\nversion = "0.1.0"\nedition = "2021"\n\n[workspace]\n' > "$probe/Cargo.toml"
cargo run --quiet --manifest-path "$probe/Cargo.toml" > "$probe/tests.blood"
cat "$package/port.blood" "$probe/tests.blood" > "$probe/package/port.blood"
cp "$package/package.blood" "$probe/package/"
(cd "$probe/package" && blood test port.blood)
