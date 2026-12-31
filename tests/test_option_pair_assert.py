"""Cross-type iterator comparison leaves the failed operands available to Debug."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_const_param_arrays import CHECKOUT, CLI, TOOLCHAIN, blood_env, installed


ORACLE = """
struct Left(u64);
struct Right(u64);
impl PartialEq<Right> for Left {
    fn eq(&self, rhs: &Right) -> bool { self.0 + 100 == rhs.0 }
}
impl fmt::Debug for Left {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "L{}", self.0) }
}
impl fmt::Debug for Right {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "R{}", self.0) }
}
fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    for left in 0..=4 {
        for right in 0..=4 {
            for bad in [false, true] {
                let result = std::panic::catch_unwind(|| {
                    assert_equal((0..left).map(Left),
                        (0..right).map(|i| Right(i + 100 + u64::from(bad && i == 2))));
                });
                println!("{left} {right} {} {}", u8::from(bad), u8::from(result.is_ok()));
            }
        }
    }
}
"""


NEGATIVE = """
pub fn guarded<I: IntoIterator, J: IntoIterator>(a: Option<I::Item>, b: Option<J::Item>, stop: bool)
    -> bool where I::Item: PartialEq<J::Item> {
    match (&a, &b) { (Some(a), Some(b)) if !stop => a == b, _ => false }
}
pub fn inverted<I: IntoIterator, J: IntoIterator>(a: Option<I::Item>, b: Option<J::Item>)
    -> bool where I::Item: PartialEq<J::Item> {
    match (&a, &b) { (Some(a), Some(b)) => a != b, _ => false }
}
pub fn diagnostic<I: IntoIterator>(a: Option<I::Item>) where I::Item: fmt::Debug {
    panic!("{:?}", { eprintln!("input"); a });
}
"""


WITNESSES = """namespace baport
struct Left { n: u64 }
struct Right { n: u64 }
struct Front { at: u64, n: u64 }
struct Back { at: u64, n: u64, bad: bool }
impl BaTrait_std_iter_Iterator<Left> for Front {}
impl BaTrait_std_iter_IntoIterator<Left, Front> for Front {
    fn into_iter(move arg0: Self) -> Front { arg0 }
    fn into_iter_next(mut arg0: Front) -> Option<Left> {
        if arg0.at == arg0.n { return .None }
        arg0.at += 1
        .Some(Left { n: arg0.at - 1 })
    }
}
impl BaTrait_std_iter_Iterator<Right> for Back {}
impl BaTrait_std_iter_IntoIterator<Right, Back> for Back {
    fn into_iter(move arg0: Self) -> Back { arg0 }
    fn into_iter_next(mut arg0: Back) -> Option<Right> {
        if arg0.at == arg0.n { return .None }
        let offset = if arg0.bad && arg0.at == 2 { 101u64 } else { 100u64 }
        arg0.at += 1
        .Some(Right { n: offset + arg0.at - 1 })
    }
}
impl BaCrossPartialEq<Right> for Left {
    fn eq(arg0: Self, arg1: Right) -> bool { arg0.n + 100 == arg1.n }
}
impl BaTrait_std_fmt_Debug for Left {
    fn debug_text(value: Self) -> str {
        if value.n == 6 { assert 1u64 / (value.n - 6) == 1 }
        "left"
    }
}
impl BaTrait_std_fmt_Debug for Right {
    fn debug_text(value: Self) -> str {
        if value.n == 106 { assert 1u64 / (value.n - 106) == 1 }
        "right"
    }
}
"""


@unittest.skipUnless(installed() and (CHECKOUT / "src/lib.rs").is_file(), "requires pinned itertools")
class OptionPairAssert(unittest.TestCase):
    def test_equal_and_failed_comparisons(self):
        lib = (CHECKOUT / "src/lib.rs").read_text()
        start = lib.index("pub fn assert_equal<")
        source = "use std::fmt;\n" + lib[start:lib.index("\n}", start) + 2] + "\n"
        with tempfile.TemporaryDirectory() as dirname:
            root = Path(dirname)
            port = root / "port"
            (root / "oracle.rs").write_text(source + ORACLE)
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2021", "oracle.rs"], cwd=root, check=True)
            rows = subprocess.check_output([root / "oracle"], text=True).splitlines()
            (root / "input.rs").write_text(source + NEGATIVE)
            translated = subprocess.run([*CLI, root / "input.rs", port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            items = {f["name"]: f["todo"] for f in json.loads((port / "translation.json").read_text())["functions"]}
            self.assertIsNone(items["assert_equal"], items)
            for name in ("guarded", "inverted", "diagnostic"):
                self.assertIsNotNone(items[name], items)
            (port / "witness.blood").write_text(WITNESSES)
            checked = subprocess.run(["blood", "check", "--all-errors"], cwd=port, capture_output=True, text=True)
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            cases = [[], [], []]
            function = "assert_equal<Left, Front, Front, Right, Back, Back>"
            for row in rows:
                left, right, bad, ok = map(int, row.split())
                args = (f"Front {{ at: 0, n: {left} }}, "
                        f"Back {{ at: 0, n: {right}, bad: {str(bool(bad)).lower()} }}")
                cases[ok].append(f'test "compare {left} {right} {bad}" {{ {function}({args}) }}')
            self.assertEqual(sum(map(len, cases)), 50)
            # A division trap inside Debug distinguishes a formatted mismatch
            # from an immediate assertion. Matching values must never format.
            for left, right in ((7, 7), (7, 6), (6, 7)):
                args = f"Front {{ at: 0, n: {left} }}, Back {{ at: 0, n: {right}, bad: false }}"
                cases[1 if left == right else 2].append(f'test "debug {left} {right}" {{ {function}({args}) }}')
            for group, tests in enumerate(cases):
                ok = int(group == 1)
                path = port / f"compare{group}_test.blood"
                path.write_text("namespace baport\n" + "\n".join(tests) + "\n")
                result = subprocess.run(["blood", "test", "--engine", "native", path.name], cwd=port,
                                        capture_output=True, text=True, env=blood_env())
                output = result.stdout + result.stderr
                self.assertEqual(result.returncode, 1 - ok, output)
                n = len(tests)
                self.assertIn(f"executed={n} passed={ok*n} failed={(1-ok)*n} skipped=0 refused=0", output)
                trap = "division_by_zero" if group == 2 else "assertion_failed"
                self.assertEqual(output.count(f"blood trap: {trap}"), (1-ok)*n, output)
