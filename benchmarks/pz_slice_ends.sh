#!/bin/sh
# Extract private methods and their data types from the measured checkout.
set -eu
crates=$1
out=$2
gpu=$crates/pz-gpu/src

for pkg in radio characters; do
    case $pkg in
        radio) xml=$crates/pz-radio/src/xml.rs ;;
        characters) xml=$crates/pz-characters/src/population/xml.rs ;;
    esac
    sed -n '/^pub struct Element {/,/^}/p; /^pub enum Node {/,/^}/p; /^fn close(/,/^}/p' "$xml" > "$out/$pkg.rs"
done

{
    sed -n '/^pub enum Program {/,/^}/p; /^pub struct GlState {/,/^}/p; /^impl Default for GlState {/,/^}/p; /^pub struct PipeKey {/,/^}/p; /^pub enum TargetKind {/,/^}/p' "$gpu/state.rs"
    echo 'impl GlState {'
    sed -n '/^    pub fn scissor_box(/,/^    }/p; /^    fn mask_bits(/,/^    }/p; /^    pub fn pipe_key(/,/^    }/p' "$gpu/state.rs"
    echo '}'
    for module in vehicle model outline vispoly; do
        echo "mod $module { use super::*;"
        sed -n '/^pub struct VehicleKey {/,/^}/p; /^pub struct ModelKey {/,/^}/p; /^pub enum Op {/,/^}/p; /^pub enum SpriteSource {/,/^}/p' "$gpu/$module.rs"
        echo '}'
    done
    echo '#[derive(Clone, Copy, PartialEq)]'
    sed -n '/^enum PassTarget {/,/^}/p' "$gpu/lib.rs"
    sed -n '/^enum Tex2 {/,/^}/p; /^struct PassDesc {/,/^}/p; /^struct Batch {/,/^}/p' "$gpu/lib.rs"
    echo 'impl FrameBuilder {'
    sed -n '/^    fn push_vehicle(/,/^    }/p; /^    fn push_model(/,/^    }/p; /^    fn push_outline(/,/^    }/p; /^    fn push_vision(/,/^    }/p' "$gpu/lib.rs"
    echo '}'
} > "$out/frame.rs"
