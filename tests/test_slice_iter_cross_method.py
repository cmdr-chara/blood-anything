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
pub struct Heap {
    items: Vec<u8>,
}

impl Heap {
    pub fn new() -> Self {
        Self { items: vec![] }
    }
    pub fn push(&mut self, x: u8) {
        self.items.push(x);
    }
    pub fn iter(&self) -> std::slice::Iter<'_, u8> {
        self.items.iter()
    }
}

pub fn make_heap() -> Heap {
    let mut h = Heap::new();
    for x in [3u8, 1, 4, 1, 5] {
        h.push(x);
    }
    h
}

pub fn consume_method(h: &Heap) -> u64 {
    let mut total = 0u64;
    for x in h.iter() {
        total += *x as u64;
    }
    total
}

pub fn consume_count(h: &Heap) -> u64 {
    h.iter().count() as u64
}

pub fn consume_skip_two(h: &Heap) -> u64 {
    let mut it = h.iter();
    it.next();
    it.next();
    let mut total = 0u64;
    for x in it {
        total += *x as u64;
    }
    total
}

pub fn consume_second_level(h: &Heap) -> u64 {
    let it = h.iter();
    pull_all(it)
}

fn pull_all(mut it: std::slice::Iter<'_, u8>) -> u64 {
    let mut total = 0u64;
    while let Some(x) = it.next() {
        total += *x as u64;
    }
    total
}

pub fn consume_for_param(h: &Heap) -> u64 {
    pull_for(h.iter())
}

fn pull_for(it: std::slice::Iter<'_, u8>) -> u64 {
    let mut total = 0u64;
    for x in it {
        total += *x as u64;
    }
    total
}

pub fn consume_third_level(h: &Heap) -> u64 {
    relay(h.iter())
}

fn relay(it: std::slice::Iter<'_, u8>) -> u64 {
    pull_for(it)
}

pub fn consume_effect_order(h: &Heap) -> u64 {
    let it = h.iter();
    pull_for(it) + consume_count(h) * 100
}

pub fn consume_middle(h: &Heap) -> u64 {
    let mut it = h.iter();
    it.next();
    it.next_back();
    let mut digits = 0;
    for x in it {
        digits = digits * 10 + *x as u64;
    }
    digits
}

pub fn drain(it: &mut std::slice::Iter<'_, u8>) {
    for _ in it {}
}

pub fn after_drain(h: &Heap) -> usize {
    let mut it = h.iter();
    drain(&mut it);
    it.len()
}

pub fn after_break(h: &Heap) -> usize {
    let mut it = h.iter();
    for x in &mut it {
        if *x == 4 { break; }
    }
    it.len()
}

pub fn after_any(h: &Heap) -> usize {
    let mut it = h.iter();
    let found = it.any(|x| *x == 4);
    if found { it.len() } else { 99 }
}
"""

ORACLE = r"""
fn main() {
    let h = iterprobe::make_heap();
    println!("m {}", iterprobe::consume_method(&h));
    println!("c {}", iterprobe::consume_count(&h));
    println!("s {}", iterprobe::consume_skip_two(&h));
    println!("sl {}", iterprobe::consume_second_level(&h));
    println!("fp {}", iterprobe::consume_for_param(&h));
    println!("tl {}", iterprobe::consume_third_level(&h));
    println!("eo {}", iterprobe::consume_effect_order(&h));
    println!("middle {}", iterprobe::consume_middle(&h));
}
"""

CALLS = [
    ("consume_method", "m"),
    ("consume_count", "c"),
    ("consume_skip_two", "s"),
    ("consume_second_level", "sl"),
    ("consume_for_param", "fp"),
    ("consume_third_level", "tl"),
    ("consume_effect_order", "eo"),
    ("consume_middle", "middle"),
]


def installed():
    return shutil.which("blood") and shutil.which("rustup")


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


@unittest.skipUnless(installed(), "blood/rustup missing")
class SliceIterCrossMethod(unittest.TestCase):
    def test_cross_method_slice_cursor_matches_rust(self):
        tmp = Path(tempfile.mkdtemp(prefix="ba-sliceiter-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        main = tmp / "main"
        (main / "src").mkdir(parents=True)
        (main / "Cargo.toml").write_text(
            '[package]\nname = "iterprobe"\nversion = "0.1.0"\nedition = "2021"\n\n'
            '[lib]\nname = "iterprobe"\npath = "src/lib.rs"\n'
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
            [str(main / "target/debug/iterprobe")], capture_output=True, text=True,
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
        for name in ("drain", "after_break", "after_any"):
            self.assertIn("borrowed slice cursor", items[name]["todo"], name)
        self.assertEqual(items["after_drain"]["todo"], "blocked by drain")
        for name, _ in CALLS:
            self.assertIsNone(items[name]["todo"], f"{name}: {items[name]['todo']}")
        for name in ["Heap::iter", "pull_all", "pull_for", "relay", "make_heap"]:
            matches = [k for k in items if k.endswith(name)]
            for key in matches:
                self.assertIsNone(items[key]["todo"], f"{key}: {items[key]['todo']}")

        tests = []
        for name, label in CALLS:
            tests.append(f"""
test "cross method {name}" {{
    let h = make_heap()
    assert {name}(h) == {rows[label]}u64
}}
""")
        test = port / "sliceiter_test.blood"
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
