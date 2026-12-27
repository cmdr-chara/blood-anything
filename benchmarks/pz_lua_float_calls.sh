#!/bin/sh
# Extract the private pinned Lua float-call helpers used by
# pz_lua_float_calls.rs. Extraction keeps the exact pinned bodies and only
# adjusts visibility, names and imports so they compile outside their module.
set -eu
crates=$1
out=$2

if git -C "$crates/.." rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    test "$(git -C "$crates/.." rev-parse HEAD)" = 1049195dbbef05fd72a2dead13ce44478d17441f
fi

tooltip=$crates/pz-lua-api/src/item_tooltip/mod.rs
components=$crates/pz-lua-api/src/item_tooltip/components.rs
target=$out/lua_float_calls_extracted.rs

{
    cat <<'EOF'
use pz_entity::components::attributes::AttributeValue;
use pz_ui::tooltip::java_float_to_string;

EOF
    sed -n '/^pub(crate) fn fstr/,/^}/p' "$tooltip"
    echo
    sed -n '/^fn string_value/,/^}/p' "$components"
} | sed \
    -e 's/^pub(crate) fn fstr/pub fn fstr_oracle/' \
    -e 's/^fn string_value/pub fn string_value_oracle/' \
    -e 's/super::fstr/fstr_oracle/g' \
    > "$target"

grep -q '^pub fn fstr_oracle' "$target"
grep -q '^pub fn string_value_oracle' "$target"
grep -q 'java_float_to_string(v)' "$target"
grep -q 'fstr_oracle(\*f)' "$target"
