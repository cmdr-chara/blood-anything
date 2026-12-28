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

LIB_RS = r"""
pub fn consume_refs<'a>(mut it: impl Iterator<Item = &'a f64>) -> f64 {
    let mut total = 0.0;
    while let Some(x) = it.next() {
        total += *x;
    }
    total
}

pub fn consume_generic<'a, I: Iterator<Item = &'a f64>>(mut it: I) -> f64 {
    let mut total = 0.0;
    while let Some(x) = it.next() {
        total += *x;
    }
    total
}

pub fn caller_slice() -> f64 {
    let data = [1.0f64, 2.0, 3.0];
    consume_refs(data.iter())
}

pub fn caller_slice_offset() -> f64 {
    let data = [1.0f64, 2.0, 3.0, 4.0];
    consume_refs(data[1..].iter())
}

// A slice cursor stored in a local and then passed is not a construction
// temporary rustc moves exactly once, so the linear proof rejects it.
pub fn caller_slice_local_negative() -> f64 {
    let data = [1.0f64, 2.0, 3.0, 4.0];
    let cursor = data.iter();
    consume_refs(cursor)
}

pub fn caller_indirect() -> f64 {
    relay() + 100.0
}

fn relay() -> f64 {
    let data = [5.0f64, 6.0];
    consume_refs(data.iter())
}

pub fn caller_generic_direct() -> f64 {
    let data = [7.0f64, 8.0];
    consume_generic::<std::slice::Iter<'_, f64>>(data.iter())
}

pub fn caller_empty() -> f64 {
    let data: [f64; 0] = [];
    consume_refs(data.iter())
}

pub fn enumerate_sum<'a>(it: impl Iterator<Item = &'a f64>) -> f64 {
    let mut total = 0.0;
    for (i, x) in it.enumerate() {
        total += *x * (i as f64);
    }
    total
}

pub fn caller_enumerate() -> f64 {
    let data = [1.0f64, 2.0, 3.0];
    enumerate_sum(data.iter())
}

pub fn ema_like<'a>(it: impl Iterator<Item = &'a f64>, window: usize) -> Vec<f64> {
    let alpha = 2.0 / (1.0 + window as f64);
    it.enumerate()
        .scan(0.0f64, move |ma, (i, price)| {
            *ma = if i <= window {
                if i == 0 { *price } else { f64::midpoint(*ma, *price) }
            } else {
                alpha * price + (1.0 - alpha) * *ma
            };
            Some(*ma)
        })
        .collect()
}

pub fn caller_ema() -> f64 {
    let data = [2.0f64, 5.0, 3.0, 8.2, 6.0, 9.0, 10.0];
    let r = ema_like(data.iter(), 3);
    r.iter().sum()
}

pub fn identity<'a>(it: impl Iterator<Item = &'a f64>) -> impl Iterator<Item = &'a f64> {
    it
}

pub fn caller_identity() -> f64 {
    let data = [1.0f64, 2.0, 3.0];
    consume_refs(identity(data.iter()))
}

pub fn make_slice_iter_direct<'a>(data: &'a [f64]) -> impl Iterator<Item = &'a f64> + 'a {
    data.iter()
}

pub fn consume_for_opaque() -> f64 {
    let data = [1.0f64, 2.0, 3.0];
    let mut total = 0.0;
    for x in make_slice_iter_direct(&data) {
        total += *x;
    }
    total
}

pub fn consume_for_opaque_offset() -> f64 {
    let data = [1.0f64, 2.0, 3.0, 4.0];
    let mut it = make_slice_iter_direct(&data);
    it.next();
    let mut total = 0.0;
    for x in it {
        total += *x;
    }
    total
}

pub fn scan_none_stops<'a>(it: impl Iterator<Item = &'a f64>) -> usize {
    it.scan(0.0f64, |acc, x| {
        *acc += x;
        if *acc > 4.0 { None } else { Some(*acc) }
    })
    .count()
}

pub fn caller_scan_none() -> f64 {
    let data = [1.0f64, 2.0, 3.0, 4.0];
    scan_none_stops(data.iter()) as f64
}

// Count over a scan machine with a captured scalar factor and an early
// None: captures ride in the machine tuple and the closure stops before
// the source is exhausted.
pub fn scan_count_captured<'a>(it: impl Iterator<Item = &'a f64>, factor: f64) -> usize {
    it.scan(0.0f64, move |acc, x| {
        *acc += x * factor;
        if *acc > 10.0 { None } else { Some(*acc) }
    })
    .count()
}

pub fn caller_count_captured() -> f64 {
    let data = [1.0f64, 2.0, 3.0, 4.0];
    scan_count_captured(data.iter(), 2.0) as f64
}

// The same machine consumed by count in mutually exclusive branches: each
// branch moves it exactly once along its own path, so no branch may see
// any state or binding of the other's pull loop.
pub fn scan_count_branches<'a>(it: impl Iterator<Item = &'a f64>, pick: bool) -> usize {
    let machine = it.scan(0.0f64, |acc, x| {
        *acc += x;
        if *acc > 5.0 { None } else { Some(*acc) }
    });
    if pick { machine.count() } else { machine.count() }
}

pub fn caller_count_branches() -> f64 {
    let data = [1.0f64, 2.0, 3.0, 4.0];
    scan_count_branches(data.iter(), true) as f64
}

// A capture through a field projection cannot ride in the machine tuple:
// copying the root would duplicate the whole struct, so the scan machine
// is rejected outright.
pub struct Scaled {
    factor: f64,
    extra: f64,
}

pub fn scan_capture_field_negative<'a>(it: impl Iterator<Item = &'a f64>) -> usize {
    let s = Scaled { factor: 2.0, extra: 9.0 };
    let _ = s.extra;
    it.scan(0.0f64, move |acc, x| {
        *acc += x * s.factor;
        Some(*acc)
    })
    .count()
}

// The original offset shape: an advanced cursor stored in a local is not
// a construction temporary, so the linear proof rejects it.
pub fn caller_slice_offset_negative() -> f64 {
    let data = [1.0f64, 2.0, 3.0, 4.0];
    let mut it = data.iter();
    it.next();
    consume_refs(it)
}
"""

ORACLE = r"""
fn main() {
    println!("cs {}", implprobe::caller_slice());
    println!("co {}", implprobe::caller_slice_offset());
    println!("ci {}", implprobe::caller_indirect());
    println!("cg {}", implprobe::caller_generic_direct());
    println!("ce {}", implprobe::caller_empty());
    println!("cen {}", implprobe::caller_enumerate());
    println!("cem {}", implprobe::caller_ema());
    println!("csn {}", implprobe::caller_scan_none());
    println!("cc {}", implprobe::caller_count_captured());
    println!("cb {}", implprobe::caller_count_branches());
    println!("cid {}", implprobe::caller_identity());
    println!("cfo {}", implprobe::consume_for_opaque());
    println!("coo {}", implprobe::consume_for_opaque_offset());
}
"""

CALLS = [
    ("caller_slice", "cs"),
    ("caller_slice_offset", "co"),
    ("caller_indirect", "ci"),
    ("caller_generic_direct", "cg"),
    ("caller_empty", "ce"),
    ("caller_enumerate", "cen"),
    ("caller_ema", "cem"),
    ("caller_scan_none", "csn"),
    ("caller_count_captured", "cc"),
    ("caller_count_branches", "cb"),
    ("caller_identity", "cid"),
    ("consume_for_opaque", "cfo"),
    ("consume_for_opaque_offset", "coo"),
]


def installed():
    return shutil.which("blood") and shutil.which("rustup")


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


@unittest.skipUnless(installed(), "blood/rustup missing")
class ImplIteratorWitness(unittest.TestCase):
    def test_slice_cursor_witness_matches_rust(self):
        tmp = Path(tempfile.mkdtemp(prefix="ba-implwit-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        main = tmp / "main"
        (main / "src").mkdir(parents=True)
        (main / "Cargo.toml").write_text(
            '[package]\nname = "implprobe"\nversion = "0.1.0"\nedition = "2021"\n\n'
            '[lib]\nname = "implprobe"\npath = "src/lib.rs"\n'
        )
        (main / "src/lib.rs").write_text(LIB_RS)
        bin_src = main / "src/main.rs"
        bin_src.write_text(ORACLE)
        built = subprocess.run(
            ["rustup", "run", TOOLCHAIN, "cargo", "build", "--quiet", "--offline"],
            cwd=main, capture_output=True, text=True,
        )
        self.assertEqual(built.returncode, 0, built.stderr[-1500:])
        run = subprocess.run(
            [str(main / "target/debug/implprobe")], capture_output=True, text=True,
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
        for name, _ in CALLS:
            self.assertIsNone(items[name]["todo"], f"{name}: {items[name]['todo']}")
        for name in ["consume_refs", "consume_generic", "relay", "enumerate_sum", "ema_like", "scan_none_stops", "identity",
            "make_slice_iter_direct", "consume_for_opaque", "consume_for_opaque_offset",
            "scan_count_captured", "scan_count_branches"]:
            self.assertIsNone(items[name]["todo"], f"{name}: {items[name]['todo']}")
        self.assertIn("moves", str(items["caller_slice_local_negative"]["todo"]))
        self.assertIn("moves", str(items["caller_slice_offset_negative"]["todo"]))
        self.assertIsNotNone(items["scan_capture_field_negative"]["todo"])

        tests = []
        for name, label in CALLS:
            tests.append(f"""
test "witness {name}" {{
    assert {name}() == {rows[label]}f64
}}
""")
        test = port / "witness_test.blood"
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

    def test_witness_negatives_and_incomplete_impl(self):
        tmp = Path(tempfile.mkdtemp(prefix="ba-implneg2-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        main = tmp / "main"
        (main / "src").mkdir(parents=True)
        (main / "Cargo.toml").write_text(
            '[package]\nname = "implneg2"\nversion = "0.1.0"\nedition = "2021"\n\n'
            '[lib]\nname = "implneg2"\npath = "src/lib.rs"\n'
        )
        (main / "src/lib.rs").write_text(r"""
use std::cell::Cell;

pub fn consume_cell<'a>(mut it: impl Iterator<Item = &'a Cell<f64>>) -> f64 {
    let mut total = 0.0;
    while let Some(x) = it.next() {
        total += x.get();
    }
    total
}

pub fn caller_cell() -> f64 {
    let data = [Cell::new(1.0f64)];
    consume_cell(data.iter())
}

pub struct CustomClone(u8);
impl Clone for CustomClone {
    fn clone(&self) -> Self {
        CustomClone(self.0 + 1)
    }
}
impl Copy for CustomClone {}

pub fn consume_custom<'a>(mut it: impl Iterator<Item = &'a CustomClone>) -> u8 {
    match it.next() {
        Some(x) => x.0,
        None => 0,
    }
}

pub fn caller_custom() -> u8 {
    let data = [CustomClone(4)];
    consume_custom(data.iter())
}
""")
        port = tmp / "port"
        result = subprocess.run(
            [*CLI, str(main / "Cargo.toml"), str(port), "--rustc"],
            capture_output=True, text=True, env=blood_env(),
        )
        self.assertEqual(result.returncode, 0, result.stderr[-1500:])
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        # &Cell elements: Blood erasure copies pointees that Rust aliases.
        self.assertIsNotNone(items["caller_cell"]["todo"])
        # Handwritten Clone in the element tree: the snapshot copy would skip it.
        self.assertIsNotNone(items["caller_custom"]["todo"])

    def test_borrowed_cursor_rejected(self):
        tmp = Path(tempfile.mkdtemp(prefix="ba-implneg4-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        main = tmp / "main"
        (main / "src").mkdir(parents=True)
        (main / "Cargo.toml").write_text(
            '[package]\nname = "implneg4"\nversion = "0.1.0"\nedition = "2021"\n\n'
            '[lib]\nname = "implneg4"\npath = "src/lib.rs"\n'
        )
        (main / "src/lib.rs").write_text(r"""
pub fn consume_borrowed() -> f64 {
    let data = [1.0f64, 2.0];
    let mut it = data.iter();
    let mut total = 0.0;
    for x in &mut it {
        total += *x;
    }
    total
}

pub fn consume_by_ref() -> f64 {
    let data = [1.0f64, 2.0];
    let mut it = data.iter();
    let mut total = 0.0;
    for x in it.by_ref() {
        total += *x;
    }
    total
}
""")
        port = tmp / "port"
        result = subprocess.run(
            [*CLI, str(main / "Cargo.toml"), str(port), "--rustc"],
            capture_output=True, text=True, env=blood_env(),
        )
        self.assertEqual(result.returncode, 0, result.stderr[-1500:])
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        # Borrowed cursors mutate the original through the pull: writeback of
        # the advanced window is not modeled, so both stay conservative TODOs.
        self.assertIn("borrowed slice cursor", str(items["consume_borrowed"]["todo"]))
        self.assertIsNotNone(items["consume_by_ref"]["todo"])

    def test_incomplete_impl_not_emitted(self):
        # One caller pulls with next, another folds with count on the same
        # trait object. The count operation is not synthesized for slice
        # cursors, so no incomplete impl may reach Blood.
        tmp = Path(tempfile.mkdtemp(prefix="ba-implneg3-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        main = tmp / "main"
        (main / "src").mkdir(parents=True)
        (main / "Cargo.toml").write_text(
            '[package]\nname = "implneg3"\nversion = "0.1.0"\nedition = "2021"\n\n'
            '[lib]\nname = "implneg3"\npath = "src/lib.rs"\n'
        )
        (main / "src/lib.rs").write_text(r"""
pub fn pull<'a>(mut it: impl Iterator<Item = &'a f64>) -> f64 {
    let mut total = 0.0;
    while let Some(x) = it.next() {
        total += *x;
    }
    total
}

pub fn count_it<'a>(it: impl Iterator<Item = &'a f64>) -> usize {
    it.count()
}

pub fn caller_pull() -> f64 {
    let data = [1.0f64, 2.0];
    pull(data.iter())
}

pub fn caller_count() -> usize {
    let data = [1.0f64, 2.0];
    count_it(data.iter())
}
""")
        port = tmp / "port"
        result = subprocess.run(
            [*CLI, str(main / "Cargo.toml"), str(port), "--rustc"],
            capture_output=True, text=True, env=blood_env(),
        )
        self.assertEqual(result.returncode, 0, result.stderr[-1500:])
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        # However count resolves, the package must never carry an incomplete
        # slice cursor impl: blood check is the verdict.
        if items["caller_pull"]["todo"] is None or items["caller_count"]["todo"] is None:
            env = blood_env()
            checked = subprocess.run(
                ["blood", "check", "--db", port / "check-db"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertEqual(
                checked.returncode, 0, (checked.stdout + checked.stderr)[-1500:]
            )

    def test_non_copy_element_rejected(self):
        tmp = Path(tempfile.mkdtemp(prefix="ba-implneg-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        main = tmp / "main"
        (main / "src").mkdir(parents=True)
        (main / "Cargo.toml").write_text(
            '[package]\nname = "implneg"\nversion = "0.1.0"\nedition = "2021"\n\n'
            '[lib]\nname = "implneg"\npath = "src/lib.rs"\n'
        )
        (main / "src/lib.rs").write_text(r"""
pub fn consume_strings<'a>(mut it: impl Iterator<Item = &'a String>) -> usize {
    let mut total = 0usize;
    while let Some(x) = it.next() {
        total += x.len();
    }
    total
}

pub fn caller_string() -> usize {
    let data = [String::from("ab")];
    consume_strings(data.iter())
}
""")
        port = tmp / "port"
        result = subprocess.run(
            [*CLI, str(main / "Cargo.toml"), str(port), "--rustc"],
            capture_output=True, text=True, env=blood_env(),
        )
        self.assertEqual(result.returncode, 0, result.stderr[-1500:])
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        # String does not copy out of the snapshot exactly: the witness stays
        # conservative instead of duplicating heap data.
        self.assertIsNotNone(items["caller_string"]["todo"])


if __name__ == "__main__":
    unittest.main()
