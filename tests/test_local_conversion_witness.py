import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


SOURCE = r"""
pub trait Output {
    type Item: Copy;
}
pub trait Convert<A> {
    fn convert(value: A) -> Self;
}
#[derive(Copy, Clone)]
pub struct Target;
impl Output for Target {
    type Item = u8;
}
impl Convert<i32> for u8 {
    fn convert(value: i32) -> Self {
        assert!(value != -999);
        if value < 0 {
            0
        } else if value > 255 {
            255
        } else {
            value as u8
        }
    }
}
pub fn transfer<D, A>(src: &mut [A], dst: &mut [D::Item], replace: A)
where
    D: Output + Copy,
    D::Item: Convert<A>,
    A: Copy,
{
    for (a, b) in src.iter_mut().zip(dst.iter_mut()) {
        let item = D::Item::convert(*a);
        *b = item;
        *a = replace;
    }
}
pub fn run(src: &mut [i32], dst: &mut [u8], replace: i32) {
    transfer::<Target, i32>(src, dst, replace);
}
pub fn conflicting<D, A, B>(a: A, b: B) -> (D::Item, D::Item)
where
    D: Output + Copy,
    D::Item: Convert<A> + Convert<B>,
    A: Copy,
    B: Copy,
{
    (D::Item::convert(a), D::Item::convert(b))
}
"""

ORACLE = r"""
fn main() {
    for (n, m) in [(5, 5), (2, 4), (4, 2), (0, 3), (3, 0)] {
        let mut src = [-7, 0, 42, 255, 256];
        let mut dst = [100; 5];
        run(&mut src[..n], &mut dst[..m], -11);
        println!("{} {} [{:?}, {:?}]", n, m, src, dst);
    }
    let mut src = [9, -999];
    let mut dst = [0, 0];
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run(&mut src, &mut dst, -11);
    }));
    assert!(result.is_err());
    assert_eq!(src, [-11, -999]);
    assert_eq!(dst, [9, 0]);
}
"""

WITNESS = """
namespace baport
impl BaTrait_Convert<i32> for u8 {
    fn convert_A(move x: i32) -> Self { u8_convert(x) }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ConversionWitness(unittest.TestCase):
    def test_zip_copy_conversion(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            source.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"] + report["instances"]}
            for name in ("transfer", "transfer__Target_i32", "u8_convert", "run"):
                self.assertIsNone(todos[name], name)
            self.assertEqual(todos["conflicting"], "propagated trait requirement not writable in signature")

            (root / "oracle.rs").write_text(SOURCE + ORACLE)
            subprocess.run(["rustc", "--edition=2021", "oracle.rs"], cwd=root, check=True)
            rust = subprocess.run(
                [root / "oracle"], cwd=root, check=True, capture_output=True, text=True,
            )
            samples = rust.stdout.splitlines()
            self.assertEqual(len(samples), 5)
            calls = ("transfer<u8, Target, i32>", "transfer__Target_i32", "run")
            with (port / "conversion_test.blood").open("w") as out:
                out.write(WITNESS)
                out.write('test "converted" {\n')
                for sample in samples:
                    n, m, arrays = sample.split(maxsplit=2)
                    src, dst = json.loads(arrays)
                    for index, call in enumerate(calls):
                        tag = f"{n}_{m}_{index}"
                        out.write(f"    let a{tag}: [i32; 5] = [-7, 0, 42, 255, 256]\n")
                        out.write(f"    let b{tag}: [u8; 5] = [100, 100, 100, 100, 100]\n")
                        out.write(f"    {call}(mut a{tag}[0..{n}], mut b{tag}[0..{m}], -11i32)\n")
                        for i, (a, b) in enumerate(zip(src, dst)):
                            out.write(f"    assert a{tag}[{i}] == {a}i32 && b{tag}[{i}] == {b}u8\n")
                out.write("}\n")
                for index, call in enumerate(calls):
                    out.write(f'test "fails{index}" {{\n')
                    out.write("    let a: [i32; 2] = [9, -999]\n    let b: [u8; 2] = [0, 0]\n")
                    out.write(f"    {call}(mut a[..], mut b[..], -11i32)\n}}\n")

            for case in ("converted", "fails0", "fails1", "fails2"):
                result = subprocess.run(
                    ["blood", "test", case, "--engine", "native", "--db", root / "db"],
                    cwd=port, env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
                    capture_output=True, text=True,
                )
                output = result.stdout + result.stderr
                if case == "converted":
                    self.assertEqual(result.returncode, 0, output)
                    self.assertIn("executed=1 passed=1 failed=0", output, output)
                else:
                    self.assertNotEqual(result.returncode, 0, output)
                    self.assertIn("executed=1 passed=0 failed=1", output, output)
                    self.assertIn("blood trap: assertion_failed in baport:baport.u8_convert", output, output)
