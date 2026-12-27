import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", "/tmp/ba-clones/Rust"))

TUPLE_SOURCE = r'''
use std::cmp::Ordering;
pub fn cmp_code(a: (f64, (f64, f64)), b: (f64, (f64, f64))) -> i8 {
    match a.partial_cmp(&b) {
        Some(Ordering::Less) => -1,
        Some(Ordering::Equal) => 0,
        Some(Ordering::Greater) => 1,
        None => 2,
    }
}
pub fn cmp_trailing(a: (f64, (f64, f64), f64), b: (f64, (f64, f64), f64)) -> i8 {
    match a.partial_cmp(&b) {
        Some(Ordering::Less) => -1,
        Some(Ordering::Equal) => 0,
        Some(Ordering::Greater) => 1,
        None => 2,
    }
}
pub fn cmp_refs(a: &(f64, f64), b: &(f64, f64)) -> i8 {
    match a.partial_cmp(b) {
        Some(Ordering::Less) => -1,
        Some(Ordering::Equal) => 0,
        Some(Ordering::Greater) => 1,
        None => 2,
    }
}
#[derive(PartialEq, PartialOrd)]
pub struct Key(pub u8);
pub fn cmp_struct(a: (u8, Key), b: (u8, Key)) -> i8 {
    match a.partial_cmp(&b) {
        Some(Ordering::Less) => -1,
        Some(Ordering::Equal) => 0,
        Some(Ordering::Greater) => 1,
        None => 2,
    }
}
'''

TUPLE_ORACLE = r'''
fn main() {
    let nan = f64::from_bits(9221120237041090560);
    assert_eq!(cmp_code((0.0, (0.0, 0.0)), (1.0, (0.0, 0.0))), -1);
    assert_eq!(cmp_code((0.0, (0.0, 0.0)), (0.0, (1.0, 0.0))), -1);
    assert_eq!(cmp_code((0.0, (0.0, 0.0)), (0.0, (0.0, 1.0))), -1);
    assert_eq!(cmp_code((0.0, (0.0, 0.0)), (0.0, (0.0, 0.0))), 0);
    assert_eq!(cmp_code((1.0, (0.0, 0.0)), (0.0, (0.0, 0.0))), 1);
    assert_eq!(cmp_code((nan, (0.0, 0.0)), (0.0, (0.0, 0.0))), 2);
    assert_eq!(cmp_code((0.0, (nan, 0.0)), (0.0, (0.0, 0.0))), 2);
    assert_eq!(cmp_code((0.0, (nan, 0.0)), (1.0, (0.0, 0.0))), -1);
    assert_eq!(cmp_refs(&(-0.0, 1.0), &(0.0, 2.0)), -1);
    assert_eq!(cmp_trailing((0.0, (0.0, 0.0), 0.0), (0.0, (0.0, 0.0), 1.0)), -1);
    assert_eq!(cmp_trailing((0.0, (0.0, 0.0), 1.0), (0.0, (0.0, 0.0), 0.0)), 1);
    assert_eq!(cmp_trailing((0.0, (nan, 0.0), 0.0), (0.0, (0.0, 0.0), 1.0)), 2);
    assert_eq!(cmp_trailing((0.0, (nan, 0.0), 0.0), (1.0, (0.0, 0.0), 0.0)), -1);
}
'''

LOTS = [
    (4.4, 14.0),
    (6.7, 15.25),
    (6.9, 12.8),
    (2.1, 11.1),
    (9.5, 14.9),
    (13.2, 11.9),
    (10.3, 12.3),
    (6.8, 9.5),
    (3.3, 7.7),
    (0.6, 5.1),
    (5.3, 2.4),
    (8.45, 4.7),
    (11.5, 9.6),
    (13.8, 7.3),
    (12.9, 3.1),
    (11.0, 1.1),
]

HULL_CASES = [
    [],
    [(0.0, 0.0)],
    [(2.0, 2.0), (1.0, 1.0), (0.0, 0.0)],
    [(2.0, 2.0), (1.0, 2.0), (0.0, 0.0)],
    LOTS,
    [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (0.0, 0.0), (0.5, 0.4)],
    [(-0.0, 0.0), (1.0, 0.0), (0.0, -1.0), (-1.0, 0.0)],
]


def rust_float(value):
    return repr(value)


def rust_points(points):
    return "[" + ", ".join(f"({rust_float(x)}, {rust_float(y)})" for x, y in points) + "]"


def blood_points(points):
    return "[" + ", ".join(f"({rust_float(x)}f64, {rust_float(y)}f64)" for x, y in points) + "]"


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class PartialTupleOrdering(unittest.TestCase):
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

    def test_tuple_partial_ordering_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(TUPLE_SOURCE + TUPLE_ORACLE)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            ran = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)

            source = root / "input.rs"
            source.write_text(TUPLE_SOURCE)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["cmp_code"]["todo"])
            self.assertIsNone(items["cmp_refs"]["todo"])
            self.assertIsNone(items["cmp_trailing"]["todo"])
            self.assertEqual(items["cmp_struct"]["todo"], "unsupported partial ordering operands")

            test = port / "tuple_partial_test.blood"
            test.write_text('''namespace baport

test "tuple partial ordering" {
    let nan: f64 = f64.from_bits(9221120237041090560u64)
    assert cmp_code((0.0f64, (0.0f64, 0.0f64)), (1.0f64, (0.0f64, 0.0f64))) == -1i8
    assert cmp_code((0.0f64, (0.0f64, 0.0f64)), (0.0f64, (1.0f64, 0.0f64))) == -1i8
    assert cmp_code((0.0f64, (0.0f64, 0.0f64)), (0.0f64, (0.0f64, 1.0f64))) == -1i8
    assert cmp_code((0.0f64, (0.0f64, 0.0f64)), (0.0f64, (0.0f64, 0.0f64))) == 0i8
    assert cmp_code((1.0f64, (0.0f64, 0.0f64)), (0.0f64, (0.0f64, 0.0f64))) == 1i8
    assert cmp_code((nan, (0.0f64, 0.0f64)), (0.0f64, (0.0f64, 0.0f64))) == 2i8
    assert cmp_code((0.0f64, (nan, 0.0f64)), (0.0f64, (0.0f64, 0.0f64))) == 2i8
    assert cmp_code((0.0f64, (nan, 0.0f64)), (1.0f64, (0.0f64, 0.0f64))) == -1i8
    assert cmp_refs((-0.0f64, 1.0f64), (0.0f64, 2.0f64)) == -1i8
    assert cmp_trailing((0.0f64, (0.0f64, 0.0f64), 0.0f64), (0.0f64, (0.0f64, 0.0f64), 1.0f64)) == -1i8
    assert cmp_trailing((0.0f64, (0.0f64, 0.0f64), 1.0f64), (0.0f64, (0.0f64, 0.0f64), 0.0f64)) == 1i8
    assert cmp_trailing((0.0f64, (nan, 0.0f64), 0.0f64), (0.0f64, (0.0f64, 0.0f64), 1.0f64)) == 2i8
    assert cmp_trailing((0.0f64, (nan, 0.0f64), 0.0f64), (1.0f64, (0.0f64, 0.0f64), 0.0f64)) == -1i8
}
''')
            self.check_and_native(root, port, test)

    def test_real_convex_hull_matches_rust(self):
        real = CHECKOUT / "src/general/convex_hull.rs"
        if not real.exists():
            self.skipTest("TheAlgorithms checkout unavailable")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rust_source = real.read_text()
            emitter = r'''
fn emit(name: &str, input: &[(f64, f64)]) {
    let out = convex_hull_graham(input);
    print!("{name}");
    for (x, y) in out.iter() { print!(" {} {}", x.to_bits(), y.to_bits()); }
    println!();
}
fn main() {
'''
            for index, case in enumerate(HULL_CASES):
                emitter += f"    let case{index}: [(f64, f64); {len(case)}] = {rust_points(case)};\n"
                emitter += f"    emit(\"case{index}\", &case{index});\n"
            emitter += "}\n"
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(rust_source + emitter)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = {}
            for row in subprocess.check_output([binary], text=True).splitlines():
                parts = row.split()
                rows[parts[0]] = [int(x) for x in parts[1:]]

            source = root / "convex_hull.rs"
            source.write_text(rust_source)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["sort_by_min_angle", "calc_z_coord_vector_product", "convex_hull_graham"]:
                self.assertIsNone(items[name]["todo"], name)

            assertions = []
            for index, case in enumerate(HULL_CASES):
                expected = rows[f"case{index}"]
                local = f"hull{index}"
                assertions.append(f"let {local}: Vec<(f64, f64)> = convex_hull_graham({blood_points(case)})")
                assertions.append(f"assert {local}.len() == {len(expected) // 2}")
                for point in range(len(expected) // 2):
                    xbits, ybits = expected[2 * point], expected[2 * point + 1]
                    assertions.append(f"assert {local}[{point}].0.to_bits() == {xbits}u64")
                    assertions.append(f"assert {local}[{point}].1.to_bits() == {ybits}u64")
            test = port / "convex_hull_test.blood"
            body = "\n        ".join(assertions)
            test.write_text(f'''namespace baport

test "real convex hull" {{
    provide {{ BaFfi }} {{
        {body}
    }}
}}
''')
            self.check_and_native(root, port, test)


if __name__ == "__main__":
    unittest.main()
