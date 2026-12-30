#!/bin/sh
set -eu
crates=$1
out=$2
test "$(git -C "$crates/.." rev-parse HEAD)" = 1049195dbbef05fd72a2dead13ce44478d17441f

extract_derived_enum() {
    file=$1
    name=$2
    target=$3
    awk -v start="enum ${name} {" '
        $0 == start && capture == 0 { print previous; capture = 1 }
        capture { print; if ($0 == "}") exit; next }
        { previous = $0 }
    ' "$file" > "$target"
    grep -q "^enum ${name} {" "$target"
}

appearance="$crates/pz-lua-api/src/bind_appearance.rs"
climate="$crates/pz-lua-api/src/bind_climate.rs"

extract_derived_enum "$appearance" Key "$out/appearance_key_extracted.rs"
sed -n '/^pub struct AppearanceObject {/,/^}/p' "$appearance" > "$out/appearance_object_extracted.rs"
grep -q '^pub struct AppearanceObject {' "$out/appearance_object_extracted.rs"
sed -n '/^impl LuaObject for AppearanceObject {/,/^}/p' "$appearance" > "$out/appearance_impl_extracted.rs"
grep -q 'fn class_name' "$out/appearance_impl_extracted.rs"
grep -q 'fn as_any' "$out/appearance_impl_extracted.rs"

extract_derived_enum "$climate" Front "$out/climate_front_extracted.rs"
extract_derived_enum "$climate" SeasonRef "$out/climate_season_ref_extracted.rs"
extract_derived_enum "$climate" Obj "$out/climate_obj_extracted.rs"
grep '^struct ClimateObject(Obj);$' "$climate" > "$out/climate_object_extracted.rs"
sed -n '/^impl LuaObject for ClimateObject {/,/^}/p' "$climate" > "$out/climate_impl_extracted.rs"
grep -q 'fn class_name' "$out/climate_impl_extracted.rs"
grep -q 'fn as_any' "$out/climate_impl_extracted.rs"
