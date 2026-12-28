"""Mandatory differential tests for user-type item comparisons through the
unique-blanket Itertools forwarding: natural ordering (NcItem), divergent
lt override (NcRev), manual-clone dispatch (X) and derived-over-manual
refusal (OuterX). Sources embed into the pinned itertools clone; cargo is
the oracle at test time; blood runs natively on fresh databases.
"""
import os
import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent
def itertools_checkout():
    candidates = [
        pathlib.Path(os.environ["BA_ITERTOOLS_CHECKOUT"]) if os.environ.get("BA_ITERTOOLS_CHECKOUT") else None,
        REPO.parent / "clones" / "itertools",
        pathlib.Path.home() / "repos" / "clones" / "itertools",
    ]
    for candidate in candidates:
        if candidate is not None and (candidate / "Cargo.toml").is_file():
            return candidate
    return None

BAWIT = '''
#[derive(Clone)]
pub struct NcItem { pub key: u64, pub tag: std::num::NonZeroU32 }
impl PartialEq for NcItem {
    fn eq(&self, other: &Self) -> bool { self.key == other.key }
}
impl Eq for NcItem {}
impl PartialOrd for NcItem {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        self.key.partial_cmp(&other.key)
    }
}
impl Ord for NcItem {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering { self.key.cmp(&other.key) }
}

#[derive(Clone)]
pub struct NcRev { pub key: u64, pub tag: std::num::NonZeroU32 }
impl PartialEq for NcRev {
    fn eq(&self, other: &Self) -> bool { self.key == other.key }
}
impl Eq for NcRev {}
impl PartialOrd for NcRev {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        self.key.partial_cmp(&other.key)
    }
    fn lt(&self, other: &Self) -> bool { self.key > other.key }
}
impl Ord for NcRev {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering { self.key.cmp(&other.key) }
}

pub struct X(pub u32);
impl Copy for X {}
impl Clone for X {
    fn clone(&self) -> Self { X(self.0 + 1) }
}
impl PartialEq for X {
    fn eq(&self, other: &Self) -> bool { self.0 == other.0 }
}
impl Eq for X {}
impl PartialOrd for X {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        self.0.partial_cmp(&other.0)
    }
}
impl Ord for X {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering { self.0.cmp(&other.0) }
}

#[derive(Clone)]
pub struct OuterX { pub inner: X, pub tag: u32 }
impl PartialEq for OuterX {
    fn eq(&self, other: &Self) -> bool { self.inner.0 == other.inner.0 }
}
impl Eq for OuterX {}
impl PartialOrd for OuterX {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        self.inner.0.partial_cmp(&other.inner.0)
    }
}
impl Ord for OuterX {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering { self.inner.cmp(&other.inner) }
}

macro_rules! item_iter {
    ($name:ident, $item:ty, $make:path) => {
        pub struct $name { pub pos: u32, pub len: u32 }
        impl Iterator for $name {
            type Item = $item;
            fn next(&mut self) -> Option<$item> {
                if self.pos < self.len {
                    self.pos += 1;
                    let key = [5u64, 3, 9, 1, 8, 9][(self.pos - 1) as usize % 6];
                    Some($make(key))
                } else {
                    None
                }
            }
        }
    };
}

impl NcItem { fn new(key: u64) -> Self { NcItem { key, tag: std::num::NonZeroU32::new(1).unwrap() } } }
impl NcRev { fn new(key: u64) -> Self { NcRev { key, tag: std::num::NonZeroU32::new(1).unwrap() } } }
impl X { fn new(key: u64) -> Self { X(key as u32) } }
impl OuterX { fn new(key: u64) -> Self { OuterX { inner: X(key as u32), tag: 1 } } }
item_iter!(NcIt2, NcItem, NcItem::new);
item_iter!(NcIt3, NcRev, NcRev::new);
item_iter!(XIt, X, X::new);
item_iter!(OuterIt, OuterX, OuterX::new);

macro_rules! drivers {
    ($gen:ident, $spec:ident, $drv:ident, $it:ident, $item:ty) => {
        pub fn $gen<I: Iterator<Item = $item>>(it: I) -> i64 {
            use crate::Itertools as _;
            match it.position_minmax() {
                crate::MinMaxResult::NoElements => -1,
                crate::MinMaxResult::OneElement(x) => 1000 + x as i64,
                crate::MinMaxResult::MinMax(a, b) => (a * 1000 + b) as i64,
            }
        }
        pub fn $spec(len: u32) -> i64 {
            $gen($it { pos: 0, len })
        }
        pub fn $drv(len: u32) -> i64 {
            $spec(len)
        }
    };
}

drivers!(pmm_ni_generic, pmm_ni_specialized, pmm_ni_drive, NcIt2, NcItem);
drivers!(pmm_nr_generic, pmm_nr_specialized, pmm_nr_drive, NcIt3, NcRev);
drivers!(pmm_x_generic, pmm_x_specialized, pmm_x_drive, XIt, X);
drivers!(pmm_ox_generic, pmm_ox_specialized, pmm_ox_drive, OuterIt, OuterX);

pub fn touch_x_clone(len: u32) -> u32 {
    let x = X(len);
    x.clone().0 + x.0
}
'''

ORACLE_BIN = '''
fn main() {
    for len in [0u32, 1, 3, 5, 6] {
        println!("ni {} {}", len, itertools::bawit::pmm_ni_drive(len));
        println!("nr {} {}", len, itertools::bawit::pmm_nr_drive(len));
        println!("px {} {}", len, itertools::bawit::pmm_x_drive(len));
        println!("ox {} {}", len, itertools::bawit::pmm_ox_drive(len));
    }
    println!("xc 0 {}", itertools::bawit::X(42).clone().0);
}
'''


def blood_binary():
    blood = shutil.which("blood")
    if blood is None:
        raise unittest.SkipTest("blood toolchain unavailable")
    return blood


def toolchain():
    channel = "nightly-2026-10-01"
    pinned = REPO / "rust-toolchain.toml"
    if pinned.exists():
        for line in pinned.read_text().splitlines():
            if line.strip().startswith("channel"):
                channel = line.split("=")[1].strip().strip('"')
    return channel


class NcItemPositionMinmaxTest(unittest.TestCase):
    def test_user_item_witness_differential(self):
        checkout = itertools_checkout()
        if checkout is None:
            self.fail("pinned itertools checkout missing: set BA_ITERTOOLS_CHECKOUT")
        blood = blood_binary()
        holder = tempfile.TemporaryDirectory(prefix="ba-ncitem-")
        self.addCleanup(holder.cleanup)
        work = pathlib.Path(holder.name) / "crate"
        shutil.copytree(checkout, work, ignore=shutil.ignore_patterns("target"))
        (work / "src" / "bawit.rs").write_text(BAWIT)
        lib = work / "src" / "lib.rs"
        text = lib.read_text()
        if "pub mod bawit;" not in text:
            lib.write_text(text + "\npub mod bawit;\n")
        (work / "src" / "bin").mkdir(exist_ok=True)
        (work / "src" / "bin" / "oracle.rs").write_text(ORACLE_BIN)

        oracle_run = subprocess.run(
            ["rustup", "run", toolchain(), "cargo", "run", "--quiet", "--bin", "oracle"],
            cwd=work, capture_output=True, text=True,
        )
        if oracle_run.returncode != 0:
            raise AssertionError(f"oracle build failed: {oracle_run.stderr[-400:]}")
        oracle = {}
        for line in oracle_run.stdout.strip().splitlines():
            prefix, length, value = line.split()
            oracle[(prefix, int(length))] = int(value)
        expected_keys = {
            (prefix, length)
            for prefix in ("ni", "nr", "px", "ox")
            for length in (0, 1, 3, 5, 6)
        } | {("xc", 0)}
        self.assertEqual(set(oracle), expected_keys)
        self.assertEqual(len(oracle), 21)
        # The manual clone increments: rust oracle for X(42).clone().0 is 43.
        self.assertEqual(oracle[("xc", 0)], 43)
        # The divergent lt override must flip positions relative to natural
        # ordering: this is what makes the selection test non-vacuous.
        self.assertNotEqual(oracle[("nr", 3)], oracle[("ni", 3)])

        # The oracle binary must not interfere with the library translation.
        (work / "src" / "bin" / "oracle.rs").unlink()
        target = pathlib.Path(holder.name) / "out"
        result = subprocess.run(
            ["python3", str(REPO / "skills/blood-anything/scripts/ba.py"),
             "translate", "--rustc", str(work / "Cargo.toml"), str(target)],
            cwd=REPO, capture_output=True, text=True,
        )
        if result.returncode != 0:
            raise AssertionError(f"translation failed: {result.stderr[-400:]}")
        port = (target / "port.blood").read_text()

        # Natural ordering and divergent override both forward completely.
        self.assertIn("impl BaTrait_Itertools<NcItem> for NcIt2 {", port)
        self.assertIn("impl BaTrait_Itertools<NcRev> for NcIt3 {", port)
        self.assertNotIn("TODO bawit::pmm_ni", port)
        self.assertNotIn("TODO bawit::pmm_nr", port)
        # Derived-over-manual must refuse: the derived clone body is never
        # lowered, so no exact row exists for OuterX.
        self.assertIn("TODO bawit::pmm_ox", port)
        self.assertNotIn("impl BaTrait_std_iter_Iterator<OuterX>", port)

        tests = []
        for (prefix, length), value in sorted(oracle.items()):
            if prefix in ("ox", "xc"):
                continue
            expr = "(0 - 1)" if value == -1 else str(value)
            fn = {"ni": "pmm_ni", "nr": "pmm_nr", "px": "pmm_x"}[prefix]
            tests.append(
                f'test "{prefix} drive {length}" {{\n    assert {fn}_drive({length}) == {expr}\n}}'
            )
            item_ty = {"ni": "NcIt2", "nr": "NcIt3", "px": "XIt"}[prefix]
            tests.append(
                f'test "{prefix} generic direct {length}" {{\n    assert {fn}_generic(move {item_ty} {{ pos: 0, len: {length} }}) == {expr}\n}}'
            )
        tests.append(
            'test "x item_clone row direct" {\n'
            '    let cloned: X = BaTrait_std_iter_Iterator.item_clone<XIt>(X { field0: 42 })\n'
            '    assert cloned.field0 == 43\n'
            '}'
        )
        self.assertEqual(len(tests), 31)
        with open(target / "port.blood", "a") as handle:
            handle.write("\n" + "\n".join(tests) + "\n")

        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            [blood, "--db", str(target / "checkdb"), "check", "port.blood"],
            cwd=target, env=env, capture_output=True, text=True,
        )
        self.assertEqual(check.returncode, 0, check.stderr[-500:] + check.stdout[-500:])
        native = subprocess.run(
            [blood, "--db", str(target / "testdb"), "test", "--engine", "native", "port.blood"],
            cwd=target, env=env, capture_output=True, text=True,
        )
        self.assertEqual(native.returncode, 0, native.stderr[-500:] + native.stdout[-500:])
        summary = native.stdout.strip().splitlines()[-1]
        listed = int(re.search(r"listed=(\d+)", summary).group(1))
        picked = int(re.search(r"picked=(\d+)", summary).group(1))
        executed = int(re.search(r"executed=(\d+)", summary).group(1))
        passed = int(re.search(r"passed=(\d+)", summary).group(1))
        failed = int(re.search(r"failed=(\d+)", summary).group(1))
        skipped = int(re.search(r"skipped=(\d+)", summary).group(1))
        refused = int(re.search(r"refused=(\d+)", summary).group(1))
        # blood 0.0.23 prints listed=0 without a name filter; the picked,
        # executed and passed counters must cover every generated test.
        self.assertEqual((listed, picked, executed, passed, failed, skipped, refused),
                         (0, 31, 31, 31, 0, 0, 0), summary)


if __name__ == "__main__":
    unittest.main()
