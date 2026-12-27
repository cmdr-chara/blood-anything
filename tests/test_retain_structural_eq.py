import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

SOURCE = r'''
#[derive(Clone, PartialEq)]
pub struct Point { pub x: f64, pub y: f64 }

pub fn retain_different(mut points: Vec<Point>, min: Point) -> Vec<Point> {
    points.retain(|p| p != &min);
    points
}

pub fn retain_effect(log: &mut u64, min: Point) -> (Vec<Point>, u64) {
    *log += 1;
    let mut points = ({ *log += 2; vec![
        Point { x: 0.0, y: 0.0 },
        Point { x: 1.0, y: 0.0 },
        Point { x: 2.0, y: 0.0 },
    ] });
    points.retain(|p| p != &min);
    *log += 4;
    (points, *log)
}

#[derive(Clone)]
pub struct Manual { pub x: u8 }
impl PartialEq for Manual {
    fn eq(&self, other: &Self) -> bool { self.x == other.x }
}
pub fn retain_manual(mut values: Vec<Manual>, x: Manual) -> Vec<Manual> {
    values.retain(|p| p != &x);
    values
}
'''

ORACLE_MAIN = r'''
fn show(name: &str, points: Vec<Point>) {
    print!("{name}");
    for p in points { print!(" {:.1}/{:.1}", p.x, p.y); }
    println!();
}
fn main() {
    let min = Point { x: 1.0, y: 0.0 };
    let input = vec![
        Point { x: 0.0, y: 0.0 },
        Point { x: 1.0, y: 0.0 },
        Point { x: 2.0, y: 0.0 },
        Point { x: 1.0, y: 0.0 },
        Point { x: 3.0, y: 0.0 },
    ];
    show("plain", retain_different(input, min.clone()));
    show("empty", retain_different(vec![min.clone(), min.clone()], min.clone()));
    let mut log = 0;
    let (out, count) = retain_effect(&mut log, min);
    show("effect", out);
    println!("effect-count {count}");
}
'''


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class RetainStructuralEq(unittest.TestCase):
    def test_retain_structural_equality_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "retain_structural.rs"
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
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["retain_different"]["todo"])
            self.assertIsNone(items["retain_effect"]["todo"])
            self.assertEqual(items["retain_manual"]["todo"], "Vec::retain predicate")

            def point(x, y):
                return f"Point {{ x: {x}f64, y: {y}f64 }}"
            input_values = "[" + ", ".join([
                point(0, 0), point(1, 0), point(2, 0), point(1, 0), point(3, 0)
            ]) + "]"
            assertions = [
                f"let out: Vec<Point> = retain_different({input_values}, {point(1, 0)})",
                f"assert out.len() == {len(rows['plain'])}u64",
            ]
            for at, pair in enumerate(rows["plain"]):
                x, y = pair.split("/")
                assertions.append(f"assert out[{at}].x == {x}f64")
                assertions.append(f"assert out[{at}].y == {y}f64")
            assertions.extend([
                f"assert retain_different([{point(1, 0)}, {point(1, 0)}], {point(1, 0)}).len() == 0u64",
                f"let effected: (Vec<Point>, u64) = retain_effect(mut 0u64, {point(1, 0)})",
                f"assert effected.0.len() == {len(rows['effect'])}u64",
                f"assert effected.1 == {rows['effect-count'][0]}u64",
            ])
            test = port / "retain_structural_test.blood"
            test.write_text(
                "namespace baport\n\ntest \"retain structural equality\" {\n    "
                + "\n    ".join(assertions)
                + "\n}\n"
            )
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
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", test.name],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            output = native.stdout + native.stderr
            self.assertIn("executed=1 passed=1 failed=0", output)
            self.assertIn("refused=0", output)


if __name__ == "__main__":
    unittest.main()
