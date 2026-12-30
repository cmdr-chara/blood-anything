#!/bin/sh
# Extract private Option-callback callers and helpers unchanged from the pinned pz-rs checkout.
set -eu
crates=$1
out=$2
sed -n '/^fn trim_trailing_empty/,/^}/p' "$crates/pz-text/src/text_manager.rs" > "$out/trim_trailing_empty_extracted.rs"
grep -q '^fn trim_trailing_empty' "$out/trim_trailing_empty_extracted.rs"
grep -q 'v.pop();' "$out/trim_trailing_empty_extracted.rs"
sed -n '/^fn java_split_newlines/,/^}/p' "$crates/pz-text/src/text_manager.rs" > "$out/java_split_newlines_extracted.rs"
grep -q '^fn java_split_newlines' "$out/java_split_newlines_extracted.rs"
grep -q 'trim_trailing_empty(out)' "$out/java_split_newlines_extracted.rs"
sed -n '/^fn nfe/,/^}/p;/^fn int(/,/^}/p' "$crates/pz-world/src/cell_loader.rs" > "$out/cell_int_extracted.rs"
grep -q '^fn int(' "$out/cell_int_extracted.rs"
grep -q 'and_then(parse_int)' "$out/cell_int_extracted.rs"
{ echo 'impl RagdollBuilderReplica {'; sed -n '/^    fn skeleton_hierarchy/,/^    }/p' "$crates/pz-ragdoll/src/builder.rs"; echo '}'; } > "$out/ragdoll_hierarchy_method_extracted.rs"
grep -q '^    fn skeleton_hierarchy' "$out/ragdoll_hierarchy_method_extracted.rs"
grep -q 'parent_skeleton_bone_index' "$out/ragdoll_hierarchy_method_extracted.rs"
{ echo 'impl AnimTransitionReplica {'; sed -n '/^    pub fn has_anim/,/^    }/p' "$crates/pz-anim/src/animset.rs"; echo '}'; } > "$out/has_anim_method_extracted.rs"
grep -q '^    pub fn has_anim' "$out/has_anim_method_extracted.rs"
grep -q 'is_none_or' "$out/has_anim_method_extracted.rs"
{ echo 'impl MoodlesReplica {'; sed -n '/^    pub fn moodle(/,/^    }/p;/^    fn npe/,/^    }/p;/^    pub fn moodle_level(/,/^    }/p;/^    pub fn is_max_moodle_level/,/^    }/p' "$crates/pz-characters/src/character/moodles.rs"; echo '}'; } > "$out/moodle_methods_extracted.rs"
grep -q '^    pub fn moodle_level' "$out/moodle_methods_extracted.rs"
grep -q '^    pub fn is_max_moodle_level' "$out/moodle_methods_extracted.rs"
{ echo 'impl MoodleReplica {'; sed -n '/^    pub fn level/,/^    }/p' "$crates/pz-characters/src/character/moodles.rs"; echo '}'; } > "$out/moodle_level_method_extracted.rs"
grep -q '^    pub fn level' "$out/moodle_level_method_extracted.rs"
