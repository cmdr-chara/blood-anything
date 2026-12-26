import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = '[package]\nname = "{}"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n'

DEP = r'''
pub trait Pix: Copy + Clone { type Subpixel: Copy + Clone; }
pub struct G<P, Container> { pub data: Container, pub n: u32, pub marker: core::marker::PhantomData<P> }
impl<P: Pix, Container: Clone> Clone for G<P, Container> {
    fn clone(&self) -> Self {
        G { data: self.data.clone(), n: self.n, marker: core::marker::PhantomData }
    }
}
pub struct BadG<P, Container> { pub data: Container, pub n: u32, pub marker: core::marker::PhantomData<P> }
static COUNT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
impl<P: Pix, Container: Clone> Clone for BadG<P, Container> {
    fn clone(&self) -> Self {
        COUNT.fetch_add(1, core::sync::atomic::Ordering::SeqCst);
        BadG { data: self.data.clone(), n: self.n, marker: core::marker::PhantomData }
    }
}
pub struct LoopG<P, Container> { pub data: Container, pub n: u32, pub marker: core::marker::PhantomData<P> }
impl<P: Pix, Container: Clone> Clone for LoopG<P, Container> {
    fn clone(&self) -> Self {
        let _out: Self = LoopG { data: self.data.clone(), n: self.n, marker: core::marker::PhantomData };
        loop {}
    }
}
pub struct EffectZ;
static ZCOUNT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
impl Clone for EffectZ {
    fn clone(&self) -> Self {
        ZCOUNT.fetch_add(1, core::sync::atomic::Ordering::SeqCst);
        EffectZ
    }
}
pub struct ZG<P, Container> { pub data: Container, pub z: EffectZ, pub marker: core::marker::PhantomData<P> }
impl<P: Pix, Container: Clone> Clone for ZG<P, Container> {
    fn clone(&self) -> Self {
        ZG { data: self.data.clone(), z: self.z.clone(), marker: core::marker::PhantomData }
    }
}
pub struct DeadG<P, Container> { pub data: Container, pub n: u32, pub marker: core::marker::PhantomData<P> }
impl<P: Pix, Container: Clone> Clone for DeadG<P, Container> {
    fn clone(&self) -> Self {
        let _dead = self.n / self.n;
        DeadG { data: self.data.clone(), n: self.n, marker: core::marker::PhantomData }
    }
}
'''

APP = r'''
use dep::{BadG, DeadG, G, LoopG, Pix, ZG};
#[derive(Clone, Copy)]
pub struct Band;
impl Pix for Band { type Subpixel = u8; }
pub fn usegeneric<P: Pix>(x: &G<P, Vec<P::Subpixel>>) -> G<P, Vec<P::Subpixel>> { x.clone() }
pub fn concrete(x: &G<Band, Vec<u8>>) -> G<Band, Vec<u8>> { usegeneric(x) }
pub fn usebad<P: Pix>(x: &BadG<P, Vec<P::Subpixel>>) -> BadG<P, Vec<P::Subpixel>> { x.clone() }
pub fn useloop<P: Pix>(x: &LoopG<P, Vec<P::Subpixel>>) -> LoopG<P, Vec<P::Subpixel>> { x.clone() }
pub fn usez<P: Pix>(x: &ZG<P, Vec<P::Subpixel>>) -> ZG<P, Vec<P::Subpixel>> { x.clone() }
pub fn usedead<P: Pix>(x: &DeadG<P, Vec<P::Subpixel>>) -> DeadG<P, Vec<P::Subpixel>> { x.clone() }
'''

MAIN = r'''
use app::*;
use dep::G;
fn vec_literal(v: &[u8]) -> String {
    let parts: Vec<String> = v.iter().map(|x| format!("{}u8", x)).collect();
    format!("[{}]", parts.join(", "))
}
fn main() {
    let source = G::<Band, Vec<u8>> { data: vec![7, 8], n: 9, marker: core::marker::PhantomData };
    let direct = usegeneric(&source);
    println!("    assert direct.data == {}", vec_literal(&direct.data));
    println!("    assert direct.n == {}", direct.n);
    let source2 = G::<Band, Vec<u8>> { data: vec![3, 4], n: 5, marker: core::marker::PhantomData };
    let cloned = concrete(&source2);
    println!("    assert cloned.data == {}", vec_literal(&cloned.data));
    println!("    assert cloned.n == {}", cloned.n);
}
'''


class CrossCrateStructuralClone(unittest.TestCase):
    def test_projection_bearing_manual_clone_is_proven_and_effectful_clone_rejected(self):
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
            self.assertIsNone(functions["usegeneric"]["todo"])
            self.assertIsNone(functions["concrete"]["todo"])
            for name in ("usebad", "useloop", "usez", "usedead"):
                self.assertEqual(
                    functions[name]["todo"],
                    "clone of a type with a handwritten Clone impl",
                    name,
                )
            blood = (port / "port.blood").read_text()
            self.assertIn("(x).clone()", blood)

            oracle = subprocess.run(
                ["cargo", "run", "--quiet"],
                cwd=root / "app", check=True, capture_output=True, text=True, timeout=300,
            ).stdout
            test = '''

impl BaTrait_dep_Pix<u8> for Band {
}

test "cross crate structural clone direct generic literals" {
    let source = Ext_dep__G<Band, Vec<u8>> { data: [7u8, 8u8], n: 9, marker: () }
    let direct = usegeneric<u8, Band>(source)
    let source2 = Ext_dep__G<Band, Vec<u8>> { data: [3u8, 4u8], n: 5, marker: () }
    let cloned = concrete(source2)
''' + oracle + '''}
'''
            with (port / "port.blood").open("a") as output:
                output.write(test)
            env = os.environ.copy()
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            env.setdefault("BLOOD_CC", "clang-19")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(root / "blood-db")],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = result.stdout + result.stderr
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output, output[-2000:])


if __name__ == "__main__":
    unittest.main()
