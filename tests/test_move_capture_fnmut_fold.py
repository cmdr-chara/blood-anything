import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
CHECKOUT = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", ROOT.parent / "clones" / "itertools"))


def installed():
    return shutil.which("blood") and shutil.which("rustup")


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


def run_native_and_check(port, test):
    env = blood_env()
    native = subprocess.run(
        ["blood", "test", "--engine", "native", "--db", port / "native-db", test],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    return native, subprocess.run(
        ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )


# A move-captured FnMut param-typed local invoked inside an inlined fold
# callback. The capture uses the same mutable slot, so the stateful
# mutations of f must persist across iterations exactly like the moved
# closure's own state in Rust.
STANDALONE = r"""
pub trait CFn<T> {
    type Out;
    fn call(&mut self, t: T) -> Self::Out;
}
pub struct M<I, F> { pub iter: I, pub f: F }
impl<I, F> M<I, F>
where I: Iterator, F: CFn<I::Item> {
    pub fn fold_it<Acc, G>(self, init: Acc, mut fold_f: G) -> Acc
    where G: FnMut(Acc, F::Out) -> Acc {
        let mut f = self.f;
        self.iter.fold(init, move |acc, v| fold_f(acc, f.call(v)))
    }
}

#[derive(Clone, Copy)]
pub struct Wheel { pub index: u64, pub end: u64 }
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.index >= self.end { None } else {
            let at = self.index;
            self.index += 1;
            Some(at + 1)
        }
    }
}

pub struct Stateful { pub count: u64 }
impl CFn<u64> for Stateful {
    type Out = u64;
    fn call(&mut self, t: u64) -> u64 {
        self.count += 1;
        t * 10 + self.count
    }
}

pub fn concrete() -> u64 {
    let m = M { iter: Wheel { index: 0, end: 3 }, f: Stateful { count: 0 } };
    m.fold_it(100u64, |acc, v| acc + v)
}
"""

ORACLE_MAIN = r"""
fn main() {
    println!("r:{}", concrete());
    let m = M { iter: Wheel { index: 0, end: 0 }, f: Stateful { count: 0 } };
    println!("empty:{}", m.fold_it(7u64, |acc, v| acc + v));
    fn direct<I, F>(x: M<I, F>) -> u64
    where I: Iterator<Item = u64>, F: CFn<u64, Out = u64> {
        x.fold_it(0u64, |acc, v| acc * 2 + v)
    }
    println!("direct:{}", direct(M { iter: Wheel { index: 4, end: 5 }, f: Stateful { count: 10 } }));
}
"""

# Failing closure state must not leak into the outer slot in a way Rust
# forbids: after the move capture, rebinding f is illegal in Rust, so no
# program can observe a difference. The negative case is a capture with a
# projection, which stays conservative.
NEGATIVE = r"""
pub trait CFn<T> {
    type Out;
    fn call(&mut self, t: T) -> Self::Out;
}
pub struct M<I, F> { pub iter: I, pub f: F }
impl<I, F> M<I, F>
where I: Iterator<Item = u64>, F: CFn<u64, Out = u64> {
    pub fn fold_projected(mut self, init: u64, mut fold_f: impl FnMut(u64, u64) -> u64) -> u64 {
        self.iter.fold(init, move |acc, v| fold_f(acc, self.f.call(v)))
    }
}
"""

BLOOD_TEST = r"""
@derive(Copy)
pub struct W { pub index: u64, pub end: u64 }

impl BaTrait_std_iter_Iterator<u64> for W {
    fn next(mut arg0: Self) -> Option<u64> {
        if arg0.index >= arg0.end { Option<u64>.None } else {
            let at = arg0.index
            arg0.index += 1
            Option<u64>.Some(at + 1)
        }
    }
}

pub struct St { pub count: u64 }

impl BaTrait_CFn<u64, u64> for St {
    fn call_T(mut arg0: Self, move arg1: u64) -> u64 {
        arg0.count += 1
        arg1 * 10 + arg0.count
    }
}

pub struct Plus { pub extra: u64 }

impl BaFnMutVV<u64, u64, u64> for Plus {
    fn invoke(mut this: Self, move arg0: u64, move arg1: u64) -> u64 {
        arg0 + arg1 + this.extra
    }
}

fn hit() -> u64 {
    let input = M<W, St> { iter: W { index: 0, end: 3 }, f: St { count: 0 } }
    M_I__F__fold_it<u64, W, u64, St, u64, Plus>(move input, move 100, move Plus { extra: 0 })
}

fn empty() -> u64 {
    let input = M<W, St> { iter: W { index: 0, end: 0 }, f: St { count: 0 } }
    M_I__F__fold_it<u64, W, u64, St, u64, Plus>(move input, move 7, move Plus { extra: 0 })
}

test "move capture fnmut fold direct generic" {
    assert hit() == 166u64
    assert empty() == 7u64
}
"""


REAL_WITNESS = r"""
@derive(Copy)
pub struct RW { pub index: u64, pub end: u64 }

impl BaTrait_std_iter_Iterator<u64> for RW {
    fn count(move arg0: Self) -> u64 { arg0.end - arg0.index }
    fn item_clone(arg0: u64) -> u64 { arg0 }
    fn item_cmp(arg0: u64, arg1: u64) -> Ext_std__cmp__Ordering { Ext_std__cmp__Ordering.Equal }
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<u64> { [] }
    fn item_eq(arg0: u64, arg1: u64) -> bool { arg0 == arg1 }
    fn item_lt(arg0: u64, arg1: u64) -> bool { arg0 < arg1 }
    fn item_ne(arg0: u64, arg1: u64) -> bool { arg0 != arg1 }
    fn last(move arg0: Self) -> Option<u64> { Option<u64>.None }
    fn next(mut arg0: Self) -> Option<u64> {
        if arg0.index >= arg0.end { Option<u64>.None } else {
            let at = arg0.index
            arg0.index += 1
            Option<u64>.Some(at + 1)
        }
    }
    fn nth(mut arg0: Self, move arg1: u64) -> Option<u64> {
        let advanced = arg0.index + arg1
        if advanced < arg0.end { arg0.index = advanced } else { arg0.index = arg0.end }
        BaTrait_std_iter_Iterator.next(mut arg0)
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        let n = arg0.end - arg0.index
        (n, Option<u64>.Some(n))
    }
}

pub struct RSt { pub count: u64 }

impl BaTrait_adaptors_map_MapSpecialCaseFn<u64, u64> for RSt {
    fn call_T(mut arg0: Self, move arg1: u64) -> u64 {
        arg0.count += 1
        arg1 * 10 + arg0.count
    }
}

pub struct RPlus { pub extra: u64 }

impl BaFnMutVV<u64, u64, u64> for RPlus {
    fn invoke(mut this: Self, move arg0: u64, move arg1: u64) -> u64 {
        arg0 + arg1 + this.extra
    }
}

fn real_hit() -> u64 {
    let input = MapSpecialCase<RW, RSt> { iter: RW { index: 0, end: 3 }, f: RSt { count: 0 } }
    adaptors__map__MapSpecialCase_I__R__fold<u64, RW, u64, RSt, u64, RPlus>(move input, move 100, move RPlus { extra: 0 })
}

fn real_empty() -> u64 {
    let input = MapSpecialCase<RW, RSt> { iter: RW { index: 0, end: 0 }, f: RSt { count: 0 } }
    adaptors__map__MapSpecialCase_I__R__fold<u64, RW, u64, RSt, u64, RPlus>(move input, move 7, move RPlus { extra: 0 })
}

test "map special case fold real direct generic" {
    assert real_hit() == 166u64
    assert real_empty() == 7u64
}
"""


@unittest.skipUnless(installed(), "blood/rustup missing")
class MoveCaptureFnMutFold(unittest.TestCase):
    def translate(self, source, name="probe"):
        tmp = Path(tempfile.mkdtemp(prefix="ba-msc-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        src = tmp / f"{name}.rs"
        src.write_text(source)
        out = tmp / "port"
        result = subprocess.run(
            CLI + [str(src), str(out)],
            capture_output=True,
            text=True,
            env=blood_env(),
        )
        self.assertEqual(result.returncode, 0, result.stderr[-2000:])
        return out

    def rust_oracle(self, source, main):
        tmp = Path(tempfile.mkdtemp(prefix="ba-msc-oracle-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        src = tmp / "main.rs"
        src.write_text(source + main)
        binary = tmp / "oracle"
        build = subprocess.run(
            ["rustup", "run", TOOLCHAIN, "rustc", "-O", str(src), "-o", str(binary)],
            capture_output=True,
            text=True,
        )
        self.assertEqual(build.returncode, 0, build.stderr[-2000:])
        return subprocess.run([binary], capture_output=True, text=True).stdout

    def test_stateful_capture_matches_rust(self):
        oracle = self.rust_oracle(STANDALONE, ORACLE_MAIN)
        self.assertIn("r:166", oracle)
        self.assertIn("empty:7", oracle)
        self.assertIn("direct:61", oracle)
        out = self.translate(STANDALONE)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNone(items["M::<I, F>::fold_it"]["todo"])
        test = out / "witness.blood"
        test.write_text("namespace baport\n" + BLOOD_TEST)
        native, check = run_native_and_check(out, test)
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        self.assertIn("executed=1 passed=1 failed=0", native.stdout)
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    def test_projected_capture_conservative(self):
        out = self.translate(NEGATIVE)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertEqual(items["M::<I, F>::fold_projected"]["todo"], "projected iterator capture by value")


    def test_itertools_map_special_case_fold_direct_generic(self):
        checkout = CHECKOUT / "Cargo.toml"
        if not checkout.exists():
            self.skipTest("itertools checkout missing")
        tmp = Path(tempfile.mkdtemp(prefix="ba-msc-real-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        port = tmp / "port"
        result = subprocess.run(
            CLI + [str(checkout), str(port)],
            capture_output=True,
            text=True,
            env=blood_env(),
        )
        self.assertEqual(result.returncode, 0, result.stderr[-2000:])
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        key = "<adaptors::map::MapSpecialCase<I, R> as std::iter::Iterator>::fold"
        self.assertIsNone(items[key]["todo"])
        test = port / "msc_test.blood"
        test.write_text("namespace baport\n" + REAL_WITNESS)
        native, check = run_native_and_check(port, test)
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        self.assertIn("executed=1 passed=1 failed=0", native.stdout)
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
