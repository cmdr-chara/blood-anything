import json
import os
import shutil
import subprocess
import sys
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

pub struct Window {
    pub data: Vec<u8>,
    pub offset: usize,
}
impl Deref for Window {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        let start = if self.offset < self.data.len() { self.offset } else { self.data.len() };
        &self.data[start..]
    }
}

pub fn checked_window(data: Vec<u8>, offset: usize, i: usize) -> Option<u8> {
    let w = Window { data, offset };
    let buf = Buffer::<Band, Window> { data: w, marker: PhantomData };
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

pub fn asmut_swap_ends(x: &mut MutBuf) {
    let n = x.data.len();
    let buf = x.as_mut();
    if n > 0 {
        let a = buf[0];
        let b = buf[n - 1];
        buf[0] = b;
        buf[n - 1] = a;
    }
}

pub struct OffsetMutBuf {
    pub data: Vec<u8>,
}
impl Deref for OffsetMutBuf {
    type Target = [u8];
    fn deref(&self) -> &[u8] { &self.data[1..] }
}
impl DerefMut for OffsetMutBuf {
    fn deref_mut(&mut self) -> &mut [u8] { &mut self.data[1..] }
}

pub fn offset_asmut_first(x: &mut OffsetMutBuf) -> u8 {
    let buf = x.as_mut();
    buf[0] = 9;
    buf[0]
}
'''

MAIN = r'''
use std::marker::PhantomData;

fn blood_u8s(values: &[u8]) -> String {
    values.iter().map(|v| format!("{v}u8")).collect::<Vec<_>>().join(", ")
}

fn blood_opt_u8(value: Option<u8>) -> String {
    match value {
        Some(value) => format!("Option<u8>.Some({value}u8)"),
        None => "Option<u8>.None".to_owned(),
    }
}

fn blood_opt_slice(value: Option<&[u8]>) -> String {
    match value {
        Some(values) => format!("Option<[u8]>.Some([{}])", blood_u8s(values)),
        None => "Option<[u8]>.None".to_owned(),
    }
}

fn buffer_literal() -> &'static str {
    "Buffer<Band, Vec<u8>> { data: [5u8, 7u8, 11u8], marker: () }"
}

fn window_buffer_literal(offset: usize) -> String {
    format!(
        "Buffer<Band, Window> {{ data: Window {{ data: [5u8, 7u8, 11u8], offset: {offset} }}, marker: () }}"
    )
}

fn main() {
    println!("test \"overloaded slice deref\" {{");
    let values = vec![5u8, 7, 11];
    let buf = probe::Buffer::<probe::Band, Vec<u8>> {
        data: values.clone(),
        marker: PhantomData,
    };

    let raw = buf.raw();
    println!(
        "    assert Buffer_P__C__raw<u8, Band, Vec<u8>>({}) == [{}]",
        buffer_literal(),
        blood_u8s(raw)
    );

    for (index, actual) in [(0usize, buf.checked(0)), (2, buf.checked(2)), (3, buf.checked(3))] {
        println!(
            "    assert Buffer_P__C__checked<u8, Band, Vec<u8>>({}, {index}) == {}",
            buffer_literal(),
            blood_opt_u8(actual.copied())
        );
    }

    for (start, end, actual) in [
        (0usize, 2usize, buf.ranged(0, 2)),
        (2, 1, buf.ranged(2, 1)),
        (0, 4, buf.ranged(0, 4)),
    ] {
        println!(
            "    assert Buffer_P__C__ranged<u8, Band, Vec<u8>>({}, {start}, {end}) == {}",
            buffer_literal(),
            blood_opt_slice(actual)
        );
    }

    for (index, expected) in [(0usize, Some(5u8)), (2, Some(11)), (3, None)] {
        let direct = probe::checked_direct(&buf, index);
        assert_eq!(direct, expected);
        println!(
            "    assert checked_direct<u8, Band, Vec<u8>>({}, {index}) == {}",
            buffer_literal(),
            blood_opt_u8(direct)
        );
    }
    for (offset, index) in [(0usize, 0usize), (1, 0), (1, 2), (3, 0), (4, 0)] {
        let buf = probe::Buffer::<probe::Band, probe::Window> {
            data: probe::Window { data: values.clone(), offset },
            marker: PhantomData,
        };
        let raw = buf.raw();
        println!(
            "    assert Buffer_P__C__raw<u8, Band, Window>({}) == [{}]",
            window_buffer_literal(offset),
            blood_u8s(raw)
        );
        let direct = probe::checked_direct(&buf, index);
        println!(
            "    assert checked_direct<u8, Band, Window>({}, {index}) == {}",
            window_buffer_literal(offset),
            blood_opt_u8(direct)
        );
        let indirect = probe::checked_window(values.clone(), offset, index);
        assert_eq!(direct, indirect);
        println!(
            "    assert checked_window([{}], {offset}, {index}) == {}",
            blood_u8s(&values),
            blood_opt_u8(indirect)
        );
    }

    for (index, values) in [
        (1usize, vec![5u8, 7, 11]),
        (3usize, vec![5u8, 7, 11]),
        (0usize, Vec::<u8>::new()),
    ] {
        let actual = probe::checked_vec(values.clone(), index);
        println!(
            "    assert checked_vec([{}], {index}) == {}",
            blood_u8s(&values),
            blood_opt_u8(actual)
        );
    }
    for (case, values) in [
        (0usize, vec![5u8, 7, 11, 13]),
        (1, vec![5u8]),
        (2, Vec::<u8>::new()),
    ] {
        let mut buf = probe::MutBuf { data: values.clone() };
        probe::asmut_swap_ends(&mut buf);
        println!("    let mutbuf{case} = MutBuf {{ data: [{}] }}", blood_u8s(&values));
        println!("    asmut_swap_ends(mut mutbuf{case})");
        for (index, value) in buf.data.iter().enumerate() {
            println!("    assert mutbuf{case}.data[{index}] == {value}u8");
        }
    }
    println!("}}");
}
'''


@unittest.skipUnless(shutil.which("blood"), "Blood toolchain not available")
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
                [sys.executable, "skills/blood-anything/scripts/ba.py", "translate",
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
                "Window_deref",
                "checked_window",
            ]:
                self.assertIsNone(functions[name]["todo"], name)
            self.assertIsNone(functions["asmut_swap_ends"]["todo"])
            self.assertEqual(functions["concrete_checked"]["todo"], "overloaded slice dereference")
            self.assertEqual(functions["mutable_first"]["todo"], "overloaded index")
            self.assertIsNotNone(functions["offset_asmut_first"]["todo"])

            blood = (port / "port.blood").read_text()
            self.assertIn("fn deref(arg0: Self) -> Self_Target from { arg0 }", blood)
            self.assertIn("C: BaTrait_std_ops_Deref<[P_Subpixel]>", blood)
            self.assertIn("impl BaTrait_std_ops_Deref<[u8]> for Vec<u8>", blood)
            self.assertIn("impl BaTrait_std_ops_Deref<[u8]> for Window", blood)

            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, check=True,
                capture_output=True, text=True, timeout=300,
            ).stdout

            blood_bin = shutil.which("blood")
            env = os.environ.copy()
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                [blood_bin, "check", "--json", "--all-errors", "--db", str(root / "check-db")],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(check.returncode, 0, (check.stdout + check.stderr)[-2500:])
            check_report = json.loads(check.stdout)
            self.assertTrue(check_report["ok"], check.stdout[-2500:])
            self.assertEqual(check_report.get("diagnostics", []), [], check.stdout[-2500:])

            (port / "port.blood").write_text(blood + oracle)
            result = subprocess.run(
                [blood_bin, "test", "--engine", "native", "--db", str(root / "test-db")],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = result.stdout + result.stderr
            self.assertEqual(result.returncode, 0, output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output, output[-2500:])


if __name__ == "__main__":
    unittest.main()
