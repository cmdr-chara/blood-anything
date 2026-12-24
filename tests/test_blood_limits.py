import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path


@unittest.skipUnless(shutil.which("blood"), "requires Blood")
class BloodLimits(unittest.TestCase):
    def test_blanket_trait_impl_is_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "package.blood").write_text(
                'Package {\n    name: "bloodlimit"\n    version: "0.1.0"\n}\n'
            )
            (root / "main.blood").write_text(
                """namespace bloodlimit

pub trait CastInto<T: Copy> {
    fn cast(arg0: Self) -> T
}
pub trait CastFrom<T: Copy> {
    fn cast_from(arg0: T) -> Self
}
impl CastInto<u32> for u32 {
    fn cast(x: u32) -> u32 { x }
}
impl<T: Copy, U: Copy + CastInto<T>> CastFrom<U> for T {
    fn cast_from(x: U) -> T { CastInto<T>.cast(x) }
}
"""
            )
            result = subprocess.run(
                ["blood", "check"], cwd=root, capture_output=True, text=True
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("blanket_impl", result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
