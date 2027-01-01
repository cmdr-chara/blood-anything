"""Arena MIR is opt-in. Exercise generated code, host calls and rejection paths."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r"""
#![allow(dead_code)]
pub fn direct(x: i32) -> i32 {
    x + 1
}

pub fn pair<'a>(p: &'a mut [i32], n: usize, k: i32) -> &'a mut i32 {
    let v = &mut p[n];
    *v = -2 * *v + k;
    v
}
pub fn choose<'a>(data: &'a mut [i32], first: bool) -> &'a mut i32 {
    if first {
        pair(data, 0, 7)
    } else {
        pair(data, 1, -3)
    }
}
pub fn sum<'a>(n: u32, total: &'a mut u32) -> &'a mut u32 {
    let mut i = 0;
    while i < n {
        let f = |a| a + i;
        *total = f(*total);
        i += 1;
    }
    total
}
pub fn wide(a: u128, b: u128, target: &mut u128) -> &mut u128 {
    *target = (a / b) + (a % b) * 2;
    target
}
pub fn first(s: &mut [u8]) -> &mut u8 {
    s[0] = b"abc"[1];
    &mut s[0]
}
pub trait Action {
    fn apply(&mut self, n: u32) -> u32;
}
pub fn relay<'a, T: Action>(actor: &mut T, x: &'a mut u32) -> &'a mut u32 {
    *x = actor.apply(*x);
    x
}
#[derive(Clone, Copy)]
pub struct Pair {
    a: [i32; 2],
}
pub fn copy(p: &mut Pair) -> &mut i32 {
    let mut other = *p;
    other.a[1] += 10;
    p.a[0] = other.a[1];
    &mut p.a[0]
}
pub union Overlap {
    pub a: u8,
    pub b: u16,
}
pub unsafe fn invalid(x: &mut Overlap) -> &mut u8 {
    unsafe { &mut x.a }
}
pub unsafe fn caller(x: &mut Overlap) -> &mut u8 {
    unsafe { invalid(x) }
}
"""

ORACLE = """
fn main() {
    for n in [0, 1, 2, 13, 37] {
        let mut total = 3;
        let result = *sum(n, &mut total);
        println!("{n} {result}");
    }
    for (a, b) in [(7, 3), (1 << 64, 13), ((1 << 127) + 71, (1 << 65) + 1), (u128::MAX, 1)] {
        let mut out = 0;
        println!("{a} {b} {}", wide(a, b, &mut out));
    }
}
"""

PROBE = """
namespace baport

layer Adjust: BaMirCalls {
    fn invoke(mut mem: BaMirMemory, context: u64, symbol: str, args: [BaMirValue]) -> BaMirValue {
        assert symbol == "<T as Action>::apply" && args.len() == 2
        let ptr = args[0].lo
        mem.slots[ptr].lo += 1
        baMirScalar(args[1].lo + context)
    }
}

test "arena writeback" {
    let bytes: Vec<u8> = [0, 1]
    let head = first(mut bytes[..])
    assert head[0] == 98u8
    let mem = BaMirMemory { slots: [] }
    let base = baMirAlloc(mut mem, 3)
    let values = baMirRecord(mut mem, 0, [baMirScalar(5), baMirScalar(8)])
    mem.slots[base] = values
    let a = choose(mut mem, 0, baMirWords(base, 2), baMirBool(true))
    assert a.lo == values.first && mem.slots[a.lo].lo.to_i32() == -3
    assert mem.slots[values.first + 1].lo == 8
    let b = choose(mut mem, 0, baMirWords(base, 2), baMirBool(false))
    assert b.lo == values.first + 1 && mem.slots[b.lo].lo.to_i32() == -19

    let pairData = baMirRecord(mut mem, 0, [baMirScalar(17), baMirScalar(4)])
    let owner = baMirRecord(mut mem, 0, [pairData])
    mem.slots[base] = owner
    let slot = copy(mut mem, 0, baMirScalar(base))
    assert slot.lo == pairData.first && mem.slots[slot.lo].lo == 14
    assert mem.slots[slot.lo + 1].lo == 4

    provide { Adjust } {
        let result = relay(mut mem, 11, baMirScalar(base + 1), baMirScalar(slot.lo))
        assert result.lo == slot.lo && mem.slots[slot.lo].lo == 25
        assert mem.slots[base + 1].lo == 1
    }
    let target = base + 2
    // ORACLE
}

test "arena bounds" {
    let mem = BaMirMemory { slots: [] }
    let root = baMirAlloc(mut mem, 1)
    let values = baMirRecord(mut mem, 0, [baMirScalar(5)])
    mem.slots[root] = values
    let result = choose(mut mem, 0, baMirWords(root, 1), baMirBool(false))
}
"""


def words(value):
    return f"baMirWords({value & ((1 << 64) - 1)}u64, {value >> 64}u64)"


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class MirFallback(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.source = self.root / "sample.rs"
        self.source.write_text(SOURCE)

    def translate(self, name, *flags):
        port = self.root / name
        run = subprocess.run(
            [*CLI, self.source, port, *flags], capture_output=True, text=True,
            env={**os.environ, "BA_MIR_FALLBACK": "1"},
        )
        self.assertEqual(run.returncode, 0, run.stderr)
        subprocess.run(["blood", "check", "--all-errors", "--db", self.root / (name + ".db")],
                       cwd=port, check=True)
        result = json.loads((port / "translation.json").read_text())
        return result, {item["name"]: item for item in result["functions"]}

    def test_inventory_and_rejection(self):
        before, direct = self.translate("direct")
        after, rows = self.translate("arena", "--mir-fallback", "--verify", "--count", "4")
        self.assertEqual(direct.keys(), rows.keys())
        self.assertEqual(before["translated"], after["direct_translated"])
        self.assertEqual(after["translated"], before["translated"] + after["mir_translated"])
        self.assertEqual(after["translated"] + after["blocked"], len(rows))
        self.assertEqual(after["verified_symbols"], ["direct"])
        self.assertEqual(after["verified_samples"], 4)
        self.assertEqual(after["mir_requires_host"], 1)
        self.assertTrue(after["needs_port"])
        self.assertNotIn("mir", rows["first"])
        for name in ("pair", "choose", "sum", "wide", "relay", "copy"):
            self.assertTrue(direct[name]["todo"])
            self.assertEqual(rows[name]["mir"]["direct_blocker"], direct[name]["todo"])
            self.assertFalse(rows[name]["verifiable"])
            self.assertIsNone(rows[name]["todo"])
        self.assertEqual(rows["choose"]["calls"], ["pair"])
        self.assertEqual(rows["sum"]["needs"], [])
        self.assertEqual(rows["relay"]["mir"]["imports"], {"BaMirCalls": ["<T as Action>::apply"]})
        for name in ("invalid", "caller"):
            self.assertTrue(rows[name]["todo"])
            self.assertIn("overlapping union", rows[name]["mir_error"])
            self.assertNotIn(name, after["symbols"])

    def test_native(self):
        self.translate("arena", "--mir-fallback")
        port = self.root / "arena"
        self.source.write_text(SOURCE + ORACLE)
        exe = self.root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024",
                        self.source, "-o", exe], check=True)
        checks = []
        for line in subprocess.check_output([exe], text=True).splitlines():
            match list(map(int, line.split())):
                case [n, result]:
                    checks.append(f"""mem.slots[target] = baMirScalar(3)
    assert sum(mut mem, 0, baMirScalar({n}), baMirScalar(target)).lo == target
    assert mem.slots[target].lo == {result}u64""")
                case [a, b, result]:
                    checks.append(f"""assert wide(mut mem, 0, {words(a)}, {words(b)}, baMirScalar(target)).lo == target
    assert baMirEq(mem.slots[target], {words(result)})""")
                case _:
                    self.fail(line)
        self.assertEqual(len(checks), 9)
        (port / "probe_test.blood").write_text(PROBE.replace("// ORACLE", "\n    ".join(checks)))
        for test, expect in (("arena writeback", "passed=1 failed=0"), ("arena bounds", "passed=0 failed=1")):
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", self.root / "native", test],
                cwd=port, text=True, capture_output=True,
            )
            output = run.stdout + run.stderr
            self.assertIn(f"executed=1 {expect} skipped=0 refused=0", output, output)
            if test == "arena bounds":
                self.assertIn("blood trap: assertion_failed", output)
                self.assertNotEqual(run.returncode, 0)
            else:
                self.assertEqual(run.returncode, 0, output)

    def test_self_contained_graph(self):
        self.source.write_text("""
pub fn exchange<'a, T>(a: &'a mut T, b: &mut T) -> &'a mut T {
    std::mem::swap(a, b);
    a
}
pub fn clip<'a>(a: &'a mut f32, b: &mut f32) -> &'a mut f32 {
    let v = exchange(a, b);
    *v = v.abs().clamp(0.0, 5.0);
    v
}
""")
        report, rows = self.translate("native", "--mir-fallback")
        self.assertEqual(report["mir_requires_host"], 0)
        self.assertEqual(report["mir_host_free"], 2)
        self.assertEqual(report["mir_specialized"], 0)
        self.assertEqual(rows["clip"]["calls"], ["exchange"])
        for row in rows.values():
            self.assertFalse(row["needs"])
            self.assertEqual(row["mir"]["imports"], {})
        port = self.root / "native"
        code = (port / "port.blood").read_text()
        self.assertNotIn("BaMirCalls", code)
        self.assertNotIn("BaMirInstances", code)
        (port / "probe_test.blood").write_text("""
namespace baport

test "MIR generic call swaps the caller's slots and preserves the returned address" {
    let mem = BaMirMemory { slots: [] }
    let at = baMirAlloc(mut mem, 2)
    mem.slots[at] = baMirScalar(1077936128)
    mem.slots[at + 1] = baMirScalar(3238002688)
    let result = clip(mut mem, 0, baMirScalar(at), baMirScalar(at + 1))
    assert result.lo == at
    assert f32.from_bits(mem.slots[at].lo.to_u32()) == 5.0f32
    assert f32.from_bits(mem.slots[at + 1].lo.to_u32()) == 3.0f32
}
""")
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.root / "native-test"],
            cwd=port, text=True, capture_output=True,
        )
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", run.stdout + run.stderr)

    def test_unresolved_call_keeps_generic_bindings_and_drops(self):
        self.source.write_text("""
pub trait Action { fn apply(&mut self, n: u32) -> u32; }
pub fn exchange<'a, T>(a: &'a mut T, b: &mut T) -> &'a mut T {
    std::mem::swap(a, b);
    a
}
pub fn run<'a, T: Action>(mut actor: T, a: &'a mut u32, b: &mut u32) -> &'a mut u32 {
    let v = exchange(a, b);
    *v = actor.apply(*v);
    v
}
""")
        report, rows = self.translate("mixed", "--mir-fallback")
        self.assertEqual(report["mir_host_free"], 1)
        self.assertEqual(report["mir_requires_host"], 1)
        self.assertEqual(rows["exchange"]["needs"], [])
        self.assertEqual(rows["exchange"]["mir"]["imports"], {})
        self.assertEqual(set(rows["run"]["needs"]), {"BaMirCalls", "BaMirInstances", "BaMirDrops"})
        self.assertEqual(rows["run"]["mir"]["imports"]["BaMirDrops"], ["T"])
        self.assertEqual(rows["run"]["mir"]["imports"]["BaMirInstances"], ["exchange::<u32>"])
        self.assertNotIn("exchange", rows["run"]["calls"])
        helper, = report["mir_helpers"]
        self.assertEqual(rows["run"]["calls"], [helper["name"]])
        self.assertEqual(helper["mir"]["imports"]["BaMirCalls"], ["std::mem::swap::<T>"])

    def test_native_binding_requires_the_pinned_source(self):
        checkout = os.environ.get("BA_ALGORITHMS_CHECKOUT")
        if not checkout:
            self.skipTest("requires the pinned TheAlgorithms/Rust checkout")
        sample = Path(checkout) / "src/sorting/sleep_sort.rs"
        original = sample.read_bytes()
        src = self.root / "src"
        (src / "sorting").mkdir(parents=True)
        (src / "lib.rs").write_text("pub mod sorting { pub mod sleep_sort; }\n")
        module = src / "sorting/sleep_sort.rs"
        module.write_bytes(original)
        self.source = self.root / "Cargo.toml"
        self.source.write_text(
            '[package]\nname = "the_algorithms_rust"\nversion = "0.1.0"\nedition = "2024"\n'
            '[workspace]\n'
        )
        report, rows = self.translate("pinned", "--mir-fallback")
        entry = rows["sleep_sort"]
        self.assertEqual(entry["needs"], [])
        self.assertEqual(entry["mir"]["native_binding"], "baMirSleepSort")
        alias = entry["mir"]["hosted_alternative"]
        hosted = next(r for r in report["mir_helpers"] if r["name"] == alias)
        self.assertIn("BaMirCalls", hosted["needs"])

        changed = original.replace(b"20 * x", b"30 * x")
        self.assertNotEqual(original, changed)
        module.write_bytes(changed)
        _, rows = self.translate("changed", "--mir-fallback")
        entry = rows["sleep_sort"]
        self.assertNotIn("native_binding", entry["mir"])
        self.assertNotIn("hosted_alternative", entry["mir"])
        self.assertEqual(entry["needs"], hosted["needs"])
        self.assertEqual(entry["mir"]["imports"], hosted["mir"]["imports"])
