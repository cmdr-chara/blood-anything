"""Lazy-order slice chunk_by(...).map(...).collect semantics."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


LIB_RS = r"""
#[derive(Copy)]
pub struct CopyCustom(pub u8);

impl Clone for CopyCustom {
    fn clone(&self) -> Self { CopyCustom(self.0 + 100) }
}

pub fn group_heads(xs: &[u8]) -> Vec<u8> {
    xs.chunk_by(|a, b| a == b).map(|row| row[0]).collect()
}

pub fn rebound<'a>(xs: &'a [u8], other: &'a [u8]) -> Vec<u8> {
    let mut current = xs;
    current.chunk_by(|a, b| a == b)
        .map(|row| { current = other; row[0] })
        .collect()
}

pub fn asymmetric(xs: &[u8]) -> Vec<(u8, u8)> {
    xs.chunk_by(|a, b| a < b).map(|row| (row[0], row.len() as u8)).collect()
}

fn make(seed: u8) -> Vec<u8> { (0..seed).collect() }

pub fn temporary(seed: u8) -> Vec<u8> {
    make(seed).chunk_by(|a, b| a + 1 == *b).map(|row| row[0]).collect()
}

pub fn effect_order(xs: &[u8], log: &mut Vec<u8>) -> Vec<u8> {
    xs.chunk_by(|a, b| {
        log.push(*a);
        log.push(*b);
        a == b
    })
    .map(|row| row[0])
    .collect()
}

pub fn copy_custom(xs: &[CopyCustom]) -> Vec<u8> {
    xs.chunk_by(|a, b| a.0 == b.0)
      .map(|row| row[0].0 + row.len() as u8)
      .collect()
}

pub fn copy_custom_rows(xs: &[CopyCustom]) -> u8 {
    let rows: Vec<&[CopyCustom]> = xs.chunk_by(|a, b| a.0 == b.0).map(|row| row).collect();
    rows[0][0].0 + rows.len() as u8
}

pub fn copy_custom_tuple_rows(xs: &[CopyCustom]) -> u8 {
    let rows: Vec<(u8, &[CopyCustom])> = xs.chunk_by(|a, b| a.0 == b.0).map(|row| (0u8, row)).collect();
    rows[0].1[0].0 + rows.len() as u8
}

pub fn generic_rows<T: Copy>(xs: &[T], pick: fn(&T) -> u32) -> Vec<(u32, T)> {
    xs.chunk_by(|a, b| pick(a) == pick(b))
      .map(|row| (pick(&row[0]), row[0]))
      .collect()
}

pub fn generic_caller(xs: &[u8]) -> Vec<(u32, u8)> {
    generic_rows(xs, |v| (*v % 7) as u32)
}

pub fn panic_order(xs: &[u8]) -> Vec<u8> {
    xs.chunk_by(|a, b| if *a == 9 { panic!("pred") } else { true })
      .map(|row| if row.len() > 2 { panic!("map") } else { row[0] })
      .collect()
}

pub fn noncopy(xs: &[String]) -> usize {
    xs.chunk_by(|a, b| a == b).map(|row| row.len()).collect::<Vec<_>>().len()
}

fn side_effect(v: &mut u8) { *v += 1 }

pub fn labeled_non_tail(xs: &[u8], out: &mut u8) -> u8 {
    'outer: for x in xs {
        for y in xs {
            if x == y { break 'outer }
        }
        side_effect(out);
    }
    xs.len() as u8
}

pub fn labeled_two_loops(xs: &[u8], out: &mut u8) -> u8 {
    'outer: for x in xs {
        for y in xs {
            if x == y { break 'outer }
        }
        for z in xs {
            *out += *z;
        }
    }
    xs.len() as u8
}
"""

ORACLE = r"""
fn print_u8s(label: &str, values: &[u8]) {
    println!("    assert {label}.len() == {}", values.len());
    for (index, value) in values.iter().enumerate() {
        println!("    assert {label}[{index}] == {value}u8");
    }
}

fn print_pairs(label: &str, values: &[(u8, u8)]) {
    println!("    assert {label}.len() == {}", values.len());
    for (index, (head, len)) in values.iter().enumerate() {
        println!("    assert {label}[{index}] == ({head}u8, {len}u8)");
    }
}

fn print_generic(label: &str, values: &[(u32, u8)]) {
    println!("    assert {label}.len() == {}", values.len());
    for (index, (key, value)) in values.iter().enumerate() {
        println!("    assert {label}[{index}] == ({key}u32, {value}u8)");
    }
}

fn main() {
    println!("namespace baport");
    println!("test \u{22}chunk_by collect matches Rust\u{22} {{");
    for (case, xs) in [
        vec![],
        vec![1u8],
        vec![1, 1, 2, 2, 2, 1, 3, 3],
        vec![1, 2, 3, 1, 2, 2, 3],
    ].into_iter().enumerate() {
        let init = xs.iter().map(|v| format!("{v}u8")).collect::<Vec<_>>().join(", ");
        println!("    let in{case}: Vec<u8> = [{init}]");
        println!("    let heads{case} = group_heads(in{case})");
        print_u8s(&format!("heads{case}"), &chunkprobe::group_heads(&xs));
        println!("    let rebound{case} = rebound(in{case}, [42u8])");
        print_u8s(&format!("rebound{case}"), &chunkprobe::rebound(&xs, &[42]));
        println!("    let asym{case} = asymmetric(in{case})");
        print_pairs(&format!("asym{case}"), &chunkprobe::asymmetric(&xs));
    }
    for seed in [0u8, 1, 4, 9] {
        println!("    let temp{seed} = temporary({seed}u8)");
        print_u8s(&format!("temp{seed}"), &chunkprobe::temporary(seed));
    }
    for (case, xs) in [vec![1u8, 2, 3, 4], vec![1, 1, 2, 1, 1]].into_iter().enumerate() {
        let init = xs.iter().map(|v| format!("{v}u8")).collect::<Vec<_>>().join(", ");
        let mut rust_log = vec![];
        let rust_out = chunkprobe::effect_order(&xs, &mut rust_log);
        println!("    let ein{case}: Vec<u8> = [{init}]");
        println!("    let elog{case}: Vec<u8> = []");
        println!("    let eout{case} = effect_order(ein{case}, mut elog{case})");
        print_u8s(&format!("eout{case}"), &rust_out);
        print_u8s(&format!("elog{case}"), &rust_log);
    }
    let custom = [
        chunkprobe::CopyCustom(2), chunkprobe::CopyCustom(2),
        chunkprobe::CopyCustom(3), chunkprobe::CopyCustom(4),
    ];
    println!("    let custom_in: Vec<CopyCustom> = [CopyCustom {{ field0: 2u8 }}, CopyCustom {{ field0: 2u8 }}, CopyCustom {{ field0: 3u8 }}, CopyCustom {{ field0: 4u8 }}]");
    println!("    let custom_out = copy_custom(custom_in)");
    print_u8s("custom_out", &chunkprobe::copy_custom(&custom));
    println!("    let custom_rows_in: Vec<CopyCustom> = [CopyCustom {{ field0: 2u8 }}, CopyCustom {{ field0: 2u8 }}, CopyCustom {{ field0: 3u8 }}, CopyCustom {{ field0: 4u8 }}]");
    println!("    let custom_rows = copy_custom_rows(custom_rows_in)");
    println!("    assert custom_rows == {}u8", chunkprobe::copy_custom_rows(&custom));
    println!("    let custom_tuple_rows_in: Vec<CopyCustom> = [CopyCustom {{ field0: 2u8 }}, CopyCustom {{ field0: 2u8 }}, CopyCustom {{ field0: 3u8 }}, CopyCustom {{ field0: 4u8 }}]");
    println!("    let custom_tuple_rows = copy_custom_tuple_rows(custom_tuple_rows_in)");
    println!("    assert custom_tuple_rows == {}u8", chunkprobe::copy_custom_tuple_rows(&custom));

    let xs = vec![1u8, 2, 3, 1, 1, 2, 3, 3, 4];
    let init = xs.iter().map(|v| format!("{v}u8")).collect::<Vec<_>>().join(", ");
    let expected = chunkprobe::generic_rows(&xs, |v| (*v % 7) as u32);
    println!("    let gin: Vec<u8> = [{init}]");
    println!("    let direct = generic_rows<u8>(gin, {{ (v: u8) -> u32 => {{ let baCast: u8 = (v % 7); baCast.to_u32() }} }})");
    print_generic("direct", &expected);
    println!("    let instanced = generic_rows__u8(gin, {{ (v: u8) -> u32 => {{ let baCast: u8 = (v % 7); baCast.to_u32() }} }})");
    print_generic("instanced", &expected);
    println!("    let caller = generic_caller(gin)");
    print_generic("caller", &expected);
    println!("}}");
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ChunkByCollect(unittest.TestCase):
    def test_chunk_by_collect_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "crate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text("""[package]
name = "chunkprobe"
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
            for name in [
                "group_heads", "asymmetric", "temporary", "effect_order",
                "copy_custom", "copy_custom_rows", "copy_custom_tuple_rows", "generic_rows", "generic_caller", "panic_order",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertEqual(items["noncopy"]["todo"], "chunk_by element")
            self.assertEqual(items["labeled_non_tail"]["todo"], "labeled for loop")
            self.assertEqual(items["labeled_two_loops"]["todo"], "labeled for loop")
            instance_names = {item["name"]: item for item in report["instances"]}
            self.assertIn("generic_rows__u8", instance_names)
            self.assertIsNone(instance_names["generic_rows__u8"]["todo"])

            blood_test = oracle.stdout.replace("chunkprobe::CopyCustom", "CopyCustom")
            (port / "chunk_by_test.blood").write_text(blood_test)
            (port / "chunk_by_panics.blood").write_text("""namespace baport
test "predicate panic precedes map" { let input: Vec<u8> = [1u8, 1, 9]; let _ = panic_order(input) }
test "map panic follows row scan" { let input: Vec<u8> = [1u8, 1, 1]; let _ = panic_order(input) }
""")
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "chunk_by_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)

            panics = subprocess.run(
                ["blood", "test", "chunk_by_panics.blood", "--engine", "native", "--db", root / "panic.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            panic_output = panics.stdout + panics.stderr
            self.assertIn("executed=2 passed=0 failed=2", panic_output)
            self.assertEqual(panic_output.count("blood trap: assertion_failed"), 2)


if __name__ == "__main__":
    unittest.main()
