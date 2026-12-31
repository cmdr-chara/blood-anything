"""Use the pinned tuple From and next implementations through the generic constructor."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_itertools_tuple_windows import CLI, ITERTOOLS, TOOLCHAIN, installed
from test_typed import installed as typed_installed
from witness_stubs import complete


ORACLE = r"""
use std::cell::Cell;
use std::rc::Rc;

struct Rows(Vec<u32>, Rc<Cell<u64>>);
struct Cursor(std::vec::IntoIter<u32>, Rc<Cell<u64>>);
impl IntoIterator for Rows {
    type Item = u32;
    type IntoIter = Cursor;
    fn into_iter(self) -> Cursor { Cursor(self.0.into_iter(), self.1) }
}
impl Iterator for Cursor {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        self.1.set(self.1.get() + 1);
        self.0.next().filter(|n| *n != 0)
    }
}

fn main() {
    for (i, (xs, ys)) in [
        (vec![], vec![9]), (vec![7], vec![]), (vec![4,5], vec![6,7]),
        (vec![1,2,3,4], vec![5]), (vec![3,0,9], vec![7,2,1]),
        (vec![3,4,5,6], vec![7,0,8,2]),
    ].into_iter().enumerate() {
        let a = Rc::new(Cell::new(0));
        let b = Rc::new(Cell::new(0));
        println!("test \"multizip {i}\" {{");
        println!("    let pair = (Rows {{ values: {xs:?} }}, Rows {{ values: {ys:?} }})");
        println!("    let z = multizip<(Cursor, Cursor), (Rows, Rows)>(move pair)");
        let mut z = itertools::multizip((Rows(xs, a.clone()), Rows(ys, b.clone())));
        for n in 0..6 {
            println!("    let p{n} = ziptuple__Zip__A__B___next<u32, Cursor, u32, Cursor>(mut z)");
            match z.next() {
                Some((x,y)) => println!("    assert p{n} is .Some(v) && v.0 == {x} && v.1 == {y}"),
                None => println!("    assert p{n}.is_none()"),
            }
            println!("    assert z.t.0.calls == {} && z.t.1.calls == {}", a.get(), b.get());
        }
        println!("}}");
    }
}
"""

IMPL = """namespace baport

struct Rows { values: Vec<u32> }
struct Cursor { values: Vec<u32>, at: u64, calls: u64 }
impl BaTrait_std_iter_IntoIterator<u32, Cursor> for Rows {
    fn into_iter(move v: Self) -> Cursor {
        Cursor { values: v.values, at: 0u64, calls: 0u64 }
    }
}
impl BaTrait_std_iter_Iterator<u32> for Cursor {
    fn next(mut it: Self) -> Option<u32> {
        it.calls += 1
        if it.at == it.values.len() { return .None }
        let x = it.values[it.at]
        it.at += 1
        if x == 0 { .None } else { .Some(x) }
    }
}
impl BaTrait_std_convert_Into<Zip<(Cursor, Cursor)>> for (Rows, Rows) {
    fn into_T(move pair: Self) -> Zip<(Cursor, Cursor)> {
        ziptuple__Zip___A_as_std__iter__IntoIterator___IntoIter___B_as_std__iter__IntoIterator___IntoIter___from<u32, Cursor, Rows, u32, Cursor, Rows>(move pair)
    }
}
"""


@unittest.skipUnless(typed_installed(), "requires Blood and pinned rustc-dev")
class MultiZip(unittest.TestCase):
    @unittest.skipUnless(installed(), "requires the itertools checkout")
    def test_pinned_conversion_and_poll_order(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="zip_oracle"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nitertools={{path="{ITERTOOLS.resolve().as_posix()}"}}\n'
            )
            (root / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.check_output(["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=root, text=True)
            out = root / "port"
            subprocess.run([*CLI, ITERTOOLS / "Cargo.toml", out], check=True, stdout=subprocess.DEVNULL)
            functions = json.loads((out / "translation.json").read_text())["functions"]
            item = next(f for f in functions if f["rust"] == "ziptuple::multizip")
            self.assertIsNone(item["todo"])
            code = (out / "port.blood").read_text()
            fixture = complete(code, IMPL)
            (out / "zip_test.blood").write_text(fixture + "\n" + oracle)
            run = subprocess.run(["blood", "test", "--engine", "native"], cwd=out, text=True, capture_output=True)
            self.assertEqual(run.returncode, 0, (run.stdout + run.stderr)[:2000])
            self.assertIn("executed=6 passed=6", run.stdout + run.stderr)

    def test_exact_from_obligation_and_forwarding(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""
pub struct Zip<T> { pub t: T }
pub fn transfer<T, U>(t: U) -> Zip<T> where Zip<T>: From<U> {
    <Zip<T> as From<U>>::from(t)
}
pub fn forward<T, U>(t: U) -> Zip<T> where Zip<T>: From<U> { transfer(t) }
impl From<i64> for Zip<i32> {
    fn from(item: i64) -> Self { Self { t: item as i32 } }
}
pub fn invoke(t: i64) -> i32 { transfer::<i32, i64>(t).t }

pub struct Borrowed<'a, T> { pub v: &'a T }
pub fn borrowed<'a, T, U>(s: U) -> Borrowed<'a, T> where Borrowed<'a, T>: From<U> {
    Borrowed::from(s)
}
pub fn nested<T, U>(s: U) -> Zip<Vec<T>> where Zip<Vec<T>>: From<U> {
    <Zip<Vec<T>> as From<U>>::from(s)
}
pub trait Convert<U> { fn from(s: U) -> Self; }
pub fn unrelated<T, U>(s: U) -> Zip<T> where Zip<T>: Convert<U> + From<U> {
    <Zip<T> as Convert<U>>::from(s)
}
""")
            out = root / "port"
            subprocess.run([*CLI, "--edition", "2021", source, out], check=True, stdout=subprocess.DEVNULL)
            functions = json.loads((out / "translation.json").read_text())["functions"]
            self.assertEqual({f["rust"] for f in functions if f["todo"]}, {"borrowed", "nested", "unrelated"})
            code = (out / "port.blood").read_text()
            self.assertIn("BaTrait_std_convert_Into.into_T(move t)", code)
            self.assertIn("transfer<T, U>(move t)", code)
            fixture = out / "forward_test.blood"
            fixture.write_text("""namespace baport
test "forward and specialize" {
    let a = forward<i32, i64>(-17i64)
    assert a.t == -17
    assert invoke(42i64) == 42
}
""")
            run = subprocess.run(["blood", "test", "--engine", "native"], cwd=out, text=True, capture_output=True)
            self.assertEqual(run.returncode, 0, (run.stdout + run.stderr)[:2000])
            self.assertIn("executed=1 passed=1", run.stdout + run.stderr)
            # Specializing the same function for a source without an Into witness must fail.
            (out / "missing.blood").write_text("""namespace baport
pub fn missing(t: u8) -> Zip<i32> { forward<i32, u8>(t) }
""")
            check = subprocess.run(["blood", "check", "--json"], cwd=out, capture_output=True, text=True)
            self.assertNotEqual(check.returncode, 0)
            self.assertIn("BaTrait_std_convert_Into", check.stdout + check.stderr)
