"""Direct Rust/Blood comparison for imageproc suppress::local_maxima."""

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
IMAGEPROC = Path(os.environ.get("BA_IMAGEPROC_CHECKOUT", Path.home() / "repos/clones/imageproc"))

LOCAL_MAXIMA_SOURCE = '''pub fn local_maxima<T>(ts: &[T], radius: u32) -> Vec<T>
where
    T: Position + Score + Copy,
{
    let mut ordered_ts = ts.to_vec();
    ordered_ts.sort_by_key(|&c| (c.y(), c.x()));'''
CHUNK_SOURCE = '''let rows: Vec<(u32, &[T])> = ordered_ts
        .chunk_by(|a, b| a.y() == b.y())
        .map(|row| (row[0].y(), row))
        .collect();'''

WITNESS = '''
impl BaTrait_std_marker_Copy for Corner {
    fn copy_value(value: Self) -> Self { value }
}
impl BaTrait_std_marker_Freeze for Corner {}
impl BaTrait_std_clone_Clone for Corner {
    fn clone_from(mut arg0: Self, arg1: Self) -> () { arg0 = arg1 }
    fn clone_op(arg0: Self) -> Self { arg0 }
}
'''


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
        and (IMAGEPROC / "Cargo.toml").is_file()
    )


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and imageproc checkout")
class ImageprocLocalMaxima(unittest.TestCase):
    def test_local_maxima_matches_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        suppress = (checkout / "src/suppress.rs").read_text()
        self.assertIn(LOCAL_MAXIMA_SOURCE, suppress)
        self.assertIn(CHUNK_SOURCE, suppress)

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(
                items["suppress::local_maxima"]["todo"],
                items["suppress::local_maxima"]["todo"],
            )

            oracle_crate = root / "oracle"
            (oracle_crate / "src").mkdir(parents=True)
            (oracle_crate / "Cargo.toml").write_text(
                '[package]\nname="localmaxoracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'imageproc={{ path={json.dumps(str(checkout))}, default-features=false }}\n'
            )
            (oracle_crate / "src/main.rs").write_text(r'''
use imageproc::corners::Corner;
use imageproc::suppress::local_maxima;

fn corner(c: &Corner) -> String {
    format!(
        "Corner {{ x: {}u32, y: {}u32, score: f32.from_bits({}) }}",
        c.x, c.y, c.score.to_bits()
    )
}

fn corners(cs: &[Corner]) -> String {
    cs.iter().map(corner).collect::<Vec<_>>().join(", ")
}

fn main() {
    println!("namespace baport");
    println!("test \u{22}local maxima matches Rust\u{22} {{");
    let cases: Vec<(u32, Vec<Corner>)> = vec![
        (0, vec![]),
        (0, vec![Corner::new(1, 2, 3.0)]),
        (1, vec![
            Corner::new(0, 0, 1.0), Corner::new(1, 0, 2.0),
            Corner::new(4, 0, 3.0), Corner::new(2, 1, 4.0),
            Corner::new(5, 1, 2.0), Corner::new(8, 2, 5.0),
        ]),
        (2, vec![
            Corner::new(3, 0, 2.0), Corner::new(1, 0, 2.0),
            Corner::new(7, 1, 6.0), Corner::new(2, 1, 5.5),
            Corner::new(9, 2, 1.0), Corner::new(10, 2, 7.0),
            Corner::new(12, 2, 7.0),
        ]),
        (10, vec![
            Corner::new(0, 0, 1.0), Corner::new(30, 0, 2.0),
            Corner::new(4, 4, 3.0), Corner::new(40, 5, 1.0),
        ]),
        (1, vec![
            Corner::new(2, 5, 4.0), Corner::new(1, 2, 4.0),
            Corner::new(1, 5, 4.0), Corner::new(0, 2, 3.0),
            Corner::new(3, 2, 4.0), Corner::new(2, 2, 4.0),
        ]),
    ];
    for (case, (radius, input)) in cases.into_iter().enumerate() {
        let expected = local_maxima(&input, radius);
        println!("    let input{}: Vec<Corner> = [{}]", case, corners(&input));
        println!("    let got{} = local_maxima<Corner>(input{}, {}u32)", case, case, radius);
        println!("    assert got{}.len() == {}", case, expected.len());
        for (index, value) in expected.iter().enumerate() {
            println!("    assert corners__Corner_eq_derived(got{}[{}], {})", case, index, corner(value));
        }
    }
    println!("}}");
}
''')
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=oracle_crate,
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            test = oracle.stdout.replace("namespace baport\n", "namespace baport\n" + WITNESS, 1)
            (port / "local_maxima_test.blood").write_text(test)

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "local_maxima_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
