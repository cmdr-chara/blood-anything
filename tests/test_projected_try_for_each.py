"""A short-circuiting reborrow retains both cursors and the failed operands."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_const_param_arrays import CLI, TOOLCHAIN, blood_env, installed

SOURCE = r"""
pub struct Rest<I, J: Iterator, T> { source: I, requested: J, mismatch: (Option<T>, J::Item) }

pub fn advance<I, J, F>(mut src: I, sequence: J, mut equal: F)
    -> Result<I, Rest<I, J::IntoIter, I::Item>>
where I: Iterator, J: IntoIterator, F: FnMut(&I::Item, &J::Item) -> bool
{
    let mut keys = sequence.into_iter();
    match keys.by_ref().try_for_each(|key| match src.next() {
        Some(item) if equal(&item, &key) => Ok(()),
        found => Err((found, key)),
    }) {
        Err(mismatch) => Err(Rest { source: src, requested: keys, mismatch }),
        Ok(()) => Ok(src),
    }
}
pub fn advance_exact<I, J>(src: I, sequence: J) -> Result<I, Rest<I, J::IntoIter, I::Item>>
where I: Iterator, J: IntoIterator, I::Item: PartialEq<J::Item> {
    advance(src, sequence, |x, y| x == y)
}
pub struct Cursor { values: Vec<u64>, at: usize, calls: usize }
impl Iterator for Cursor {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        self.calls += 1;
        if self.at < self.values.len() {
            self.at += 1;
            Some(self.values[self.at - 1])
        } else { None }
    }
}
pub fn probe(src: Cursor, seq: Cursor) -> Result<Cursor, Rest<Cursor, Cursor, u64>> {
    advance_exact(src, seq)
}
"""

ORACLE = r"""
fn main() {
    let cursor = |values| Cursor { values, at: 0, calls: 0 };
    for n in 0..=4 {
        for k in 0..=4 {
            for exact in [false, true] {
                let left = cursor((0..n).collect());
                let offset = u64::from(!exact || k == 3);
                let right = cursor((offset..offset + k).collect());
                let mut calls = 0;
                let result = if exact {
                    advance_exact(left, right)
                } else {
                    advance(left, right, |a, b| {
                        calls += 1;
                        *a + 1 == *b && calls < 3
                    })
                };
                print!("{n} {k} {} {calls} ", exact as u8);
                match result {
                    Ok(it) => println!("ok {} {}", it.at, it.calls),
                    Err(rest) => {
                        let found = rest.mismatch.0.map_or("none".to_owned(), |v| v.to_string());
                        println!("err {} {} {} {} {found} {}", rest.source.at, rest.source.calls,
                            rest.requested.at, rest.requested.calls, rest.mismatch.1);
                    }
                }
            }
        }
    }
}
"""


def cursor(n, offset=0):
    values = ", ".join(f"{i + offset}u64" for i in range(int(n)))
    return f"Cursor {{ values: [{values}], at: 0, calls: 0 }}"


def blood_case(row):
    n, k, exact, calls, status, at, polls, *tail = row.split()
    offset = int(exact == "0" or k == "3")
    args = f"move {cursor(n)}, move {cursor(k, offset)}"
    callback = "{ (a: u64, b: u64) -> bool => { calls += 1; a + 1 == b && calls < 3 } }"
    function = "advance_exact" if exact == "1" else "advance"
    if exact == "0":
        args += ", " + callback
    if status == "ok":
        predicate = f".Ok(it) => it.at == {at} && it.calls == {polls}, .Err(_) => false"
    else:
        pos, count, found, key = tail
        expected = ".None" if found == "none" else f".Some({found})"
        predicate = f""".Ok(_) => false, .Err(rest) =>
            rest.source.at == {at} && rest.source.calls == {polls}
            && rest.requested.at == {pos} && rest.requested.calls == {count}
            && rest.mismatch.0 == Option<u64>{expected} && rest.mismatch.1 == {key}"""
    return f"""
test "projected reborrow {n} {k} {exact}" {{
    let calls = 0u64
    let result = {function}<u64, Cursor, u64, Cursor, Cursor>({args})
    assert match move result {{ {predicate} }}
    assert calls == {calls}
}}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc nightly")
class ProjectedTryForEach(unittest.TestCase):
    def translate(self, root, source):
        path = root / "scan.rs"
        path.write_text(source)
        port = root / "port"
        translated = subprocess.run([*CLI, path, port], capture_output=True, text=True)
        self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
        check = subprocess.run(["blood", "check", "--all-errors"], cwd=port, capture_output=True, text=True)
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        report = json.loads((port / "translation.json").read_text())
        return port, {item["name"]: item["todo"] for item in report["functions"]}

    def test_guard_and_residual_follow_rust(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, todo = self.translate(root, SOURCE)
            for name in ("advance", "advance_exact", "probe"):
                self.assertIsNone(todo[name], todo)
            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE)
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", oracle, "-o", root / "oracle"], check=True)
            rows = subprocess.check_output([root / "oracle"], text=True).splitlines()
            self.assertEqual(len(rows), 50)
            test = port / "advance_test.blood"
            test.write_text("namespace baport\n" + "".join(map(blood_case, rows)))
            native = subprocess.run(["blood", "test", "--engine", "native", test], cwd=port,
                                    capture_output=True, text=True, env=blood_env())
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=50 passed=50 failed=0 skipped=0 refused=0", native.stdout)

    def test_projected_cursor_without_conversion_is_rejected(self):
        source = """
pub fn direct<J: IntoIterator>(mut keys: J::IntoIter) -> Result<(), J::Item> {
    keys.by_ref().try_for_each(|key| Err(key))
}
pub fn alias<J: IntoIterator>(iter: J::IntoIter) -> Result<(), J::Item> {
    let mut keys = iter;
    keys.by_ref().try_for_each(|key| Err(key))
}
pub struct Cursor(pub u64);
impl Iterator for Cursor {
    type Item = u64;
    fn next(&mut self) -> Option<u64> { self.0 += 1; Some(self.0) }
}
pub fn probe(src: Cursor) -> Result<(), u64> { direct::<Cursor>(src) }
"""
        with tempfile.TemporaryDirectory() as directory:
            port, todo = self.translate(Path(directory), source)
            for name in ("direct", "alias", "probe"):
                self.assertIsNotNone(todo[name], todo)
            self.assertNotIn("into_iter_next", (port / "port.blood").read_text())

    def test_override_through_forwarder_is_rejected(self):
        for method in [
            "fn by_ref(&mut self) -> &mut Self { self.at += 1; self }",
            """fn try_for_each<F, R>(&mut self, _: F) -> R
               where F: FnMut(u64) -> R, R: std::ops::Try<Output = ()> { panic!() }""",
            """fn try_fold<B, F, R>(&mut self, _: B, _: F) -> R
               where F: FnMut(B, u64) -> R, R: std::ops::Try<Output = B> { panic!() }""",
        ]:
            with self.subTest(method=method), tempfile.TemporaryDirectory() as directory:
                source = SOURCE.replace("type Item = u64;", "type Item = u64;\n" + method)
                _, todo = self.translate(Path(directory), "#![feature(try_trait_v2)]\n" + source)
                self.assertIsNone(todo["advance"])
                self.assertEqual(todo["probe"], "concrete trait witness", todo)


if __name__ == "__main__":
    unittest.main()
