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
pub enum E<T> { A([T; 2]), B }
pub fn split<T>(x: E<T>) -> Option<(T, T)> {
    match x {
        E::A([a, b]) => Some((a, b)),
        E::B => None,
    }
}
pub fn use_split(x: E<u64>) -> u64 {
    match split(x) { Some((a, b)) => a + b * 10, None => 0 }
}
pub fn main_use() -> u64 { use_split(E::A([3u64, 4])) }
pub fn split_vec(x: E<Vec<u8>>) -> Option<(Vec<u8>, Vec<u8>)> { split(x) }
#[derive(Copy)]
pub struct Pt(pub u64, pub u64);
impl Clone for Pt {
    fn clone(&self) -> Self { Pt(self.0 + 100, self.1) }
}
pub fn split_pt(x: E<Pt>) -> Option<(Pt, Pt)> { split(x) }
pub fn split_pt_array(x: [Pt; 2]) -> (Pt, Pt) { let [a, b] = x; (a, b) }
pub fn use_pt_array() -> u64 {
    let (a, b) = split_pt_array([Pt(2, 9), Pt(3, 8)]);
    a.0 * 10 + b.0
}
pub fn empty<T>(x: [T; 0]) -> u64 { let [] = x; 7 }
pub fn use_empty() -> u64 { empty::<Vec<u8>>([]) }
'''

STANDALONE_MAIN = r'''
fn main() {
    println!("generic:{}", match split(E::A([3u64, 4])) { Some((a, b)) => a + b * 10, None => 0 });
    println!("none:{}", split::<u64>(E::B).is_none());
    println!("special:{}", match split(E::A([5u64, 6])) { Some((a, b)) => a * 100 + b, None => 0 });
    println!("caller:{}", main_use());
    println!("vec:{}", split_vec(E::A([vec![2u8], vec![3]])).map(|pair| pair.0[0] * 10 + pair.1[0]).unwrap_or(0));
    println!("pt:{}", split_pt(E::A([Pt(2, 9), Pt(3, 8)])).map(|pair| pair.0.0 * 10 + pair.1.0).unwrap_or(0));
    println!("ptarray:{}", use_pt_array());
    println!("empty:{}", use_empty());
}
'''

UPTO_BLOOD = r'''
pub struct UpTo { next: u64, end: u64 }

impl BaTrait_std_iter_Iterator<u64> for UpTo {
    fn count(move arg0: Self) -> u64 {
        if arg0.next >= arg0.end { 0 } else { arg0.end - arg0.next }
    }
    fn item_clone(arg0: u64) -> u64 { arg0 }
    fn item_eq(a: u64, b: u64) -> bool { a == b }
    fn item_ne(a: u64, b: u64) -> bool { a != b }
    fn item_cmp(arg0: u64, arg1: u64) -> Ext_std__cmp__Ordering {
        if arg0 < arg1 { .Less } else if arg0 > arg1 { .Greater } else { .Equal }
    }
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<u64> {
        let out: Vec<u64> = []
        let state = arg0
        while state.next < state.end {
            out.push(state.next)
            state.next += 1
        }
        out
    }
    fn item_lt(arg0: u64, arg1: u64) -> bool { arg0 < arg1 }
    fn last(move arg0: Self) -> Option<u64> {
        if arg0.next >= arg0.end { Option<u64>.None } else { Option<u64>.Some(arg0.end - 1) }
    }
    fn next(mut arg0: Self) -> Option<u64> {
        if arg0.next >= arg0.end {
            Option<u64>.None
        } else {
            let out = arg0.next
            arg0.next += 1
            Option<u64>.Some(out)
        }
    }
    fn nth(mut arg0: Self, move arg1: u64) -> Option<u64> {
        let at = arg0.next + arg1
        if at >= arg0.end {
            arg0.next = arg0.end
            Option<u64>.None
        } else {
            arg0.next = at + 1
            Option<u64>.Some(at)
        }
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        let len = if arg0.next >= arg0.end { 0 } else { arg0.end - arg0.next }
        (len, Option<u64>.Some(len))
    }
}

impl BaTrait_Itertools<u64> for UpTo {
}

impl BaIteratorFold<u64, u64> for UpTo {
    fn fold(move iter: Self, move init: u64, f: (move u64, move u64) -> u64) -> u64 {
        let state = iter
        let acc = init
        while state.next < state.end {
            let item = state.next
            state.next += 1
            acc = f(move acc, move item)
        }
        acc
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


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class CopyArrayPatterns(unittest.TestCase):
    def test_shared_slice_binding_reads_noncopy_elements_in_place(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "records.rs"
            source.write_text("""
pub struct Entry<T> { pub key: u64, pub value: T }

pub fn score<T>(rows: &[Entry<T>]) -> u64 {
    if let [first, tail @ ..] = rows {
        tail.iter().fold(first.key, |acc, item| acc * 10 + item.key)
    } else { 99 }
}

pub fn direct(rows: &[Entry<u64>]) -> u64 { score(rows) }
pub fn indirect(rows: &[Entry<u64>]) -> u64 { direct(rows) }

pub fn by_mut(rows: &mut [Entry<u64>]) {
    if let [first, ..] = rows { first.key += 1; }
}

pub fn by_value(rows: &[(u64, u64)]) -> u64 {
    match *rows { [first, ..] => first.0, _ => 0 }
}
""")
            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + """
fn main() {
    let rows: Vec<_> = (1..=6).map(|key| Entry { key, value: 0u64 }).collect();
    for n in 0..=rows.len() { println!("{}", indirect(&rows[..n])); }
}
""")
            binary = root / "oracle"
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", oracle, "-o", binary], check=True)
            expected = subprocess.check_output([binary], text=True).splitlines()
            self.assertEqual(len(expected), 7)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            for name in ("by_mut", "by_value"):
                self.assertIn("slice pattern", todos[name])

            entries = ", ".join(f"Entry<u64> {{ key: {i}, value: 0 }}" for i in range(1, 7))
            test = port / "records_test.blood"
            lines = ["namespace baport", 'test "borrowed record and tail" {',
                     f"    let rows: Vec<Entry<u64>> = [{entries}]"]
            for n, result in enumerate(expected):
                for function in ("score<u64>", "score__u64", "direct", "indirect"):
                    lines.append(f"    assert {function}(rows[..{n}]) == {result}")
            test.write_text("\n".join([*lines, "}", ""]))
            native, check = run_native_and_check(port, test)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)

    def test_copy_array_bindings_generic_concrete_and_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "arrays.rs"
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
            self.assertEqual(expected, {
                "generic": "43", "none": "true", "special": "506", "caller": "43",
                "vec": "23", "pt": "23", "ptarray": "23", "empty": "7",
            })

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for name in ["split", "use_split", "main_use", "split_pt_array", "use_pt_array", "empty", "use_empty"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["split_vec"]["todo"], "blocked by split__std__vec__Vec_u8_")
            self.assertIsNone(items["split_pt"]["todo"])

            test = port / "copy_array_test.blood"
            test.write_text(
                "namespace baport\n\n"
                'test "copy array destructuring" {\n'
                "    assert match split<u64>(move E<u64>.A { field0: [3, 4] }) { .Some((a, b)) => (a + (b * 10)), .None => 0 } == 43\n"
                "    assert split<u64>(move E<u64>.B) == Option<(u64, u64)>.None\n"
                "    assert match split__u64(move E<u64>.A { field0: [5, 6] }) { .Some((a, b)) => ((a * 100) + b), .None => 0 } == 506\n"
                "    assert use_split(move E<u64>.A { field0: [3, 4] }) == 43\n"
                "    assert main_use() == 43\n"
                "    let (pa, pb) = split_pt_array([Pt { field0: 2, field1: 9 }, Pt { field0: 3, field1: 8 }])\n"
                "    assert ((pa.field0 * 10) + pb.field0) == 23\n"
                "    assert use_pt_array() == 23\n    assert match split_pt(move E<Pt>.A { field0: [Pt { field0: 2, field1: 9 }, Pt { field0: 3, field1: 8 }] }) { .Some((a, b)) => ((a.field0 * 10) + b.field0), .None => 0 } == 23\n"
                "    assert empty<Vec<u8>>(move []) == 7\n"
                "    assert use_empty() == 7\n"
                "}\n"
            )
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_exactly_one_error_next_and_fold(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="copy-array-oracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(CHECKOUT.resolve()))} }}\n'
            )
            (root / "oracle/src/main.rs").write_text(
                'use itertools::Itertools;\n'
                'fn main() {\n'
                '    let mut err = vec![3u64, 4, 5, 6].into_iter().at_most_one().unwrap_err();\n'
                '    let mut snapshot = err.clone();\n'
                '    for _ in 0..3 { println!("{snapshot:?}"); snapshot.next(); }\n'
                '    for _ in 0..5 { print!("{}:", err.next().map(|x| x.to_string()).unwrap_or("N".into())); }\n'
                '    println!();\n'
                '    let err = vec![3u64, 4, 5, 6].into_iter().at_most_one().unwrap_err();\n'
                '    println!("fold:{}", err.fold(100u64, |acc, x| acc + x));\n'
                '    let mut empty = Vec::<u64>::new().into_iter().exactly_one().unwrap_err();\n'
                '    println!("empty:{}:{}", empty.next().is_none(), empty.next().is_none());\n'
                '}\n'
            )
            oracle_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root / "oracle",
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            lines = oracle_run.stdout.splitlines()
            self.assertEqual(lines[3:], ["3:4:5:6:N:", "fold:118", "empty:true:true"])

            port = root / "port"
            translated = subprocess.run([*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["<exactly_one_err::ExactlyOneError<I> as std::iter::Iterator>::next"]["todo"])
            self.assertIsNone(items["<exactly_one_err::ExactlyOneError<I> as std::iter::Iterator>::fold"]["todo"])
            self.assertIsNone(items["<exactly_one_err::ExactlyOneError<I> as std::fmt::Debug>::fmt"]["todo"])

            test = port / "exactly_one_error_test.blood"
            test.write_text(
                "namespace baport\n"
                + UPTO_BLOOD
                + r'''
test "exactly one error copy array state" {
    let err: ExactlyOneError<UpTo, u64> = ExactlyOneError<UpTo, u64> {
        first_two: Option<Ext_either__Either<[u64; 2], u64>>.Some(Ext_either__Either<[u64; 2], u64>.Left { field0: [3, 4] }),
        inner: UpTo { next: 5, end: 7 },
    }
    assert exactly_one_err__ExactlyOneError_I__fmt_debug<u64, UpTo>(err) == EXPECT_BOTH
    assert exactly_one_err__ExactlyOneError_I__next<u64, UpTo>(mut err) == Option<u64>.Some(3)
    assert exactly_one_err__ExactlyOneError_I__fmt_debug<u64, UpTo>(err) == EXPECT_ONE
    assert exactly_one_err__ExactlyOneError_I__next<u64, UpTo>(mut err) == Option<u64>.Some(4)
    assert exactly_one_err__ExactlyOneError_I__fmt_debug<u64, UpTo>(err) == EXPECT_NONE
    assert exactly_one_err__ExactlyOneError_I__next<u64, UpTo>(mut err) == Option<u64>.Some(5)
    assert exactly_one_err__ExactlyOneError_I__next<u64, UpTo>(mut err) == Option<u64>.Some(6)
    assert exactly_one_err__ExactlyOneError_I__next<u64, UpTo>(mut err) == Option<u64>.None

    let right_state: ExactlyOneError<UpTo, u64> = ExactlyOneError<UpTo, u64> {
        first_two: Option<Ext_either__Either<[u64; 2], u64>>.Some(Ext_either__Either<[u64; 2], u64>.Right { field0: 9 }),
        inner: UpTo { next: 0, end: 0 },
    }
    assert exactly_one_err__ExactlyOneError_I__next<u64, UpTo>(mut right_state) == Option<u64>.Some(9)
    assert exactly_one_err__ExactlyOneError_I__next<u64, UpTo>(mut right_state) == Option<u64>.None

    let empty_state: ExactlyOneError<UpTo, u64> = ExactlyOneError<UpTo, u64> {
        first_two: Option<Ext_either__Either<[u64; 2], u64>>.None,
        inner: UpTo { next: 0, end: 0 },
    }
    assert exactly_one_err__ExactlyOneError_I__next<u64, UpTo>(mut empty_state) == Option<u64>.None
    assert exactly_one_err__ExactlyOneError_I__next<u64, UpTo>(mut empty_state) == Option<u64>.None

    let folded: ExactlyOneError<UpTo, u64> = ExactlyOneError<UpTo, u64> {
        first_two: Option<Ext_either__Either<[u64; 2], u64>>.Some(Ext_either__Either<[u64; 2], u64>.Left { field0: [3, 4] }),
        inner: UpTo { next: 5, end: 7 },
    }
    assert exactly_one_err__ExactlyOneError_I__fold<u64, UpTo, u64>(move folded, move 100, { (move acc: u64, move item: u64) -> u64 => acc + item }) == 118

    let produced = exactly_one<u64, UpTo>(move UpTo { next: 3, end: 6 })
    match produced {
        .Err(err) => {
            assert exactly_one_err__ExactlyOneError_I__next<u64, UpTo>(mut err) == Option<u64>.Some(3)
            assert exactly_one_err__ExactlyOneError_I__next<u64, UpTo>(mut err) == Option<u64>.Some(4)
            assert exactly_one_err__ExactlyOneError_I__next<u64, UpTo>(mut err) == Option<u64>.Some(5)
            assert exactly_one_err__ExactlyOneError_I__next<u64, UpTo>(mut err) == Option<u64>.None
        },
        .Ok(_) => assert false,
    }
}
'''.replace("EXPECT_BOTH", json.dumps(lines[0]))
                .replace("EXPECT_ONE", json.dumps(lines[1]))
                .replace("EXPECT_NONE", json.dumps(lines[2]))
            )
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
