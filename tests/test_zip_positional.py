import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]

PROBE = r'''
pub fn skipped(input: &[u8], dst: &mut [u8]) {
    for (part, d) in input
        .chunks_exact(2)
        .filter(|c| c[0] != 0)
        .zip(dst.iter_mut())
    {
        *d = part[1];
    }
}

pub fn skipped_inverted(input: &[u8], dst: &mut [u8]) {
    for (d, part) in dst
        .iter_mut()
        .zip(input.chunks_exact(2).filter(|c| c[0] != 0))
    {
        *d = part[1];
    }
}

pub fn plain(input: &[u8], dst: &mut [u8]) {
    for (part, d) in input.chunks_exact(2).zip(dst.iter_mut()) {
        *d = part[1];
    }
}

pub fn plain_inverted(input: &[u8], dst: &mut [u8]) {
    for (d, part) in dst.iter_mut().zip(input.chunks_exact(2)) {
        *d = part[1];
    }
}

pub fn skip_positions(input: &[u8], dst: &mut [u8]) {
    for (part, d) in input.chunks_exact(2).skip(1).zip(dst.iter_mut()) {
        *d = part[1];
    }
}

pub fn take_positions(input: &[u8], dst: &mut [u8]) {
    for (part, d) in input.chunks_exact(2).take(2).zip(dst.iter_mut()) {
        *d = part[1];
    }
}

pub fn rev_positions(input: &[u8], dst: &mut [u8]) {
    for (part, d) in input.chunks_exact(2).rev().zip(dst.iter_mut()) {
        *d = part[1];
    }
}

pub fn zip_take_positions(input: &[u8], dst: &mut [u8]) {
    for (part, d) in input.chunks_exact(2).zip(dst.iter_mut()).take(2) {
        *d = part[1];
    }
}

pub fn copy_generic<T: Copy>(input: &[T], dst: &mut [T]) {
    for (value, d) in input.iter().zip(dst.iter_mut()) {
        *d = *value;
    }
}

pub fn indexed_chunks(input: &[u8], dst: &mut Vec<[u8; 4]>) {
    for (d, part) in dst[0].iter_mut().zip(input.chunks(2)) {
        *d = part[0];
    }
}

pub fn indexed_caller(input: &[u8], dst: &mut Vec<[u8; 4]>) {
    indexed_chunks(input, dst)
}

pub fn indexed_effect_order(input: &[u8], dst: &mut Vec<[u8; 2]>, events: &mut Vec<u8>) {
    for (d, part) in dst[{ events.push(1); 0 }]
        .iter_mut()
        .zip(({ events.push(2); input }).chunks(2))
    {
        *d = part[0];
    }
}

pub fn indexed_argument(input: &[u8], dst: &mut Vec<[u8; 2]>, events: &mut Vec<u8>) {
    for (part, d) in ({ events.push(1); input })
        .chunks(2)
        .zip(dst[{ events.push(2); 0 }].iter_mut())
    {
        *d = part[0];
    }
}
'''

NEGATIVE_PROBE = r'''
pub fn map_may_panic(input: &[u8], dst: &mut [u8]) {
    for (value, d) in input
        .iter()
        .map(|x| if *x == 8 { panic!("bad") } else { *x })
        .zip(dst.iter_mut())
    {
        *d = value;
    }
}

pub fn map_effect(input: &[u8], dst: &mut [u8], sink: &mut u8) {
    for (value, d) in input
        .iter()
        .map(|x| {
            *sink = sink.wrapping_add(1);
            *x
        })
        .zip(dst.iter_mut())
    {
        *d = value;
    }
}
'''


def installed():
    return shutil.which("cargo") and shutil.which("blood")


@unittest.skipUnless(installed(), "requires cargo and Blood")
class ZipPositional(unittest.TestCase):
    def test_repeat_after_slice_uses_zip_ordinal(self):
        source = r'''
pub fn masked(a: &[u8], b: &[u8], mask: &[u8], ticks: &mut u32) -> bool {
    a.iter().zip(b.iter())
        .zip(mask.iter().chain(std::iter::repeat({ *ticks += 1; &255u8 })))
        .all(|((&x, &y), &z)| { *ticks += 10; x & z == y })
}
pub fn call(a: &[u8], b: &[u8], m: &[u8], ticks: &mut u32) -> bool {
    masked(a, b, m, ticks)
}
pub fn indirect(a: &[u8], b: &[u8], m: &[u8], ticks: &mut u32) -> bool {
    call(a, b, m, ticks)
}
pub fn ordered(a: &[u8], m: &[u8], trace: &mut u32) -> u64 {
    a.iter().rev().skip({ *trace = *trace * 10 + 1; 1 }).step_by(2)
        .zip(({ *trace = *trace * 10 + 2; m }).iter()
            .chain(std::iter::repeat({ *trace = *trace * 10 + 3; &9u8 })))
        .fold(0, |v, (&x, &y)| v * 257 + (x ^ y) as u64)
}
static ROWS: [(&[u8], &[u8], u8); 3] = [
    (b"ab", b"", 1), (b"", b"123", 2), (b"z", b"Q", 3)
];
pub fn table() -> u64 {
    let mut value = 0;
    for &(a, b, tag) in &ROWS {
        value = value * 1000 + a.len() * 100 + b.len() * 10 + tag as usize;
    }
    value as u64
}
const LINKS: [(&str, &[&str]); 3] = [
    ("root", &["a", "b", "c"]), ("a", &["d"]), ("b", &["e", "f"]),
];
pub fn links() -> u64 {
    let mut total = 0;
    for (node, children) in LINKS {
        total += node.len() as u64;
        for child in children { total += child.len() as u64; }
    }
    total
}
fn repeat(_x: &u8) -> std::iter::Repeat<&u8> { panic!() }
pub fn custom(a: &[u8], m: &[u8]) -> bool {
    a.iter().zip(m.iter().chain(repeat(&5u8))).all(|(&x, &y)| x == y)
}
pub fn cursor(a: &[u8], m: &mut std::slice::Iter<'_, u8>) -> bool {
    a.iter().zip(m.chain(std::iter::repeat(&5u8))).all(|(&x, &y)| x == y)
}
pub fn ordered_effect(a: &[u8], m: &[u8], log: &mut Vec<u8>) -> u64 {
    a.iter().map(|v| { log.push(*v); *v }).step_by(2)
        .zip(m.iter().chain(std::iter::repeat(&9u8)))
        .fold(0, |v, (x, y)| v + (x ^ *y) as u64)
}
'''
        main = r'''
fn main() {
    let data = [15, 7, 3, 8, 2, 5, 10];
    let mask = [1, 7, 255];
    println!("namespace baport");
    for n in 0..=data.len() {
        for k in 0..=mask.len() {
            for len in [0, 2, 7] {
                let a = &data[..n];
                let b = &data[..len];
                let m = &mask[..k];
                let mut ticks = 0;
                let result = masked(a, b, m, &mut ticks);
                let mut trace = 0;
                let folded = ordered(a, m, &mut trace);
                println!("test \"zip {n} {k} {len}\" {{");
                println!("    let a: Vec<u8> = {a:?}");
                println!("    let b: Vec<u8> = {b:?}");
                println!("    let m: Vec<u8> = {m:?}");
                for function in ["masked", "call", "indirect"] {
                    println!("    let count_{function}: u32 = 0");
                    println!("    assert {function}(a, b, m, mut count_{function}) == {result}");
                    println!("    assert count_{function} == {ticks}u32");
                }
                println!("    let trace: u32 = 0");
                println!("    assert ordered(a, m, mut trace) == {folded}u64");
                println!("    assert trace == {trace}u32");
                println!("}}");
            }
        }
    }
    println!("test \"mixed length tuple slices\" {{ assert table() == {}u64 }}", table());
    println!("test \"nested string slices\" {{ assert links() == {}u64 }}", links());
}
'''
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = root / "probe.rs"
            probe.write_text(source)
            port = root / "port"
            subprocess.run([*CLI, probe, port], stdout=subprocess.DEVNULL, check=True)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["rust"]: f["todo"] for f in report["functions"]}
            for name in ("masked", "call", "indirect", "ordered", "table", "links"):
                self.assertIsNone(todos[name], name)
            for name in ("custom", "cursor", "ordered_effect"):
                self.assertIsNotNone(todos[name], name)
            oracle = root / "oracle.rs"
            oracle.write_text(source + main)
            binary = root / "oracle"
            subprocess.run(["rustc", "--edition=2021", oracle, "-o", binary], check=True)
            test = port / "padded_test.blood"
            test.write_bytes(subprocess.check_output([binary]))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.check_output(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check"],
                cwd=port, env=env, text=True,
            )
            verdict = json.loads(check)
            self.assertTrue(verdict["ok"])
            self.assertEqual(verdict["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native", test.name],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=98 executed=98 passed=98 failed=0 skipped=0 refused=0",
                          native.stdout + native.stderr)

    def test_positional_zip_matches_rust_and_filtered_zip_is_conservative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = root / "probe.rs"
            probe.write_text(PROBE)
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                """[package]
name = "zip-positional-oracle"
version = "0.1.0"
edition = "2021"
"""
            )
            (oracle / "src/main.rs").write_text(
                '''include!("../../probe.rs");

fn show(name: &str, dst: &[u8]) {
    println!("{}={:?}", name, dst);
}

fn main() {
    let input = [0u8, 3, 1, 7, 2, 8];
    let mut dst = [9u8, 9];
    plain(&input, &mut dst);
    show("plain", &dst);
    let mut dst = [9u8, 9];
    plain_inverted(&input, &mut dst);
    show("plain_inverted", &dst);
    let mut dst = [9u8, 9];
    skip_positions(&input, &mut dst);
    show("skip", &dst);
    let mut dst = [9u8, 9];
    take_positions(&input, &mut dst);
    show("take", &dst);
    let mut dst = [9u8, 9];
    rev_positions(&input, &mut dst);
    show("rev", &dst);
    let mut dst = [9u8, 9];
    zip_take_positions(&input, &mut dst);
    show("zip_take", &dst);
    let mut short = [9u8];
    plain(&input, &mut short);
    show("short", &short);
    let mut copied = [9u8, 9];
    copy_generic::<u8>(&[1, 2, 3], &mut copied);
    show("copy", &copied);
    let mut indexed = vec![[9u8; 4]];
    indexed_chunks(&[1, 2, 3, 4, 5], &mut indexed);
    println!("indexed={:?}", indexed[0]);
    let mut through = vec![[9u8; 4]];
    indexed_caller(&[6, 2, 7], &mut through);
    println!("through={:?}", through[0]);
    let mut effect_dst = vec![[9u8; 2]];
    let mut events = Vec::new();
    indexed_effect_order(&[4, 2, 5], &mut effect_dst, &mut events);
    println!("effect={:?}/{:?}", effect_dst[0], events);
    let mut events = Vec::new();
    indexed_argument(&[7, 8, 9], &mut effect_dst, &mut events);
    println!("argument={:?}/{:?}", effect_dst[0], events);
}
'''
            )
            run = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=oracle, capture_output=True, text=True
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            values = {}
            for line in run.stdout.splitlines():
                name, data = line.split("=", 1)
                values[name] = data.strip()
            self.assertEqual(values["plain"], "[3, 7]")
            self.assertEqual(values["plain_inverted"], "[3, 7]")
            self.assertEqual(values["skip"], "[7, 8]")
            self.assertEqual(values["take"], "[3, 7]")
            self.assertEqual(values["rev"], "[8, 7]")
            self.assertEqual(values["zip_take"], "[3, 7]")
            self.assertEqual(values["short"], "[3]")
            self.assertEqual(values["copy"], "[1, 2]")
            self.assertEqual(values["indexed"], "[1, 3, 5, 9]")
            self.assertEqual(values["through"], "[6, 7, 9, 9]")
            self.assertEqual(values["effect"], "[4, 5]/[1, 2]")
            self.assertEqual(values["argument"], "[7, 9]/[1, 2]")

            port = root / "port"
            result = subprocess.run([*CLI, probe, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["skipped"]["todo"], "zip iterable")
            self.assertEqual(items["skipped_inverted"]["todo"], "zip iterable")
            for name in [
                "plain",
                "plain_inverted",
                "skip_positions",
                "take_positions",
                "rev_positions",
                "zip_take_positions",
                "copy_generic",
                "indexed_chunks",
                "indexed_caller",
                "indexed_effect_order",
                "indexed_argument",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))

            def blood_array(name):
                data = values[name]
                if data == "[]":
                    return "[]"
                return "[" + ", ".join(part.strip() + "u8" for part in data.strip("[]").split(",")) + "]"

            def call_test(fn, output, width=2):
                return (
                    f"    let dst = [9u8{', 9u8' * (width - 1)}]\n"
                    f"    {fn}([0u8, 3u8, 1u8, 7u8, 2u8, 8u8], mut dst)\n"
                    f"    assert dst == {blood_array(output)}"
                )

            cases = [
                call_test("plain", "plain"),
                call_test("plain_inverted", "plain_inverted"),
                call_test("skip_positions", "skip"),
                call_test("take_positions", "take"),
                call_test("rev_positions", "rev"),
                call_test("zip_take_positions", "zip_take"),
                call_test("plain", "short", 1),
                (
                    "    let copied = [9u8, 9u8]\n"
                    "    copy_generic<u8>([1u8, 2u8, 3u8], mut copied)\n"
                    f"    assert copied == {blood_array('copy')}"
                ),
                (
                    "    let indexed: Vec<[u8; 4]> = [[9u8, 9u8, 9u8, 9u8]]\n"
                    "    indexed_chunks([1u8, 2u8, 3u8, 4u8, 5u8], mut indexed)\n"
                    "    assert indexed[0] == [1u8, 3u8, 5u8, 9u8]"
                ),
                (
                    "    let through: Vec<[u8; 4]> = [[9u8, 9u8, 9u8, 9u8]]\n"
                    "    indexed_caller([6u8, 2u8, 7u8], mut through)\n"
                    "    assert through[0] == [6u8, 7u8, 9u8, 9u8]"
                ),
                (
                    "    let effect_dst: Vec<[u8; 2]> = [[9u8, 9u8]]\n"
                    "    let events: Vec<u8> = []\n"
                    "    indexed_effect_order([4u8, 2u8, 5u8], mut effect_dst, mut events)\n"
                    "    assert effect_dst[0] == [4u8, 5u8]\n"
                    "    assert events == [1u8, 2u8]"
                ),
                (
                    "    let argument_dst: Vec<[u8; 2]> = [[4u8, 5u8]]\n"
                    "    let events: Vec<u8> = []\n"
                    "    indexed_argument([7u8, 8u8, 9u8], mut argument_dst, mut events)\n"
                    "    assert argument_dst[0] == [7u8, 9u8]\n"
                    "    assert events == [1u8, 2u8]"
                ),
            ]
            (port / "zip_positional_oracle.blood").write_text(
                """namespace baport

test "positional mutable zip matches rust" {
%s
}
"""
                % "\n".join(cases)
            )
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "zip-check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "zip-test-db"), "test", "--engine", "native", "zip_positional_oracle.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0", native.stdout + native.stderr)

    def test_effectful_or_panicking_map_zip_stays_conservative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = root / "probe.rs"
            probe.write_text(NEGATIVE_PROBE)
            port = root / "port"
            result = subprocess.run([*CLI, probe, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["map_may_panic"]["todo"], "zip iterable")
            self.assertEqual(items["map_effect"]["todo"], "zip iterable")


if __name__ == "__main__":
    unittest.main()
