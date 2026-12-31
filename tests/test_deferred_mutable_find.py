import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", "/tmp/ba-clones/Rust"))
REAL_SOURCE = CHECKOUT / "src/machine_learning/k_nearest_neighbors.rs"

SIMPLE = r'''
#[derive(Copy, Debug)]
struct Key(u8);
impl Clone for Key { fn clone(&self) -> Self { *self } }
impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0 || (self.0 == 1 && other.0 == 3) || (self.0 == 3 && other.0 == 1)
    }
}

pub fn tally_generic<T: Copy + PartialEq>(labels: &[T]) -> (Vec<(T, u64)>, u64) {
    let mut counts: Vec<(T, u64)> = Vec::new();
    let mut probes = 0u64;
    for &label in labels {
        let found = counts.iter_mut().find(|(l, _)| {
            probes += 1;
            *l == label
        });
        if let Some((_, count)) = found {
            *count += 1;
        } else {
            counts.push((label, 1));
        }
    }
    (counts, probes)
}

pub fn tally_u8(labels: &[u8]) -> (Vec<(u8, u64)>, u64) {
    tally_generic(labels)
}

pub fn tally_key(labels: &[Key]) -> (Vec<(Key, u64)>, u64) {
    tally_generic(labels)
}

struct Row { id: i32, value: i32 }
pub fn search_saved(n: i32) -> i32 {
    let mut rows = vec![Row { id: 2, value: 1 }, Row { id: 1, value: 3 }, Row { id: 2, value: 4 }];
    let found = rows.iter_mut().find(|v| v.id == n);
    if let Some(r) = found {
        r.value += 1;
    }
    rows[0].value * 100 + rows[1].value * 10 + rows[2].value
}

pub fn intervening() -> u64 {
    let mut counts: Vec<(u8, u64)> = vec![(2, 1)];
    let mut probes = 0u64;
    let found = counts.iter_mut().find(|(l, _)| {
        probes += 1;
        *l == 2
    });
    probes += 10;
    if let Some((_, count)) = found {
        *count += 1;
    }
    probes
}
'''

ORACLE_MAIN = r'''
fn print_tally_u8(name: &str, labels: &[u8]) {
    let (counts, probes) = tally_u8(labels);
    print!("{name} p{probes}");
    for (label, count) in counts { print!(" {label}:{count}"); }
    println!();
}
fn print_tally_key(name: &str, labels: &[Key]) {
    let (counts, probes) = tally_key(labels);
    print!("{name} p{probes}");
    for (label, count) in counts { print!(" {}:{count}", label.0); }
    println!();
}
fn main() {
    print_tally_u8("empty", &[]);
    print_tally_u8("mixed", &[2, 1, 2, 2, 3]);
    print_tally_key("keymixed", &[Key(1), Key(2), Key(1), Key(4), Key(2)]);
    print_tally_key("collision", &[Key(1), Key(3), Key(2), Key(4), Key(1)]);
    println!("search2 {}", search_saved(2));
    println!("search1 {}", search_saved(1));
    println!("search3 {}", search_saved(3));
}
'''


def parse_counts(row):
    parts = row.split()
    probes = int(parts[1][1:])
    counts = []
    for item in parts[2:]:
        label, count = item.split(":")
        counts.append((int(label), int(count)))
    return counts, probes


def counts_u8(counts, probes):
    pairs = ", ".join(f"({label}u8, {count}u64)" for label, count in counts)
    return f"([{pairs}], {probes}u64)"


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class DeferredMutableFind(unittest.TestCase):
    def translate(self, source, port):
        result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def check_and_native(self, root, port, test):
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            ["blood", "--db", str(root / (test.stem + "-check-db")), "check", "--json", "--all-errors"],
            cwd=port,
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
        native = subprocess.run(
            ["blood", "--db", str(root / (test.stem + "-test-db")), "test", "--engine", "native", test.name],
            cwd=port,
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        output = native.stdout + native.stderr
        self.assertIn("executed=1 passed=1 failed=0", output)
        self.assertIn("refused=0", output)

    def test_scoped_find_result_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SIMPLE + ORACLE_MAIN)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = {}
            for row in subprocess.check_output([binary], text=True).splitlines():
                name = row.split()[0]
                if name.startswith("search"):
                    rows[name] = int(row.split()[1])
                else:
                    rows[name] = parse_counts(row)

            source = root / "input.rs"
            source.write_text(SIMPLE)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["tally_generic", "tally_u8", "tally_key", "search_saved"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["intervening"]["todo"], "find item")
            instances = {item["name"]: item for item in report.get("instances", [])}
            self.assertIsNone(instances["tally_generic__u8"]["todo"])
            self.assertIsNone(instances["tally_generic__Key"]["todo"])

            key_input = "[Key { field0: 1u8 }, Key { field0: 2u8 }, Key { field0: 1u8 }, Key { field0: 4u8 }, Key { field0: 2u8 }]"
            collision_input = "[Key { field0: 1u8 }, Key { field0: 3u8 }, Key { field0: 2u8 }, Key { field0: 4u8 }, Key { field0: 1u8 }]"
            test = port / "deferred_find_test.blood"
            test.write_text(f'''namespace baport

test "scoped mutable find result" {{
    assert tally_generic<u8>([]) == {counts_u8(*rows["empty"])}
    assert tally_generic<u8>([2u8, 1u8, 2u8, 2u8, 3u8]) == {counts_u8(*rows["mixed"])}
    assert tally_generic__u8([2u8, 1u8, 2u8, 2u8, 3u8]) == {counts_u8(*rows["mixed"])}
    assert tally_u8([2u8, 1u8, 2u8, 2u8, 3u8]) == {counts_u8(*rows["mixed"])}
    let key_direct = tally_generic<Key>({key_input})
    assert key_direct.1 == {rows["keymixed"][1]}u64
    assert key_direct.0.len() == {len(rows["keymixed"][0])}u64
    assert key_direct.0[0].0.field0 == {rows["keymixed"][0][0][0]}u8
    assert key_direct.0[0].1 == {rows["keymixed"][0][0][1]}u64
    assert key_direct.0[1].0.field0 == {rows["keymixed"][0][1][0]}u8
    assert key_direct.0[1].1 == {rows["keymixed"][0][1][1]}u64
    assert key_direct.0[2].0.field0 == {rows["keymixed"][0][2][0]}u8
    assert key_direct.0[2].1 == {rows["keymixed"][0][2][1]}u64
    let key_instance = tally_generic__Key({key_input})
    assert key_instance.1 == {rows["keymixed"][1]}u64
    assert key_instance.0[0].0.field0 == {rows["keymixed"][0][0][0]}u8
    assert key_instance.0[0].1 == {rows["keymixed"][0][0][1]}u64
    let key_caller = tally_key({key_input})
    assert key_caller.1 == {rows["keymixed"][1]}u64
    assert key_caller.0[0].0.field0 == {rows["keymixed"][0][0][0]}u8
    assert key_caller.0[0].1 == {rows["keymixed"][0][0][1]}u64
    let key_collision = tally_key({collision_input})
    assert key_collision.1 == {rows["collision"][1]}u64
    assert key_collision.0[0].1 == {rows["collision"][0][0][1]}u64
    assert key_collision.0[1].1 == {rows["collision"][0][1][1]}u64
    assert search_saved(2) == {rows["search2"]}
    assert search_saved(1) == {rows["search1"]}
    assert search_saved(3) == {rows["search3"]}
}}
''')
            self.check_and_native(root, port, test)

    @unittest.skipUnless(REAL_SOURCE.is_file(), "requires the TheAlgorithms checkout")
    def test_real_knn_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            wrapper = root / "oracle.rs"
            wrapper.write_text(f'''#[path = {json.dumps(str(REAL_SOURCE.resolve()))}]
mod knn;
use knn::k_nearest_neighbors;

fn print_result(name: &str, result: Option<f64>) {{
    match result {{
        Some(value) => println!("{{name}} some {{}}", value.to_bits()),
        None => println!("{{name}} none"),
    }}
}}
fn training2d() -> Vec<(Vec<f64>, f64)> {{
    vec![
        (vec![0.0, 0.0], 0.0),
        (vec![1.0, 0.0], 0.0),
        (vec![0.0, 1.0], 0.0),
        (vec![5.0, 5.0], 1.0),
        (vec![6.0, 5.0], 1.0),
        (vec![5.0, 6.0], 1.0),
    ]
}}
fn main() {{
    print_result("standard0", k_nearest_neighbors(training2d(), vec![0.5, 0.5], 3));
    print_result("standard1", k_nearest_neighbors(training2d(), vec![5.5, 5.5], 3));
    print_result("one", k_nearest_neighbors(
        vec![(vec![1.0], 0.0), (vec![2.0], 0.0), (vec![3.0], 0.0), (vec![8.0], 1.0), (vec![9.0], 1.0), (vec![10.0], 1.0)],
        vec![2.5], 3));
    print_result("empty", k_nearest_neighbors(vec![], vec![1.0, 2.0], 3));
    print_result("zero", k_nearest_neighbors(vec![(vec![1.0], 0.0)], vec![1.5], 0));
    print_result("ragged", k_nearest_neighbors(
        vec![(vec![1.0, 2.0], 0.0), (vec![2.0, 3.0], 0.0), (vec![5.0], 1.0)],
        vec![1.5, 2.5], 2));
}}
''')
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", wrapper, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            oracle = {}
            for row in subprocess.check_output([binary], text=True).splitlines():
                name, kind, *bits = row.split()
                oracle[name] = (kind, int(bits[0]) if bits else None)

            port = root / "port"
            self.translate(REAL_SOURCE, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["euclidean_distance"]["todo"])
            self.assertIsNone(items["k_nearest_neighbors"]["todo"])

            def points2(origin):
                return "[" + ", ".join(
                    f"([{x}.0f64, {y}.0f64], {label}.0f64)"
                    for x, y, label in origin
                ) + "]"

            training2d = points2([(0, 0, 0), (1, 0, 0), (0, 1, 0), (5, 5, 1), (6, 5, 1), (5, 6, 1)])
            training1d = "[" + ", ".join(
                f"([{x}.0f64], {label}.0f64)" for x, label in [(1, 0), (2, 0), (3, 0), (8, 1), (9, 1), (10, 1)]
            ) + "]"
            ragged = "[([1.0f64, 2.0f64], 0.0f64), ([2.0f64, 3.0f64], 0.0f64), ([5.0f64], 1.0f64)]"
            assertions = []
            inputs = {
                "standard0": (training2d, "[0.5f64, 0.5f64]", "3u64"),
                "standard1": (training2d, "[5.5f64, 5.5f64]", "3u64"),
                "one": (training1d, "[2.5f64]", "3u64"),
                "empty": ("[]", "[1.0f64, 2.0f64]", "3u64"),
                "zero": ("[([1.0f64], 0.0f64)]", "[1.5f64]", "0u64"),
                "ragged": (ragged, "[1.5f64, 2.5f64]", "2u64"),
            }
            for name, (training, test_point, k) in inputs.items():
                kind, bits = oracle[name]
                call = f"k_nearest_neighbors({training}, {test_point}, {k})"
                if kind == "none":
                    assertions.append(f"    assert {call} == Option<f64>.None")
                else:
                    assertions.append(
                        f"    match {call} {{ .Some(value) => assert value.to_bits() == {bits}u64, .None => assert false }}"
                    )
            test = port / "knn_test.blood"
            needs_ffi = "BaFfi" in items["k_nearest_neighbors"]["needs"]
            body = "\n".join(assertions)
            if needs_ffi:
                body = "    provide { BaFfi } {\n" + body + "\n    }"
            test.write_text('namespace baport\n\ntest "real k nearest neighbors" {\n' + body + "\n}\n")
            self.check_and_native(root, port, test)


if __name__ == "__main__":
    unittest.main()
