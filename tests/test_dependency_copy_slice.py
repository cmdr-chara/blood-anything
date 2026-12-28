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
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    return shutil.which("blood") and shutil.which("rustup")


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


DEP_RS = r"""
#[derive(Debug)]
pub struct CopyError(pub u8);

pub struct Buffer {
    pub data: Vec<u8>,
    pub width: u32,
}

impl Buffer {
    pub fn copy_from(&mut self, other: &Buffer, x: u32, y: u32) -> Result<(), CopyError> {
        if x >= self.width || y >= self.width {
            return Err(CopyError(1));
        }
        let n = other.data.len().min(self.data.len());
        self.data[..n].copy_from_slice(&other.data[..n]);
        Ok(())
    }
    pub fn copy_range(&mut self, other: &Buffer, start: usize, end: usize) {
        self.data[start..end].copy_from_slice(&other.data[start..end]);
    }
    pub fn copy_tail(&mut self, other: &Buffer, from: usize) {
        let n = other.data.len();
        self.data[from..].copy_from_slice(&other.data[from..]);
    }
    pub fn copy_empty(&mut self, other: &Buffer, at: usize) {
        self.data[at..at].copy_from_slice(&other.data[at..at]);
    }
    pub fn copy_twice(&mut self, other: &Buffer) {
        self.data[0..1].copy_from_slice(&other.data[0..1]);
        self.data[1..2].copy_from_slice(&other.data[1..2]);
    }
    pub fn copy_full(&mut self, other: &Buffer) {
        let n = self.data.len().min(other.data.len());
        self.data[..].copy_from_slice(&other.data[..]);
        let _ = n;
    }
}

#[derive(Debug)]
pub struct StrErr {
    pub msg: String,
    pub code: u8,
}

impl Buffer {
    pub fn copy_str_err(&mut self, other: &Buffer, x: u32, note: String) -> Result<(), StrErr> {
        if x >= self.width {
            return Err(StrErr { msg: note, code: x as u8 });
        }
        let n = other.data.len().min(self.data.len());
        self.data[..n].copy_from_slice(&other.data[..n]);
        Ok(())
    }
    pub fn copy_drop(&mut self, other: &Buffer) -> Result<(), DropErr> {
        if self.width == 0 {
            return Err(DropErr(1));
        }
        let n = other.data.len().min(self.data.len());
        self.data[..n].copy_from_slice(&other.data[..n]);
        Ok(())
    }
}

#[derive(Debug)]
pub struct DropErr(pub u8);

impl Drop for DropErr {
    fn drop(&mut self) {}
}

pub struct PtrErr {
    pub p: *const u8,
}

impl Buffer {
    pub fn copy_ptr_err(&mut self, other: &Buffer) -> Result<(), PtrErr> {
        if self.width == 0 {
            return Err(PtrErr { p: 0 as *const u8 });
        }
        let n = other.data.len().min(self.data.len());
        self.data[..n].copy_from_slice(&other.data[..n]);
        Ok(())
    }
}

pub struct PairBuffer {
    pub data: Vec<(u8, u8)>,
}

impl PairBuffer {
    pub fn copy_pairs(&mut self, other: &PairBuffer) {
        let n = other.data.len().min(self.data.len());
        self.data[..n].copy_from_slice(&other.data[..n]);
    }
}
"""

MAIN_RS = r"""
use depimg::Buffer;

pub fn copy_or_err(out: &mut Buffer, src: &Buffer) -> bool {
    out.copy_from(src, 0, 0).is_ok()
}

pub fn range_copy(out: &mut Buffer, src: &Buffer) {
    out.copy_range(src, 1, 3);
}

pub fn tail_copy(out: &mut Buffer, src: &Buffer) {
    out.copy_tail(src, 2);
}

pub fn empty_copy(out: &mut Buffer, src: &Buffer) {
    out.copy_empty(src, 1);
}

pub fn twice_copy(out: &mut Buffer, src: &Buffer) {
    out.copy_twice(src);
}

pub fn full_copy(out: &mut Buffer, src: &Buffer) {
    out.copy_full(src);
}

pub fn indirect_copy(out: &mut Buffer, src: &Buffer) -> bool {
    copy_or_err(out, src)
}

pub fn pair_copy(out: &mut depimg::PairBuffer, src: &depimg::PairBuffer) {
    out.copy_pairs(src);
}

pub fn copy_or_err_str(out: &mut Buffer, src: &Buffer, note: String) -> bool {
    out.copy_str_err(src, 0, note).is_ok()
}

pub fn copy_or_err_drop(out: &mut Buffer, src: &Buffer) -> bool {
    out.copy_drop(src).is_ok()
}

pub fn copy_or_err_ptr(out: &mut Buffer, src: &Buffer) -> bool {
    out.copy_ptr_err(src).is_ok()
}

pub fn unwrap_copy(out: &mut Buffer, src: &Buffer, note: String) {
    out.copy_str_err(src, 0, note).unwrap();
}
"""

ORACLE_MAIN = r"""
use depimg::Buffer;

fn buffer(data: &[u8]) -> Buffer {
    Buffer { data: data.to_vec(), width: 4 }
}

fn main() {
    let mut out = buffer(&[0, 0, 0]);
    let src = buffer(&[7, 8, 9]);
    println!("ce {}", mainprobe::copy_or_err(&mut out, &src));
    println!("ced {:?}", out.data);
    let mut short_out = buffer(&[0, 0, 0]);
    let short = buffer(&[5]);
    println!("cs {}", mainprobe::copy_or_err(&mut short_out, &short));
    println!("csd {:?}", short_out.data);
    let mut err_out = buffer(&[0, 0]);
    println!("cerr {}", mainprobe::copy_or_err(&mut err_out, &src));
    println!("cerrd {:?}", err_out.data);
    let mut range_out = buffer(&[0, 0, 0, 0]);
    let range_src = buffer(&[9, 8, 7, 6]);
    mainprobe::range_copy(&mut range_out, &range_src);
    println!("range {:?}", range_out.data);
    let mut tail_out = buffer(&[0, 0, 0, 0]);
    mainprobe::tail_copy(&mut tail_out, &range_src);
    println!("tail {:?}", tail_out.data);
    let mut empty_out = buffer(&[1, 2, 3]);
    mainprobe::empty_copy(&mut empty_out, &range_src);
    println!("empty {:?}", empty_out.data);
    let mut twice_out = buffer(&[0, 0, 0]);
    mainprobe::twice_copy(&mut twice_out, &range_src);
    println!("twice {:?}", twice_out.data);
    let mut full_out = buffer(&[0, 0, 0, 0]);
    mainprobe::full_copy(&mut full_out, &range_src);
    println!("full {:?}", full_out.data);
    let mut ind_out = buffer(&[0, 0, 0]);
    println!("ind {}", mainprobe::indirect_copy(&mut ind_out, &src));
    println!("indd {:?}", ind_out.data);
    let mut lin_out = buffer(&[0, 0, 0]);
    println!("lin {}", mainprobe::copy_or_err_str(&mut lin_out, &src, "n".to_string()));
    println!("lind {:?}", lin_out.data);
    let mut linw_out = buffer(&[0, 0, 0]);
    println!("linw {}", mainprobe::copy_or_err_str(&mut linw_out, &short, "w".to_string()));
    println!("linwd {:?}", linw_out.data);
    let mut un_out = buffer(&[0, 0, 0]);
    mainprobe::unwrap_copy(&mut un_out, &src, "u".to_string());
    println!("unw {:?}", un_out.data);
}
"""


@unittest.skipUnless(installed(), "blood/rustup missing")
class DependencyCopySlice(unittest.TestCase):
    def build_crate(self):
        tmp = Path(tempfile.mkdtemp(prefix="ba-depcopy-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        dep = tmp / "dep"
        main = tmp / "main"
        (dep / "src").mkdir(parents=True)
        (main / "src").mkdir(parents=True)
        (dep / "Cargo.toml").write_text(
            '[package]\nname = "depimg"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        (dep / "src/lib.rs").write_text(DEP_RS)
        (main / "Cargo.toml").write_text(
            '[package]\nname = "mainprobe"\nversion = "0.1.0"\nedition = "2021"\n\n'
            "[dependencies]\ndepimg = { path = \"../dep\" }\n"
        )
        (main / "src/lib.rs").write_text(MAIN_RS)
        return tmp, main

    def test_dependency_copy_slice_matches_rust(self):
        tmp, main = self.build_crate()
        # Oracle: compile and run the real binary crate.
        bin_src = main / "src/main.rs"
        bin_src.write_text(ORACLE_MAIN)
        built = subprocess.run(
            ["rustup", "run", TOOLCHAIN, "cargo", "build", "--quiet", "--offline"],
            cwd=main, capture_output=True, text=True,
        )
        self.assertEqual(built.returncode, 0, built.stderr[-1500:])
        run = subprocess.run(
            [str(main / "target/debug/mainprobe")], capture_output=True, text=True,
        )
        self.assertEqual(run.returncode, 0, run.stderr)
        rows = {}
        for line in run.stdout.splitlines():
            label, _, value = line.partition(" ")
            rows[label] = value
        bin_src.unlink()

        port = tmp / "port"
        result = subprocess.run(
            [*CLI, str(main / "Cargo.toml"), str(port), "--rustc"],
            capture_output=True, text=True, env=blood_env(),
        )
        self.assertEqual(result.returncode, 0, result.stderr[-1500:])
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        for name in ["copy_or_err", "range_copy", "tail_copy", "empty_copy",
                     "twice_copy", "full_copy", "indirect_copy", "copy_or_err_str",
                     "unwrap_copy"]:
            self.assertIsNone(items[name]["todo"], f"{name}: {items[name]['todo']}")
        # A custom Drop implementation anywhere in the error tree makes
        # destruction observable, so linear copies stay rejected there.
        self.assertIsNotNone(items["copy_or_err_drop"]["todo"])
        # Raw pointers have no live Blood representation of their pointee,
        # so linear copies never admit them even in owned moves.
        self.assertIsNotNone(items["copy_or_err_ptr"]["todo"])
        # Non-primitive elements cannot use the bitwise machine copy: the
        # Clone-free requirement is enforced conservatively.
        self.assertIsNotNone(items["pair_copy"]["todo"])

        def vec(items):
            values = [x.strip() for x in items.strip("[]").split(",") if x.strip()]
            return f"[{', '.join(f'{v}u8' for v in values)}]"

        def buf(data, width=4):
            return f"Ext_depimg__Buffer {{ data: {vec(data)}, width: {width}u32 }}"

        tests = []
        tests.append(f"""
test "copy exact" {{
    let out = {buf('[0, 0, 0]')}
    let src = {buf('[7, 8, 9]')}
    assert copy_or_err(mut out, src) == {rows['ce']}
    assert out.data == {vec(rows['ced'])}
}}
""")
        tests.append(f"""
test "copy short source" {{
    let out = {buf('[0, 0, 0]')}
    let src = {buf('[5]')}
    assert copy_or_err(mut out, src) == {rows['cs']}
    assert out.data == {vec(rows['csd'])}
}}
""")
        tests.append(f"""
test "copy error leaves destination" {{
    let out = {buf('[0, 0]')}
    let src = {buf('[7, 8, 9]')}
    assert copy_or_err(mut out, src) == {rows['cerr']}
    assert out.data == {vec(rows['cerrd'])}
}}
""")
        tests.append(f"""
test "copy half open range" {{
    let out = {buf('[0, 0, 0, 0]')}
    let src = {buf('[9, 8, 7, 6]')}
    range_copy(mut out, src)
    assert out.data == {vec(rows['range'])}
}}
""")
        tests.append(f"""
test "copy range from" {{
    let out = {buf('[0, 0, 0, 0]')}
    let src = {buf('[9, 8, 7, 6]')}
    tail_copy(mut out, src)
    assert out.data == {vec(rows['tail'])}
}}
""")
        tests.append(f"""
test "copy empty range" {{
    let out = {buf('[1, 2, 3]')}
    let src = {buf('[9, 8, 7, 6]')}
    empty_copy(mut out, src)
    assert out.data == {vec(rows['empty'])}
}}
""")
        tests.append(f"""
test "copy twice reassignment" {{
    let out = {buf('[0, 0, 0]')}
    let src = {buf('[9, 8, 7, 6]')}
    twice_copy(mut out, src)
    assert out.data == {vec(rows['twice'])}
}}
""")
        tests.append(f"""
test "copy full range" {{
    let out = {buf('[0, 0, 0, 0]')}
    let src = {buf('[9, 8, 7, 6]')}
    full_copy(mut out, src)
    assert out.data == {vec(rows['full'])}
}}
""")
        tests.append(f"""
test "indirect caller" {{
    let out = {buf('[0, 0, 0]')}
    let src = {buf('[7, 8, 9]')}
    assert indirect_copy(mut out, src) == {rows['ind']}
    assert out.data == {vec(rows['indd'])}
}}
""")
        tests.append(f"""
test "linear copy success writes" {{
    let out = {buf('[0, 0, 0]')}
    let src = {buf('[7, 8, 9]')}
    assert copy_or_err_str(mut out, src, "n") == {rows['lin']}
    assert out.data == {vec(rows['lind'])}
}}
""")
        tests.append(f"""
test "linear copy short source" {{
    let out = {buf('[0, 0, 0]')}
    let src = {buf('[5]')}
    assert copy_or_err_str(mut out, src, "w") == {rows['linw']}
    assert out.data == {vec(rows['linwd'])}
}}
""")
        tests.append(f"""
test "unwrap copy writes" {{
    let out = {buf('[0, 0, 0]')}
    let src = {buf('[7, 8, 9]')}
    unwrap_copy(mut out, src, "u")
    assert out.data == {vec(rows['unw'])}
}}
""")
        test = port / "depcopy_test.blood"
        test.write_text("namespace baport\n" + "\n".join(tests))
        env = blood_env()
        checked = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
            cwd=port, capture_output=True, text=True, env=env,
        )
        reportc = json.loads(checked.stdout)
        self.assertEqual(checked.returncode, 0, checked.stdout[-1500:] + checked.stderr[-800:])
        self.assertEqual(reportc["diagnostics"], [])
        count = len(tests)
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", port / "native-db", test.name],
            cwd=port, capture_output=True, text=True, env=env,
        )
        output = native.stdout + native.stderr
        self.assertEqual(native.returncode, 0, output[-2500:])
        self.assertIn(
            f"picked={count} executed={count} passed={count} failed=0 skipped=0 refused=0", output
        )


if __name__ == "__main__":
    unittest.main()
