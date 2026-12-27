#!/bin/sh
# Extract the private pinned popman file-name methods for pz_file_names.rs.
set -eu
crates=$1
out=$2

if git -C "$crates/.." rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    test "$(git -C "$crates/.." rev-parse HEAD)" = 1049195dbbef05fd72a2dead13ce44478d17441f
fi

mcd=$crates/pz-popman/src/native/mcd.rs
popman=$crates/pz-popman/src/native/popman.rs
{
    cat <<'RS'
use pz_popman::native::mcd::McdCell;
use pz_popman::native::popman::Native;
use pz_popman::native::GameState;
use std::path::PathBuf;

type CellIdx = usize;

trait OracleMcdFileName {
    fn file_name(&self, gs: &GameState) -> PathBuf;
}

impl OracleMcdFileName for McdCell {
RS
    sed -n '/^    fn file_name(&self, gs: &GameState) -> PathBuf {/,/^    }/p' "$mcd"
    cat <<'RS'
}

trait OracleNativeFileNames {
    fn zpop_file(&self, name: &str) -> PathBuf;
    fn cell_file(&self, c: CellIdx) -> PathBuf;
}

impl OracleNativeFileNames for Native {
RS
    sed -n '/^    fn zpop_file(&self, name: &str) -> PathBuf {/,/^    }/p' "$popman"
    echo
    sed -n '/^    fn cell_file(&self, c: CellIdx) -> PathBuf {/,/^    }/p' "$popman"
    cat <<'RS'
}

pub fn mcd_file_name(cell: &McdCell, gs: &GameState) -> PathBuf {
    cell.file_name(gs)
}

pub fn native_zpop_file(native: &Native, name: &str) -> PathBuf {
    native.zpop_file(name)
}

pub fn native_cell_file(native: &Native, c: CellIdx) -> PathBuf {
    native.cell_file(c)
}
RS
} > "$out/pz_file_names_extracted.rs"

grep -q '^    fn file_name(&self, gs: &GameState) -> PathBuf {' "$out/pz_file_names_extracted.rs"
grep -q '^    fn zpop_file(&self, name: &str) -> PathBuf {' "$out/pz_file_names_extracted.rs"
grep -q '^    fn cell_file(&self, c: CellIdx) -> PathBuf {' "$out/pz_file_names_extracted.rs"
grep -q '^pub fn mcd_file_name' "$out/pz_file_names_extracted.rs"
