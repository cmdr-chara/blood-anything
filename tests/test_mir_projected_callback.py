import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


DEP = r"""
pub fn generate<F>(width: u32, height: u32, mut f: F) -> Vec<u32>
where
    F: FnMut(u32, u32) -> u32,
{
    let mut result = Vec::new();
    let mut y = 0;
    while y < height {
        let mut x = 0;
        while x < width {
            result.push(f(x, y));
            x += 1;
        }
        y += 1;
    }
    result
}
pub fn duplicate<F>(mut f: F) -> u32
where
    F: FnMut(u32, u32) -> u32 + Copy,
{
    let mut other = f;
    f(0, 1) + other(1, 0)
}
pub fn after<F: FnMut(u32, u32) -> u32>(mut callback: F, v: u32) -> u32 {
    callback(v, 1)
}
"""

APP = r"""
use moveddep::generate;
pub trait Pixel {
    type Word;
    fn seed(&self) -> Self::Word;
}
#[derive(Clone, Copy)]
pub struct First(pub u32);
#[derive(Clone, Copy)]
pub struct Second(pub u32);
impl Pixel for First {
    type Word = u32;
    fn seed(&self) -> u32 {
        self.0
    }
}
impl Pixel for Second {
    type Word = u32;
    fn seed(&self) -> u32 {
        self.0 + 1
    }
}
pub fn pattern<P: Pixel<Word = u32>>(p: &P, w: u32, h: u32, k: u32) -> Vec<u32> {
    let mut start = p.seed();
    generate(w, h, move |x, y| {
        start += y * k + x;
        start
    })
}
pub fn first(a: &First) -> Vec<u32> {
    pattern(a, 3, 2, 10)
}
pub fn second(a: &Second) -> Vec<u32> {
    pattern(a, 2, 3, 20)
}
pub fn borrowed(k: &mut u32) -> Vec<u32> {
    generate(1, 3, |x, y| {
        *k += x + y;
        *k
    })
}
pub fn copied(mut k: u32) -> u32 {
    moveddep::duplicate(move |x, y| {
        k += x + y;
        k
    })
}
pub fn projected(mut pair: (u32, u32)) -> Vec<u32> {
    generate(3, 1, move |x, y| {
        pair.0 += x + y;
        pair.0
    })
}
pub fn owned(v: Vec<u32>) -> Vec<u32> {
    generate(1, 1, move |x, y| v[0] + x + y)
}
pub fn capture_order(mut k: u32) -> u32 {
    moveddep::after(move |x, y| k + x + y, { k = 24; k })
}
"""

ORACLE = r"""
use movedapp::{capture_order, first, second, pattern, First, Second};
fn main() {
    println!("{}", capture_order(10));
    for seed in [0, 19, 1000] {
        let a = first(&First(seed));
        let b = second(&Second(seed));
        assert_eq!(a, pattern(&First(seed), 3, 2, 10));
        assert_eq!(b, pattern(&Second(seed), 2, 3, 20));
        println!("{seed} {a:?}");
        println!("{seed} {b:?}");
    }
    assert!(pattern(&First(u32::MAX), 0, 3, 10).is_empty());
    assert!(std::panic::catch_unwind(|| first(&First(u32::MAX))).is_err());
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class CapturedCallback(unittest.TestCase):
    def test_projected_seed_and_fn_mut(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            app = root / "movedapp"
            port = root / "port"
            for name, code in [("moveddep", DEP), ("movedapp", APP)]:
                crate = root / name
                (crate / "src").mkdir(parents=True)
                manifest = f'[package]\nname="{name}"\nversion="0.1.0"\nedition="2021"\n'
                if crate == app:
                    manifest += '[dependencies]\nmoveddep={path="../moveddep"}\n'
                (crate / "Cargo.toml").write_text(manifest)
                (crate / "src/lib.rs").write_text(code)
            subprocess.run([*CLI, app / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            blocked = {f["name"] for f in report["functions"] if f["todo"]}
            self.assertEqual(blocked, {"borrowed", "copied", "projected", "owned"})
            subprocess.run(["blood", "check", "--json", "--all-errors"], cwd=port,
                           check=True, stdout=subprocess.DEVNULL)
            (app / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=app, text=True, capture_output=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            code = """namespace baport
test "empty" {
    let p = First { field0: 4294967295u32 }
    assert pattern<First>(p, 0, 3, 10).len() == 0u64
}
"""
            order, *rows = oracle.stdout.splitlines()
            code += f'test "capture before later argument" {{ assert capture_order(10) == {order}u32 }}\n'
            for i, row in enumerate(rows):
                seed, values = row.split(" ", 1)
                pixel, args = ("First", "3, 2, 10") if i % 2 == 0 else ("Second", "2, 3, 20")
                code += f"""
test "{pixel} seed {seed}" {{
    let p = {pixel} {{ field0: {seed}u32 }}
    let a = pattern<{pixel}>(p, {args})
    let b = pattern__{pixel}(p, {args})
    let c = {pixel.lower()}(p)
"""
                data = json.loads(values)
                for name in "abc":
                    code += f"    assert {name}.len() == {len(data)}u64\n"
                    for index, value in enumerate(data):
                        code += f"    assert {name}[{index}] == {value}u32\n"
                code += "}\n"
            tests = port / "capture_test.blood"
            tests.write_text(code)
            self.native(port, 8, 0)
            tests.write_text("""namespace baport
test "second callback overflows" {
    let p = First { field0: 4294967295u32 }
    let output = first(p)
}
""")
            self.native(port, 0, 1)

    def native(self, port, passed, failed):
        result = subprocess.run(
            ["blood", "test", "--engine", "native"], cwd=port, text=True,
            env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True,
        )
        output = result.stdout + result.stderr
        self.assertIn(f"executed={passed + failed} passed={passed} failed={failed} "
                      "skipped=0 refused=0", output, output[:1500])
        self.assertEqual(result.returncode == 0, failed == 0, output)
