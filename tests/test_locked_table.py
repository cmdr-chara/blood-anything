"""Rust vector allocation metadata and lexical RwLock guards in recursive calls."""
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_num_bigint_algorithms import ALGORITHMS, blood_test, environment, translate
from test_typed import installed


SOURCE = ALGORITHMS / "src/math/bell_numbers.rs"
NEGATIVE = """
impl MemTable {
    fn reserve(&mut self, n: usize) { self.buffer.reserve(n); }
}
pub fn missing_metadata() -> usize {
    let table = MemTable::new();
    table.capacity()
}
pub fn hidden_update() {
    let mut table = LOOKUP_TABLE_LOCK.write().unwrap();
    table.reserve(12);
}
pub fn escape() -> usize {
    let table = LOOKUP_TABLE_LOCK.read().unwrap();
    let alias = &*table;
    alias.capacity()
}
pub fn early_write(skip: bool) {
    let mut table = LOOKUP_TABLE_LOCK.write().unwrap();
    if skip { return; }
    table.resize(3);
}
pub fn late_read(n: u32) -> BigUint { bell_number(n) }
"""

# Only the Rust executable records the locks. The unmodified source is
# translated. An independent Rust Vec supplies the allocator transitions.
DRIVER = r"""
fn main() {
    let mut capacity = Vec::<BigUint>::new();
    for size in [3, 7, 9, 27] {
        let old = capacity.capacity();
        capacity.resize(size, BigUint::zero());
        println!("cap {} {} {}", old, size, capacity.capacity());
    }
    for n in [0, 1, 2, 6, 6, 8, 7, 26, 3] {
        let value = bell_number(n);
        let table = LOOKUP_TABLE_LOCK.read().unwrap();
        println!("check {n} {value} {} {}", table.buffer.len(), table.capacity());
    }
}
"""


def oracle(root, source):
    observed = source.replace(
        "let lookup_table = LOOKUP_TABLE_LOCK.read().unwrap();",
        'let lookup_table = LOOKUP_TABLE_LOCK.read().unwrap(); println!("R");',
    ).replace(
        "let mut lookup_table = LOOKUP_TABLE_LOCK.write().unwrap();",
        'let mut lookup_table = LOOKUP_TABLE_LOCK.write().unwrap(); println!("W");',
    )
    main = root / "src/main.rs"
    main.write_text(observed + DRIVER)
    cmd = ["cargo", "run", "--offline", "--quiet"]
    rows = subprocess.check_output(cmd, cwd=root, env=environment(), text=True).splitlines()
    # With spare capacity after resize(3), the source skips resize(4).
    # Its indexed set panics, and the still-held writer poisons the lock.
    main.write_text(source + """
fn main() {
    assert_eq!(bell_number(2), BigUint::from(2u32));
    let attempt = std::panic::catch_unwind(|| bell_number(3));
    println!("{} {}", attempt.is_err(), LOOKUP_TABLE_LOCK.is_poisoned());
}
""")
    failure = subprocess.run(cmd, cwd=root, env=environment(), capture_output=True, text=True, check=True)
    assert failure.stdout.strip() == "true true", failure
    return rows


def layer(methods, service, transitions):
    new = methods["MemTable::new"]["name"]
    return f"""
service Inspect {{
    fn check(expected: str, length: u64, capacity: u64);
}}
layer Store: {service}, Inspect {{
    let data: std.sync.Mutex<Vec<MemTable>> = std.sync.Mutex.new<Vec<MemTable>>([])
    let trace: std.sync.Mutex<str> = std.sync.Mutex.new<str>("")
    let step: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    let cap: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn read() -> Option<(u64, (MemTable, u64))> {{
        let ticket = step.fetch_add(1u64, std.sync.Ordering.AcqRel)
        assert ticket % 2 == 0
        trace.with(|mut text| text.push("R"))
        let table = data.with(|mut rows| if rows.is_empty() {{ {new}() }} else {{ rows[0].clone() }})
        .Some((ticket, (move table, cap.load(std.sync.Ordering.Acquire))))
    }}
    fn release(ticket: u64) {{
        assert step.fetch_add(1u64, std.sync.Ordering.AcqRel) == ticket + 1
    }}
    fn write() -> Option<(u64, MemTable)> {{
        let ticket = step.fetch_add(1u64, std.sync.Ordering.AcqRel)
        assert ticket % 2 == 0
        trace.with(|mut text| text.push("W"))
        let table = data.with(|mut rows| if rows.is_empty() {{ {new}() }} else {{ rows[0].clone() }})
        .Some((ticket, move table))
    }}
    fn commit(ticket: u64, move table: MemTable) {{
        let old = cap.load(std.sync.Ordering.Acquire)
        let size = table.buffer.len()
        if size > old {{
            let updated = {transitions}
            cap.store(updated, std.sync.Ordering.Release)
        }}
        data.with(|mut rows| {{ rows.clear(); rows.push(table.clone()) }})
        assert step.fetch_add(1u64, std.sync.Ordering.AcqRel) == ticket + 1
    }}
    fn check(expected: str, length: u64, capacity: u64) {{
        assert step.load(std.sync.Ordering.Acquire) % 2 == 0
        trace.with(|mut text| {{ assert text == expected; text = "".clone() }})
        assert cap.load(std.sync.Ordering.Acquire) == capacity
        data.with(|mut rows| {{ assert (if rows.is_empty() {{ 0u64 }} else {{ rows[0].buffer.len() }}) == length }})
    }}
}}
"""


@unittest.skipUnless(installed() and SOURCE.exists(), "requires Blood and pinned TheAlgorithms")
class LockedTable(unittest.TestCase):
    def test_capacity_and_guards(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="bellprobe"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\nnum-bigint="=0.4.8"\nnum-traits="=0.2.19"\n')
            source = SOURCE.read_text()
            (root / "src/lib.rs").write_text(source + NEGATIVE)
            port = root / "port"
            report = translate(root / "Cargo.toml", port)
            items = {f["rust"]: f for f in report["functions"]}
            for name in ("MemTable::capacity", "bell_number", "late_read"):
                self.assertIsNone(items[name]["todo"], items[name])
            for name in ("missing_metadata", "hidden_update", "escape", "early_write"):
                self.assertIsNotNone(items[name]["todo"], name)
            service, = items["bell_number"]["needs"]
            self.assertEqual(items["late_read"]["needs"], [service])
            for name in ("get", "capacity", "resize", "set"):
                self.assertIn(items[f"MemTable::{name}"]["name"], items["bell_number"]["calls"])

            checks, transitions, trace = [], [], ""
            for row in oracle(root, source):
                if row in ("R", "W"):
                    trace += row
                elif row.startswith("cap "):
                    _, old, size, value = row.split()
                    transitions.append(f"if old == {old} && size == {size} {{ {value}u64 }} else ")
                else:
                    _, n, value, size, capacity = row.split()
                    checks.append(f'assert std.bigint.BigInt.to_str(late_read({n}u32).raw) == "{value}"')
                    checks.append(f'Inspect.check("{trace}", {size}u64, {capacity}u64)')
                    trace = ""
            host = layer(items, service, "".join(transitions) + "{ assert false }")
            good = port / "memo_test.blood"
            (port / "host.blood").write_text("namespace baport\n" + host)
            good.write_text("namespace baport\n" + f"""
test "Rust lock order, capacity, memoized values and early returns" {{
    provide {{ Store }} {{
        {chr(10).join(checks)}
    }}
}}
""")
            subprocess.run(["blood", "check", "--db", root / "check"], cwd=port, check=True)
            result = blood_test(port, root / "test", good.name)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout)

            negative = port / "fail_test.blood"
            negative.write_text("namespace baport\n" + f"""
layer Poisoned: {service} {{
    fn read() -> Option<(u64, (MemTable, u64))> {{ .None }}
    fn release(ticket: u64) {{}}
    fn write() -> Option<(u64, MemTable)> {{ .None }}
    fn commit(ticket: u64, move table: MemTable) {{}}
}}
layer PoisonedWrite: {service} {{
    fn read() -> Option<(u64, (MemTable, u64))> {{
        .Some((0u64, ({items["MemTable::new"]["name"]}(), 0u64)))
    }}
    fn release(ticket: u64) {{}}
    fn write() -> Option<(u64, MemTable)> {{ .None }}
    fn commit(ticket: u64, move table: MemTable) {{}}
}}
test "poisoned read guard" {{
    provide {{ Poisoned }} {{ let x = bell_number(1u32) }}
}}
test "poisoned write guard" {{
    provide {{ PoisonedWrite }} {{ let x = bell_number(2u32) }}
}}
test "spare capacity is not initialized storage" {{
    provide {{ Store }} {{
        let two = bell_number(2u32)
        let three = bell_number(3u32)
    }}
}}
test "reject short capacity" {{
    let table = {items["MemTable::new"]["name"]}()
    {items["MemTable::resize"]["name"]}(mut table, 3u64)
    let bad = {items["MemTable::capacity"]["name"]}((move table, 2u64))
}}
""")
            result = blood_test(port, root / "bad", negative.name)
            output = result.stdout + result.stderr
            self.assertIn("executed=4 passed=0 failed=4", output)
            self.assertIn("blood trap:", output)
