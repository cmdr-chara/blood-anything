import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
CHECKOUT = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", ROOT.parent / "clones" / "itertools"))

POSITIVE = r'''
pub struct Inc(pub u64);
impl Clone for Inc {
    fn clone(&self) -> Self { Inc(self.0 + 1) }
}
pub struct Wrap { pub value: Option<Option<Inc>> }
impl Clone for Wrap {
    fn clone(&self) -> Self { Wrap { value: self.value.clone() } }
}
pub fn clone_wrap(x: Wrap) -> Wrap { x.clone() }
pub fn read(x: Wrap) -> u64 {
    match x.value { Some(Some(v)) => v.0, Some(None) => 100, None => 200 }
}
pub fn caller() -> u64 { read(clone_wrap(Wrap { value: Some(Some(Inc(3))) })) }
pub fn clone_nested<T: Clone>(x: Option<Option<T>>) -> Option<Option<T>> { x.clone() }
pub fn generic_caller() -> u64 {
    match clone_nested(Some(Some(Inc(5)))) { Some(Some(v)) => v.0, _ => 0 }
}
pub fn clone_array<T: Clone>(x: [T; 3]) -> [T; 3] { x.clone() }
pub fn fixed_array_caller() -> u64 {
    let a = clone_array([Inc(1), Inc(2), Inc(3)]);
    a[0].0 * 100 + a[1].0 * 10 + a[2].0
}
pub fn clone_array0<T: Clone>(x: [T; 0]) -> [T; 0] { x.clone() }
pub fn zero_array_caller() -> u64 { clone_array0::<Inc>([]).len() as u64 }
pub fn borrowed_caller() -> u64 {
    let x = 7u64;
    let y = clone_nested(Some(Some(&x)));
    match y { Some(Some(v)) => *v, _ => 0 }
}
#[derive(Clone)]
pub struct LoanS<'a>(pub &'a String);
pub fn loan_caller() -> u64 {
    let s = "caffè東京".to_string();
    let y = clone_nested(Some(Some(LoanS(&s))));
    match y { Some(Some(v)) => v.0.len() as u64, _ => 0 }
}
pub fn forward_loan() -> u64 { loan_caller() }
'''

NEGATIVE = r'''
use std::cell::Cell;
pub struct Bad(pub u64);
static mut N: u64 = 0;
impl Clone for Bad {
    fn clone(&self) -> Self { unsafe { N += 1; Bad(N) } }
}
pub struct BadWrap { pub value: Option<Option<Bad>> }
impl Clone for BadWrap {
    fn clone(&self) -> Self { BadWrap { value: self.value.clone() } }
}
pub fn clone_nested<T: Clone>(x: Option<Option<T>>) -> Option<Option<T>> { x.clone() }
pub fn bad_caller() -> u64 {
    match clone_nested(Some(Some(Bad(5)))) { Some(Some(v)) => v.0, _ => 0 }
}
pub fn bad_wrap_caller(x: BadWrap) -> BadWrap { x.clone() }
pub fn clone_array_const<T: Clone, const N: usize>(x: [T; N]) -> [T; N] { x.clone() }

pub struct G<T>(pub T);
impl<T: Clone> Clone for G<T> {
    fn clone(&self) -> Self { G(self.0.clone()) }
}
pub fn clone_generic_leaf<T: Clone>(x: Option<Option<G<T>>>) -> Option<Option<G<T>>> { x.clone() }
pub fn clone_vec_leaf<T: Clone>(x: Option<Vec<T>>) -> Option<Vec<T>> { x.clone() }
#[derive(Clone)]
pub struct LoanC<'a>(pub &'a Cell<u64>);
pub fn cell_caller() -> u64 {
    let c = Cell::new(3u64);
    let y = clone_nested(Some(Some(LoanC(&c))));
    c.set(9);
    match y { Some(Some(v)) => v.0.get(), _ => 0 }
}
'''

ORACLE_MAIN = r'''
fn main() {
    println!("caller:{}", caller());
    println!("generic:{}", generic_caller());
    println!("array:{}", fixed_array_caller());
    println!("zero:{}", zero_array_caller());
    println!("borrowed:{}", borrowed_caller());
    println!("loan:{}", forward_loan());
    let direct = clone_nested(Some(Some(Inc(8))));
    println!("direct:{}", match direct { Some(Some(v)) => v.0, _ => 0 });
    let direct_array = clone_array([Inc(4), Inc(5), Inc(6)]);
    println!("direct_array:{}:{}:{}", direct_array[0].0, direct_array[1].0, direct_array[2].0);
}
'''

REAL_ORACLE = r'''
use itertools::Itertools;
fn main() {
    let mut it = vec![1u64, 1, 3]
        .into_iter()
        .coalesce(|t, item| if t == item { Ok(t + item) } else { Err((t, item)) });
    println!("first:{:?}", it.next());
    println!("before:{:?}", it);
    let cl = it.clone();
    println!("clone:{:?}", cl);
    for end in 0..=8u64 {
        let mut stream = (0..end).coalesce(|a, b| Err((a, b)));
        for step in 0..=end + 1 {
            println!("state:{end}:{step}:{stream:?}");
            stream.next();
        }
    }
}
'''

NUMS_WITNESS = r'''
@derive(Copy)
struct Nums { index: u64, end: u64 }

impl BaTrait_std_clone_Clone for Nums {
    fn clone_op(arg0: Nums) -> Nums { Nums { index: arg0.index, end: arg0.end } }
}

impl BaTrait_std_iter_Iterator<u64> for Nums {
    fn all_G(mut arg0: Self, arg1: (move u64) -> bool) -> bool {
        let acc: bool = true
        while arg0.index < arg0.end {
            let item = arg0.index
            arg0.index += 1
            if !arg1(item) { acc = false
            break }
        }
        acc
    }
    fn count(move arg0: Self) -> u64 { arg0.end - arg0.index }
    fn item_clone(arg0: u64) -> u64 { arg0 }
    fn item_eq(a: u64, b: u64) -> bool { a == b }
    fn item_ne(a: u64, b: u64) -> bool { a != b }
    fn item_cmp(arg0: u64, arg1: u64) -> Ext_std__cmp__Ordering {
        if arg0 < arg1 { Ext_std__cmp__Ordering.Less } else if arg0 == arg1 { Ext_std__cmp__Ordering.Equal } else { Ext_std__cmp__Ordering.Greater }
    }
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<u64> {
        let out: Vec<u64> = []
        while arg0.index < arg0.end {
            out.push(arg0.index)
            arg0.index += 1
        }
        out
    }
    fn item_lt(arg0: u64, arg1: u64) -> bool { arg0 < arg1 }
    fn last(move arg0: Self) -> Option<u64> {
        if arg0.index < arg0.end { .Some(arg0.end - 1) } else { .None }
    }
    fn next(mut arg0: Self) -> Option<u64> {
        if arg0.index < arg0.end {
            let item = arg0.index
            arg0.index += 1
            .Some(item)
        } else { .None }
    }
    fn nth(mut arg0: Self, move arg1: u64) -> Option<u64> {
        if arg0.index + arg1 < arg0.end {
            arg0.index += arg1 + 1
            .Some(arg0.index - 1)
        } else {
            arg0.index = arg0.end
            .None
        }
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        let remaining = arg0.end - arg0.index
        (remaining, .Some(remaining))
    }
}
'''

NUMS_DEBUG = r'''
impl BaTrait_std_fmt_Debug for Nums {
    fn debug_text(value: Self) -> str {
        let text = "".clone()
        std.text.push_u64(mut text, value.index)
        text.push("..")
        std.text.push_u64(mut text, value.end)
        text
    }
}
'''

INTOITER_WITNESS = r'''
impl BaTrait_std_iter_IntoIterator<u64, Nums> for Nums {
    fn into_iter(move arg0: Self) -> Nums { arg0 }
    fn into_iter_intersperse(move arg0: Nums, move arg1: u64) -> IntersperseWith<Nums, IntersperseElementSimple<u64>, u64> {
        assert false
    }
    fn into_iter_join(mut arg0: Nums, sep: str) -> str { assert false }
    fn into_iter_max(move arg0: Nums) -> Option<u64> { .None }
    fn into_iter_min(move arg0: Nums) -> Option<u64> { .None }
    fn into_iter_next(mut arg0: Nums) -> Option<u64> {
        if arg0.index < arg0.end {
            let item = arg0.index
            arg0.index += 1
            .Some(item)
        } else { .None }
    }
    fn into_iter_rev(move arg0: Nums) -> Ext_std__iter__Rev<Nums> {
        Ext_std__iter__Rev<Nums> { iter: arg0 }
    }
    fn into_iter_sorted(move arg0: Nums) -> Vec<u64> { [] }
    fn into_iter_sorted_unstable(move arg0: Nums) -> Vec<u64> { [] }
}
'''


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


def check_and_native(port, root, test):
    env = blood_env()
    native = subprocess.run(
        ["blood", "test", "--engine", "native", "--db", root / "native-db", test],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    check = subprocess.run(
        ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    return native, check


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class StructuralClone(unittest.TestCase):
    def test_derived_copy_and_generic_clone_dispatch(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "records.rs"
            source.write_text(r'''
#[derive(Copy)]
pub struct Value(pub u8);
impl Clone for Value {
    fn clone(&self) -> Self { Value(self.0 + 9) }
}
#[derive(Clone, Copy)]
pub struct Record { pub first: Value, pub second: Value }
#[derive(Clone, Copy)]
pub struct Generic<T>(pub T);
pub fn copy_record(r: &Record) -> Record { r.clone() }
pub fn copy_generic<T: Copy>(r: &Generic<T>) -> Generic<T> { r.clone() }
pub fn forward<T: Copy>(r: &Generic<T>) -> Generic<T> { copy_generic(r) }
pub fn concrete(r: &Generic<Value>) -> Generic<Value> { forward(r) }
pub fn nested(r: &Option<Record>) -> Option<Record> { r.clone() }
''')
            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + r'''
fn main() {
    for byte in 0..=246 {
        let r = Record { first: Value(byte), second: Value(246 - byte) };
        let g = Generic(Value(byte));
        let c = copy_record(&r);
        let n = nested(&Some(r)).unwrap();
        println!("{} {} {} {} {} {} {}", c.first.0, c.second.0, n.first.0, n.second.0,
                 copy_generic(&g).0.0, forward(&g).0.0, concrete(&g).0.0);
    }
}
''')
            binary = root / "oracle"
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", oracle, "-o", binary], check=True)
            rows = subprocess.check_output([binary], text=True).splitlines()
            self.assertEqual(len(rows), 247)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            test = port / "record_clone_test.blood"
            cases = []
            for byte, row in enumerate(rows):
                first, second, left, right, generic, forwarded, concrete = row.split()
                cases.append(f'''test "record clone {byte}" {{
    let r = Record {{ first: Value {{ field0: {byte} }}, second: Value {{ field0: {246-byte} }} }}
    let c = copy_record(r)
    assert c.first.field0 == {first}u8
    assert c.second.field0 == {second}u8
    let n = nested(Option<Record>.Some(r))
    assert match n {{ .Some(v) => v.first.field0 == {left}u8 && v.second.field0 == {right}u8, _ => false }}
    let g = Generic<Value> {{ field0: Value {{ field0: {byte} }} }}
    assert copy_generic<Value>(g).field0.field0 == {generic}u8
    assert copy_generic__Value(g).field0.field0 == {generic}u8
    assert forward<Value>(g).field0.field0 == {forwarded}u8
    assert forward__Value(g).field0.field0 == {forwarded}u8
    assert concrete(g).field0.field0 == {concrete}u8
    assert g.field0.field0 == {byte}u8
}}''')
            test.write_text("namespace baport\n" + "\n".join(cases) + "\n")
            native, check = check_and_native(port, root, test)
            self.assertEqual(check.returncode, 0, check.stdout[:1500] + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            self.assertEqual(native.returncode, 0, native.stdout[:1500] + native.stderr[:1500])
            self.assertIn("picked=247 executed=247 passed=247 failed=0 skipped=0 refused=0",
                          native.stdout)

    def test_nested_option_array_custom_leaf_and_conservative_negatives(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "clone.rs"
            source.write_text(POSITIVE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(POSITIVE + ORACLE_MAIN)
            oracle_bin = root / "oracle-bin"
            compiled = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle_source, "-o", oracle_bin],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            oracle = subprocess.run([oracle_bin], capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            expected = dict(line.split(":", 1) for line in oracle.stdout.splitlines())

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for name in [
                "<Inc as std::clone::Clone>::clone",
                "<Wrap as std::clone::Clone>::clone",
                "clone_nested",
                "clone_array",
                "caller",
                "generic_caller",
                "fixed_array_caller",
                "clone_array0",
                "zero_array_caller",
                "borrowed_caller",
                "loan_caller",
                "forward_loan",
            ]:
                self.assertIsNone(items[name]["todo"], name)

            # The concrete body can clone the immutable text snapshot
            # directly. A shared Cell below still requires aliasing.
            loan_instance, = [
                item for item in report["instances"]
                if item["rust"] == "clone_nested" and item["types"][0].startswith("LoanS<")
            ]
            self.assertIsNone(loan_instance["todo"])
            test = port / "structural_clone_test.blood"
            arr = expected["direct_array"].split(":")
            test.write_text(
                "namespace baport\n\n"
                'test "structural clone invokes leaf implementations" {\n'
                f"    assert caller() == {expected['caller']}\n"
                f"    assert generic_caller() == {expected['generic']}\n"
                f"    assert fixed_array_caller() == {expected['array']}\n"
                f"    assert zero_array_caller() == {expected['zero']}\n"
                f"    assert borrowed_caller() == {expected['borrowed']}\n"
                f"    assert loan_caller() == {expected['loan']}\n"
                f"    assert forward_loan() == {expected['loan']}\n"
                f"    let text = {loan_instance['name']}(move Option<Option<LoanS>>.Some("
                'Option<LoanS>.Some(LoanS { field0: "caffè東京" })))\n'
                '    assert match text { .Some(.Some(v)) => v.field0 == "caffè東京", _ => false }\n'
                "    let direct = clone_nested<Inc>(move Option<Option<Inc>>.Some(Option<Inc>.Some(Inc { field0: 8 })))\n"
                f"    assert match direct {{ .Some(.Some(v)) => v.field0, _ => 0u64 }} == {expected['direct']}\n"
                "    let direct_array = clone_array<Inc>(move [Inc { field0: 4 }, Inc { field0: 5 }, Inc { field0: 6 }])\n"
                f"    assert direct_array[0].field0 == {arr[0]}\n"
                f"    assert direct_array[1].field0 == {arr[1]}\n"
                f"    assert direct_array[2].field0 == {arr[2]}\n"
                "    let none = clone_nested<Inc>(move Option<Option<Inc>>.Some(Option<Inc>.None))\n"
                "    assert match none { .Some(.None) => true, _ => false }\n"
                "}\n"
            )
            native, check = check_and_native(port, root, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

            negative_source = root / "negative.rs"
            negative_source.write_text(NEGATIVE)
            negative_port = root / "negative-port"
            translated = subprocess.run([*CLI, negative_source, negative_port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((negative_port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertEqual(items["bad_caller"]["todo"], "concrete trait witness")
            self.assertEqual(items["<BadWrap as std::clone::Clone>::clone"]["todo"], "blocked by Bad_clone")
            self.assertEqual(items["bad_wrap_caller"]["todo"], "blocked by Bad_clone")
            self.assertEqual(items["clone_array_const"]["todo"], "symbolic array Clone length")
            self.assertEqual(items["clone_generic_leaf"]["todo"], "generic composite Clone leaf")
            self.assertIsNone(items["clone_vec_leaf"]["todo"])
            self.assertEqual(items["cell_caller"]["todo"], "unsupported item LoanC")
            negative_check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "negative-check-db"],
                cwd=negative_port,
                capture_output=True,
                text=True,
                env=blood_env(),
            )
            self.assertEqual(negative_check.returncode, 0, negative_check.stdout + negative_check.stderr)
            self.assertEqual(json.loads(negative_check.stdout)["diagnostics"], [])

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_coalesce_clone_real_shape(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="clone-oracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(CHECKOUT.resolve()))} }}\n'
            )
            (root / "oracle/src/main.rs").write_text(REAL_ORACLE)
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root / "oracle",
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            self.assertIn("first:Some(2)", oracle.stdout)
            self.assertIn("before:CoalesceBy { iter: IntoIter([]), last: Some(Some(3)) }", oracle.stdout)
            self.assertIn("clone:CoalesceBy { iter: IntoIter([]), last: Some(Some(3)) }", oracle.stdout)

            port = root / "port"
            translated = subprocess.run([*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["<adaptors::coalesce::CoalesceBy<I, F, C> as std::clone::Clone>::clone"]["todo"])
            self.assertIsNone(items["<adaptors::coalesce::CoalesceBy<I, F, C> as std::fmt::Debug>::fmt"]["todo"])
            self.assertIsNone(items["<flatten_ok::FlattenOk<I, T, E> as std::clone::Clone>::clone"]["todo"])

            debug_cases = []
            for row in oracle.stdout.splitlines():
                if not row.startswith("state:"):
                    continue
                _, end, step, expected = row.split(":", 3)
                end, step = int(end), int(step)
                index = 0 if step == 0 else min(step + 1, end)
                if step == 0:
                    last = "Option<Option<u64>>.None"
                elif step < end:
                    last = f"Option<Option<u64>>.Some(Option<u64>.Some({step}))"
                else:
                    last = "Option<Option<u64>>.Some(Option<u64>.None)"
                debug_cases.append(
                    f'    let s{end}_{step} = CoalesceBy<Nums, u64, NoCount, u64, u64> {{ '
                    f'iter: Nums {{ index: {index}, end: {end} }}, last: {last}, f: 0 }}\n'
                    f'    assert adaptors__coalesce__CoalesceBy_I__F__C__fmt_debug'
                    f'<u64, Nums, u64, u64, NoCount>(s{end}_{step}) == {json.dumps(expected)}\n'
                )
            self.assertEqual(len(debug_cases), 54)
            test = port / "coalesce_clone_test.blood"
            test.write_text(
                "namespace baport\n"
                + NUMS_WITNESS
                + NUMS_DEBUG
                + '\nimpl BaTrait_adaptors_coalesce_CountItem<u64, u64> for NoCount {\n}\n'
                + INTOITER_WITNESS + '\n'
                + 'test "coalesce clone preserves the real state shape" {\n'
                + "".join(debug_cases)
                + "    let original = CoalesceBy<Nums, u64, NoCount, u64, u64> { iter: Nums { index: 3, end: 3 }, last: Option<Option<u64>>.Some(Option<u64>.Some(3)), f: 9 }\n"
                "    let cloned = adaptors__coalesce__CoalesceBy_I__F__C__clone<u64, Nums, u64, u64, NoCount>(original)\n"
                "    assert cloned.iter.index == 3\n"
                "    assert cloned.iter.end == 3\n"
                "    assert cloned.f == 9\n"
                "    assert match cloned.last { .Some(.Some(v)) => v == 3, _ => false }\n"
                "    let empty = CoalesceBy<Nums, u64, NoCount, u64, u64> { iter: Nums { index: 0, end: 0 }, last: Option<Option<u64>>.Some(Option<u64>.None), f: 1 }\n"
                "    let cloned_empty = adaptors__coalesce__CoalesceBy_I__F__C__clone<u64, Nums, u64, u64, NoCount>(empty)\n"
                "    assert match cloned_empty.last { .Some(.None) => true, _ => false }\n"
                "    let flat = FlattenOk<Nums, Nums, u64, Nums> {\n"
                "        iter: Ext_std__iter__Fuse<Nums> { iter: Option<Nums>.Some(Nums { index: 1, end: 4 }) },\n"
                "        inner_front: Option<Nums>.Some(Nums { index: 2, end: 3 }),\n"
                "        inner_back: Option<Nums>.None,\n"
                "    }\n"
                "    let flat_clone = flatten_ok__FlattenOk_I__T__E__clone<Nums, u64, Nums, Nums, u64>(flat)\n"
                "    assert match flat_clone.iter.iter { .Some(v) => v.index == 1 && v.end == 4, .None => false }\n"
                "    assert match flat_clone.inner_front { .Some(v) => v.index == 2 && v.end == 3, .None => false }\n"
                "    assert match flat_clone.inner_back { .Some(_) => false, .None => true }\n"
                "}\n"
            )
            native, check = check_and_native(port, root, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
