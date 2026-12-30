import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = '[package]\nname = "{}"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n'

DEP = r'''
pub trait Pick<Out> {
    fn pick(&self) -> Out;
}
pub struct Pair<T>(pub T, pub T);
impl<T: Copy> Pick<T> for Pair<T> {
    fn pick(&self) -> T { self.0 }
}
impl<T: Copy> Pick<(T, T)> for Pair<T> {
    fn pick(&self) -> (T, T) { (self.0, self.1) }
}

pub trait Produce {
    type Out;
    fn make(&self) -> Self::Out;
}
pub struct Pack<T>(pub T);
impl<T: Copy> Produce for Pack<T> {
    type Out = T;
    fn make(&self) -> T { self.0 }
}
'''

APP = r'''
use dep::{Pack, Pair, Pick, Produce};

pub fn pickfirst<T: Copy>(pair: &Pair<T>) -> T
where
    Pair<T>: Pick<T>,
{
    pair.pick()
}

pub fn pickany<T: Copy, Out>(pair: &Pair<T>) -> Out
where
    Pair<T>: Pick<Out>,
{
    pair.pick()
}

pub fn pickpair<T: Copy>(pair: &Pair<T>) -> (T, T)
where
    Pair<T>: Pick<(T, T)>,
{
    pair.pick()
}

pub fn produceproven<T: Copy>(pack: &Pack<T>) -> T
where
    Pack<T>: Produce<Out = T>,
{
    pack.make()
}

pub fn produceunproven<T>(pack: &Pack<T>) -> T
where
    Pack<T>: Produce<Out = T>,
{
    pack.make()
}

pub fn direct_literals() -> (u8, u16) {
    let pair = Pair(3u8, 4u8);
    let pack = Pack(7u16);
    let _ = pickpair(&pair);
    (pickfirst(&pair), produceproven(&pack))
}
'''

ORACLE = r'''
test "coherent impl direct generic literals" {
    let pair = Ext_dep__Pair<u8> { field0: 3u8, field1: 4u8 }
    assert pickfirst<u8>(pair) == 3u8
    let pairagain = Ext_dep__Pair<u8> { field0: 5u8, field1: 6u8 }
    let picked = pickpair<u8>(pairagain)
    assert picked.0 == 5u8
    assert picked.1 == 6u8
    let pack = Ext_dep__Pack<u16> { field0: 7u16 }
    assert produceproven<u16>(pack) == 7u16
    let direct = direct_literals()
    assert direct.0 == 3u8
    assert direct.1 == 7u16
}
'''


class MirCoherentImpl(unittest.TestCase):
    def test_unique_instantiation_and_unproven_bounds(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            for name in ("dep", "app"):
                (root / name / "src").mkdir(parents=True)
                (root / name / "Cargo.toml").write_text(MANIFEST.format(name))
            with (root / "app/Cargo.toml").open("a") as manifest:
                manifest.write('[dependencies]\ndep = { path = "../dep" }\n')
            (root / "dep/src/lib.rs").write_text(DEP)
            (root / "app/src/lib.rs").write_text(APP)
            port = root / "port"
            subprocess.run(
                ["python3", "skills/blood-anything/scripts/ba.py", "translate",
                 str(root / "app/Cargo.toml"), str(port), "--rustc"],
                cwd=ROOT, check=True, capture_output=True, timeout=600,
            )
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(functions["pickfirst"]["todo"])
            self.assertIsNone(functions["pickpair"]["todo"])
            self.assertIsNone(functions["produceproven"]["todo"])
            self.assertIsNotNone(functions["pickany"]["todo"])
            self.assertIsNotNone(functions["produceunproven"]["todo"])

            blood = (port / "port.blood").read_text() + ORACLE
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
