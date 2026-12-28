import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = '[package]\nname = "{}"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n'

DEP = r'''
use std::ops::Deref;

pub trait Pix: Copy {
    type Subpixel: Copy;
    const CHANNELS: u8;
    fn from_slice(slice: &[Self::Subpixel]) -> &Self;
}


#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct StableBand<T>(pub [T; 1]);
impl<T: Copy> Pix for StableBand<T> {
    type Subpixel = T;
    const CHANNELS: u8 = 1;
    fn from_slice(slice: &[T]) -> &Self {
        let same = slice.len() == 1;
        assert!(same);
        unsafe { &*(slice.as_ptr() as *const Self) }
    }
}

#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct ChangedBand<T>(pub [T; 1]);
impl<T: Copy> Pix for ChangedBand<T> {
    type Subpixel = T;
    const CHANNELS: u8 = 1;
    fn from_slice(slice: &[T]) -> &Self {
        let same = slice.len() == 1;
        let mut current = slice;
        current = &slice[1..];
        assert!(same);
        unsafe { &*(current.as_ptr() as *const Self) }
    }
}

#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct MultiCastBand<T>(pub [T; 1]);
impl<T: Copy> Pix for MultiCastBand<T> {
    type Subpixel = T;
    const CHANNELS: u8 = 1;
    fn from_slice(slice: &[T]) -> &Self {
        assert_eq!(slice.len(), 1);
        unsafe {
            let erased = slice.as_ptr() as *const ();
            &*(erased as *const Self)
        }
    }
}

#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct TupleBand<T>(pub [T; 1]);
impl<T: Copy> Pix for TupleBand<T> {
    type Subpixel = T;
    const CHANNELS: u8 = 1;
    fn from_slice(slice: &[T]) -> &Self {
        let same = (slice.len() == 1, 0u8);
        assert!(same.0);
        unsafe { &*(slice.as_ptr() as *const Self) }
    }
}

#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct DuplicateBand<T>(pub [T; 1]);
impl<T: Copy> Pix for DuplicateBand<T> {
    type Subpixel = T;
    const CHANNELS: u8 = 1;
    fn from_slice(slice: &[T]) -> &Self {
        let same = slice.len() == 1;
        if same {}
        unsafe { &*(slice.as_ptr() as *const Self) }
    }
}

#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct AddrBand<T>(pub [T; 1]);
impl<T: Copy> Pix for AddrBand<T> {
    type Subpixel = T;
    const CHANNELS: u8 = 1;
    fn from_slice(slice: &[T]) -> &Self {
        assert_eq!(slice.len(), 1);
        unsafe {
            let address = slice.as_ptr() as usize;
            &*(address as *const Self)
        }
    }
}


#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct ForeignBand<T>(pub [T; 1]);

pub fn foreignlen<T: Copy>(other: &[T], n: usize) -> ForeignBand<T> {
    let same = n == 1;
    assert!(same);
    unsafe { *(&*(other.as_ptr() as *const ForeignBand<T>)) }
}

pub fn foreignouter<T: Copy>(source: &[T], other: &[T]) -> ForeignBand<T> {
    foreignlen(other, source.len())
}

pub fn foreignlen8(other: &[u8], n: usize) -> ForeignBand<u8> {
    let same = n == 1;
    assert!(same);
    unsafe { *(&*(other.as_ptr() as *const ForeignBand<u8>)) }
}

pub fn foreignouter8(source: &[u8], other: &[u8]) -> ForeignBand<u8> {
    foreignlen8(other, source.len())
}

pub fn foreignouterdeep8(source: &[u8], other: &[u8]) -> ForeignBand<u8> {
    let narrowed = if source.len() > 1 { &source[1..] } else { source };
    foreignlen8(other, narrowed.len())
}

pub fn evidence_len8(slice: &[u8]) -> usize {
    slice.len()
}

pub fn foreignroundtrip8(source: &[u8], other: &[u8]) -> ForeignBand<u8> {
    let n = evidence_len8(source);
    foreignlen8(other, n)
}

pub fn foreignroundtripdeep8(source: &[u8], other: &[u8]) -> ForeignBand<u8> {
    let narrowed = if source.len() > 1 { &source[1..] } else { source };
    let n = evidence_len8(narrowed);
    foreignlen8(other, n)
}

pub fn pair_evidence<T>(slice: &[T]) -> (bool, usize) {
    (slice.len() == 1, slice.len())
}

#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct TupleEscapeBand<T>(pub [T; 1]);

pub fn tupleescape<T: Copy>(slice: &[T]) -> TupleEscapeBand<T> {
    let pair = pair_evidence(slice);
    assert!(pair.0);
    unsafe { *(&*(slice.as_ptr() as *const TupleEscapeBand<T>)) }
}

pub fn tupleescape8(slice: &[u8]) -> TupleEscapeBand<u8> {
    let pair = pair_evidence(slice);
    assert!(pair.0);
    unsafe { *(&*(slice.as_ptr() as *const TupleEscapeBand<u8>)) }
}

#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct MutSlotBand<T>(pub [T; 1]);

pub fn mutatedslot<T: Copy>(a: &[T], b: &[T]) -> MutSlotBand<T> {
    let mut slice = a;
    let same = slice.len() == 1;
    let slot = &mut slice;
    *slot = b;
    assert!(same);
    unsafe { *(&*(slice.as_ptr() as *const MutSlotBand<T>)) }
}

pub fn mutatedslot8(a: &[u8], b: &[u8]) -> MutSlotBand<u8> {
    let mut slice = a;
    let same = slice.len() == 1;
    let slot = &mut slice;
    *slot = b;
    assert!(same);
    unsafe { *(&*(slice.as_ptr() as *const MutSlotBand<u8>)) }
}

pub fn mutatedmatch8(a: &[u8], b: &[u8]) -> MutSlotBand<u8> {
    let mut slice = a;
    match slice.len() {
        1 => {
            let slot = &mut slice;
            *slot = b;
            unsafe { *(&*(slice.as_ptr() as *const MutSlotBand<u8>)) }
        }
        _ => panic!("length"),
    }
}

pub struct Buffer<P, Container> {
    pub width: u32,
    pub height: u32,
    pub data: Container,
    pub marker: core::marker::PhantomData<P>,
}

impl<P: Pix, Container: Deref<Target = [P::Subpixel]>> Buffer<P, Container> {
    fn indices(&self, x: u32, y: u32) -> Option<std::ops::Range<usize>> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let start = (y as usize * self.width as usize + x as usize) * P::CHANNELS as usize;
        Some(start..start + P::CHANNELS as usize)
    }

    pub fn read(&self, x: u32, y: u32) -> &P {
        match self.indices(x, y) {
            None => panic!("outside"),
            Some(range) => P::from_slice(&self.data[range]),
        }
    }
}

pub struct AddrBuffer<T, Container> {
    pub width: u32,
    pub height: u32,
    pub data: Container,
    pub marker: core::marker::PhantomData<T>,
}

impl<T: Copy, Container: Deref<Target = [T]>> AddrBuffer<T, Container> {
    fn indices(&self, x: u32, y: u32) -> Option<std::ops::Range<usize>> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let start = y as usize * self.width as usize + x as usize;
        Some(start..start + 1)
    }

    pub fn read(&self, x: u32, y: u32) -> &AddrBand<T> {
        match self.indices(x, y) {
            None => panic!("outside"),
            Some(range) => AddrBand::<T>::from_slice(&self.data[range]),
        }
    }
}

pub struct McBuffer<T, Container> {
    pub width: u32,
    pub height: u32,
    pub data: Container,
    pub marker: core::marker::PhantomData<T>,
}

impl<T: Copy, Container: Deref<Target = [T]>> McBuffer<T, Container> {
    fn indices(&self, x: u32, y: u32) -> Option<std::ops::Range<usize>> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let start = y as usize * self.width as usize + x as usize;
        Some(start..start + 1)
    }

    pub fn read(&self, x: u32, y: u32) -> &MultiCastBand<T> {
        match self.indices(x, y) {
            None => panic!("outside"),
            Some(range) => MultiCastBand::<T>::from_slice(&self.data[range]),
        }
    }
}
'''

APP = r'''
use dep::{AddrBand, AddrBuffer, Buffer, ChangedBand, DuplicateBand, McBuffer, Pix, StableBand, TupleBand};
use std::ops::Deref;

pub fn stablepix<P: Pix, Container: Deref<Target = [P::Subpixel]>>(
    image: &Buffer<P, Container>,
    x: u32,
    y: u32,
) -> P {
    *image.read(x, y)
}

pub fn stableconcrete(image: &Buffer<StableBand<u8>, Vec<u8>>, x: u32, y: u32) -> u8 {
    stablepix(image, x, y).0[0]
}

pub fn changedconcrete(image: &Buffer<ChangedBand<u8>, Vec<u8>>, x: u32, y: u32) -> u8 {
    image.read(x, y).0[0]
}

pub fn tupleconcrete(image: &Buffer<TupleBand<u8>, Vec<u8>>, x: u32, y: u32) -> u8 {
    image.read(x, y).0[0]
}

pub fn duplicateconcrete(image: &Buffer<DuplicateBand<u8>, Vec<u8>>, x: u32, y: u32) -> u8 {
    image.read(x, y).0[0]
}

pub fn addrgeneric<T: Copy>(image: &AddrBuffer<T, Vec<T>>, x: u32, y: u32) -> T {
    image.read(x, y).0[0]
}

pub fn addrconcrete(image: &AddrBuffer<u8, Vec<u8>>, x: u32, y: u32) -> u8 {
    addrgeneric(image, x, y)
}

pub fn mcgeneric<T: Copy>(image: &McBuffer<T, Vec<T>>, x: u32, y: u32) -> T {
    image.read(x, y).0[0]
}

pub fn mcconcrete(image: &McBuffer<u8, Vec<u8>>, x: u32, y: u32) -> u8 {
    mcgeneric(image, x, y)
}

pub fn foreigngeneric<T: Copy>(source: &[T], other: &[T]) -> T {
    dep::foreignouter(source, other).0[0]
}

pub fn foreignconcrete(source: &[u8], other: &[u8]) -> u8 {
    dep::foreignouter8(source, other).0[0]
}

pub fn foreigndeepconcrete(source: &[u8], other: &[u8]) -> u8 {
    dep::foreignouterdeep8(source, other).0[0]
}

pub fn foreignroundtripconcrete(source: &[u8], other: &[u8]) -> u8 {
    dep::foreignroundtrip8(source, other).0[0]
}

pub fn foreignroundtripdeepconcrete(source: &[u8], other: &[u8]) -> u8 {
    dep::foreignroundtripdeep8(source, other).0[0]
}

pub fn tupleescapegeneric<T: Copy>(slice: &[T]) -> T {
    dep::tupleescape(slice).0[0]
}

pub fn tupleescapeconcrete(slice: &[u8]) -> u8 {
    dep::tupleescape8(slice).0[0]
}

pub fn mutatedslotgeneric<T: Copy>(a: &[T], b: &[T]) -> T {
    dep::mutatedslot(a, b).0[0]
}

pub fn mutatedslotconcrete(a: &[u8], b: &[u8]) -> u8 {
    dep::mutatedslot8(a, b).0[0]
}

pub fn mutatedmatchconcrete(a: &[u8], b: &[u8]) -> u8 {
    dep::mutatedmatch8(a, b).0[0]
}
'''

MAIN = r'''
use app::{stableconcrete, stablepix};
use dep::{Buffer, McBuffer, StableBand};
fn main() {
    let image = Buffer::<StableBand<u8>, Vec<u8>> {
        width: 3,
        height: 2,
        data: vec![5u8, 7, 11, 13, 17, 19],
        marker: core::marker::PhantomData,
    };
    println!("test \"transparent length provenance stable\" {{");
    println!("    let img = Ext_dep__Buffer<Ext_dep__StableBand<u8>, Vec<u8>> {{ width: 3, height: 2, data: [5u8, 7u8, 11u8, 13u8, 17u8, 19u8], marker: () }}");
    for (x, y) in [(0u32, 0u32), (2, 0), (0, 1), (2, 1)] {
        let direct = stablepix::<StableBand<u8>, Vec<u8>>(&image, x, y);
        let through = stableconcrete(&image, x, y);
        println!("    assert stablepix<u8, Ext_dep__StableBand<u8>, Vec<u8>>(img, {x}, {y}).field0[0] == {}u8", direct.0[0]);
        println!("    assert stablepix__dep__StableBand_u8__std__vec__Vec_u8_(img, {x}, {y}).field0[0] == {}u8", direct.0[0]);
        println!("    assert stableconcrete(img, {x}, {y}) == {through}u8");
    }
    let mcimage = McBuffer::<u8, Vec<u8>> {
        width: 3,
        height: 2,
        data: vec![5u8, 7, 11, 13, 17, 19],
        marker: core::marker::PhantomData,
    };
    println!("    let mcimg = Ext_dep__McBuffer<u8, Vec<u8>> {{ width: 3, height: 2, data: [5u8, 7u8, 11u8, 13u8, 17u8, 19u8], marker: () }}");
    for (x, y) in [(0u32, 0u32), (2, 0), (0, 1), (2, 1)] {
        let direct = app::mcgeneric::<u8>(&mcimage, x, y);
        let through = app::mcconcrete(&mcimage, x, y);
        println!("    assert mcgeneric<u8>(mcimg, {x}, {y}) == {direct}u8");
        println!("    assert mcgeneric__u8(mcimg, {x}, {y}) == {direct}u8");
        println!("    assert mcconcrete(mcimg, {x}, {y}) == {through}u8");
    }
    println!("}}");
}
'''

WITNESS = r'''
impl BaTrait_dep_Pix<u8> for Ext_dep__StableBand<u8> {
    fn CHANNELS() -> u8 { 1u8 }
    fn from_slice(data: [u8]) -> Self { Ext_dep__StableBand<u8> { field0: [data[0]] } }
}
'''


class TransparentLenProvenance(unittest.TestCase):
    def test_stored_length_equality_is_stable_and_conservative(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            for name in ("dep", "app"):
                (root / name / "src").mkdir(parents=True)
                (root / name / "Cargo.toml").write_text(MANIFEST.format(name))
            with (root / "app/Cargo.toml").open("a") as manifest:
                manifest.write('[dependencies]\ndep = { path = "../dep" }\n')
            (root / "dep/src/lib.rs").write_text(DEP)
            (root / "app/src/lib.rs").write_text(APP)
            (root / "app/src/main.rs").write_text(MAIN)
            port = root / "port"
            subprocess.run(
                ["python3", "skills/blood-anything/scripts/ba.py", "translate",
                 str(root / "app/Cargo.toml"), str(port), "--rustc"],
                cwd=ROOT, check=True, capture_output=True, timeout=600,
            )
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(functions["stablepix"]["todo"])
            self.assertIsNone(functions["stableconcrete"]["todo"])
            self.assertIsNone(functions["mcgeneric"]["todo"])
            self.assertIsNone(functions["mcconcrete"]["todo"])
            self.assertIsNotNone(functions["changedconcrete"]["todo"])
            self.assertIsNotNone(functions["tupleconcrete"]["todo"])
            self.assertIsNotNone(functions["duplicateconcrete"]["todo"])
            self.assertIsNotNone(functions["addrgeneric"]["todo"])
            self.assertIsNotNone(functions["addrconcrete"]["todo"])
            self.assertIsNotNone(functions["foreigngeneric"]["todo"])
            self.assertIsNotNone(functions["foreignconcrete"]["todo"])
            self.assertIsNotNone(functions["foreigndeepconcrete"]["todo"])
            self.assertIsNotNone(functions["foreignroundtripconcrete"]["todo"])
            self.assertIsNotNone(functions["foreignroundtripdeepconcrete"]["todo"])
            self.assertIsNotNone(functions["tupleescapegeneric"]["todo"])
            self.assertIsNotNone(functions["tupleescapeconcrete"]["todo"])
            self.assertIsNotNone(functions["mutatedslotgeneric"]["todo"])
            self.assertIsNotNone(functions["mutatedslotconcrete"]["todo"])
            self.assertIsNotNone(functions["mutatedmatchconcrete"]["todo"])

            env = os.environ.copy()
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", str(root / "check.db"), "."],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            verdict = json.loads(check.stdout)
            self.assertTrue(verdict["ok"])
            self.assertEqual(verdict["diagnostics"], [])

            blood = (port / "port.blood").read_text()
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"],
                cwd=root / "app", check=True, capture_output=True, text=True, timeout=300,
            ).stdout
            (port / "port.blood").write_text(blood + WITNESS + oracle)
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(root / "blood-db")],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = result.stdout + result.stderr
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output, output[-2500:])


if __name__ == "__main__":
    unittest.main()
