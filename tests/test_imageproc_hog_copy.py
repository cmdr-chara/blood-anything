"""Direct Rust/Blood comparison for imageproc hog::copy."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, TOOLCHAIN, installed


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocHogCopy(unittest.TestCase):
    def test_generic_clone_from_slice_semantics_match_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        hog = (checkout / "src/hog.rs").read_text()
        start = hog.index("fn copy<T: Copy>")
        end = hog.index("\n}\n", start) + 3
        body = hog[start:end].strip()
        self.assertIn("clone_from_slice", body)

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["copy"]["todo"], items["copy"]["todo"])

            oracle = root / "oracle.rs"
            oracle.write_text(body + r'''

#[derive(Copy)]
struct Odd(u64);
impl Clone for Odd {
    fn clone(&self) -> Self { Odd(self.0 + 100) }
    fn clone_from(&mut self, other: &Self) { self.0 += other.0; }
}

fn main() {
    let mut floats = [0f32; 2];
    copy(&[1.5f32, 2.5, 3.5], &mut floats);
    println!("floats={:?}", floats);
    let mut ints = [0u16; 3];
    copy(&[7u16, 8, 9, 10], &mut ints);
    println!("ints={:?}", ints);
    let mut odd = [Odd(3), Odd(5)];
    copy(&[Odd(11), Odd(7), Odd(99)], &mut odd);
    println!("odd0={}", odd[0].0);
    println!("odd1={}", odd[1].0);
}
''')
            compile_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", oracle, "-o", root / "oracle-bin"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compile_run.returncode, 0, compile_run.stdout + compile_run.stderr)
            rows = {}
            for line in subprocess.check_output([root / "oracle-bin"], text=True).splitlines():
                name, value = line.split("=", 1)
                rows[name] = value.strip()

            floats = rows["floats"].strip("[]").split(", ")
            ints = rows["ints"].strip("[]").split(", ")
            test = f'''namespace baport

@derive(Copy)
pub struct Odd {{ n: u64 }}
impl BaTrait_std_clone_Clone for Odd {{
    fn clone_op(x: Self) -> Self {{ Odd {{ n: x.n + 100u64 }} }}
    fn clone_from(mut x: Self, y: Self) -> () {{ x.n += y.n }}
}}

test "hog copy preserves generic clone_from semantics" {{
    let floats = [0f32, 0f32]
    copy<f32>([1.5, 2.5, 3.5], mut floats)
    assert floats == [{floats[0]}, {floats[1]}]
    let ints = [0u16, 0u16, 0u16]
    copy<u16>([7u16, 8u16, 9u16, 10u16], mut ints)
    assert ints == [{ints[0]}u16, {ints[1]}u16, {ints[2]}u16]
    let odd = [Odd {{ n: 3u64 }}, Odd {{ n: 5u64 }}]
    copy<Odd>([Odd {{ n: 11u64 }}, Odd {{ n: 7u64 }}, Odd {{ n: 99u64 }}], mut odd)
    assert odd[0].n == {rows['odd0']}u64
    assert odd[1].n == {rows['odd1']}u64
}}
'''
            (port / "hog_copy_test.blood").write_text(test)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "hog_copy_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output)
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
