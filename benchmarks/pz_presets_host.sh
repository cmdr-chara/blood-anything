#!/bin/sh
# From the repository root, after workspace translation:
# BLOOD_NO_VERDICT_CACHE=1 sh benchmarks/pz_presets_host.sh ../pz-rs pz-port
set -eu
workspace=$(realpath "$1")
probe=$(mktemp -d)
trap 'rm -rf "$probe"' EXIT
mkdir "$probe/src"
cp benchmarks/pz_presets_host.rs "$probe/src/main.rs"
cat > "$probe/Cargo.toml" <<EOF
[package]
name = "preset-alias"
version = "0.1.0"
edition = "2024"
[dependencies]
pz-inventory = { path = "$workspace/crates/pz-inventory" }
EOF

# Add the scalar ABI to a disposable copy of the generated package.
cp -R "$2" "$probe/port"
sed 's/symbols: \[/symbols: ["ba_set_max", /' "$2/package.blood" > "$probe/port/package.blood"
cat > "$probe/port/preset_bridge.blood" <<'EOF'
namespace ba_pz_inventory

@export("ba_set_max")
pub fn ba_set_max(acquired: i32, old: i32, next: i32) -> i32 {
    let slot: Option<DevicePresetsView> = .None
    if acquired != 0 {
        slot = .Some(DevicePresetsView { max_presets: old })
    }
    device__DevicePresetsRef_set_max_presets(mut slot, next)
    device__DevicePresetsRef_max_presets(slot)
}
EOF
(
    cd "$probe/port"
    blood build ba_pz_inventory --db "$probe/ffi.db" --release --emit staticlib -o "$probe/libpreset.a"
)
RUSTFLAGS="-L native=$probe" cargo +nightly-2026-10-01 run --quiet --manifest-path "$probe/Cargo.toml"
