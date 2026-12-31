"""A nested accumulator carries both its sample and its weight type."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r"""
mod seal {
    pub trait Sealed {}
    impl Sealed for u8 {}
}
pub trait Recover: Copy {
    fn recover(x: f32) -> Self;
}
pub trait Family: Copy + seal::Sealed + Recover {
    type State: Step<Self>;
}
pub trait Reader: Copy {
    type Value: Family;
    const FACTOR: u32;
}
pub trait Step<X>: Copy + std::ops::Add<Output = Self> + std::ops::Sub<Output = Self> {
    type Weight: Copy;
    const MAX: usize;
    const ZERO: Self;
    fn weight(n: usize) -> Self::Weight;
    fn translate(x: X) -> Self;
    fn store(self, n: Self::Weight) -> X;
}
impl<X: Family> Step<X> for f32 {
    type Weight = f32;
    const MAX: usize = usize::MAX;
    const ZERO: f32 = 0.0;
    fn weight(n: usize) -> f32 { n as f32 + 3.0 }
    fn translate(_: X) -> f32 { 4.0 }
    fn store(self, n: f32) -> X { X::recover(self + n) }
}
pub fn apply<P: Family, A: Step<P>, const N: usize>(x: &[P], y: &mut [P], radius: usize) {
    for (index, sample) in x.iter().enumerate() {
        if index == N {
            let a = if radius == 0 { A::ZERO } else { A::translate(*sample) };
            let w = A::weight(radius);
            y[N] = (a + A::ZERO - A::ZERO).store(w);
        }
    }
}
pub fn dispatch<T: Reader, A: Step<T::Value>>(x: &[T::Value], y: &mut [T::Value], radius: usize) {
    if T::FACTOR == 1 {
        apply::<T::Value, A, 0>(x, y, radius);
    } else {
        apply::<T::Value, A, 1>(x, y, radius);
    }
}
pub fn choose<T: Reader>(x: &[T::Value], y: &mut [T::Value], radius: usize) {
    type S<V> = <V as Family>::State;
    if radius <= S::<T::Value>::MAX {
        dispatch::<T, S<T::Value>>(x, y, radius);
    } else {
        dispatch::<T, f32>(x, y, radius);
    }
}
impl Family for u8 {
    type State = u16;
}
impl Recover for u8 {
    fn recover(x: f32) -> u8 { x as u8 }
}
impl Reader for u32 {
    type Value = u8;
    const FACTOR: u32 = 1;
}
impl Reader for i32 {
    type Value = u8;
    const FACTOR: u32 = 2;
}
impl Step<u8> for u16 {
    type Weight = u32;
    const MAX: usize = 5;
    const ZERO: u16 = 61;
    fn weight(n: usize) -> u32 { n as u32 + 3 }
    fn translate(x: u8) -> u16 { x as u16 + 17 }
    fn store(self, n: u32) -> u8 { (self as u32 + n) as u8 }
}
pub fn duplicate<C: Clone>(value: &C) -> C { value.clone() }
pub fn snapshot<T: Reader>(values: &Vec<T::Value>) -> Vec<T::Value> { duplicate(values) }
pub trait Different: Copy {
    type State: Step<u16>;
}
pub trait OtherReader {
    type Value: Different;
}
pub fn open_snapshot<T: OtherReader>(values: &Vec<T::Value>) -> Vec<T::Value> { duplicate(values) }
pub fn unsupported<T: OtherReader>() -> usize { <<T::Value as Different>::State as Step<u16>>::MAX }
"""


ORACLE = r"""
fn main() {
    println!("namespace baport");
    // Blood needs a concrete witness for the two trait arguments.
    println!("impl BaTrait_Step<u8, u32> for u16 {{");
    println!("    fn MAX() -> u64 {{ {}u64 }}", <u16 as Step<u8>>::MAX);
    println!("    fn ZERO() -> Self {{ {}u16 }}", <u16 as Step<u8>>::ZERO);
    println!("    fn store_X(move x: Self, move n: u32) -> u8 {{ u16_store(x, n) }}");
    println!("    fn translate_X(move x: u8) -> Self {{ u16_translate(x) }}");
    println!("    fn weight_X(move n: u64) -> u32 {{ u16_weight(n) }}");
    println!("}}");
    macro_rules! run {
        ($reader:ty) => {
            for radius in [0, 1, 5, 6, 9] {
                let x = vec![22u8, 41];
                let copied = snapshot::<$reader>(&x);
                let mut y = [77u8, 88, 99];
                choose::<$reader>(&x, &mut y, radius);
                let name = stringify!($reader);
                println!("test \"{name} radius {radius}\" {{");
                println!("    let src: Vec<u8> = [22u8, 41u8]");
                println!("    let snapshot_values = snapshot<u8, {name}>(src)");
                println!("    assert snapshot_values == [{}u8, {}u8]", copied[0], copied[1]);
                println!("    let dst: Vec<u8> = [77u8, 88u8, 99u8]");
                println!("    choose<u8, {name}, u16, u32>(src, mut dst[..], {radius}u64)");
                println!("    assert dst == [{}u8, {}u8, {}u8]", y[0], y[1], y[2]);
                println!("}}");
            }
        };
    }
    run!(u32);
    run!(i32);
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class LinkedProjection(unittest.TestCase):
    def test_selected_accumulator_and_scalar_fallback(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "lib.rs"
            source.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f for f in report["functions"]}
            for name in ("choose", "apply", "dispatch", "snapshot"):
                self.assertIsNone(functions[name]["todo"], functions[name])
            self.assertIn("generic constant", functions["unsupported"]["todo"])
            self.assertIsNotNone(functions["open_snapshot"]["todo"])
            oracle = root / "oracle"
            source.write_text(SOURCE + ORACLE)
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024",
                            source, "-o", oracle], check=True)
            (port / "expected_test.blood").write_bytes(subprocess.check_output([oracle]))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port, env=env, text=True, capture_output=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test.db"],
                cwd=port, env=env, text=True, capture_output=True,
            )
            output = result.stdout + result.stderr
            self.assertEqual(result.returncode, 0, output)
            self.assertIn("executed=10 passed=10 failed=0 skipped=0 refused=0", output)
