"""Owned-Vec flat_map collect semantics, including callback state."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


LIB_RS = r"""
#[derive(Copy, Clone)]
pub struct Pair(pub u8, pub u16);

pub fn simple() -> Vec<u8> {
    [1u8, 3].into_iter().flat_map(|x| vec![x, x + 10]).collect()
}

pub fn pairs() -> Vec<Pair> {
    [1u8, 3].into_iter().flat_map(|x| vec![Pair(x, 7), Pair(x + 1, 8)]).collect()
}

pub fn stateful() -> (Vec<u8>, u8) {
    let mut total = 0u8;
    let out = [2u8, 3].into_iter().flat_map(|x| {
        total += 1;
        vec![x, total]
    }).collect();
    (out, total)
}

pub fn empty_inner() -> Vec<u8> {
    [1u8, 2, 3].into_iter().flat_map(|x| if x == 2 { vec![] } else { vec![x] }).collect()
}

pub fn named_inner(x: u8) -> Vec<u8> { vec![x, x + 1] }
pub fn named() -> Vec<u8> { [1u8, 4].into_iter().flat_map(named_inner).collect() }

pub fn strings() -> Vec<String> {
    [1u8].into_iter().flat_map(|x| vec![x.to_string()]).collect()
}

pub fn ranges() -> Vec<u8> {
    [1u8].into_iter().flat_map(|x| x..(x + 2)).collect()
}
"""

ORACLE = r"""
fn print_vec(name: &str, values: &[u8]) {
    println!("    let {name}_flat = flatprobe::{name}()");
    println!("    assert {name}_flat.len() == {}", values.len());
    for (index, value) in values.iter().enumerate() {
        println!("    assert {name}_flat[{}] == {}u8", index, value);
    }
}

fn main() {
    println!("namespace baport");
    println!("test \"flat_map owned Vec collect\" {{");
    print_vec("simple", &flatprobe::simple());
    println!("    let pairs_flat = flatprobe::pairs()");
    let pairs = flatprobe::pairs();
    println!("    assert pairs_flat.len() == {}", pairs.len());
    for (index, pair) in pairs.iter().enumerate() {
        println!("    assert pairs_flat[{}].field0 == {}u8", index, pair.0);
        println!("    assert pairs_flat[{}].field1 == {}u16", index, pair.1);
    }
    let (state_values, state_total) = flatprobe::stateful();
    println!("    let state_result = flatprobe::stateful()");
    println!("    assert state_result.0.len() == {}", state_values.len());
    for (index, value) in state_values.iter().enumerate() {
        println!("    assert state_result.0[{}] == {}u8", index, value);
    }
    println!("    assert state_result.1 == {}u8", state_total);
    print_vec("empty_inner", &flatprobe::empty_inner());
    print_vec("named", &flatprobe::named());
    println!("}}");
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class FlatMapVecCollect(unittest.TestCase):
    def test_owned_vec_flat_map_collect_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "crate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text("""[package]
name = "flatprobe"
version = "0.1.0"
edition = "2021"
""")
            (crate / "src/lib.rs").write_text(LIB_RS)
            (crate / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=crate, capture_output=True, text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            subprocess.run([*CLI, crate / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["simple", "pairs", "stateful", "empty_inner", "named"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertEqual(items["strings"]["todo"], "flat_map item")
            self.assertEqual(items["ranges"]["todo"], "flat_map output")

            (port / "flat_map_test.blood").write_text(oracle.stdout.replace("flatprobe::", ""))
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "flat_map_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
