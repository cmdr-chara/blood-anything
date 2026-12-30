#!/bin/sh
# Extract the private pure text comparison and font-block parser exercised by
# pz_text_case.rs. The oracle supplies their public crate dependencies.
set -eu
crates=$1
out=$2
{
    sed -n '/^fn upper(/,/^}/p; /^fn lower(/,/^}/p; /^pub(crate) fn equals_ignore_case(/,/^}/p' "$crates/pz-text/src/translator.rs"
    sed -n '/^fn fonts_from_string(/,/^}/p; /^fn is_blank(/,/^}/p' "$crates/pz-text/src/text_manager.rs"
} > "$out/text_case_extracted.rs"
grep -q '^pub(crate) fn equals_ignore_case(' "$out/text_case_extracted.rs"
grep -q '^fn fonts_from_string(' "$out/text_case_extracted.rs"
