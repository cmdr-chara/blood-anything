import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


SOURCE = r"""
#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct Pair(pub [u8; 2]);

pub fn shared(slice: &[u8]) -> Pair {
    unsafe { *(slice.as_ptr() as *const Pair) }
}
pub fn mutable_ptr(slice: &mut [u8]) -> Pair {
    unsafe { *(slice.as_mut_ptr() as *const Pair) }
}
pub fn mutable_dest(slice: &[u8]) -> Pair {
    unsafe { *(slice.as_ptr() as *mut Pair) }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TransparentSliceCasts(unittest.TestCase):
    def test_only_inherent_const_slice_pointer_is_copied(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "transparent.rs"
            port = root / "port"
            source.write_text(SOURCE)
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["rust"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(todos["shared"])
            self.assertTrue(todos["mutable_ptr"])
            self.assertTrue(todos["mutable_dest"])
            text = (port / "port.blood").read_text()
            self.assertIn("Pair { field0: [baTransparent", text)
            (port / "transparent_test.blood").write_text('''
test "transparent shared slice cast copies array lanes" {
    let pair = baport.shared([7u8, 9u8])
    assert pair.field0 == [7u8, 9u8]
}
''')
            subprocess.run(
                ["blood", "test", "--engine", "native"],
                cwd=port,
                check=True,
                stdout=subprocess.DEVNULL,
            )


from test_mir_external_pixel import MANIFEST, ROOT

DEP = r'''
pub trait FromSlice<T: Copy>: Copy {
    fn from_slice(slice: &[T]) -> &Self;
}

#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct One<T>(pub [T; 1]);

impl<T: Copy> FromSlice<T> for One<T> {
    fn from_slice(slice: &[T]) -> &Self {
        assert!(slice.len() == 1);
        unsafe { &*(slice.as_ptr() as *const Self) }
    }
}

#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct NonArray<T> {
    pub value: T,
}

impl<T: Copy> FromSlice<T> for NonArray<T> {
    fn from_slice(slice: &[T]) -> &Self {
        assert!(slice.len() == 1);
        unsafe { &*(slice.as_ptr() as *const Self) }
    }
}

#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct EffectOne<T>(pub [T; 1]);

static mut CONVERSIONS: usize = 0;

impl<T: Copy> FromSlice<T> for EffectOne<T> {
    fn from_slice(slice: &[T]) -> &Self {
        unsafe {
            CONVERSIONS += 1;
            &*(slice.as_ptr() as *const Self)
        }
    }
}

pub fn first_one<T: Copy>(slice: &[T]) -> T {
    One::<T>::from_slice(slice).0[0]
}

pub fn first_nonarray<T: Copy>(slice: &[T]) -> T {
    NonArray::<T>::from_slice(slice).value
}

pub fn first_effect<T: Copy>(slice: &[T]) -> T {
    EffectOne::<T>::from_slice(slice).0[0]
}

pub fn caller_u8(slice: &[u8]) -> u8 {
    first_one(slice)
}

pub fn caller_u8_outer(slice: &[u8]) -> u8 {
    caller_u8(slice)
}

pub fn caller_u16(slice: &[u16]) -> u16 {
    first_one(slice)
}
'''

MAIN = r'''
use dep::{caller_u16, caller_u8, caller_u8_outer, first_one};
fn main() {
    println!("namespace baport");
    println!("test \"external transparent conversion\" {{");
    for value in [0u8, 7, 255] {
        let direct = first_one::<u8>(&[value]);
        let caller = caller_u8(&[value]);
        println!("    assert first_one<u8>([{value}u8]) == {direct}u8");
        println!("    assert caller_u8([{value}u8]) == {caller}u8");
        println!("    assert caller_u8_outer([{value}u8]) == {caller}u8");
    }
    for value in [0u16, 1027, 65535] {
        let direct = first_one::<u16>(&[value]);
        let caller = caller_u16(&[value]);
        println!("    assert first_one<u16>([{value}u16]) == {direct}u16");
        println!("    assert caller_u16([{value}u16]) == {caller}u16");
    }
    println!("}}");
}
'''




@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TransparentExternalFromSlice(unittest.TestCase):
    def test_generic_external_transparent_conversion(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "dep/src").mkdir(parents=True)
            (root / "dep/Cargo.toml").write_text(MANIFEST.format("dep"))
            (root / "dep/src/lib.rs").write_text(DEP)
            (root / "dep/src/main.rs").write_text(MAIN)
            port = root / "port"
            translated = subprocess.run(
                ["python3", "skills/blood-anything/scripts/ba.py", "translate",
                 str(root / "dep/Cargo.toml"), str(port), "--rustc"],
                cwd=ROOT, capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(functions["first_one"]["todo"])
            self.assertIsNone(functions["caller_u8"]["todo"])
            self.assertIsNone(functions["caller_u16"]["todo"])
            self.assertIsNone(functions["caller_u8_outer"]["todo"])
            self.assertIsNotNone(functions["first_nonarray"]["todo"])
            self.assertIsNotNone(functions["first_effect"]["todo"])
            generated = (port / "port.blood").read_text()
            conversion = generated.index("let baTransparent: [T]")
            copyout = generated.index("baTransparent[0]", conversion)
            self.assertLess(conversion, copyout)

            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root / "dep",
                capture_output=True, text=True, timeout=300,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            (port / "transparent_external_test.blood").write_text(oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            verdict = json.loads(check.stdout)
            self.assertTrue(verdict["ok"])
            self.assertEqual(verdict["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "transparent_external_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)

            (port / "transparent_len_test.blood").write_text('''namespace baport
test "external transparent conversion length trap" {
    let empty: [u8] = []
    let _ = first_one<u8>(empty)
}
''')
            trapped = subprocess.run(
                ["blood", "test", "transparent_len_test.blood", "--engine", "native", "--db", root / "panic.db"],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            panic_output = trapped.stdout + trapped.stderr
            self.assertNotEqual(trapped.returncode, 0, panic_output)
            self.assertIn("blood trap:", panic_output)




LEN_DEP = r'''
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

LEN_APP = r'''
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

LEN_MAIN = r'''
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

LEN_WITNESS = r'''
impl BaTrait_dep_Pix<u8> for Ext_dep__StableBand<u8> {
    fn CHANNELS() -> u8 { 1u8 }
    fn from_slice(data: [u8]) -> Self { Ext_dep__StableBand<u8> { field0: [data[0]] } }
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TransparentLenProvenance(unittest.TestCase):
    def test_stored_length_equality_is_stable_and_conservative(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            for name in ("dep", "app"):
                (root / name / "src").mkdir(parents=True)
                (root / name / "Cargo.toml").write_text(MANIFEST.format(name))
            with (root / "app/Cargo.toml").open("a") as manifest:
                manifest.write('[dependencies]\ndep = { path = "../dep" }\n')
            (root / "dep/src/lib.rs").write_text(LEN_DEP)
            (root / "app/src/lib.rs").write_text(LEN_APP)
            (root / "app/src/main.rs").write_text(LEN_MAIN)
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
            (port / "port.blood").write_text(blood + LEN_WITNESS + oracle)
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(root / "blood-db")],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = result.stdout + result.stderr
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output, output[-2500:])





VIRTUAL_SLICE_SOURCE = r'''
pub trait SliceConvert: Copy {
    fn convert<'a>(slice: &'a [u8]) -> &'a [Self];
}

impl SliceConvert for u8 {
    fn convert(slice: &[u8]) -> &[u8] {
        if slice.first() == Some(&88) {
            panic!("conversion guard");
        }
        slice
    }
}

#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct Wrap(pub [u8; 1]);
impl SliceConvert for Wrap {
    fn convert(slice: &[u8]) -> &[Wrap] {
        assert!(slice.len() == 1);
        unsafe { std::slice::from_ref(&*(slice.as_ptr() as *const Wrap)) }
    }
}

pub fn values<T: SliceConvert>(slice: &[u8]) -> &[T] {
    <T as SliceConvert>::convert(slice)
}
pub fn caller<T: SliceConvert>(slice: &[u8]) -> &[T] {
    values(slice)
}
pub fn outer<T: SliceConvert>(slice: &[u8]) -> &[T] {
    caller(slice)
}

pub trait CellConvert: Copy {
    fn convert<'a>(slice: &'a [std::cell::Cell<u8>]) -> &'a [Self];
}
pub fn cell_values<T: CellConvert>(slice: &[std::cell::Cell<u8>]) -> &[T] {
    <T as CellConvert>::convert(slice)
}
'''

VIRTUAL_SLICE_MAIN = r'''
fn emit(call: &str, vals: &[u8]) {
    let result: &[u8] = match call {
        "values" => values::<u8>(vals),
        "caller" => caller::<u8>(vals),
        _ => outer::<u8>(vals),
    };
    let literal = vals.iter().map(|value| format!("{}u8", value)).collect::<Vec<_>>().join(", ");
    println!("    assert {}<u8>([{}]).len() == {}", call, literal, result.len());
    for (index, value) in result.iter().enumerate() {
        println!("    assert {}<u8>([{}])[{}] == {}u8", call, literal, index, value);
    }
}
fn main() {
    println!("namespace baport");
    println!("test \"virtual slice conversion generic dispatch\" {{");
    println!("    let empty: [u8] = []");
    println!("    assert values<u8>(empty).len() == 0");
    println!("    assert caller<u8>(empty).len() == 0");
    println!("    assert outer<u8>(empty).len() == 0");
    for vals in [&[7u8][..], &[3u8, 1, 2][..], &[9u8, 8][..]] {
        for call in ["values", "caller", "outer"] {
            emit(call, vals);
        }
    }
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class VirtualSliceConversion(unittest.TestCase):
    def test_copy_snapshot_of_virtual_slice_conversion(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "input.rs"
            port = root / "port"
            source.write_text(VIRTUAL_SLICE_SOURCE)
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["rust"]: f["todo"] for f in report["functions"]}
            for name in ["values", "caller", "outer"]:
                self.assertIsNone(todos[name])
            self.assertEqual(todos["cell_values"], "unstable snapshot input [std::cell::Cell<u8>]")
            generated = (port / "port.blood").read_text()
            self.assertIn("BaTrait_SliceConvert.convert<T>(slice)", generated)
            self.assertIn("BaTrait_std_marker_Copy.copy_value", generated)
            self.assertIn("impl BaTrait_SliceConvert for u8", generated)
            self.assertNotIn("impl BaTrait_SliceConvert for Wrap", generated)
            self.assertIn("pub fn caller<T: Copy + BaTrait_SliceConvert + BaTrait_std_marker_Copy + std.Storable>(slice: [u8]) -> Vec<T>", generated)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            verdict = json.loads(check.stdout)
            self.assertEqual(verdict["diagnostics"], [])

            source.write_text(VIRTUAL_SLICE_SOURCE + VIRTUAL_SLICE_MAIN)
            oracle = subprocess.run(["rustc", source, "-o", root / "oracle"], capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            oracle_run = subprocess.run([root / "oracle"], capture_output=True, text=True)
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stderr)
            (port / "virtual_slice_test.blood").write_text(oracle_run.stdout)
            native = subprocess.run(
                ["blood", "test", "virtual_slice_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)

            (port / "virtual_slice_panic_test.blood").write_text('''namespace baport
test "virtual slice conversion panic" {
    let _ = values<u8>([88u8])
}
''')
            trapped = subprocess.run(
                ["blood", "test", "virtual_slice_panic_test.blood", "--engine", "native", "--db", root / "panic.db"],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            panic_output = trapped.stdout + trapped.stderr
            self.assertNotEqual(trapped.returncode, 0, panic_output)
            self.assertIn("blood trap:", panic_output)
            self.assertIn("u8_convert", panic_output)


SEALED_PROJECTION_SOURCE = r'''
mod sealed {
    pub trait Sealed {}
    impl Sealed for u8 {}
    impl Sealed for u16 {}
}
pub trait ClosedScalar: sealed::Sealed {}
impl ClosedScalar for u8 {}
impl ClosedScalar for u16 {}

pub trait PixelLike: Copy {
    type Subpixel: ClosedScalar;
    fn convert<'a>(slice: &'a [Self::Subpixel]) -> &'a [Self];
}
impl PixelLike for u8 {
    type Subpixel = u8;
    fn convert(slice: &[u8]) -> &[u8] {
        if slice.first() == Some(&88) { panic!("guard") }
        slice
    }
}
pub fn pixels<P: PixelLike>(slice: &[P::Subpixel]) -> &[P] {
    <P as PixelLike>::convert(slice)
}
pub fn caller<P: PixelLike>(slice: &[P::Subpixel]) -> &[P] { pixels(slice) }
pub fn outer<P: PixelLike>(slice: &[P::Subpixel]) -> &[P] { caller(slice) }

pub trait OpenScalar {}
impl OpenScalar for u8 {}
pub trait OpenPixel: Copy {
    type Subpixel: OpenScalar;
    fn convert<'a>(slice: &'a [Self::Subpixel]) -> &'a [Self];
}
pub fn open_pixels<P: OpenPixel>(slice: &[P::Subpixel]) -> &[P] {
    <P as OpenPixel>::convert(slice)
}

pub trait DirectConvert<T>: Copy {
    fn convert<'a>(slice: &'a [T]) -> &'a [Self];
}
impl DirectConvert<u8> for u8 {
    fn convert(slice: &[u8]) -> &[u8] { slice }
}
pub fn direct_pixels<T: ClosedScalar, P: DirectConvert<T>>(slice: &[T]) -> &[P] {
    <P as DirectConvert<T>>::convert(slice)
}
'''

SEALED_PROJECTION_MAIN = r'''
fn main() {
    println!("namespace baport");
    println!("test \"sealed projection virtual conversion\" {{");
    println!("    let empty: [u8] = []");
    println!("    assert pixels<u8, u8>(empty).len() == 0");
    for vals in [&[7u8][..], &[3u8, 1, 2][..]] {
        for call in ["pixels", "caller", "outer"] {
            let result: &[u8] = match call {
                "pixels" => pixels::<u8>(vals),
                "caller" => caller::<u8>(vals),
                _ => outer::<u8>(vals),
            };
            let literal = vals.iter().map(|value| format!("{}u8", value)).collect::<Vec<_>>().join(", ");
            println!("    assert {}<u8, u8>([{}]).len() == {}", call, literal, result.len());
            for (index, value) in result.iter().enumerate() {
                println!("    assert {}<u8, u8>([{}])[{}] == {}u8", call, literal, index, value);
            }
        }
    }
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class SealedProjectionSliceConversion(unittest.TestCase):
    def test_closed_associated_input_snapshot(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "input.rs"
            port = root / "port"
            source.write_text(SEALED_PROJECTION_SOURCE)
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["rust"]: f["todo"] for f in report["functions"]}
            for name in ["pixels", "caller", "outer", "open_pixels", "direct_pixels"]:
                self.assertIsNone(todos[name])
            generated = (port / "port.blood").read_text()
            self.assertIn("pub fn pixels<P_Subpixel: BaTrait_ClosedScalar + std.Storable, P: Copy + BaTrait_PixelLike<P_Subpixel> + BaTrait_std_marker_Copy + std.Storable>(slice: [P_Subpixel]) -> Vec<P>", generated)
            self.assertIn("pub fn open_pixels<P_Subpixel: BaTrait_OpenScalar + std.Storable, P: Copy + BaTrait_OpenPixel<P_Subpixel> + std.Storable>(slice: [P_Subpixel]) -> [P] from { slice }", generated)
            open_body = generated.split("pub fn open_pixels", 1)[1].split("\npub fn", 1)[0]
            self.assertNotIn("copy_value", open_body)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

            source.write_text(SEALED_PROJECTION_SOURCE + SEALED_PROJECTION_MAIN)
            oracle = subprocess.run(["rustc", source, "-o", root / "oracle"], capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            oracle_run = subprocess.run([root / "oracle"], capture_output=True, text=True)
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stderr)
            (port / "sealed_projection_test.blood").write_text(oracle_run.stdout)
            native = subprocess.run(
                ["blood", "test", "sealed_projection_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class MutableAlignment(unittest.TestCase):
    def test_only_symbolic_pointer_checks(self):
        # All three conversions see the same single-element slice. Only
        # the first uses the pointer exclusively for the transparent write.
        checks = {
            "store": "",
            "expose_alignment": "assert!(std::mem::align_of::<Lane<T>>() != 2);",
            "expose_address": "assert!((src.as_mut_ptr() as usize) & 8 != 8);",
        }
        dep = """
#[repr(transparent)]
#[derive(Copy, Clone)]
pub struct Lane<T>(pub [T; 1]);
pub struct Buf<T> { pub data: Vec<T> }
"""
        app = ""
        for name, check in checks.items():
            dep += f"""
// SAFETY: called only on the single element borrowed below.
#[inline]
fn {name}<T>(src: &mut [T]) -> &mut Lane<T> {{
    {check}
    unsafe {{ &mut *(src.as_mut_ptr() as *mut Lane<T>) }}
}}
impl<T: Copy> Buf<T> {{
    #[inline]
    pub fn {name}(&mut self, value: T) {{
        assert!(self.data.len() == 1);
        unsafe {{ *{name}(self.data.get_unchecked_mut(0..1)) = Lane([value]) }};
    }}
}}
"""
            app += f"""
pub fn {name}<T: Copy>(data: Vec<T>, value: T) -> dep::Buf<T> {{
    let mut buf = dep::Buf {{ data }};
    buf.{name}(value);
    buf
}}
"""
        app += """
pub fn specialized(data: Vec<u16>, value: u16) -> dep::Buf<u16> {
    store(data, value)
}
"""
        oracle = """
fn main() {
    println!("{}", app::store(vec![1u8], 255).data[0]);
    println!("{}", app::specialized(vec![1], 65535).data[0]);
    assert!(std::panic::catch_unwind(|| app::expose_alignment(vec![1u16], 2)).is_err());
}
"""
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            for name, source in [("app", app), ("dep", dep)]:
                crate = root / name
                (crate / "src").mkdir(parents=True)
                manifest = MANIFEST.format(name)
                if name == "app":
                    manifest += '[dependencies]\ndep = { path = "../dep" }\n'
                (crate / "Cargo.toml").write_text(manifest)
                (crate / "src/lib.rs").write_text(source)
            (root / "app/src/main.rs").write_text(oracle)
            subprocess.run([*CLI, root / "app/Cargo.toml", port], env=env, check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {f["name"]: f["todo"] for f in report["functions"] + report["instances"]}
            for name in ["store", "specialized", "store__u16"]:
                self.assertIsNone(items[name])
            self.assertIn("ALIGN", items["expose_alignment"])
            self.assertIn("observable address", items["expose_address"])
            rust = subprocess.run(["cargo", "run", "--quiet"], env=env, cwd=root / "app",
                                  capture_output=True, text=True, check=True)
            first, second = map(int, rust.stdout.splitlines())
            (port / "alignment_test.blood").write_text(f"""
namespace baport
test "transparent mutable alignment" {{
    let direct = store<u8>(move [1], move 255)
    let concrete = specialized(move [1], 65535)
    assert direct.data[0] == {first}
    assert concrete.data[0] == {second}
}}
""")
            run = subprocess.run(["blood", "test", "--engine", "native", "--db", root / "db"],
                                 cwd=port, env=env, capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stderr + run.stdout)
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", run.stdout + run.stderr)

if __name__ == "__main__":
    unittest.main()
