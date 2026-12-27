import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from test_typed import installed

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = ROOT / "skills/blood-anything/scripts"

POSITIVE = """
pub trait ErrT { fn describe(&self) -> u64; }
pub struct MyErr;
impl ErrT for MyErr { fn describe(&self) -> u64 { 7 } }

pub struct Bytes<R> { pub value: u64, pub marker: core::marker::PhantomData<R> }
impl<R: ErrT> Iterator for Bytes<R> {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.value == 0 { None } else { self.value -= 1; Some(self.value) }
    }
}

pub fn consume<I: Iterator<Item = u64>>(mut it: I) -> u64 {
    let mut acc = 0u64;
    while let Some(x) = it.next() {
        acc = acc.wrapping_mul(31).wrapping_add(x);
    }
    acc
}
pub fn visit<R: ErrT>(x: u64) -> u64 {
    let b = Bytes::<R> { value: x, marker: core::marker::PhantomData };
    consume(b)
}
pub fn concrete() -> u64 { visit::<MyErr>(5) }

pub struct IoWrap<R> { pub bytes: Bytes<R> }
impl<R: ErrT> IoWrap<R> {
    pub fn pull(&mut self) -> u64 {
        let mut acc = 0u64;
        while let Some(x) = self.bytes.next() {
            acc = acc.wrapping_mul(31).wrapping_add(x);
        }
        acc
    }
}
pub fn visit2<R: ErrT>(x: u64) -> u64 {
    let mut w = IoWrap::<R> { bytes: Bytes { value: x, marker: core::marker::PhantomData } };
    w.pull()
}
pub fn concrete2() -> u64 { visit2::<MyErr>(5) }
"""

NEGATIVE_TAIL = """
// Negative: this conditional Iterator implementation cannot be translated
// because its method uses the untranslatable process id, so no witness may
// be emitted and the parametric dependent must stay a TODO.
pub struct BadBytes<R> { pub value: u64, pub marker: core::marker::PhantomData<R> }
impl<R: ErrT> Iterator for BadBytes<R> {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.value == 0 { None } else { self.value -= 1; Some(self.value + std::process::id() as u64) }
    }
}
pub fn consume_bad<I: Iterator<Item = u64>>(mut it: I) -> u64 {
    let mut acc = 0u64;
    while let Some(x) = it.next() {
        acc = acc.wrapping_mul(31).wrapping_add(x);
    }
    acc
}
pub fn visit_bad<R: ErrT>(x: u64) -> u64 {
    let b = BadBytes::<R> { value: x, marker: core::marker::PhantomData };
    consume_bad(b)
}
pub fn concrete_bad() -> u64 { visit_bad::<MyErr>(5) }
"""

ORACLE = r'''
fn main() {
    println!("namespace baport\ntest \"local conditional witness\" {{");
    println!("    assert concrete() == {}u64", lcw::concrete());
    println!("    assert concrete2() == {}u64", lcw::concrete2());
    for value in [0u64, 1, 3, 5, 300] {
        println!("    assert visit<MyErr>({value}u64) == {}u64", lcw::visit::<lcw::MyErr>(value));
        println!("    assert visit2<MyErr>({value}u64) == {}u64", lcw::visit2::<lcw::MyErr>(value));
    }
    println!("    assert visit__MyErr(5u64) == {}u64", lcw::visit::<lcw::MyErr>(5));
    println!("    assert visit__MyErr(0u64) == {}u64", lcw::visit::<lcw::MyErr>(0));
    println!("}}");
}
'''


def build_crate(tmp: Path, lib: str, oracle: bool) -> Path:
    crate = tmp / "lcw"
    (crate / "src").mkdir(parents=True)
    binary = "\n[[bin]]\nname = \"oracle\"\npath = \"src/bin/oracle.rs\"\n" if oracle else ""
    (crate / "Cargo.toml").write_text(
        "[package]\nname = \"lcw\"\nversion = \"0.1.0\"\nedition = \"2021\"\n" + binary + "\n[workspace]\n"
    )
    (crate / "src/lib.rs").write_text(lib)
    if oracle:
        (crate / "src/bin").mkdir()
        (crate / "src/bin/oracle.rs").write_text(ORACLE)
    return crate


def env():
    result = dict(os.environ)
    result["PATH"] = str(Path.home() / ".local/ba-tools") + ":" + result.get("PATH", "")
    result["BLOOD_NO_VERDICT_CACHE"] = "1"
    return result


def translate(crate: Path, out: Path):
    subprocess.run(
        [sys.executable, str(SCRIPTS / "ba.py"), "translate", "--rustc",
         str(crate / "Cargo.toml"), str(out)],
        check=True, capture_output=True, timeout=240, env=env(),
    )


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class LocalConditionalWitness(unittest.TestCase):
    def test_positive(self):
        tmp = Path(tempfile.mkdtemp(prefix="lcwpos"))
        crate = build_crate(tmp, POSITIVE, True)
        cargo = subprocess.run(
            ["cargo", "run", "--quiet", "--bin", "oracle"],
            cwd=crate, capture_output=True, text=True, timeout=240,
        )
        self.assertEqual(cargo.returncode, 0, cargo.stderr[-1200:])
        out = tmp / "out"
        translate(crate, out)
        report = json.loads((out / "translation.json").read_text())
        todos = {f["rust"]: f.get("todo") for f in report["functions"]}
        for name, todo in todos.items():
            self.assertIsNone(todo, f"{name}: {todo}")
        port = (out / "port.blood").read_text()
        self.assertIn(
            "impl<R: BaTrait_ErrT> BaTrait_std_iter_Iterator<u64> for Bytes<R> {",
            port,
        )
        witness = port.split(
            "impl<R: BaTrait_ErrT> BaTrait_std_iter_Iterator<u64> for Bytes<R> {"
        )[1].split("}")[0]
        self.assertIn("Bytes_R__next(mut arg0)", witness)
        (out / "lcw_test.blood").write_text(cargo.stdout)
        check = subprocess.run(
            ["blood", "check", "--db", str(tmp / "checkdb")],
            cwd=out, capture_output=True, text=True, timeout=240, env=env(),
        )
        self.assertEqual(check.returncode, 0, check.stdout[-800:] + check.stderr[-800:])
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", str(tmp / "nativedb")],
            cwd=out, capture_output=True, text=True, timeout=240, env=env(),
        )
        self.assertEqual(native.returncode, 0, native.stdout[-800:] + native.stderr[-800:])
        self.assertIn("passed=1", native.stdout)
        self.assertIn("failed=0", native.stdout)

    def test_negative_untranslatable_method(self):
        tmp = Path(tempfile.mkdtemp(prefix="lcwneg"))
        crate = build_crate(tmp, POSITIVE + NEGATIVE_TAIL, False)
        out = tmp / "out"
        translate(crate, out)
        report = json.loads((out / "translation.json").read_text())
        todos = {f["rust"]: f.get("todo") for f in report["functions"]}
        bad_next = {k: v for k, v in todos.items() if "BadBytes" in k and "next" in k}
        self.assertTrue(bad_next)
        for todo in bad_next.values():
            self.assertIsNotNone(todo)
        visit_bad = {k: v for k, v in todos.items() if "visit_bad" in k}
        self.assertTrue(visit_bad)
        for name, todo in visit_bad.items():
            self.assertIsNotNone(todo, f"{name} unexpectedly translated")
        port = (out / "port.blood").read_text()
        self.assertNotIn("for BadBytes<R> {", port)
        # The positive conditional impl in the same crate is unaffected.
        self.assertIn(
            "impl<R: BaTrait_ErrT> BaTrait_std_iter_Iterator<u64> for Bytes<R> {",
            port,
        )
        instances = {f["name"]: f.get("todo") for f in report.get("instances", [])}
        bad_instances = {k: v for k, v in instances.items() if "visit_bad" in k}
        self.assertTrue(bad_instances)
        for name, todo in bad_instances.items():
            self.assertIsNotNone(todo, f"instance {name} unexpectedly translated")
        concrete_caller = todos.get("concrete_bad")
        self.assertIsNotNone(concrete_caller, "concrete_bad unexpectedly translated")
        # With the instance and its caller held back as TODOs the port carries
        # no unfaithful forwarding: blood check must accept what remains.
        check = subprocess.run(
            ["blood", "check", "--db", str(tmp / "checkdb")],
            cwd=out, capture_output=True, text=True, timeout=240, env=env(),
        )
        self.assertEqual(
            check.returncode, 0, check.stdout[-800:] + check.stderr[-800:]
        )


    def test_disjoint_impl_resolution(self):
        tmp = Path(tempfile.mkdtemp(prefix="lcwdj"))
        crate = tmp / "lcw"
        (crate / "src").mkdir(parents=True)
        (crate / "Cargo.toml").write_text(
            "[package]\nname = \"lcw\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n"
            "[[bin]]\nname = \"oracle\"\npath = \"src/bin/oracle.rs\"\n\n[workspace]\n"
        )
        (crate / "src/lib.rs").write_text(DISJOINT)
        (crate / "src/bin").mkdir()
        (crate / "src/bin/oracle.rs").write_text(DISJOINT_ORACLE)
        cargo = subprocess.run(
            ["cargo", "run", "--quiet", "--bin", "oracle"],
            cwd=crate, capture_output=True, text=True, timeout=240,
        )
        self.assertEqual(cargo.returncode, 0, cargo.stderr[-1200:])
        out = tmp / "out"
        translate(crate, out)
        report = json.loads((out / "translation.json").read_text())
        todos = {f["rust"]: f.get("todo") for f in report["functions"]}
        vec = {k: v for k, v in todos.items() if "use_vec" in k}
        self.assertTrue(vec)
        for name, todo in vec.items():
            self.assertIsNone(todo, f"{name}: {todo}")
        opt = {k: v for k, v in todos.items() if "use_opt" in k}
        self.assertTrue(opt)
        for name, todo in opt.items():
            self.assertIsNotNone(todo, f"{name} unexpectedly translated")
        instances = {f["name"]: f.get("todo") for f in report.get("instances", [])}
        vec_inst = {k: v for k, v in instances.items() if "use_vec" in k or "Vec_MyErr" in k}
        for name, todo in vec_inst.items():
            self.assertIsNone(todo, f"instance {name}: {todo}")
        opt_inst = {k: v for k, v in instances.items() if "use_opt" in k or "Option_MyErr" in k}
        for name, todo in opt_inst.items():
            self.assertIsNotNone(todo, f"instance {name} unexpectedly translated")
        port = (out / "port.blood").read_text()
        self.assertIn("for Choice<Vec<T>> {", port)
        self.assertNotIn("for Choice<Option<T>> {", port)
        (out / "lcw_test.blood").write_text(cargo.stdout)
        check = subprocess.run(
            ["blood", "check", "--db", str(tmp / "checkdb")],
            cwd=out, capture_output=True, text=True, timeout=240, env=env(),
        )
        self.assertEqual(check.returncode, 0, check.stdout[-800:] + check.stderr[-800:])
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", str(tmp / "nativedb")],
            cwd=out, capture_output=True, text=True, timeout=240, env=env(),
        )
        self.assertEqual(native.returncode, 0, native.stdout[-800:] + native.stderr[-800:])
        self.assertIn("passed=1", native.stdout)
        self.assertIn("failed=0", native.stdout)





DISJOINT = """
pub trait ErrT { fn describe(&self) -> u64; }
pub struct MyErr;
impl ErrT for MyErr { fn describe(&self) -> u64 { 7 } }

pub struct Choice<T> { pub value: u64, pub marker: core::marker::PhantomData<T> }
impl<T: ErrT> Iterator for Choice<Vec<T>> {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.value == 0 { None } else { self.value -= 1; Some(self.value) }
    }
}
impl<T: ErrT> Iterator for Choice<Option<T>> {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.value == 0 { None } else { self.value -= 1; Some(self.value + std::process::id() as u64) }
    }
}

pub fn consume<I: Iterator<Item = u64>>(mut it: I) -> u64 {
    let mut acc = 0u64;
    while let Some(x) = it.next() {
        acc = acc.wrapping_mul(31).wrapping_add(x);
    }
    acc
}
pub fn use_vec() -> u64 {
    let b = Choice::<Vec<MyErr>> { value: 5, marker: core::marker::PhantomData };
    consume(b)
}
pub fn use_opt() -> u64 {
    let b = Choice::<Option<MyErr>> { value: 5, marker: core::marker::PhantomData };
    consume(b)
}
"""

DISJOINT_ORACLE = r"""
fn main() {
    println!("namespace baport\ntest \"disjoint impls\" {{");
    println!("    assert use_vec() == {}u64", lcw::use_vec());
    println!("}}");
}
"""


if __name__ == "__main__":
    unittest.main()
