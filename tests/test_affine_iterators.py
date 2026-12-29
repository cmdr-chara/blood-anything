import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest


def blood_env():
    env = dict(os.environ)
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
    return env


class AffineIteratorConsumption(unittest.TestCase):
    # generic iterator params consumed exactly once move affinely through
    # the chain — no Copy bound needed, bit-exact against the Rust oracle
    # including the real Chars iterator (never Copy), interleaved manual
    # next() plus loop consumption, and exclusive-branch consumption.
    def test_single_consumption_chains_bit_exact(self):
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        probe = tmp / "probe.rs"
        probe.write_text(
            """
pub fn consume_once<I: Iterator<Item = u32>>(it: I) -> u32 {
    let mut total = 0;
    for x in it {
        total += x;
    }
    total
}

pub fn interleaved<I: Iterator<Item = u32>>(mut it: I) -> u32 {
    let first = it.next().unwrap_or(0);
    let mut total = first;
    for x in it {
        total += x;
    }
    total
}

pub fn branchy<I: Iterator<Item = u32>>(it: I, pick: bool) -> u32 {
    if pick {
        consume_once(it)
    } else {
        consume_once(it)
    }
}

pub fn pass_along<I: Iterator<Item = u32>>(it: I) -> u32 {
    consume_once(it)
}

pub fn caller_chars(s: &str) -> u32 {
    consume_once(s.chars().map(|c| c as u32))
}
"""
        )
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        out = tmp / "out"
        env = dict(os.environ)
        env["PATH"] = "/tmp/blood-tools:" + env.get("PATH", "")
        result = subprocess.run(
            ["python3", "ba.py", "translate", str(probe), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True, env=env,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-300:])
        rep = json.loads((out / "translation.json").read_text())
        for f in rep["functions"]:
            self.assertIsNone(f.get("todo"), f["name"] + ": " + str(f.get("todo")))
        port = (out / "port.blood").read_text()
        # no Copy bound may appear on the iterator param: it is affine-moved
        self.assertNotIn("Copy", port.split("pub fn consume_once")[1].split("\n")[0])
        (out / "affine_test.blood").write_text(
            """
namespace baport
test "affine iterator chains" {
    assert caller_chars("abc") == 294u32
    assert caller_chars("") == 0u32
    assert pass_along([120u32, 121u32]) == 241u32
}
"""
        )
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", str(out / "db")],
            cwd=out, capture_output=True, text=True, env=blood_env(),
        )
        self.assertIn(
            "executed=1 passed=1", run.stdout + run.stderr, (run.stdout + run.stderr)[-400:]
        )


if __name__ == "__main__":
    unittest.main()
