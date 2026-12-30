import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from tests.fold_witness import streamed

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

#[derive(Clone, Copy)]
pub struct Stateful { pub count: u64 }
impl CFn<u64> for Stateful {
    type Out = u64;
    fn call(&mut self, t: u64) -> u64 {
        self.count += 1;
        t * 10 + self.count
    }
}

pub fn copied<I,F>(m:M<I,F>, mut callback:F) -> (u64,u64)
where I: Iterator<Item=u64>, F: CFn<u64,Out=u64> + Copy {
    let output = m.iter.fold(10, move |acc,v| acc + callback.call(v));
    (output,callback.call(0))
}
pub fn copied_callback<I:Iterator<Item=u64>, G: FnMut(u64,u64)->u64 + Copy>(input:M<I,u64>, mut cb:G) -> (u64,u64) {
    let output = input.iter.fold(10, move |acc,v| cb(acc, v));
    (output,cb(0,0))
}
pub struct Override;
impl Iterator for Override {
    type Item = u64;
    fn next(&mut self) -> Option<u64> { None }
    fn fold<B, F:FnMut(B,u64)->B>(self, init:B, mut f:F) -> B { f(init, 100) }
}
pub fn fold_concrete<I:Iterator<Item=u64>>(m:M<I,Stateful>) -> u64 {
    let mut f = m.f;
    m.iter.fold(7, move |a,v| a + f.call(v))
}
pub fn drive_concrete() -> u64 {
    fold_concrete(M { iter:Wheel{index:0,end:3}, f:Stateful{count:0} })
}
pub fn drive_override() -> u64 {
    fold_concrete(M { iter:Override, f:Stateful{count:0} })
}
"""

ORACLE_MAIN = r"""
fn main() {
    let m = M { iter: Wheel { index: 0, end: 3 }, f: Stateful { count: 0 } };
    println!("r:{}", m.fold_it(100u64, |a, v| a + v));
    let m = M { iter: Wheel { index: 0, end: 3 }, f: Stateful { count: 0 } };
    assert_eq!(copied(m, Stateful { count: 0 }), (76, 1));
    assert_eq!(drive_concrete(), 73);
    assert_eq!(drive_override(), 1008);
    let m = M { iter: Wheel { index: 0, end: 0 }, f: Stateful { count: 0 } };
    println!("empty:{}", m.fold_it(7u64, |acc, v| acc + v));
    fn direct<I, F>(x: M<I, F>) -> u64
    where I: Iterator<Item = u64>, F: CFn<u64, Out = u64> {
        x.fold_it(0u64, |acc, v| acc * 2 + v)
    }
    println!("direct:{}", direct(M { iter: Wheel { index: 4, end: 5 }, f: Stateful { count: 10 } }));
}
"""

# Projected move captures require tracking the individual field.
NEGATIVE = r"""
pub trait CFn<T> {
    type Out;
    fn call(&mut self, t: T) -> Self::Out;
}
pub struct M<I, F> { pub iter: I, pub f: F }
impl<I, F> M<I, F>
where I: Iterator<Item = u64>, F: CFn<u64, Out = u64> {
    pub fn fold_projected(self, init: u64, mut fold_f: impl FnMut(u64, u64) -> u64) -> u64 {
        let mut wrapped = (self.f, 0u64);
        self.iter.fold(init, move |acc, v| fold_f(acc, wrapped.0.call(v)))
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

@derive(Copy)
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

priv fn hit() -> u64 {
    let input = M<W, St> { iter: W { index: 0, end: 3 }, f: St { count: 0 } }
    M_I__F__fold_it<u64, W, u64, St, u64, Plus>(move input, move 100, move Plus { extra: 0 })
}

priv fn empty() -> u64 {
    let input = M<W, St> { iter: W { index: 0, end: 0 }, f: St { count: 0 } }
    M_I__F__fold_it<u64, W, u64, St, u64, Plus>(move input, move 7, move Plus { extra: 0 })
}

test "move capture fnmut fold direct generic" {
    assert hit() == 166u64
    assert empty() == 7u64
    let direct = M<W, St> { iter: W { index: 4, end: 5 }, f: St { count: 10 } }
    assert M_I__F__fold_it<u64, W, u64, St, u64, Plus>(move direct, move 0, move Plus { extra: 0 }) == 61u64
    let m = M<W, St> { iter: W { index: 0, end: 3 }, f: St { count: 0 } }
    assert copied<W, St>(move m, move St { count: 0 }) == (76u64, 1u64)
    let normal = M<Wheel, Stateful> { iter: Wheel { index: 0, end: 3 }, f: Stateful { count: 0 } }
    assert fold_concrete<Wheel>(move normal) == 73u64
    assert drive_concrete() == 73u64
    let special = M<Override, Stateful> { iter: Override {}, f: Stateful { count: 0 } }
    assert fold_concrete__Override(move special) == 1008u64
    assert drive_override() == 1008u64
}
"""


REAL_WITNESS = r"""
@derive(Copy)
pub struct RW { pub index: u64, pub end: u64 }

impl BaTrait_std_iter_Iterator<u64> for RW {
    fn all_G(mut arg0: Self, arg1: (move u64) -> bool) -> bool { loop { match BaTrait_std_iter_Iterator.next(mut arg0) { .Some(v) => { if !arg1(move v) { return false } }, .None => return true } } }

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

impl BaTrait_std_iter_DoubleEndedIterator<u64> for RW {
    fn next_back(mut arg0: Self) -> Option<u64> {
        if arg0.index >= arg0.end { Option<u64>.None } else {
            arg0.end -= 1
            Option<u64>.Some(arg0.end + 1)
        }
    }
    fn nth_back(mut arg0: Self, move arg1: u64) -> Option<u64> {
        if arg1 < arg0.end - arg0.index { arg0.end -= arg1 } else { arg0.end = arg0.index }
        BaTrait_std_iter_DoubleEndedIterator.next_back(mut arg0)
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
        this.extra += 1
        arg0 * 2 + arg1 + this.extra
    }
}
"""

REAL_ORACLE = r"""
#[macro_use]
#[path = "IMPL_MACROS"]
mod impl_macros;
#[path = "MAP_SOURCE"]
mod map;

struct State(u64);
impl map::MapSpecialCaseFn<u64> for State {
    type Out = u64;
    fn call(&mut self, item: u64) -> u64 {
        self.0 += 1;
        item * 10 + self.0
    }
}

fn main() {
    for end in 0..=5 {
        for start in 0..=end {
            for reverse in [false, true] {
                let m = map::MapSpecialCase { iter: (start+1)..(end+1), f: State(4) };
                let mut calls = 0;
                let op = move |a, x| { calls += 1; a * 2 + x + calls };
                let value = if reverse { m.rfold(7u64, op) } else { m.fold(7u64, op) };
                println!("{} {start} {end} {value}", if reverse { "rfold" } else { "fold" });
            }
        }
    }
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
            ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", "-O", str(src), "-o", str(binary)],
            capture_output=True,
            text=True,
        )
        self.assertEqual(build.returncode, 0, build.stderr[-2000:])
        return subprocess.run([binary], check=True, capture_output=True, text=True).stdout

    def test_stateful_capture_matches_rust(self):
        oracle = self.rust_oracle(STANDALONE, ORACLE_MAIN)
        self.assertIn("r:166", oracle)
        self.assertIn("empty:7", oracle)
        self.assertIn("direct:61", oracle)
        out = self.translate(STANDALONE)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNone(items["M::<I, F>::fold_it"]["todo"])
        self.assertEqual(items["copied_callback"]["todo"], "owned iterator callback capture")
        test = out / "witness.blood"
        test.write_text("namespace baport\n" + BLOOD_TEST + streamed("W", "u64"))
        native, check = run_native_and_check(out, test)
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertTrue(json.loads(check.stdout)["ok"])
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
        self.assertIsNone(items[key.replace("Iterator>::fold", "DoubleEndedIterator>::rfold")]["todo"])
        source = REAL_ORACLE.replace("IMPL_MACROS", (CHECKOUT / "src/impl_macros.rs").as_posix())
        source = source.replace("MAP_SOURCE", (CHECKOUT / "src/adaptors/map.rs").as_posix())
        results = self.rust_oracle(source, "").splitlines()
        self.assertEqual(len(results), 42)
        cases = []
        for row in results:
            method, start, end, value = row.split()
            cases.append(f"""
test "{method} {start} {end}" {{
    let input = MapSpecialCase<RW, RSt> {{ iter: RW {{ index: {start}, end: {end} }}, f: RSt {{ count: 4 }} }}
    let actual = adaptors__map__MapSpecialCase_I__R__{method}<u64, RW, u64, RSt, u64, RPlus>(
        move input, move 7, move RPlus {{ extra: 0 }})
    assert actual == {value}u64
}}
""")
        key = "<adaptors::Tuple1Combination<I> as std::iter::Iterator>::fold"
        self.assertIsNone(items[key]["todo"])
        # Tuple1Combination lives in a private module. Compile its original
        # definition and impls with the crate's SizeHint alias.
        adapters = (CHECKOUT / "src/adaptors/mod.rs").read_text()
        start = adapters.index("pub struct Tuple1Combination")
        end = adapters.index("impl<I: Iterator> HasCombination", start)
        tuples = self.rust_oracle(
            "type SizeHint = (usize, Option<usize>);\n" + adapters[start:end],
            """
fn main() {
    for end in 0u64..=5 {
        for start in 0..=end {
            let input = Tuple1Combination::from((start + 1)..(end + 1));
            let mut calls = 0u64;
            let value = input.fold(7u64, |a, (x,)| {
                calls += 1;
                a * 10 + x + calls
            });
            println!("{start} {end} {value} {calls}");
        }
    }
}
""",
        ).splitlines()
        self.assertEqual(len(tuples), 21)
        for row in tuples:
            start, end, value, calls = row.split()
            cases.append(f"""
test "tuple fold {start} {end}" {{
    let cursor = RW {{ index: {start}, end: {end} }}
    let input = adaptors__Tuple1Combination_I__from<RW>(move cursor)
    let calls = 0u64
    let value = adaptors__Tuple1Combination_I__fold<u64, RW, u64>(move input, move 7u64,
        {{ (move a: u64, move x: BaTuple1<u64>) -> u64 => {{
            calls += 1u64
            a * 10u64 + x.field0 + calls
        }} }})
    assert value == {value}u64
    assert calls == {calls}u64
}}
""")
        test = port / "msc_test.blood"
        test.write_text("namespace baport\n" + REAL_WITNESS + streamed("RW", "u64") + "".join(cases))
        native, check = run_native_and_check(port, test)
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        self.assertIn("picked=63 executed=63 passed=63 failed=0 skipped=0 refused=0", native.stdout)
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertTrue(json.loads(check.stdout)["ok"])
        self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
