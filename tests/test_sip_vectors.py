"""Bit-exact SipHash-1-3 vectors for the blood hashing support library.

The vectors are produced by Rust's std DefaultHasher (keys zero) through
a cargo oracle; the blood implementation must reproduce them exactly,
including tail buffering across the eight-byte boundary, split writes,
native-endian integer writes and the str trailing 0xff.
"""
import pathlib
import shutil
import subprocess
import tempfile
import unittest

SOURCE = pathlib.Path(__file__).parent / "sip_vectors.blood"


@unittest.skipUnless(shutil.which("blood"), "blood missing")
class SipVectors(unittest.TestCase):
    def test_vectors_bit_exact(self):
        tmp = pathlib.Path(tempfile.mkdtemp())
        try:
            (tmp / "package.blood").write_text(
                'Package {\n    name: "siptest"\n    version: "0.1.0"\n    toolchain: "0.0.23"\n}\n'
            )
            shutil.copy(SOURCE, tmp / "sip.blood")
            env = dict(__import__("os").environ, BLOOD_NO_VERDICT_CACHE="1")
            result = subprocess.run(
                ["blood", "test", "--db", str(tmp / "db"), "sip.blood"],
                cwd=tmp, capture_output=True, text=True, env=env, timeout=120,
            )
            tail = result.stdout + result.stderr
            self.assertIn("passed=1", tail, tail[-600:])
            self.assertIn("failed=0", tail, tail[-600:])
        finally:
            shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    unittest.main()
