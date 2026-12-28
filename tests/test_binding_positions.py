"""Impl binding positions: reordered, nested and repeated type parameters
in external impl self types must bind the correct instantiation, verified
against the cargo oracle."""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, str(ROOT / "skills/blood-anything/scripts/ba.py"), "translate", "--rustc"]

DEP = 'pub trait Chan {\n    const CHANNELS: usize;\n    fn count(&self) -> usize;\n}\n\npub struct Pix<T> {\n    pub data: T,\n}\n\nimpl<T: Copy> Chan for Pix<T> {\n    const CHANNELS: usize = 3;\n    fn count(&self) -> usize {\n        Self::CHANNELS\n    }\n}\n\npub struct Arr<T, const N: usize> {\n    pub data: [T; N],\n}\n\nimpl<T: Copy> Chan for Arr<T, 3> {\n    const CHANNELS: usize = 3;\n    fn count(&self) -> usize {\n        Self::CHANNELS + 100\n    }\n}\n\nimpl<T: Copy> Chan for Arr<T, 4> {\n    const CHANNELS: usize = 4;\n    fn count(&self) -> usize {\n        Self::CHANNELS + 100\n    }\n}\n\npub struct PairP<A, B> {\n    pub a: A,\n    pub b: B,\n}\n\npub trait PickT {\n    fn pick(&self) -> u32;\n}\n\nimpl<A: Copy, B: Copy + Into<u32>> PickT for PairP<B, A> {\n    fn pick(&self) -> u32 {\n        let v: u32 = self.a.into();\n        v + 1000\n    }\n}\n\npub struct WrapP<T> {\n    pub inner: T,\n}\n\nimpl<X: Copy + Into<u32>> PickT for WrapP<PairP<X, X>> {\n    fn pick(&self) -> u32 {\n        let a: u32 = self.inner.a.into();\n        let b: u32 = self.inner.b.into();\n        a + b + 2000\n    }\n}\n'

APP = 'pub fn probe(x: u32) -> u32 {\n    let p = csdep::Pix { data: x as u8 };\n    csdep::Chan::count(&p) as u32\n}\n\npub fn probe3(x: u32) -> u32 {\n    let a = csdep::Arr { data: [x as u8; 3] };\n    csdep::Chan::count(&a) as u32\n}\n\npub fn probe4(x: u32) -> u32 {\n    let a = csdep::Arr { data: [x as u8; 4] };\n    csdep::Chan::count(&a) as u32\n}\n\npub fn probe5(x: u32) -> u32 {\n    let p = csdep::PairP { a: x as u8, b: (x + 1) as u16 };\n    csdep::PickT::pick(&p)\n}\n\npub fn probe6(x: u32) -> u32 {\n    let p = csdep::WrapP { inner: csdep::PairP { a: x as u8, b: (x + 1) as u8 } };\n    csdep::PickT::pick(&p)\n}\n'

TEST = """namespace baport

test "binding_positions" {
    assert probe5(0u32) == 1000u32
    assert probe5(5u32) == 1005u32
    assert probe5(200u32) == 1200u32
    assert probe6(0u32) == 2001u32
    assert probe6(5u32) == 2011u32
    assert probe6(200u32) == 2401u32
}
"""


class BindingPositions(unittest.TestCase):
    def translate(self, tmp):
        root = Path(tmp)
        dep = root / "dep"
        app = root / "app"
        (dep / "src").mkdir(parents=True)
        (app / "src").mkdir(parents=True)
        (dep / "Cargo.toml").write_text(
            '[package]\nname = "csdep"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        (dep / "src" / "lib.rs").write_text(DEP)
        (app / "Cargo.toml").write_text(
            '[package]\nname = "csapp"\nversion = "0.1.0"\nedition = "2021"\n'
            '\n[dependencies]\ncsdep = { path = "../dep" }\n'
        )
        (app / "src" / "lib.rs").write_text(APP)
        out = root / "out"
        subprocess.run(CLI + [str(app / "Cargo.toml"), str(out)], capture_output=True, timeout=280)
        return out

    def test_reordered_nested_repeated_translate(self):
        with tempfile.TemporaryDirectory() as tmp:
            data = json.loads((self.translate(tmp) / "translation.json").read_text())
            by_name = {f["name"]: f for f in data["functions"]}
            for name in ["probe5", "probe6"]:
                self.assertIn(name, by_name)
                self.assertFalse(by_name[name].get("todo"), f"{name}: {by_name[name].get('todo')}")

    def test_differential_oracle(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = self.translate(tmp)
            (out / "bpt.blood").write_text(TEST)
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--json", "--db",
                 str(Path(tmp) / "dbt"), "bpt.blood"],
                capture_output=True, cwd=out, timeout=280, env=env,
            )
            result = json.loads(run.stdout.decode().strip().splitlines()[-1])
            self.assertEqual(result["executed"], 1)
            self.assertEqual(result["passed"], 1)
            self.assertEqual(result["failed"], 0)


if __name__ == "__main__":
    unittest.main()
