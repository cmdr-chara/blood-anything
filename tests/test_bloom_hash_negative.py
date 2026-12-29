"""Negative witness tests: user Hash implementations outside the pinned
supported surface must be conservatively refused, never silently wrong."""
import pathlib
import shutil
import subprocess
import tempfile
import unittest

REAL = pathlib.Path("/tmp/ba-clones/Rust/src/data_structures/probabilistic/bloom_filter.rs")


def blood_env():
    import os
    env = dict(os.environ)
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
    return env


IMPL_U16 = """
pub struct Trio {
    pub a: u32,
    pub b: u16,
}
impl Hash for Trio {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_u16(self.b);
        state.write_u32(self.a);
    }
}
pub fn insert_trio(f: &mut BasicBloomFilter<16>, a: u32, b: u16) {
    BloomFilter::insert(f, Trio { a, b });
}
"""


class HashNegative(unittest.TestCase):
    def check_refusal(self, impl_source, needle):
        tmp = pathlib.Path(tempfile.mkdtemp())
        crate = tmp / "c"
        (crate / "src").mkdir(parents=True)
        shutil.copy(REAL, crate / "src/bloom_filter.rs")
        with open(crate / "src/bloom_filter.rs", "a") as extra:
            extra.write(impl_source)
        (crate / "src/lib.rs").write_text("pub mod bloom_filter;\n")
        (crate / "Cargo.toml").write_text(
            '[package]\nname = "chneg"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        out = tmp / "out"
        subprocess.run(
            ["python3", "ba.py", "translate", str(crate / "Cargo.toml"), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True,
        )
        text = (out / "port.blood").read_text()
        work = tmp / "work"
        work.mkdir()
        shutil.copy(out / "package.blood", work / "package.blood")
        (work / "port.blood").write_text(text + '\ntest "neg" {\n}\n')
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", str(work / "db"), "port.blood"],
            cwd=work, capture_output=True, text=True, env=blood_env(),
        )
        combined = run.stdout + run.stderr
        shutil.rmtree(tmp, ignore_errors=True)
        self.assertTrue(
            needle in combined,
            f"expected refusal containing {needle!r}, got: {combined[-400:]}",
        )

    @unittest.skipUnless(shutil.which("blood") and REAL.exists(), "blood and TheAlgorithms checkout required")
    def test_write_u16_refused(self):
        # write_u16 has no bit-exact helper in the pinned set: the witness
        # impl cannot carry the method, so the checker must refuse it
        self.check_refusal(IMPL_U16, "missing required method")


if __name__ == "__main__":
    unittest.main()
