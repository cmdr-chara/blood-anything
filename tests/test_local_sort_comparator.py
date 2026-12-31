import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", Path(__file__).resolve().parents[2] / "clones" / "Rust"))

SOURCE = r'''
pub fn sort_local(mut values: Vec<(u64, u8)>, offset: u64) -> Vec<(u64, u8)> {
    let cmp = |a: &(u64, u8), b: &(u64, u8)| {
        (a.0 ^ offset).partial_cmp(&(b.0 ^ offset)).unwrap()
    };
    values.sort_by(cmp);
    values
}

pub fn sort_effect(log: &mut u64, offset: u64) -> (Vec<(u64, u8)>, u64) {
    *log += 1;
    let mut values = ({ *log += 2; vec![(3u64, 0u8), (1, 1), (2, 2)] });
    let cmp = |a: &(u64, u8), b: &(u64, u8)| {
        (a.0 ^ offset).partial_cmp(&(b.0 ^ offset)).unwrap()
    };
    values.sort_by(cmp);
    *log += 4;
    (values, *log)
}

pub fn sort_mut_capture(mut values: Vec<(u64, u8)>) -> Vec<(u64, u8)> {
    let mut calls = 0u64;
    let cmp = |a: &(u64, u8), b: &(u64, u8)| {
        calls += 1;
        a.0.partial_cmp(&b.0).unwrap()
    };
    values.sort_by(cmp);
    values
}
'''

ORACLE_MAIN = r'''
fn show(name: &str, values: Vec<(u64, u8)>) {
    print!("{name}");
    for (key, tag) in values { print!(" {key}:{tag}"); }
    println!();
}
fn main() {
    show("zero", sort_local(vec![(3, 0), (1, 1), (2, 2), (1, 3), (4, 4)], 0));
    show("xor", sort_local(vec![(3, 0), (1, 1), (2, 2), (1, 3), (4, 4)], 5));
    let mut log = 0;
    let (out, count) = sort_effect(&mut log, 5);
    show("effect", out);
    println!("effect-count {count}");
}
'''


def blood_values():
    return "[(3u64, 0u8), (1u64, 1u8), (2u64, 2u8), (1u64, 3u8), (4u64, 4u8)]"


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class LocalSortComparator(unittest.TestCase):
    def translate(self, source, target):
        result = subprocess.run([*CLI, source, target], capture_output=True, text=True)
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

    def test_local_read_only_comparator_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "sort_local.rs"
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
            rows = {}
            for row in subprocess.check_output([binary], text=True).splitlines():
                parts = row.split()
                rows[parts[0]] = parts[1:]

            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["sort_local"]["todo"])
            self.assertIsNone(items["sort_effect"]["todo"])
            self.assertEqual(items["sort_mut_capture"]["todo"], "escaping closure")

            assertions = []
            for name, offset in [("zero", 0), ("xor", 5)]:
                assertions.append(f"let {name}: Vec<(u64, u8)> = sort_local({blood_values()}, {offset}u64)")
                assertions.append(f"assert {name}.len() == {len(rows[name])}u64")
                for at, pair in enumerate(rows[name]):
                    key, tag = pair.split(":")
                    assertions.append(f"assert {name}[{at}].0 == {key}u64")
                    assertions.append(f"assert {name}[{at}].1 == {tag}u8")
            assertions.extend([
                "let effected: (Vec<(u64, u8)>, u64) = sort_effect(mut 0u64, 5u64)",
                f"assert effected.0.len() == {len(rows['effect'])}u64",
                f"assert effected.1 == {rows['effect-count'][0]}u64",
            ])
            for at, pair in enumerate(rows["effect"]):
                key, tag = pair.split(":")
                assertions.append(f"assert effected.0[{at}].0 == {key}u64")
                assertions.append(f"assert effected.0[{at}].1 == {tag}u8")

            test = port / "sort_local_test.blood"
            test.write_text("namespace baport\n\ntest \"local sort comparator\" {\n    " + "\n    ".join(assertions) + "\n}\n")
            self.check_and_native(root, port, test)

    def test_real_graham_scan_matches_rust(self):
        point = CHECKOUT / "src/geometry/point.rs"
        graham = CHECKOUT / "src/geometry/graham_scan.rs"
        if not point.exists() or not graham.exists():
            self.skipTest("TheAlgorithms checkout unavailable")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            wrapper = f'''
mod geometry {{
    pub mod point {{
        include!("{point.as_posix()}");
    }}
    pub use point::Point;
    pub mod graham_scan {{
        include!("{graham.as_posix()}");
    }}
}}
pub use geometry::graham_scan::graham_scan;
pub use geometry::Point;
'''
            source = root / "graham.rs"
            source.write_text(wrapper)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["graham_scan"]["todo"])

            cases = [
                [],
                [(0.0, 0.0)],
                [(0.0, 0.0), (1.0, 0.0)],
                [(1.0, 1.0), (2.0, 1.0), (1.5, 2.0)],
                [(1.0, 1.0), (2.0, 1.0), (2.0, 2.0), (1.0, 2.0), (1.5, 1.5), (1.2, 1.3)],
                [(0.0, 0.0), (0.0, 0.0), (0.0, 0.0)],
                [(1.0, 0.0), (2.0, 0.0), (3.0, 0.0)],
                [(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0), (2.0, 1.0), (3.0, 1.5)],
            ]
            main_cases = ",\n".join(
                "        vec![" + ", ".join(f"Point::new({x!r}, {y!r})" for x, y in case) + "]"
                for case in cases
            )
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(wrapper + '''
fn main() {
    let cases = vec![
''' + main_cases + '''
    ];
    for (index, case) in cases.into_iter().enumerate() {
        let out = graham_scan(case);
        print!("case{index}");
        for point in out { print!(" {:.17}/{:.17}", point.x, point.y); }
        println!();
    }
}
''')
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
                rows[parts[0]] = parts[1:]

            assertions = []
            for index, case in enumerate(cases):
                values = "[" + ", ".join(f"Point {{ x: {x}f64, y: {y}f64 }}" for x, y in case) + "]"
                assertions.append(f"let out{index}: Vec<Point> = graham_scan({values})")
                expected = rows[f"case{index}"]
                assertions.append(f"assert out{index}.len() == {len(expected)}u64")
                for at, pair in enumerate(expected):
                    x, y = pair.split("/")
                    assertions.append(f"assert out{index}[{at}].x == {x}f64")
                    assertions.append(f"assert out{index}[{at}].y == {y}f64")
            test = port / "graham_test.blood"
            body = "\n    ".join(assertions)
            if "BaFfi" in items["graham_scan"]["needs"]:
                body = "provide { BaFfi } {\n        " + body + "\n    }"
            test.write_text('namespace baport\n\ntest "real graham scan" {\n    ' + body + "\n}\n")
            self.check_and_native(root, port, test)


if __name__ == "__main__":
    unittest.main()
