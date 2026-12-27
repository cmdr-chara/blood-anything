#!/bin/sh
# Extract the private pinned measurement helpers used by pz_font_metrics.rs.
# Extraction happens in the oracle source directory so the repository does
# not carry another copy of the external workspace sources.
set -eu
crates=$1
out=$2

if git -C "$crates/.." rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    test "$(git -C "$crates/.." rev-parse HEAD)" = 1049195dbbef05fd72a2dead13ce44478d17441f
fi

font=$crates/pz-text/src/font.rs
text_manager=$crates/pz-text/src/text_manager.rs

{
    cat <<'RS'
use pz_text::{AngelCodeFont, CharDef, TextManager, UIFont};

RS
    sed -n '/^    fn char_def/,/^    }/p' "$font" \
        | sed 's/^    fn char_def(&self/pub fn font_char_def(font: \&AngelCodeFont/' \
        | sed 's/self\./font./g'
    echo
    sed -n '/^    fn measure_x16/,/^    }/p' "$text_manager" \
        | sed 's/^    fn measure_x16(&self/pub fn manager_measure_x16(manager: \&TextManager/' \
        | sed 's/self\./manager./g'
} > "$out/font_metrics_extracted.rs"

grep -q '^pub fn font_char_def' "$out/font_metrics_extracted.rs"
grep -q '^pub fn manager_measure_x16' "$out/font_metrics_extracted.rs"
grep -q 'font.chars.get(id as usize).and_then(Option::as_ref)' "$out/font_metrics_extracted.rs"
grep -q 'manager.get_font_from_enum(font)' "$out/font_metrics_extracted.rs"
