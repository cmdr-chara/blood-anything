import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", Path(__file__).resolve().parents[2] / "clones" / "Rust"))

SOURCE = r'''
use std::ops::Add;

pub fn guarded<T: Copy + PartialOrd + Add<Output = T>>(slot: Option<(T, T)>, delta: T, out: &mut u8) {
    match slot {
        Some((limit, acc)) if acc + delta >= limit => *out = 1,
        Some(_) => *out = 2,
        _ => *out = 3,
    }
}

pub fn guarded_u8(slot: Option<(u8, u8)>, delta: u8, out: &mut u8) {
    guarded(slot, delta, out)
}

pub fn no_wildcard<T: Copy + PartialOrd + Add<Output = T>>(slot: Option<T>, delta: T, out: &mut u8) {
    match slot {
        Some(value) if value + delta >= value => *out = 1,
        Some(_) => *out = 2,
        None => *out = 3,
    }
}
'''

REAL_SOURCE = r'''
#[path=''' + json.dumps(str(CHECKOUT / "src/graph/bellman_ford.rs")) + r''']
mod bellman_impl;
pub use bellman_impl::bellman_ford;
'''

@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class EffectfulMatchGuards(unittest.TestCase):
    def test_each_guard_runs_at_most_once_in_source_order(self):
        arms = "\n".join(
            f"Some(v) if probe(visited, {tag}, v) => result = {tag},"
            for tag in range(1, 10)
        )
        source = """
fn probe(visited: &mut u64, tag: u64, value: u64) -> bool {
    *visited = *visited * 10 + tag;
    value == tag
}
pub fn choose(value: Option<u64>, visited: &mut u64) -> u64 {
    let mut result = 0u64;
    match value {
""" + arms + """
        _ => result = 99,
    }
    result
}
"""
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "choice.rs"
            fixture.write_text(source)
            oracle = root / "oracle.rs"
            oracle.write_text(source + """
fn main() {
    for value in (0..11).map(Some).chain([None]) {
        let mut visited = 0;
        let result = choose(value, &mut visited);
        println!("{result} {visited}");
    }
}
""")
            binary = root / "oracle"
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", oracle, "-o", binary], check=True)
            rows = subprocess.check_output([binary], text=True).splitlines()
            self.assertEqual(len(rows), 12)
            port = root / "port"
            subprocess.run([*CLI, fixture, port], check=True, capture_output=True)
            generated = (port / "port.blood").read_text()
            self.assertEqual(generated.count("probe(mut visited,"), 9)
            tests = ["namespace baport"]
            for index, row in enumerate(rows):
                result, visited = row.split()
                value = f".Some({index}u64)" if index < 11 else ".None"
                tests.append(f'''test "guard order {index}" {{
    let seen: u64 = 0
    assert choose(Option<u64>{value}, mut seen) == {result}u64
    assert seen == {visited}u64
}}''')
            (port / "choice_test.blood").write_text("\n".join(tests) + "\n")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.check_output(
                ["blood", "check", "--db", str(root / "check"), "--json", "--all-errors"],
                cwd=port, env=env, text=True,
            )
            self.assertEqual(json.loads(check)["diagnostics"], [])
            native = subprocess.check_output(
                ["blood", "test", "--db", str(root / "native"), "--engine", "native"],
                cwd=port, env=env, text=True,
            )
            self.assertIn("picked=12 executed=12 passed=12 failed=0 skipped=0 refused=0", native)

    def test_overlapping_fallback_direct_generic_and_caller(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "guards.rs"
            fixture.write_text(SOURCE)
            port = root / "port"
            translated = subprocess.run([*CLI, fixture, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["guarded"]["todo"])
            self.assertIsNone(functions["guarded_u8"]["todo"])
            self.assertEqual(functions["no_wildcard"]["todo"], "match guard")

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check.db"), "check", "--json", "--all-errors"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + r'''
fn main() {
    for (slot, delta) in [
        (Some((10u8, 5u8)), 5u8),
        (Some((10u8, 5u8)), 4u8),
        (None, 0u8),
    ] {
        let mut out = 9u8;
        guarded(slot, delta, &mut out);
        println!("{out}");
    }
}
''')
            binary = root / "oracle-bin"
            build = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", oracle, "-O", "-o", binary],
                capture_output=True, text=True,
            )
            self.assertEqual(build.returncode, 0, build.stderr)
            rust = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(rust.returncode, 0, rust.stderr)
            self.assertEqual(rust.stdout.splitlines(), ["1", "2", "3"])

            test = port / "guards_test.blood"
            test.write_text('''namespace baport

test "effectful guard cascade" {
    let out: u8 = 9u8
    guarded<u8>(.Some((10u8, 5u8)), 5u8, mut out)
    assert out == 1u8
    out = 9u8
    guarded<u8>(.Some((10u8, 5u8)), 4u8, mut out)
    assert out == 2u8
    out = 9u8
    guarded<u8>(.None, 0u8, mut out)
    assert out == 3u8
    out = 9u8
    guarded__u8(.Some((10u8, 5u8)), 4u8, mut out)
    assert out == 2u8
    out = 9u8
    guarded_u8(.Some((10u8, 5u8)), 5u8, mut out)
    assert out == 1u8
}
''')
            native = subprocess.run(
                ["blood", "--db", str(root / "test.db"), "test", "--engine", "native", test.name],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1", native.stdout)
            self.assertIn("refused=0", native.stdout)

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the Rust checkout")
    def test_real_bellman_ford_direct_generic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "bellman.rs"
            fixture.write_text(REAL_SOURCE)
            port = root / "bellman-port"
            translated = subprocess.run([*CLI, fixture, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["bellman_impl::bellman_ford"]["todo"])

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check.db"), "check", "--json", "--all-errors"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

            oracle = root / "oracle.rs"
            oracle.write_text(REAL_SOURCE + r'''
use std::collections::BTreeMap;
type Graph = BTreeMap<u8, BTreeMap<u8, i32>>;
fn input() -> Graph {
    BTreeMap::from([
        (0u8, BTreeMap::from([(1u8, 2i32)])),
        (1u8, BTreeMap::new()),
    ])
}
fn main() {
    let graph = input();
    let mut from_zero = BTreeMap::new();
    from_zero.insert(0u8, None);
    from_zero.insert(1u8, Some((0u8, 2i32)));
    println!("{}", bellman_ford(&graph, &0) == Some(from_zero));
    let mut from_one = BTreeMap::new();
    from_one.insert(1u8, None);
    println!("{}", bellman_ford(&graph, &1) == Some(from_one));
    let cycle = BTreeMap::from([
        (0u8, BTreeMap::from([(1u8, -2i32)])),
        (1u8, BTreeMap::from([(0u8, -2i32)])),
    ]);
    println!("{}", bellman_ford(&cycle, &0) == None);
}
''')
            binary = root / "oracle-bin"
            build = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", oracle, "-O", "-o", binary],
                capture_output=True, text=True,
            )
            self.assertEqual(build.returncode, 0, build.stderr)
            rust = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(rust.returncode, 0, rust.stderr)
            self.assertEqual(rust.stdout.splitlines(), ["true", "true", "true"])

            test = port / "bellman_test.blood"
            test.write_text('''namespace baport

test "real bellman ford" {
    let graph: Vec<(u8, Vec<(u8, i32)>)> = [(0u8, [(1u8, 2i32)]), (1u8, [])]
    let expected: Vec<(u8, Option<(u8, i32)>)> = [(0u8, .None), (1u8, .Some((0u8, 2i32)))]
    assert bellman_ford<u8, i32>(graph, 0u8) == .Some(expected)
    let start_one: Vec<(u8, Option<(u8, i32)>)> = [(1u8, .None)]
    assert bellman_ford<u8, i32>(graph, 1u8) == .Some(start_one)
    let cycle: Vec<(u8, Vec<(u8, i32)>)> = [(0u8, [(1u8, -2i32)]), (1u8, [(0u8, -2i32)])]
    assert bellman_ford<u8, i32>(cycle, 0u8) == .None
}
''')
            native = subprocess.run(
                ["blood", "--db", str(root / "test.db"), "test", "--engine", "native", test.name],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1", native.stdout)
            self.assertIn("refused=0", native.stdout)

if __name__ == "__main__":
    unittest.main()
