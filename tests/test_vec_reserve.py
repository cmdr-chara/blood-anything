import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

SOURCE = r'''
pub fn permutation(length: usize) -> Vec<usize> {
    let mut result = Vec::new();
    result.reserve_exact(length);
    for i in 0..length {
        result.push(i);
    }
    result
}

pub fn reserve_effects(length: usize, count: &mut u64) -> (u64, u64) {
    let mut result = Vec::new();
    result.reserve_exact({ *count += 1; length });
    result.reserve({ *count += 1; length + 1 });
    result.push(length as u8);
    (result.len() as u64, *count)
}

pub fn mutation(count: &mut u64) -> (Vec<u8>, u64) {
    let mut result = vec![9u8, 4];
    result.reserve_exact({ *count += 1; 3 });
    result.push(7);
    result.reserve({ *count += 1; 0 });
    result.push(8);
    (result, *count)
}

pub fn evaluation_order() -> u64 {
    let mut trace = 0u64;
    { trace = trace * 10 + 1; vec![3u8] }.reserve({ trace = trace * 10 + 2; 4 });
    { trace = trace * 10 + 3; vec![5u8] }.reserve_exact({ trace = trace * 10 + 4; 6 });
    { trace = trace * 10 + 5; vec![7u8] }.shrink_to_fit();
    let mut buffers = vec![vec![8u8], vec![9u8]];
    buffers[{ trace = trace * 10 + 6; 1 }].shrink_to_fit();
    trace
}

pub fn compact<T>(items: &mut Vec<T>, keep: usize) {
    items.truncate(keep);
    items.shrink_to_fit();
}

pub fn compact_bytes(keep: usize) -> Vec<u8> {
    let mut bytes = vec![9u8, 4, 7, 8];
    compact(&mut bytes, keep);
    bytes
}

pub fn zst(amount: usize) -> usize {
    let mut result = Vec::new();
    result.reserve_exact(amount);
    result.push(());
    result.len()
}

pub fn generic_fixed<T>(slot: &mut Vec<u8>, additional: usize) {
    slot.reserve_exact(additional);
}

pub fn caller_fixed() -> Vec<u8> {
    let mut result = vec![1u8];
    generic_fixed::<u16>(&mut result, 2);
    result.push(2);
    result
}

pub fn generic<T>(slot: &mut Vec<T>, additional: usize) {
    slot.reserve_exact(additional);
}

pub fn generic_effect(count: &mut u64) -> (Vec<u8>, u64) {
    let mut slot = vec![1u8];
    generic(&mut slot, { *count += 1; 2 });
    slot.push(3);
    (slot, *count)
}
'''

TRAPS = r'''
pub fn byte_overflow() {
    let mut result = Vec::<u64>::new();
    result.push(1);
    let max = isize::MAX as usize / std::mem::size_of::<u64>();
    result.reserve(max - result.len() + 1)
}

pub fn length_overflow() {
    let mut result = Vec::<()>::new();
    result.push(());
    result.reserve_exact(usize::MAX)
}

pub fn index_overflow() {
    let mut buffers = vec![vec![1u8]];
    buffers[1].shrink_to_fit()
}
'''

FALLIBLE = r'''
use std::collections::TryReserveError;
pub fn allocate<T>(n: usize, calls: &mut u32) -> Result<Vec<T>, TryReserveError> {
    let mut v = Vec::new();
    v.try_reserve_exact({ *calls += 1; n + v.len() })?;
    Ok(v)
}
pub fn words(n: usize, calls: &mut u32) -> Result<Vec<u32>, TryReserveError> {
    allocate(n, calls)
}
pub fn indirect(n: usize, calls: &mut u32) -> Result<Vec<u32>, TryReserveError> {
    words(n, calls)
}
pub fn stale(n: usize) -> Result<Vec<u32>, TryReserveError> {
    let mut v = Vec::new();
    v.push(1);
    v.try_reserve_exact(n)?;
    Ok(v)
}
pub fn non_scalar(n: usize) -> Result<Vec<String>, TryReserveError> {
    let mut v = Vec::new();
    v.try_reserve_exact(n)?;
    Ok(v)
}
pub fn ignored(n: usize) -> Vec<u32> {
    let mut v = Vec::new();
    let _ = v.try_reserve_exact(n);
    v
}
'''

FALLIBLE_MAIN = r'''
fn main() {
    for n in [0, 1, 7, 32, usize::MAX / 4, usize::MAX] {
        let mut calls = 0;
        let result = indirect(n, &mut calls);
        let capacity = result.map(|v| { assert!(v.is_empty()); v.capacity() }).unwrap_or(0);
        println!("{n} {calls} {capacity}");
    }
}
'''

RESERVE_PROVIDER = r'''
namespace baport
impl BaTryReserveExact for u32 {
    fn exact(mut source: Vec<u32>, additional: u64) -> std.Result<(), Ext_std__collections__TryReserveError> {
        assert source.len() == 0 && source.cap() == 0
        if additional > 2305843009213693951u64 {
            return .Err(Ext_std__collections__TryReserveError { kind: .CapacityOverflow })
        }
        let items = std.buf.filled<u32>(additional, 0u32)
        items.truncate(0)
        source = std.Vec<u32> { items: items }
        .Ok(())
    }
}
layer Reserve: BaVecReserve_u32 {
    fn exact(mut source: Vec<u32>, size: u64, align: u64, additional: u64) -> std.Result<(), Ext_std__collections__TryReserveError> {
        assert size == 4 && align == 4
        BaTryReserveExact.exact(mut source, additional)
    }
}
'''

NEGATIVE = r'''
#![feature(allocator_api)]

pub fn capacity_is_not_translated(v: &Vec<u8>) -> usize {
    v.capacity()
}

struct Node<T> {
    next: Option<Box<Node<T>>>,
    mark: Option<T>,
}

pub fn recursive_generic<T>(slot: &mut Vec<Node<T>>, additional: usize) {
    slot.reserve_exact(additional);
}

pub fn custom_allocator(slot: &mut Vec<u8, std::alloc::System>, additional: usize) {
    slot.reserve_exact(additional);
}

pub fn custom_shrink(slot: &mut Vec<u8, std::alloc::System>) {
    slot.shrink_to_fit();
}
'''

ORACLE_MAIN = r'''
fn main() {
    for len in [0usize, 1, 2, 17, 128] {
        println!("perm {len} {:?}", permutation(len));
        println!("compact {len} {:?}", compact_bytes(len));
        let mut count = 7u64;
        let got = reserve_effects(len, &mut count);
        println!("effect {len} {} {}", got.0, got.1);
    }
    println!("order {}", evaluation_order());
    for amount in [0usize, 1, 17, usize::MAX] {
        println!("zst {amount} {}", zst(amount));
    }
    let mut count = 5u64;
    let mutated = mutation(&mut count);
    println!("mutation {:?} {}", mutated.0, mutated.1);
    println!("fixed {:?}", caller_fixed());
    let mut count = 3u64;
    let generic = generic_effect(&mut count);
    println!("generic {:?} {}", generic.0, generic.1);
}
'''

TRAP_MAIN = r'''
fn main() {
    println!("byte {}", std::panic::catch_unwind(byte_overflow).is_err());
    println!("length {}", std::panic::catch_unwind(length_overflow).is_err());
    println!("index {}", std::panic::catch_unwind(index_overflow).is_err());
}
'''


def installed():
    return shutil.which("rustup") and shutil.which("blood") and shutil.which("cargo") and TOOLCHAIN in subprocess.check_output(
        ["rustup", "toolchain", "list"], text=True
    )


def vec_text(text, suffix="u64"):
    values = text.strip()[1:-1]
    if not values:
        return "[]"
    return "[" + ",".join(f"{part.strip()}{suffix}" for part in values.split(",")) + "]"


def blood_run(arguments, cwd, env):
    return subprocess.run(
        ["blood", *arguments],
        cwd=cwd,
        env=env,
        capture_output=True,
        text=True,
    )


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class VecReserve(unittest.TestCase):
    def test_consumed_vec_keeps_spare_capacity_in_both_channels(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "fixture.rs"
            source.write_text("""
fn increment(values: &mut [u8], n: u8) {
    for value in values { *value += n; }
}
pub fn edit(mut source: Vec<u8>, n: u8) -> Result<Vec<u8>, Vec<u8>> {
    increment(source.as_mut_slice(), n);
    let moved = source;
    if n == 0 { return Err(moved); }
    Ok(moved)
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            blocked = {item["rust"] for item in report["functions"] if item["todo"]}
            self.assertEqual(blocked, set())
            (port / "payload_test.blood").write_text("""namespace baport

test "move spare capacity into Ok and Err" {
    for n in 0u8..2u8 {
        let storage = std.buf.filled<u8>(43u64, 4u8)
        storage.truncate(3u64)
        let source = std.Vec<u8> { items: storage }
        assert match (try edit(move source, n)) {
            .Ok(v) => n == 1u8 && v.cap() == 43u64 && v.len() == 3u64 && v[2] == 5u8,
            .Err(e) => n == 0u8 && e.value.cap() == 43u64 && e.value.len() == 3u64 && e.value[0] == 4u8
        }
    }
}
""")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "payload.db", "payload_test.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result.stdout)

    def test_fallible_reservation_transfers_storage_and_propagates_overflow(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(FALLIBLE)
            oracle = root / "oracle.rs"
            oracle.write_text(FALLIBLE + FALLIBLE_MAIN)
            binary = root / "oracle"
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle, "-o", binary],
                check=True,
            )
            rows = subprocess.check_output([binary], text=True).splitlines()
            self.assertEqual(len(rows), 6)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            blocked = {item["rust"] for item in report["functions"] if item["todo"]}
            self.assertEqual(blocked, {"stale", "non_scalar", "ignored"})
            tests = [RESERVE_PROVIDER]
            for row in rows:
                n, calls, cap = row.split()
                for func in ("allocate<u32>", "allocate__u32", "words", "indirect"):
                    tests.append(f'''
test "reserve {func} {n}" {{
    provide {{ Reserve }} {{
        let calls = 0u32
        assert match (try {func}({n}u64, mut calls)) {{
            .Ok(v) => v.len() == 0 && v.cap() == {cap}u64 && v.cap() >= {n}u64,
            .Err(e) => {n}u64 > 0 && {cap}u64 == 0 && match e.value.kind {{
                .CapacityOverflow => true,
                _ => false
            }}
        }}
        assert calls == {calls}u32
    }}
}}
''')
            (port / "reserve_test.blood").write_text("\n".join(tests))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            checked = blood_run(["check", "--db", str(root / "check")], port, env)
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            native = blood_run(["test", "--engine", "native", "--db", str(root / "test")], port, env)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=24 executed=24 passed=24 failed=0 skipped=0 refused=0", native.stdout + native.stderr)

    def test_reserve_methods_match_rust_and_evaluate_effects_once(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(SOURCE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = subprocess.check_output([binary], text=True).splitlines()
            self.assertEqual(len(rows), 23)

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertEqual(items["generic"]["todo"], "vector element layout")
            for name in ("permutation", "reserve_effects", "mutation", "zst", "generic_fixed", "caller_fixed", "generic_effect"):
                self.assertIsNone(items[name]["todo"], name)
            generated = (port / "port.blood").read_text()
            self.assertIn("pub fn generic_fixed<T>", generated)
            self.assertIn("pub fn generic_fixed__u16", generated)
            self.assertIn("pub fn generic__u8", generated)
            self.assertNotIn("Vec.with_capacity", generated)

            lines = ["namespace baport", "", 'test "vec reserve" {']
            for row in rows:
                parts = row.split(maxsplit=2)
                if parts[0] == "order":
                    lines.append(f"    assert evaluation_order() == {parts[1]}u64")
                elif parts[0] == "perm":
                    length = int(parts[1])
                    lines.append(f"    assert permutation({length}u64) == {vec_text(parts[2])}")
                elif parts[0] == "compact":
                    length = int(parts[1])
                    expected = vec_text(parts[2], "u8")
                    for suffix, target in [("generic", "compact<u8>"), ("spec", "compact__u8")]:
                        value = f"bytes_{suffix}_{length}"
                        lines.append(f"    let {value}: Vec<u8> = [9u8, 4u8, 7u8, 8u8]")
                        lines.append(f"    {target}(mut {value}, {length}u64)")
                        lines.append(f"    assert {value} == {expected}")
                    lines.append(f"    assert compact_bytes({length}u64) == {expected}")
                elif parts[0] == "effect":
                    length = int(parts[1])
                    expected_len, expected_count = parts[2].split()
                    lines.append(f"    let count{length} = 7u64")
                    lines.append(f"    let effect{length} = reserve_effects({length}u64, mut count{length})")
                    lines.append(f"    assert effect{length}.0 == {expected_len}u64")
                    lines.append(f"    assert effect{length}.1 == {expected_count}u64")
                    lines.append(f"    assert count{length} == {expected_count}u64")
                elif parts[0] == "zst":
                    amount = parts[1]
                    expected = parts[2]
                    lines.append(f"    assert zst({amount}u64) == {expected}u64")
                elif parts[0] == "mutation":
                    vector, expected_count = row[len("mutation "):].rsplit(" ", 1)
                    lines.append("    let mutation_count = 5u64")
                    lines.append("    let mutated = mutation(mut mutation_count)")
                    lines.append(f"    assert mutated.0 == {vec_text(vector, 'u8')}")
                    lines.append(f"    assert mutated.1 == {expected_count}u64")
                    lines.append(f"    assert mutation_count == {expected_count}u64")
                elif parts[0] == "fixed":
                    fixed_vec = row[len("fixed "):]
                    lines.append("    let fixed_direct: Vec<u8> = [1u8]")
                    lines.append("    generic_fixed<u32>(mut fixed_direct, 2u64)")
                    lines.append("    fixed_direct.push(2u8)")
                    lines.append(f"    assert fixed_direct == {vec_text(fixed_vec, 'u8')}")
                    lines.append("    let fixed_spec: Vec<u8> = [1u8]")
                    lines.append("    generic_fixed__u16(mut fixed_spec, 2u64)")
                    lines.append("    fixed_spec.push(2u8)")
                    lines.append(f"    assert fixed_spec == {vec_text(fixed_vec, 'u8')}")
                    lines.append(f"    assert caller_fixed() == {vec_text(fixed_vec, 'u8')}")
                elif parts[0] == "generic":
                    generic_vec, generic_count_expected = row[len("generic "):].rsplit(" ", 1)
                    lines.append("    let specialized: Vec<u8> = [1u8]")
                    lines.append("    generic__u8(mut specialized, 2u64)")
                    lines.append("    specialized.push(3u8)")
                    lines.append(f"    assert specialized == {vec_text(generic_vec, 'u8')}")
                    lines.append("    let generic_count = 3u64")
                    lines.append("    let generic_result = generic_effect(mut generic_count)")
                    lines.append(f"    assert generic_result.0 == {vec_text(generic_vec, 'u8')}")
                    lines.append(f"    assert generic_result.1 == {generic_count_expected}u64")
                    lines.append(f"    assert generic_count == {generic_count_expected}u64")
            lines.append("}")
            (port / "vec_reserve_test.blood").write_text("\n".join(lines) + "\n")

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "vec_reserve_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)

    def test_capacity_overflow_traps_match_rust_without_allocating(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "traps.rs"
            source.write_text(TRAPS)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(TRAPS + TRAP_MAIN)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            oracle = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            self.assertEqual(oracle.stdout.splitlines(), ["byte true", "length true", "index true"])

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            for item in report["functions"]:
                self.assertIsNone(item["todo"], item["rust"])
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            for name in ("byte", "length", "index"):
                test_file = port / f"{name}_test.blood"
                test_file.write_text(f'namespace baport\ntest "{name} trap" {{ {name}_overflow() }}\n')
                check = blood_run(
                    ["check", "--json", "--all-errors", "--db", root / f"{name}-check-db"],
                    port,
                    env,
                )
                self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
                self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
                trapped = blood_run(
                    ["--db", str(root / f"{name}-db"), "test", "--engine", "native", test_file.name],
                    port,
                    env,
                )
                self.assertNotEqual(trapped.returncode, 0, name)
                self.assertIn("listed=0 picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", trapped.stdout + trapped.stderr)
                self.assertIn("blood trap: assertion_failed", trapped.stdout + trapped.stderr, name)
                self.assertIn(f"{name}_overflow", trapped.stdout + trapped.stderr, name)

    def test_capacity_stays_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "negative.rs"
            source.write_text(NEGATIVE)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertEqual(items["capacity_is_not_translated"]["todo"], "method std::vec::Vec::<T, A>::capacity")
            self.assertEqual(items["recursive_generic"]["todo"], "vector element layout")
            self.assertIsNotNone(items["custom_allocator"]["todo"])
            self.assertIsNotNone(items["custom_shrink"]["todo"])
