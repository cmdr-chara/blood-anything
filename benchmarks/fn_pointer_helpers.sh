#!/bin/sh
# Compare the function-pointer bodies of the generated TheAlgorithms package
# with the original modules.
# Usage: sh benchmarks/fn_pointer_helpers.sh /path/to/benchclones /path/to/workdir /path/to/generated-Rust
set -eu
src=$1
probe=$2
package=$3
rm -rf "$probe"
mkdir -p "$probe/src" "$probe/package"
for module in math/area_under_curve math/newton_raphson \
  searching/ternary_search_min_max searching/ternary_search_min_max_recursive \
  data_structures/heap; do
  sed -E 's/^    fn (parent_idx|children_present|left_child_idx|right_child_idx)/    pub fn \1/' \
    "$src/Rust/src/$module.rs" > "$probe/src/$(basename "$module").rs"
done
cp benchmarks/fn_pointer_oracle.rs "$probe/src/main.rs"
printf '[package]\nname = "fn-pointers"\nversion = "0.1.0"\nedition = "2021"\n\n[workspace]\n' > "$probe/Cargo.toml"
cargo run --quiet --manifest-path "$probe/Cargo.toml" > "$probe/tests.blood"
cat "$package/port.blood" "$probe/tests.blood" > "$probe/package/port.blood"
cp "$package/package.blood" "$probe/package/"
(cd "$probe/package" && blood test port.blood)
