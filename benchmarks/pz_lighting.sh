#!/bin/sh
# Copy the pinned pz-lighting crate into the oracle as a nested module.
# Usage: pz_lighting.sh <pz-rs crates directory> <oracle src directory>
set -eu
crates=$1
dst=$2/pz_lighting_proof
src=$crates/pz-lighting/src
mkdir -p "$dst/jni"
rewrite='s/crate::/crate::pz_lighting_proof::lighting_copy::/g'
sed -e 's/^mod /pub mod /' -e "$rewrite" "$src/lib.rs" > "$dst/lighting_copy.rs"
for f in color.rs lights.rs model.rs results.rs session.rs state.rs sun.rs torch.rs vision.rs world.rs; do
    sed "$rewrite" "$src/$f" > "$dst/$f"
done
for f in chunk.rs cone.rs decode.rs driver.rs input.rs lights.rs mod.rs natives.rs vision.rs; do
    sed "$rewrite" "$src/jni/$f" > "$dst/jni/$f"
done
cat >> "$dst/session.rs" <<'RS'

impl LightingSession {
    pub(crate) fn oracle_vis_bit(&self, p: i32, x: i32, y: i32, z: i32, bit: u8) -> Result<bool, LightingError> {
        self.vis_bit(p, x, y, z, bit)
    }

    pub(crate) fn oracle_current(&self) -> Option<usize> {
        self.current
    }

    pub(crate) fn oracle_state(&self, player: usize) -> Option<&LightingState> {
        self.states[player].as_deref()
    }

    pub(crate) fn oracle_put_state(&mut self, player: usize, state: LightingState) {
        self.states[player] = Some(Box::new(state));
    }
}
RS
