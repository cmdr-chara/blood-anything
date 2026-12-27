#!/bin/sh
set -eu
crates=$1
out=$2
test "$(git -C "$crates/.." rev-parse HEAD)" = 1049195dbbef05fd72a2dead13ce44478d17441f

# Compile the original types in the probe module to initialize private fields.
sed '/^\/\/!/d' "$crates/pz-worldgen/src/pzby.rs" > "$out/pzby_extracted.rs"
sed -n '/^struct Overlap {/,/^}/p; /^impl Overlap {/,/^}/p' \
    "$crates/pz-worldgen/src/basements.rs" > "$out/overlap_extracted.rs"
grep -q 'fn check(&self, h: &PzbyHeader' "$out/overlap_extracted.rs"

# Keep the struct, its derives, constructor and predicate.
awk '
    /^pub struct PendingRender {/ { print previous; copy = 1 }
    copy { print }
    /^    pub fn has_rebuilds/ { predicate = 1 }
    predicate && /^    }/ { print "}"; exit }
    { previous = $0 }
' "$crates/pz-world-render/src/invalidate.rs" > "$out/pending_render_extracted.rs"
grep -q 'pub fn has_rebuilds' "$out/pending_render_extracted.rs"
lib=$crates/pz-gpu/src/lib.rs
state=$crates/pz-gpu/src/state.rs

{
    sed -n '/^\/\/\/ Render target kinds/,/^}/p' "$state"
    echo
    sed -n '/^\/\/\/ Where a pass draws\./,/^}/p' "$lib" | sed 's/^enum PassTarget/pub enum PassTarget/'
    echo
    sed -n '/^impl PassTarget {/,/^}/p' "$lib"
    cat <<'RS'

pub fn kind_probe(target: PassTarget) -> TargetKind {
    target.kind()
}
RS
} > "$out/pass_target_extracted.rs"

grep -q '^pub enum TargetKind' "$out/pass_target_extracted.rs"
grep -q '^pub enum PassTarget' "$out/pass_target_extracted.rs"
grep -q '^impl PassTarget' "$out/pass_target_extracted.rs"
grep -q 'PassTarget::Sky(..)' "$out/pass_target_extracted.rs"

# Extract CameraFrame with its derives so the probe can call its private selector.
awk '
    /^pub struct CameraFrame \{/ { print previous; copy = 1 }
    /^impl CameraFrame \{/ { copy = 1 }
    copy { print }
    /^}/ { copy = 0 }
    { previous = $0 }
' "$crates/pz-world-render/src/hud_camera.rs" > "$out/camera_frame_extracted.rs"
grep -q 'fn camera(&self, player: usize)' "$out/camera_frame_extracted.rs"

# Extract the private default-skeleton builder on the public RagdollBuilder
# state. The extracted type is renamed only so the probe crate can give it the
# private inherent method; fields and the method body are byte-for-byte source.
builder=$crates/pz-bullet/src/pz/ragdoll_builder.rs
{
    awk '
        /^pub struct RagdollBuilder \{/ { copy = 1 }
        copy { print }
        copy && /^}/ { exit }
    ' "$builder" | sed 's/pub struct RagdollBuilder/pub struct ExtractedRagdollBuilder/'
    echo
    echo 'impl ExtractedRagdollBuilder {'
    awk '
        /^    fn create_default_skeleton\(&mut self, n: usize\) \{/ { copy = 1 }
        copy { print }
        copy && /^    \}/ { exit }
    ' "$builder"
    echo '}'
} > "$out/pose_extracted.rs"
grep -q 'pub struct ExtractedRagdollBuilder' "$out/pose_extracted.rs"
grep -q 'fn create_default_skeleton(&mut self, n: usize)' "$out/pose_extracted.rs"

sed -n '/^fn split_lines(/,/^}/p' "$crates/pz-lua-api/src/bind_misc.rs" > "$out/split_lines_extracted.rs"
grep -q '^fn split_lines(' "$out/split_lines_extracted.rs"
# Extract the private float caller verbatim. It is package-private because
# joypad configuration files use Java's String.valueOf(float) spelling.
awk '
    /^fn java_float\(v: f32\) -> String \{/ { copy = 1 }
    copy { print }
    copy && /^}/ { exit }
' "$crates/pz-input/src/controller.rs" > "$out/input_java_float_extracted.rs"
grep -q '^fn java_float(v: f32)' "$out/input_java_float_extracted.rs"
