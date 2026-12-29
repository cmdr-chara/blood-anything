"""write_usize follows the target pointer width — rustc's data layout, never
a guessed constant — and the byte decomposition preserves order and length
exactly as core's to_ne_bytes defaults. A probe hasher observes both in one
write call; high-byte values distinguish 8/16/32/64-bit decompositions."""
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

LIB = '''
use std::hash::{Hash, Hasher};
pub struct ProbeHasher { pub acc: u64 }
impl Hasher for ProbeHasher {
    fn finish(&self) -> u64 { self.acc }
    fn write(&mut self, bytes: &[u8]) {
        self.acc = self.acc.wrapping_mul(256).wrapping_add(bytes.len() as u64);
        for (i, b) in bytes.iter().enumerate() {
            self.acc = self.acc.wrapping_mul(256).wrapping_add((*b as u64).wrapping_add(i as u64));
        }
    }
}
pub fn hash_usize(x: usize) -> u64 {
    let mut h = ProbeHasher { acc: 1 };
    x.hash(&mut h);
    h.finish()
}
pub fn hash_u64(x: u64) -> u64 {
    let mut h = ProbeHasher { acc: 1 };
    x.hash(&mut h);
    h.finish()
}
'''


@unittest.skipUnless(shutil.which("cargo"), "cargo required")
class HasherWidths(unittest.TestCase):
    def test_usize_and_u64_bit_exact(self):
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        crate = tmp / "c"
        (crate / "src").mkdir(parents=True)
        (crate / "src/lib.rs").write_text(LIB)
        (crate / "Cargo.toml").write_text(
            '[package]\nname = "c"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        (crate / "src/bin").mkdir()
        (crate / "src/bin/oracle.rs").write_text(
            'include!("../lib.rs");\nfn main() {\n'
            "    for x in [0usize, 1, 255, 256, 0x0100000000000000, usize::MAX] {\n"
            '        println!("u{}:{}", x, hash_usize(x));\n'
            "    }\n"
            "    for x in [0u64, 1, 0x0100000000000000, u64::MAX] {\n"
            '        println!("w{}:{}", x, hash_u64(x));\n'
            "    }\n}\n"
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
        self.assertTrue((out / "translation.json").exists())
        lines = []
        for row in orc.stdout.strip().splitlines():
            tag, rest = row[0], row[1:]
            x, v = rest.split(":")
            fn = "hash_usize" if tag == "u" else "hash_u64"
            lines.append(f"    assert {fn}({x}u64) == {v}u64")
        work = tmp / "work"
        work.mkdir()
        shutil.copy(out / "package.blood", work / "package.blood")
        text = (out / "port.blood").read_text()
        self.assertIn("impl BaTrait_std_hash_Hasher for ProbeHasher", text)
        (work / "port.blood").write_text(
            text + '\ntest "probe" {\n' + "\n".join(lines) + "\n}\n"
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
