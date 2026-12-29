import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


DEPENDENCY = r"""
pub trait Extra {}
impl Extra for u8 {}
impl Extra for u16 {}
pub trait Read {
    type Word;
    fn values(&self) -> &[Self::Word];
}
#[derive(Clone,Copy)]
pub struct Small<T>(pub [T; 2]);
impl<T: Extra> Read for Small<T> {
    type Word = T;
    fn values(&self) -> &[T] { &self.0 }
}
#[derive(Clone,Copy)]
pub struct Large<T> { pub extra: u32, pub data: [T; 4] }
impl<T: Extra> Read for Large<T> {
    type Word = T;
    fn values(&self) -> &[T] { &self.data }
}
"""

OTHER_IMPL = r"""
impl Read for Small<u64> {
    type Word = u64;
    fn values(&self) -> &[u64] { &self.0[1..] }
}
"""

APP = r"""
use viewdep::{Small, Large, Read};
pub fn head<T: Copy>(a: &Small<T>) -> T where Small<T>: Read<Word=T> {
    a.values()[0]
}
pub fn tail<T: Copy>(a: &Large<T>) -> T where Large<T>: Read<Word=T> {
    a.values()[3]
}
pub fn first(a: &Small<u8>) -> u8 { head(a) }
pub fn last(a: &Large<u16>) -> u16 { tail(a) }
"""

ORACLE = r"""
use viewapp::{first, last};
use viewdep::{Small, Large};
fn main() {
    let a = Small([201, 55]);
    let b = Large { extra: 123, data: [1, 900, 1000, 65535] };
    println!("{} {}", first(&a), last(&b));
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ProjectedSlices(unittest.TestCase):
    def translate(self, dependency, app=APP):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        self.port = root / "port"
        self.app = root / "viewapp"
        for name, code in [("viewdep", dependency), ("viewapp", app)]:
            crate = root / name
            (crate / "src").mkdir(parents=True)
            manifest = f'[package]\nname="{name}"\nversion="0.1.0"\nedition="2021"\n'
            if name == "viewapp":
                manifest += '[dependencies]\nviewdep={path="../viewdep"}\n'
            (crate / "Cargo.toml").write_text(manifest)
            (crate / "src/lib.rs").write_text(code)
        subprocess.run([*CLI, self.app / "Cargo.toml", self.port],
                       check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["blood", "check", "--json", "--all-errors", "--db", root / "check"],
                       cwd=self.port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                       check=True, stdout=subprocess.DEVNULL)
        report = json.loads((self.port / "translation.json").read_text())
        return [f["name"] for f in report["functions"] if f["todo"]]

    def test_unit_unwrap_keeps_observable_error_effects_blocked(self):
        dependency = """
pub struct Buffer { pub value: u32 }
pub struct Verbose(u32);
impl std::fmt::Debug for Verbose {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        eprintln!("debug");
        write!(f, "{}", self.0)
    }
}
#[derive(Debug)]
pub struct Cleanup(u32);
impl Drop for Cleanup {
    fn drop(&mut self) { eprintln!("drop {}", self.0); }
}
impl Buffer {
    pub fn plain(&mut self, x: u32) -> Result<(), u32> {
        self.value = x;
        if x > 90 { Err(42) } else { Ok(()) }
    }
    pub fn trace(&mut self, x: u32) -> Result<(), Verbose> {
        self.value = x;
        if x > 90 { Err(Verbose(42)) } else { Ok(()) }
    }
    pub fn clean(&mut self, x: u32) -> Result<(), Cleanup> {
        self.value = x;
        if x > 90 { Err(Cleanup(42)) } else { Ok(()) }
    }
}
"""
        app = """
use viewdep::Buffer;
pub fn plain(b: &mut Buffer, x: u32) { b.plain(x).unwrap(); }
pub fn trace(b: &mut Buffer, x: u32) { b.trace(x).unwrap(); }
pub fn clean(b: &mut Buffer, x: u32) { b.clean(x).unwrap(); }
"""
        self.assertCountEqual(self.translate(dependency, app), ["trace", "clean"])

    def test_external_repetition_dispatches_clone(self):
        dependency = """
#[inline(never)]
// An early-bound lifetime shifts T's index relative to the caller.
pub fn repeat<'a, T: Copy + 'a>(x: &'a T, n: usize) -> Vec<T> { vec![*x; n] }
#[derive(Copy)]
pub struct External(pub u8);
impl Clone for External { fn clone(&self) -> Self { External(self.0 + 2) } }
"""
        app = """
#[derive(Copy)]
pub struct X(pub u8);
impl Clone for X { fn clone(&self) -> Self { X(self.0 + 1) } }
pub fn repeated<T: Copy>(x: T, n: usize) -> Vec<T> { viewdep::repeat(&x, n) }
pub fn first(x: X, n: usize) -> Vec<X> { repeated(x, n) }
pub fn second(n: usize) -> Vec<X> { first(X(42), n) }
pub fn local<T: Copy>(x: T, n: usize) -> Vec<T> { vec![x; n] }
pub fn local_first(x: X, n: usize) -> Vec<X> { local(x, n) }
pub fn local_second(n: usize) -> Vec<X> { local_first(X(42), n) }
pub fn direct(n: usize) -> Vec<X> { vec![X(42); n] }
use viewdep::External;
pub fn external_mir(x: External, n: usize) -> Vec<External> { viewdep::repeat(&x, n) }
pub fn external_hir(x: External, n: usize) -> Vec<External> { vec![x; n] }
pub fn external_caller(x: External, n: usize) -> Vec<External> { local(x, n) }
"""
        self.assertCountEqual(
            self.translate(dependency, app), ["external_mir", "external_hir", "external_caller"],
        )
        (self.app / "src/main.rs").write_text("""
fn main() {
    for n in 0..5 {
        let values: Vec<_> = viewapp::second(n).iter().map(|x| x.0).collect();
        for result in [viewapp::local_second(n), viewapp::direct(n)] {
            assert_eq!(result.iter().map(|x| x.0).collect::<Vec<_>>(), values);
        }
        println!("{values:?}");
    }
}
""")
        rows = subprocess.check_output(
            ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"], cwd=self.app, text=True,
        ).splitlines()
        self.assertEqual(len(rows), 5)
        tests = ["namespace baport"]
        for n, row in enumerate(rows):
            tests.append(f'test "custom clone length {n}" {{')
            x = "X { field0: 42u8 }"
            for i, call in enumerate([
                f"repeated<X>(move {x}, {n})", f"repeated__X({x}, {n})",
                f"first({x}, {n})", f"second({n})",
                f"local<X>(move {x}, {n})", f"local__X({x}, {n})",
                f"local_first({x}, {n})", f"local_second({n})", f"direct({n})",
            ]):
                tests.append(f"    let result{i} = {call}")
                tests.append(f"    assert result{i}.len() == {n}")
                for at, value in enumerate(json.loads(row)):
                    tests.append(f"    assert result{i}[{at}].field0 == {value}u8")
            tests.append("}")
        (self.port / "repeat_test.blood").write_text("\n".join(tests))
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.app.parent / "native"],
            cwd=self.port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
            text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        )
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertIn("listed=0 picked=5 executed=5 passed=5 failed=0 skipped=0 refused=0", result.stdout)

    def test_reborrow_only_the_transparent_array(self):
        dependency = r"""
#[repr(transparent)]
#[derive(Copy,Clone)]
pub struct Pixel([u8; 2]);
impl Pixel {
    #[inline]
    pub fn values(&mut self) -> &mut [u8] { &mut self.0 }
    #[inline]
    pub fn offset(&mut self) -> &mut [u8] { &mut self.0[1..] }
}
pub struct Buffer { pub data: Vec<u8> }
impl Buffer {
    #[inline]
    pub fn at(&mut self, i: usize) -> &mut Pixel {
        let data = &mut std::ops::DerefMut::deref_mut(&mut self.data)[i..i+3];
        // SAFETY: Pixel wraps the first two bytes of this three-byte loan.
        unsafe { &mut *(data.as_mut_ptr() as *mut Pixel) }
    }
}
"""
        app = r"""
use viewdep::Buffer;
fn write(a: &mut [u8], v: u8) { a[1] = v + a.len() as u8; }
pub fn update(mut b: Buffer, i: usize, v: u8) -> Buffer {
    let a = b.at(i).values();
    write(a, v);
    b
}
pub fn zipped(mut b: Buffer, i: usize, mut src: Vec<u8>) -> Buffer {
    let a = b.at(i).values();
    for (value, dest) in src.iter_mut().zip(a) {
        *dest = *value;
    }
    b
}
pub fn indexed(b: &mut Buffer, i: usize) {
    unsafe {
        let pixel = b.at(i);
        let values = pixel.values();
        for j in 0..values.len() {
            *values.get_unchecked_mut(j) = (j as u8) + 17;
        }
    }
}
pub fn per_write(b: &mut Buffer, i: usize, calls: &mut u8) {
    let pixel = b.at(i);
    for j in 0..i {
        pixel.values()[{ *calls += 1; j }] = { *calls += 3; *calls };
    }
}
pub fn per_write_again(b: &mut Buffer, i: usize) {
    let pixel = b.at(i);
    for j in 0..i {
        pixel.values()[j] = j as u8;
    }
    pixel.values()[0] = 19;
}
pub fn per_write_redirect(b: &mut Buffer, i: usize) {
    let pixel = b.at(i);
    for j in 0..1 {
        pixel.offset()[j] = 9;
    }
}
pub fn indexed_again(b: &mut Buffer, i: usize) {
    unsafe {
        let pixel = b.at(i);
        let values = pixel.values();
        for j in 0..values.len() {
            *values.get_unchecked_mut(j) = j as u8;
        }
        values[0] = 31;
    }
}
pub fn indexed_capture(b: &mut Buffer, i: usize) {
    unsafe {
        let pixel = b.at(i);
        let values = pixel.values();
        for j in 0..values.len() {
            *values.get_unchecked_mut(j) = j as u8;
        }
        let mut change = || values[0] = 31;
        change();
    }
}
pub fn save_item(mut b: Buffer, i: usize, mut src: Vec<u8>) -> Buffer {
    let mut saved = None;
    let a = b.at(i).values();
    for (value, dest) in src.iter_mut().zip(a) {
        *dest = *value;
        saved = Some(dest);
    }
    if let Some(dest) = saved { *dest = 99; }
    b
}
pub fn capture_item(mut b: Buffer, i: usize, mut src: Vec<u8>) -> Buffer {
    let a = b.at(i).values();
    for (value, dest) in src.iter_mut().zip(a) {
        let mut assign = || *dest = *value;
        assign();
    }
    b
}
pub fn twice(mut b: Buffer, i: usize, v: u8) -> Buffer {
    let a = b.at(i).values();
    write(a, v);
    write(a, 0);
    b
}
pub fn delayed(mut b: Buffer, i: usize, v: u8) -> Buffer {
    let a = b.at(i).values();
    let x = v+1;
    write(a, x);
    b
}
pub fn shift(mut b: Buffer, i: usize, v: u8) -> Buffer {
    let a = b.at(i).offset();
    write(a, v);
    b
}
pub fn capture(mut b: Buffer, i: usize, v: u8) -> Buffer {
    let a = b.at(i).values();
    let mut perform = || write(a, v);
    perform();
    b
}
"""
        self.assertCountEqual(
            self.translate(dependency, app),
            ["twice", "delayed", "shift", "capture", "save_item", "capture_item",
             "indexed_again", "indexed_capture", "per_write_again", "per_write_redirect"],
        )
        (self.app / "src/main.rs").write_text("""
fn main() {
    for i in 0..=2 {
        let b = viewdep::Buffer { data: vec![3, 5, 7, 9, 11] };
        println!("{:?}", viewapp::update(b, i, 40).data);
        let b = viewdep::Buffer { data: vec![3, 5, 7, 9, 11] };
        println!("{:?}", viewapp::zipped(b, i, vec![42; i+1]).data);
        let mut b = viewdep::Buffer { data: vec![3, 5, 7, 9, 11] };
        viewapp::indexed(&mut b, i);
        println!("{:?}", b.data);
        let mut calls = 0;
        viewapp::per_write(&mut b, i, &mut calls);
        println!("{:?}|{}", b.data, calls);
    }
}
""")
        results = subprocess.check_output(
            ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"], cwd=self.app, text=True,
        ).splitlines()
        self.assertEqual(len(results), 12)
        tests = ["namespace baport"]
        for i in range(3):
            expected, zipped, indexed, written = results[4*i:4*i+4]
            changed, calls = written.split("|")
            tests.append(f"""
test "array at offset {i}" {{
    let b = Ext_viewdep__Buffer {{ data: [3, 5, 7, 9, 11] }}
    let actual = update(move b, {i}, 40)
    let expected: Vec<u8> = {expected}
    assert actual.data == expected
    let owner = Ext_viewdep__Buffer {{ data: [3, 5, 7, 9, 11] }}
    let src: Vec<u8> = {[42] * (i + 1)}
    let written = zipped(move owner, {i}, move src)
    let wanted: Vec<u8> = {zipped}
    assert written.data == wanted
    let buf = Ext_viewdep__Buffer {{ data: [3, 5, 7, 9, 11] }}
    indexed(mut buf, {i})
    let assigned: Vec<u8> = {indexed}
    assert buf.data == assigned
    let calls: u8 = 0
    per_write(mut buf, {i}, mut calls)
    let changed: Vec<u8> = {changed}
    assert buf.data == changed && calls == {calls}u8
}}""")
        (self.port / "array_test.blood").write_text("\n".join(tests))
        native = subprocess.check_output(
            ["blood", "--db", self.port.parent / "native", "test", "--engine", "native"],
            cwd=self.port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), text=True,
        )
        self.assertIn("listed=0 picked=3 executed=3 passed=3 failed=0 skipped=0 refused=0", native)

    def test_shared_slice(self):
        self.assertEqual(self.translate(DEPENDENCY), [])
        (self.app / "src/main.rs").write_text(ORACLE)
        first, last = subprocess.check_output(
            ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
            cwd=self.app, text=True,
        ).split()
        (self.port / "read_test.blood").write_text(f"""namespace baport
test "first value" {{
    let a = Ext_viewdep__Small<u8> {{ field0: [201, 55] }}
    assert head<u8>(a) == {first}u8
    assert head__u8(a) == {first}u8
    assert first(a) == {first}u8
}}
test "last value" {{
    let b = Ext_viewdep__Large<u16> {{ extra: 123, data: [1, 900, 1000, 65535] }}
    assert tail<u16>(b) == {last}u16
    assert tail__u16(b) == {last}u16
    assert last(b) == {last}u16
}}
""")
        result = subprocess.run(
            ["blood", "test", "--engine", "native"], cwd=self.port, text=True,
            env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True,
        )
        output = result.stdout + result.stderr
        self.assertEqual(result.returncode, 0, output)
        self.assertIn("executed=2 passed=2 failed=0 skipped=0 refused=0", output)

    def test_mutable_zip_with_projected_input(self):
        app = r"""
use viewdep::{Small, Read};
use std::ops::{Add, Mul};
pub fn weighted<S, N>(out: &mut [N], input: &S, scale: N)
where
    S: Read + Copy,
    S::Word: Into<N> + Copy,
    N: Copy + Add<Output=N> + Mul<Output=N>,
{
    out.iter_mut().zip(input.values()).for_each(|(dst, &value)| {
        *dst = *dst + value.into() * scale;
    });
}
pub fn caller(out: &mut [i32], input: &Small<u8>, scale: i32) {
    weighted(out, input, scale)
}
pub fn ordered(out: &mut [[i32; 3]], input: &[i32], t: &mut i32) {
    out[{ *t = *t * 10 + 1; 0 }].iter_mut()
        .zip({ *t = *t * 10 + 2; input })
        .for_each(|(dst, &digit)| {
            assert!(digit != 9);
            *t = *t * 10 + digit;
            *dst += *t;
        });
}
pub fn retain(out: &mut [i32], input: &[i32]) {
    let mut saved = None;
    out.iter_mut().zip(input).for_each(|(dst, &v)| {
        if v > 0 { saved = Some(dst); }
    });
    if let Some(slot) = saved { *slot = 99; }
}
pub fn owned(out: &mut [i32], input: &[i32], data: Vec<i32>) {
    out.iter_mut().zip(input).for_each(move |(dst, &v)| *dst = data[0] + v);
}
"""
        self.assertCountEqual(self.translate(DEPENDENCY, app), ["retain", "owned"])
        (self.app / "src/main.rs").write_text(r"""
fn main() {
    let mut values = [2, -8, 50];
    viewapp::caller(&mut values, &viewdep::Small([201, 55]), -3);
    let mut out = [[1, 2, 3]];
    let mut trace = 0;
    viewapp::ordered(&mut out, &[3, 4, 5, 9], &mut trace);
    println!("{values:?}\n{out:?}\n{trace}");
    let failed = std::panic::catch_unwind(|| {
        viewapp::ordered(&mut [[1, 2, 3]], &[3, 9], &mut 0);
    });
    assert!(failed.is_err());
}
""")
        values, out, trace = subprocess.check_output(
            ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"], cwd=self.app,
            text=True, stderr=subprocess.PIPE,
        ).splitlines()
        (self.port / "weighted_test.blood").write_text(f"""namespace baport
impl BaTrait_viewdep_Read<u8> for Ext_viewdep__Small<u8> {{}}
impl BaOwned_BaTrait_viewdep_Read_values<u8> for Ext_viewdep__Small<u8> {{
    fn snapshot(x: Self) -> Vec<u8> {{ [x.field0[0], x.field0[1]] }}
}}
impl BaTrait_std_convert_Into<i32> for u8 {{
    fn into_T(move x: u8) -> i32 {{ x.to_i32() }}
}}
test "weighted input" {{
    let p = Ext_viewdep__Small<u8> {{ field0: [201, 55] }}
    let a: [i32; 3] = [2, -8, 50]
    let b = a.clone()
    let c = a.clone()
    weighted<u8, Ext_viewdep__Small<u8>, i32>(mut a[..], p, move -3i32)
    weighted__viewdep__Small_u8__i32(mut b[..], p, -3)
    caller(mut c[..], p, -3)
    assert a == {values}
    assert b == {values}
    assert c == {values}
    let rows: [[i32; 3]; 1] = [[1, 2, 3]]
    let t = 0i32
    ordered(mut rows[..], [3, 4, 5, 9], mut t)
    assert rows == {out}
    assert t == {trace}
}}
test "panic in shared input" {{
    let rows: [[i32; 3]; 1] = [[1, 2, 3]]
    let t = 0i32
    ordered(mut rows[..], [3, 9], mut t)
}}
""")
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", self.app / "check"],
            cwd=self.port, check=True, env=env, stdout=subprocess.DEVNULL,
        )
        for name, failed in [("weighted input", 0), ("panic in shared input", 1)]:
            result = subprocess.run(
                ["blood", "test", name, "--engine", "native", "--db", self.app / name],
                cwd=self.port, text=True, env=env, capture_output=True,
            )
            output = result.stdout + result.stderr
            self.assertEqual(result.returncode, failed, output)
            self.assertIn(f"executed=1 passed={1-failed} failed={failed} skipped=0 refused=0", output)
            if failed:
                self.assertIn("blood trap:", output)

    def test_distinct_impl_for_same_wrapper(self):
        self.assertEqual(self.translate(DEPENDENCY + OTHER_IMPL), ["head"])
