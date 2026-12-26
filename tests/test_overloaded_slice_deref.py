import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

MANIFEST = '''[package]
name = "probe"
version = "0.1.0"
edition = "2021"
[workspace]
'''

LIB = r'''
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};

pub trait Pix: Copy {
    type Subpixel: Copy;
    const CHANNELS: u8;
}

pub struct Buffer<P, C> {
    pub data: C,
    pub marker: PhantomData<P>,
}

impl<P: Pix, C: Deref<Target = [P::Subpixel]>> Buffer<P, C> {
    pub fn raw(&self) -> &[P::Subpixel] { &self.data }
    pub fn checked(&self, i: usize) -> Option<&P::Subpixel> { self.data.get(i) }
    pub fn ranged(&self, a: usize, b: usize) -> Option<&[P::Subpixel]> { self.data.get(a..b) }
}

pub fn checked_direct<P: Pix, C: Deref<Target = [P::Subpixel]>>(
    buf: &Buffer<P, C>,
    i: usize,
) -> Option<P::Subpixel> {
    buf.checked(i).copied()
}

#[derive(Clone, Copy)]
pub struct Band(pub u8);
impl Pix for Band {
    type Subpixel = u8;
    const CHANNELS: u8 = 1;
}

pub fn checked_vec(data: Vec<u8>, i: usize) -> Option<u8> {
    let buf = Buffer::<Band, Vec<u8>> { data, marker: PhantomData };
    checked_direct(&buf, i)
}

pub struct Holder(pub Vec<u8>);
impl Deref for Holder {
    type Target = [u8];
    fn deref(&self) -> &[u8] { &self.0 }
}

pub fn concrete_checked(h: Holder, i: usize) -> Option<u8> {
    h.get(i).copied()
}

pub struct MutBuf {
    pub data: Vec<u8>,
}
impl Deref for MutBuf {
    type Target = [u8];
    fn deref(&self) -> &[u8] { &self.data }
}
impl DerefMut for MutBuf {
    fn deref_mut(&mut self) -> &mut [u8] { &mut self.data }
}

pub fn mutable_first(mut x: MutBuf) -> u8 {
    x[0] = 9;
    x[0]
}
'''

MAIN = r'''
fn main() {
    println!("test \"overloaded slice deref\" {{");
    let values = vec![5u8, 7, 11];
    let buf = probe::Buffer::<probe::Band, Vec<u8>> {
        data: values.clone(),
        marker: std::marker::PhantomData,
    };
    for (index, expected) in [(0usize, Some(5u8)), (2, Some(11)), (3, None)] {
        let direct = probe::checked_direct(&buf, index);
        assert_eq!(direct, expected);
        println!(
            "    assert checked_direct<u8, Band, Vec<u8>>(Buffer<Band, Vec<u8>> {{ data: [5u8, 7u8, 11u8], marker: () }}, {index}) == {}",
            match direct {
                Some(value) => format!("Option<u8>.Some({value}u8)"),
                None => "Option<u8>.None".to_owned(),
            }
        );
    }
    for (index, values) in [
        (1usize, vec![5u8, 7, 11]),
        (3usize, vec![5u8, 7, 11]),
        (0usize, Vec::<u8>::new()),
    ] {
        let actual = probe::checked_vec(values.clone(), index);
        let blood_values = values.iter().map(|v| format!("{v}u8")).collect::<Vec<_>>().join(", ");
        println!(
            "    assert checked_vec([{blood_values}], {index}) == {}",
            match actual {
                Some(value) => format!("Option<u8>.Some({value}u8)"),
                None => "Option<u8>.None".to_owned(),
            }
        );
    }
    println!("}}");
}
'''


class OverloadedSliceDeref(unittest.TestCase):
    def test_shared_overloaded_slice_deref(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(MANIFEST)
            (root / "src/lib.rs").write_text(LIB)
            (root / "src/main.rs").write_text(MAIN)
            port = root / "port"
            subprocess.run(
                ["python3", "skills/blood-anything/scripts/ba.py", "translate",
                 str(root / "Cargo.toml"), str(port), "--rustc"],
                cwd=ROOT, check=True, capture_output=True, timeout=600,
            )
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            for name in [
                "Buffer_P__C__raw",
                "Buffer_P__C__checked",
                "Buffer_P__C__ranged",
                "checked_direct",
                "checked_vec",
            ]:
                self.assertIsNone(functions[name]["todo"], name)
            self.assertEqual(functions["concrete_checked"]["todo"], "overloaded slice dereference")
            self.assertEqual(functions["mutable_first"]["todo"], "overloaded index")

            blood = (port / "port.blood").read_text()
            self.assertIn("fn deref(arg0: Self) -> Self_Target from { arg0 }", blood)
            self.assertIn("C: BaTrait_std_ops_Deref<[P_Subpixel]>", blood)

            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, check=True,
                capture_output=True, text=True, timeout=300,
            ).stdout
            witness = (
                "impl<T> BaTrait_std_ops_Deref<[T]> for Vec<T> {\n"
                "    fn deref(arg0: Vec<T>) -> [T] { arg0[..] }\n"
                "}\n\n"
            )
            split = blood.index("pub fn Buffer_P__C__raw")
            blood = blood[:split] + witness + blood[split:] + oracle
            (port / "port.blood").write_text(blood)
            env = os.environ.copy()
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(root / "blood-db")],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = result.stdout + result.stderr
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output, output[-2500:])


if __name__ == "__main__":
    unittest.main()
