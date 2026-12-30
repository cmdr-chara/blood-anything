import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


IMAGE = os.environ.get("BA_IMAGE_CHECKOUT")

SOURCE = r"""
use image::{GenericImageView, ImageBuffer, Luma, Pixel, Rgba};

pub fn blank<P: Pixel>(w: u32, h: u32) -> ImageBuffer<P, Vec<P::Subpixel>> {
    ImageBuffer::new(w, h)
}
pub fn narrow(w: u32, h: u32) -> ImageBuffer<Luma<u8>, Vec<u8>> { blank(w, h) }
pub fn wide(w: u32, h: u32) -> ImageBuffer<Rgba<u16>, Vec<u16>> { blank(w, h) }

pub fn like<I: GenericImageView>(i: &I)
    -> ImageBuffer<I::Pixel, Vec<<I::Pixel as Pixel>::Subpixel>>
{
    ImageBuffer::new(i.width(), i.height())
}
"""

ORACLE = r"""
use probe::{like, narrow, wide};

fn main() {
    for (w, h) in [(0, 7), (5, 0), (1, 1), (3, 2)] {
        let a = narrow(w, h);
        let b = wide(w, h);
        assert_eq!(like(&a), a);
        assert_eq!(like(&b), b);
        println!("{w} {h} {:?} {:?}", a.as_raw(), b.as_raw());
    }
    assert!(std::panic::catch_unwind(|| wide(u32::MAX, u32::MAX)).is_err());
}
"""


def adapter(pixel, scalar, count):
    # Supply the dependency's public trait contracts to the generic tests.
    # Specializations use the concrete Rust impls from dependency MIR.
    return f"""
impl BaTrait_image_Pixel<{scalar}> for {pixel} {{
    fn CHANNEL_COUNT() -> u8 {{ {count}u8 }}
    fn subpixel_zero() -> {scalar} {{ 0{scalar} }}
}}
impl BaTrait_image_GenericImageView<{pixel}> for Ext_image__ImageBuffer<{pixel}, Vec<{scalar}>> {{
    fn width(arg0: Self) -> u32 {{ arg0.width }}
    fn height(arg0: Self) -> u32 {{ arg0.height }}
    fn pixel_CHANNEL_COUNT() -> u8 {{ {count}u8 }}
}}
"""


@unittest.skipUnless(IMAGE and installed(), "requires BA_IMAGE_CHECKOUT and the pinned tools")
class ProjectedConstructor(unittest.TestCase):
    def test_external_constructor(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            (root / "src").mkdir()
            manifest = root / "Cargo.toml"
            manifest.write_text(
                '[package]\nname="probe"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nimage={{path={json.dumps(IMAGE)}, default-features=false}}\n'
            )
            (root / "src/lib.rs").write_text(SOURCE)
            result = subprocess.run([*CLI, manifest, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["blocked"], 0, report["functions"])
            subprocess.run(["blood", "check", "--json", "--all-errors"], cwd=port,
                           check=True, stdout=subprocess.DEVNULL)
            (root / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.run(["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                                    cwd=root, text=True, capture_output=True)
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            code = "namespace baport\n"
            for name, scalar, count, caller in [
                ("Luma", "u8", 1, "narrow"), ("Rgba", "u16", 4, "wide")
            ]:
                pixel = f"Ext_image__{name}<{scalar}>"
                code += adapter(pixel, scalar, count)
                for row in oracle.stdout.splitlines():
                    w, h, values = row.split(" ", 2)
                    left, right = values.split("] ")
                    data = json.loads(left + "]" if count == 1 else right)
                    code += f"""
test "{name} {w} x {h}" {{
    let a = blank<{scalar}, {pixel}>({w}u32, {h}u32)
    let b = blank__image__{name}_{scalar}_({w}u32, {h}u32)
    let c = {caller}({w}u32, {h}u32)
    let d = like<{pixel}, Ext_image__ImageBuffer<{pixel}, Vec<{scalar}>>, {scalar}>(c)
"""
                    for item in "abcd":
                        code += f"    assert {item}.width == {w}u32 && {item}.height == {h}u32\n"
                        code += f"    assert {item}.data.len() == {len(data)}u64\n"
                        for index, value in enumerate(data):
                            code += f"    assert {item}.data[{index}] == {value}{scalar}\n"
                    code += "}\n"
            tests = port / "probe_test.blood"
            tests.write_text(code)
            self.native(port, 8, 0)
            tests.write_text('''namespace baport
test "checked length" { let result = wide(4294967295u32, 4294967295u32) }
''')
            self.native(port, 0, 1)

    def native(self, port, passed, failed):
        result = subprocess.run(
            ["blood", "test", "--engine", "native"], cwd=port, text=True,
            env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True,
        )
        output = result.stdout + result.stderr
        self.assertIn(f"executed={passed + failed} passed={passed} failed={failed} "
                      "skipped=0 refused=0", output, output[:1500])
        self.assertEqual(result.returncode == 0, failed == 0, output)
