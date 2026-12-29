"""User-written Hasher implementations independent of the std DefaultHasher:
the concrete witness forwards each declared trait method to the translated
user body, with signatures read back from the use-generated declaration."""
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

REAL = pathlib.Path(
    os.environ.get("BA_ALGORITHMS_CHECKOUT", "clones/Rust")
) / "src/data_structures/probabilistic/bloom_filter.rs"



EXTRA_TWO = """
pub struct XorHasher { pub acc: u64 }
impl Hasher for XorHasher {
    fn finish(&self) -> u64 { self.acc }
    fn write(&mut self, bytes: &[u8]) { for b in bytes { self.acc = self.acc.wrapping_mul(31).wrapping_add(*b as u64); } }
}
pub fn hash_with_xor(x: u32) -> u64 { let mut h = XorHasher { acc: 7 }; x.hash(&mut h); h.finish() }
"""

EXTRA = """
pub struct AddHasher {
    pub sum: u64,
}
impl Hasher for AddHasher {
    fn finish(&self) -> u64 { self.sum }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes { self.sum = self.sum.wrapping_add(*b as u64); }
    }
    fn write_u8(&mut self, x: u8) { self.sum = self.sum.wrapping_add(x as u64); }
    fn write_u32(&mut self, x: u32) { self.sum = self.sum.wrapping_add(x as u64); }
}
pub fn hash_with_add(x: u32) -> u64 {
    let mut h = AddHasher { sum: 0 };
    x.hash(&mut h);
    h.finish()
}
"""


@unittest.skipUnless(
    shutil.which("cargo") and REAL.exists(), "cargo and TheAlgorithms checkout required"
)
class HasherUserDefined(unittest.TestCase):
    def test_bit_exact_against_oracle(self):
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        crate = tmp / "c"
        (crate / "src").mkdir(parents=True)
        shutil.copy(REAL, crate / "src/bloom_filter.rs")
        with open(crate / "src/bloom_filter.rs", "a") as f:
            f.write(EXTRA)
            f.write(EXTRA_TWO)
        (crate / "src/lib.rs").write_text("pub mod bloom_filter;\n")
        (crate / "Cargo.toml").write_text(
            '[package]\nname = "ch"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        (crate / "src/bin").mkdir()
        (crate / "src/bin/oracle.rs").write_text(
            'mod bf { include!("../bloom_filter.rs");\n}\n'
            "use bf::{hash_with_add, hash_with_xor};\n"
            "fn main() {\n"
            "    for x in [0u32, 1, 255, 256, 65536, u32::MAX] {\n"
            '        println!("{}:{}:{}", x, hash_with_add(x), hash_with_xor(x));\n'
            "    }\n"
            "}\n"
        )
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        out = tmp / "out"
        subprocess.run(
            ["python3", "ba.py", "translate", str(crate / "Cargo.toml"), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True,
        )
        orc = subprocess.run(
            ["cargo", "run", "--quiet", "--release", "--bin", "oracle"],
            cwd=crate, capture_output=True, text=True,
        )
        self.assertEqual(orc.returncode, 0, orc.stderr[-300:])
        lines = []
        for row in orc.stdout.strip().splitlines():
            x, v, w = row.split(":")
            lines.append(f"    assert hash_with_add({x}u32) == {v}u64")
            lines.append(f"    assert hash_with_xor({x}u32) == {w}u64")
        work = tmp / "work"
        work.mkdir()
        shutil.copy(out / "package.blood", work / "package.blood")
        text = (out / "port.blood").read_text()
        self.assertIn("impl BaTrait_std_hash_Hasher for AddHasher", text)
        # second witness: no write_u32 override — the pinned core default
        # (native-endian bytes through the user's write) must be emitted
        self.assertIn("impl BaTrait_std_hash_Hasher for XorHasher", text)
        (work / "port.blood").write_text(
            text + '\ntest "addhash" {\n' + "\n".join(lines) + "\n}\n"
        )
        env = dict(os.environ)
        env["BLOOD_NO_VERDICT_CACHE"] = "1"
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", str(work / "db"), "port.blood"],
            cwd=work, capture_output=True, text=True, env=env,
        )
        self.assertIn(
            "executed=1 passed=1", run.stdout, (run.stdout + run.stderr)[-400:]
        )


if __name__ == "__main__":
    unittest.main()
