import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

BA = Path(__file__).parent.parent
ITERWIT = Path("/tmp/iterwit")


def translate_iterwit(out):
    env = dict(os.environ)
    env["PATH"] = str(Path.home() / ".local" / "ba-tools-023") + ":" + env.get("PATH", "")
    result = subprocess.run(
        ["python3", str(BA / "skills" / "blood-anything" / "scripts" / "ba.py"),
         "translate", "--rustc", str(ITERWIT / "Cargo.toml"), str(out)],
        capture_output=True, text=True, env=env, cwd=BA,
    )
    return result


class AffineSingleUseTest(unittest.TestCase):
    """The affine single-use proof must drop the legacy Copy fallback only
    for the demonstrated single-move shape; borrow-only, capture and loop
    uses of the receiver keep the Copy bound."""

    @classmethod
    def setUpClass(cls):
        if not ITERWIT.exists():
            raise unittest.SkipTest("iterwit fixture crate missing")
        cls.out = Path(tempfile.mkdtemp(prefix="affine")) / "out"
        cls.result = translate_iterwit(cls.out)
        cls.port = (cls.out / "port.blood").read_text()

    def test_positive_control_drops_copy(self):
        # mm_pos_control is verbatim the position_minmax body: the receiver
        # is consumed exactly once by the enumerate constructor.
        line = next(l for l in self.port.split("\n") if l.startswith("pub fn mm_pos_control<"))
        self.assertNotIn("Copy", line)
        self.assertIn("move this", line)

    def test_position_minmax_drops_copy(self):
        line = next(l for l in self.port.split("\n") if l.startswith("pub fn position_minmax<"))
        self.assertNotIn("Copy", line)

    def test_borrow_use_keeps_copy(self):
        line = next(l for l in self.port.split("\n") if l.startswith("pub fn mm_neg_borrow<"))
        self.assertIn("Copy", line)

    def test_closure_capture_keeps_copy(self):
        line = next(l for l in self.port.split("\n") if l.startswith("pub fn mm_neg_capture<"))
        self.assertIn("Copy", line)

    def test_wildcard_match_use_keeps_copy(self):
        # A match with a wildcard arm never moves the scrutinee (MIR shows
        # only the drop): a parameter used only that way is not consumed,
        # so the proof must refuse and the Copy bound stays.
        line = next(l for l in self.port.split("\n") if l.startswith("pub fn mm_neg_wildcard<"))
        self.assertIn("Copy", line)


if __name__ == "__main__":
    unittest.main()
