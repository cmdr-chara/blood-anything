#!/bin/sh
# Extract the pinned Input definition and impl used by the controller oracle.
set -eu
crates=$1
out=$2
test "$(git -C "$crates/.." rev-parse HEAD)" = 1049195dbbef05fd72a2dead13ce44478d17441f
src="$crates/pz-input/src/controller.rs"
awk '$0 == "pub struct Input {" && capture == 0 { print previous; capture = 1 } capture { print; if ($0 == "}") exit; next } { previous = $0 }' "$src" > "$out/controller_input_struct_extracted.rs"
sed -n '/^impl Input {/,/^}/p' "$src" > "$out/controller_input_impl_extracted.rs"
grep -q '^#\[derive(Clone, Debug, Default)\]$' "$out/controller_input_struct_extracted.rs"
grep -q '^pub struct Input {$' "$out/controller_input_struct_extracted.rs"
grep -q '^impl Input {$' "$out/controller_input_impl_extracted.rs"
grep -q '^}$' "$out/controller_input_impl_extracted.rs"
