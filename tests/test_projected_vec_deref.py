import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_typed import CLI, TOOLCHAIN, installed

MANIFEST = '''[package]
name = "probe"
version = "0.1.0"
edition = "2021"
[workspace]
'''

LIB = r'''
use std::marker::PhantomData;
use std::ops::Deref;

pub trait Pix: Copy {
    type Subpixel: Copy;
    const CHANNELS: u8;
}

pub struct Buffer<P, Container> {
    pub data: Container,
    pub len: u32,
    pub marker: PhantomData<P>,
}

impl<P: Pix, Container: Deref<Target = [P::Subpixel]>> Buffer<P, Container> {
    pub fn from_raw(len: u32, data: Container) -> Option<Self> {
        if data.len() < len as usize || P::CHANNELS == 0 {
            None
        } else {
            Some(Self { data, len, marker: PhantomData })
        }
    }
}

pub fn fromvec<P: Pix>(len: u32, data: Vec<P::Subpixel>) -> Option<Buffer<P, Vec<P::Subpixel>>> {
    Buffer::from_raw(len, data)
}

pub struct Holder<T>(pub Vec<T>);
impl<T> Deref for Holder<T> {
    type Target = [T];
    fn deref(&self) -> &[T] { &self.0 }
}

pub fn fromholder<P: Pix>(len: u32, data: Holder<P::Subpixel>) -> Option<Buffer<P, Holder<P::Subpixel>>> {
    Buffer::from_raw(len, data)
}

#[derive(Clone, Copy)]
pub struct Band(pub u8);
impl Pix for Band { type Subpixel = u8; const CHANNELS: u8 = 1; }

pub fn exact(data: Vec<u8>) -> usize {
    fromvec::<Band>(3, data).map(|buf| buf.data.len()).unwrap_or(0)
}
'''

MAIN = r'''
fn main() {
    println!("test \"projected vec deref direct generic\" {{");
    for (len, values) in [
        (3u32, vec![5u8, 7, 11]),
        (2u32, vec![5u8, 7, 11]),
        (4u32, vec![5u8, 7, 11]),
        (0u32, Vec::<u8>::new()),
    ] {
        let present = probe::fromvec::<probe::Band>(len, values.clone()).is_some();
        let blood_values = values.iter().map(|v| format!("{v}u8")).collect::<Vec<_>>().join(", ");
        println!(
            "    assert fromvec<u8, Band>({len}, [{blood_values}]).is_some() == {present}"
        );
    }
    println!("    assert exact([5u8, 7u8, 11u8]) == {}", probe::exact(vec![5, 7, 11]));
    println!("    assert exact([5u8, 7u8]) == {}", probe::exact(vec![5, 7]));
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ProjectedVecDeref(unittest.TestCase):
    def test_projected_vec_deref_forwarding(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(MANIFEST)
            (root / "src/lib.rs").write_text(LIB)
            (root / "src/main.rs").write_text(MAIN)
            port = root / "port"
            subprocess.run(
                [*CLI, root / "Cargo.toml", port],
                check=True, capture_output=True, timeout=600,
            )
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(functions["Buffer_P__Container__from_raw"]["todo"])
            self.assertIsNone(functions["fromvec"]["todo"])
            self.assertIsNone(functions["exact"]["todo"])
            self.assertEqual(functions["fromholder"]["todo"], "unresolved trait argument")
            blood = (port / "port.blood").read_text()
            self.assertIn("impl<T> BaTrait_std_ops_Deref<[T]> for Vec<T>", blood)

            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"], cwd=root, check=True,
                capture_output=True, text=True, timeout=300,
            ).stdout
            (port / "port.blood").write_text(blood + oracle)
            env = os.environ.copy()
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=port, env=env, check=True,
            )
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(root / "blood-db")],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = result.stdout + result.stderr
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output, output[-2500:])


if __name__ == "__main__":
    unittest.main()
