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

STANDALONE = r'''
pub fn add(a: (u64, Option<u64>), b: (u64, Option<u64>)) -> (u64, Option<u64>) {
    (a.0.saturating_add(b.0), match (a.1, b.1) {
        (Some(x), Some(y)) => x.checked_add(y),
        _ => None,
    })
}
pub fn hints(xs: &[u64]) -> (u64, Option<u64>) {
    xs.iter().map(|x| (*x, Some(*x))).reduce(add).unwrap_or((0, Some(0)))
}
pub fn nums(xs: &[u64]) -> Option<u64> { xs.iter().copied().reduce(|a, b| a + b) }
pub fn generic<T: Copy + std::ops::Add<Output = T>>(xs: &[T]) -> Option<T> {
    xs.iter().copied().reduce(|a, b| a + b)
}
pub fn generic_caller() -> u64 { generic(&[1u64, 2]).unwrap() }
pub fn effects(xs: &[u64]) -> (Option<u64>, u64) {
    let mut count = 0u64;
    let out = xs.iter().copied().reduce(|a, b| { count += 1; a + b });
    (out, count)
}
pub fn caller() -> u64 { nums(&[1, 2, 3]).unwrap() + hints(&[4, 5]).0 }
pub fn noncopy(xs: Vec<String>) -> Option<String> {
    xs.into_iter().reduce(|a, b| if a.len() >= b.len() { a } else { b })
}
pub fn borrowed<'a>(xs: &[&'a u64]) -> Option<&'a u64> {
    xs.iter().copied().reduce(|a, b| if *a >= *b { a } else { b })
}
'''

OVERRIDE = r'''
struct Stream { index: u64, end: u64 }
impl Iterator for Stream {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.index < self.end {
            let out = self.index;
            self.index += 1;
            Some(out)
        } else { None }
    }
    fn reduce<F>(self, _f: F) -> Option<u64>
    where F: FnMut(u64, u64) -> u64 {
        let _ = std::process::id();
        Some(73)
    }
}
pub fn overridden() -> u64 {
    (Stream { index: 0, end: 3 }).reduce(|a, b| a + b).unwrap_or(9)
}
pub fn generic_use<I: Iterator<Item = u64>>(it: I) -> Option<u64> {
    it.reduce(|a, b| a + b)
}
pub fn generic_overridden() -> Option<u64> {
    generic_use(Stream { index: 0, end: 3 })
}
'''

STANDALONE_MAIN = r'''
fn main() {
    println!("nums_empty:{:?}", nums(&[]));
    println!("nums_one:{:?}", nums(&[7]));
    println!("nums_many:{:?}", nums(&[1, 2, 3]));
    println!("hints_empty:{:?}", hints(&[]));
    println!("hints_many:{:?}", hints(&[4, 5, 6]));
    println!("hints_sat:{:?}", hints(&[u64::MAX, 1]));
    println!("generic_empty:{:?}", generic::<u64>(&[]));
    println!("generic_many:{:?}", generic(&[1u64, 2, 3]));
    println!("generic_caller:{}", generic_caller());
    println!("effects_empty:{:?}", effects(&[]));
    println!("effects_one:{:?}", effects(&[5]));
    println!("effects_many:{:?}", effects(&[1, 2, 3]));
    println!("caller:{}", caller());
}
'''

NUMS_WITNESS = r'''
struct Nums { index: u64, end: u64 }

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


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


def blood_test_and_check(test, root, port):
    env = blood_env()
    native = subprocess.run(
        ["blood", "test", "--engine", "native", "--db", root / "native-db", test],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    return native, subprocess.run(
        ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class IteratorReduce(unittest.TestCase):
    def test_reduce_projected_item_forwards_override_and_default(self):
        source = r"""
pub fn combine<I>(input: I) -> I::Item
where
    I: IntoIterator,
    I::Item: Default + IntoIterator + Extend<<I::Item as IntoIterator>::Item>,
{
    input.into_iter().reduce(|mut first, next| {
        first.extend(next);
        first
    }).unwrap_or_default()
}

pub fn forward<J>(input: J) -> J::Item
where
    J: IntoIterator,
    J::Item: Default + IntoIterator + Extend<<J::Item as IntoIterator>::Item>,
{
    combine(input)
}

pub fn nested<K>(input: K) -> K::Item
where
    K: IntoIterator,
    K::Item: Default + IntoIterator + Extend<<K::Item as IntoIterator>::Item>,
{
    forward(input)
}

pub fn captured<I: Iterator>(it: I, calls: &mut usize) -> Option<I::Item> {
    it.reduce(|a, _| { *calls += 1; a })
}
"""
        oracle = r"""
struct Bag(i32);
impl Default for Bag {
    fn default() -> Self { Bag(-1) }
}
impl IntoIterator for Bag {
    type Item = i32;
    type IntoIter = std::iter::Once<i32>;
    fn into_iter(self) -> Self::IntoIter { std::iter::once(self.0) }
}
impl Extend<i32> for Bag {
    fn extend<T: IntoIterator<Item=i32>>(&mut self, input: T) {
        for value in input { self.0 = self.0 * 10 + value; }
    }
}
struct Cursor(i32);
impl Iterator for Cursor {
    type Item = Bag;
    fn next(&mut self) -> Option<Bag> { panic!("unexpected next") }
    fn reduce<F: FnMut(Bag, Bag) -> Bag>(self, f: F) -> Option<Bag> {
        (1..=self.0).rev().map(Bag).reduce(f)
    }
}
fn main() {
    for n in 0..=6 {
        let result = combine(Cursor(n)).0;
        assert_eq!(forward(Cursor(n)).0, result);
        assert_eq!(nested(Cursor(n)).0, result);
        println!("{result}");
    }
}
"""
        witnesses = r"""namespace baport
pub struct Bag { value: i32 }
pub struct Cursor { count: i32 }
impl BaTrait_std_default_Default for Bag {
    fn default() -> Self { Bag { value: -1 } }
}
impl BaExtendSelf for Bag {
    fn extend(mut collection: Self, move source: Self) {
        collection.value = collection.value * 10 + source.value
    }
}
impl BaTrait_std_iter_IntoIterator<Bag, Cursor> for Cursor {
    fn into_iter(move arg0: Self) -> Cursor { arg0 }
}
impl BaTrait_std_iter_Iterator<Bag> for Cursor {}
impl BaIteratorReduce<Bag> for Cursor {
    fn reduce(move iter: Self, f: (move Bag, move Bag) -> Bag) -> Option<Bag> {
        if iter.count == 0 { return .None }
        let result = Bag { value: iter.count }
        let i = iter.count - 1
        while i > 0 {
            result = f(move result, Bag { value: i })
            i = i - 1
        }
        .Some(move result)
    }
}
"""
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle.rs").write_text(source + oracle)
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", "oracle.rs"],
                cwd=root, check=True,
            )
            expected = subprocess.check_output([root / "oracle"], text=True).splitlines()
            self.assertEqual(len(expected), 7)
            port = root / "port"
            (root / "combine.rs").write_text(source)
            subprocess.run([*CLI, root / "combine.rs", port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIn("capture", items["captured"]["todo"])
            checks = []
            for name in ("combine", "forward", "nested"):
                self.assertIsNone(items[name]["todo"], name)
                for n, value in enumerate(expected):
                    call = f"{name}<Bag, Cursor, Cursor>(Cursor {{ count: {n} }})"
                    checks.append(f"    assert {call}.value == {value}")
            test = port / "combine_test.blood"
            test.write_text(witnesses + 'test "projected reduce" {\n' + "\n".join(checks) + "\n}\n")
            native, check = blood_test_and_check(test, root, port)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)

    def test_reduce_generic_composite_callback_effects_and_negatives(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "reduce.rs"
            source.write_text(STANDALONE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(STANDALONE + STANDALONE_MAIN)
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
            for name in ["add", "hints", "nums", "generic", "generic_caller", "effects", "caller"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["noncopy"]["todo"], "iterator reduce item")
            self.assertEqual(items["borrowed"]["todo"], "iterator reduce item")

            def option_u64(text):
                if text == "None":
                    return "Option<u64>.None"
                value = re.fullmatch(r"Some\((\d+)\)", text)[1]
                return f"Option<u64>.Some({value})"

            def hint(text):
                low, high = re.fullmatch(r"\((\d+), (?:Some\((\d+)\)|None)\)", text).groups()
                upper = f"Option<u64>.Some({high})" if high is not None else "Option<u64>.None"
                return f"({low}, {upper})"

            def effect(text):
                out, count = re.fullmatch(r"\((?:Some\((\d+)\)|None), (\d+)\)", text).groups()
                value = f"Option<u64>.Some({out})" if out is not None else "Option<u64>.None"
                return f"({value}, {count})"

            test = port / "iterator_reduce_test.blood"
            test.write_text(
                "namespace baport\n\n"
                'test "iterator reduce" {\n'
                f"    assert nums([]) == {option_u64(expected['nums_empty'])}\n"
                f"    assert nums([7]) == {option_u64(expected['nums_one'])}\n"
                f"    assert nums([1, 2, 3]) == {option_u64(expected['nums_many'])}\n"
                f"    assert hints([]) == {hint(expected['hints_empty'])}\n"
                f"    assert hints([4, 5, 6]) == {hint(expected['hints_many'])}\n"
                f"    assert hints([{2**64 - 1}, 1]) == {hint(expected['hints_sat'])}\n"
                f"    assert generic<u64>([]) == {option_u64(expected['generic_empty'])}\n"
                f"    assert generic<u64>([1, 2, 3]) == {option_u64(expected['generic_many'])}\n"
                f"    assert generic__u64([1, 2, 3]) == {option_u64(expected['generic_many'])}\n"
                f"    assert generic_caller() == {expected['generic_caller']}\n"
                f"    assert effects([]) == {effect(expected['effects_empty'])}\n"
                f"    assert effects([5]) == {effect(expected['effects_one'])}\n"
                f"    assert effects([1, 2, 3]) == {effect(expected['effects_many'])}\n"
                f"    assert caller() == {expected['caller']}\n"
                "}\n"
            )
            native, check = blood_test_and_check(test, root, port)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

            negative = root / "override.rs"
            negative.write_text(OVERRIDE)
            negative_port = root / "negative-port"
            translated = subprocess.run([*CLI, negative, negative_port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((negative_port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNotNone(items["<Stream as std::iter::Iterator>::reduce"]["todo"])
            self.assertIsNotNone(items["overridden"]["todo"])
            self.assertIsNotNone(items["generic_overridden"]["todo"])

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_kmerge_size_hint(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="reduce-oracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(CHECKOUT.resolve()))} }}\n'
            )
            (root / "oracle/src/main.rs").write_text(
                'use itertools::Itertools;\n'
                'struct Nums { index: usize, end: usize }\n'
                'impl Iterator for Nums {\n'
                '    type Item = usize;\n'
                '    fn next(&mut self) -> Option<usize> {\n'
                '        if self.index < self.end { let out = self.index; self.index += 1; Some(out) } else { None }\n'
                '    }\n'
                '    fn size_hint(&self) -> (usize, Option<usize>) {\n'
                '        let remaining = self.end - self.index;\n'
                '        (remaining, Some(remaining))\n'
                '    }\n'
                '}\n'
                'fn main() {\n'
                '    let empty = Vec::<Nums>::new().into_iter().kmerge();\n'
                '    println!("empty:{:?}", empty.size_hint());\n'
                '    let small = vec![Nums { index: 0, end: 2 }, Nums { index: 0, end: 5 }].into_iter().kmerge();\n'
                '    println!("small:{:?}", small.size_hint());\n'
                '    let huge = vec![Nums { index: 0, end: usize::MAX }, Nums { index: 0, end: usize::MAX }].into_iter().kmerge();\n'
                '    println!("huge:{:?}", huge.size_hint());\n'
                '    println!("usize_max:{:?}", usize::MAX);\n'
                '}\n'
            )
            oracle_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root / "oracle",
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            expected = dict(line.split(":", 1) for line in oracle_run.stdout.splitlines())
            self.assertEqual(expected["empty"], "(0, Some(0))")
            self.assertEqual(expected["small"], "(7, Some(7))")
            maximum = int(expected["usize_max"])
            self.assertEqual(expected["huge"], f"({maximum}, None)")

            port = root / "port"
            translated = subprocess.run([*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(
                items["<kmerge_impl::KMergeBy<I, F> as std::iter::Iterator>::size_hint"]["todo"]
            )

            cases = [("empty", [], "(0, .Some(0))"), ("small", [2, 5], "(7, .Some(7))")]
            # Blood represents usize as u64. Compare overflow only when the
            # host Rust oracle uses the same width.
            if maximum == 2**64 - 1:
                cases.append(("huge", [maximum, maximum], f"({maximum}, Option<u64>.None)"))
            lines = ["namespace baport", NUMS_WITNESS, 'test "kmerge size hint reduce" {']
            for label, ends, hint in cases:
                heap = ", ".join(
                    f"HeadTail<Nums, u64> {{ head: 0, tail: Nums {{ index: 1, end: {end} }} }}"
                    for end in ends
                )
                lines.append(
                    f"    let {label}: KMergeBy<Nums, KMergeByLt, u64> = "
                    f"KMergeBy<Nums, KMergeByLt, u64> {{ heap: [{heap}], less_than: KMergeByLt {{ }} }}"
                )
                lines.append(
                    "    assert kmerge_impl__KMergeBy_I__F__size_hint"
                    f"<u64, Nums, KMergeByLt>({label}) == {hint}"
                )
            lines.append("}")
            test = port / "kmerge_reduce_test.blood"
            test.write_text("\n".join(lines) + "\n")
            native, check = blood_test_and_check(test, root, port)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
