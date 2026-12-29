import os
import pathlib
import subprocess
import sys
import tempfile
import unittest

BA = pathlib.Path(__file__).parent.parent
ITPOS = pathlib.Path("/tmp/itpos")


def installed():
    return pathlib.Path("/home/ubuntu/.local/ba-tools-023/blood").exists()


def blood_env():
    env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
    env["PATH"] = "/home/ubuntu/.local/ba-tools-023:" + env.get("PATH", "")
    return env


def translate(source, out):
    env = blood_env()
    result = subprocess.run(
        ["python3", str(BA / "skills" / "blood-anything" / "scripts" / "ba.py"),
         "translate", "--rustc", str(source), str(out)],
        capture_output=True, text=True, env=env, cwd=BA,
    )
    return out


class IterwitPositiveForwardingTest(unittest.TestCase):
    """On the isolated positive fixture (no collect_vec rows, no mm_*
    methods) every row of the unified Itertools trait has a monomorphic
    instance for CopyIt, so the forwarding witness is mandatory: the direct
    generic invocation, the specialization and the two-level caller chain
    must all check and match the Rust oracles natively. No conditional."""

    def test_direct_generic_specialization_and_callers(self):
        if not installed() or not (ITPOS / "Cargo.toml").exists():
            self.skipTest("requires blood and the isolated positive fixture")
        tmp = pathlib.Path(tempfile.mkdtemp(prefix="itpos"))
        out = translate(ITPOS / "Cargo.toml", tmp / "out")
        port = (out / "port.blood").read_text()
        self.assertIn("impl BaTrait_Itertools<u64> for CopyIt", port,
                      "forwarding witness must be emitted with complete coverage")
        port += """

pub fn pmm_direct(len: u32) -> i64 {
    pmm_generic<CopyIt>(CopyIt { pos: 0, len: len })
}

pub fn pmm_caller_one(len: u32) -> i64 {
    pmm_direct(len)
}

pub fn pmm_caller_two(len: u32) -> i64 {
    pmm_caller_one(len)
}

test "direct zero" {
    assert pmm_direct(0) == (0 - 1)
}
test "direct one" {
    assert pmm_direct(1) == 1000
}
test "direct three" {
    assert pmm_direct(3) == 1002
}
test "direct five" {
    assert pmm_direct(5) == 3002
}
test "direct six" {
    assert pmm_direct(6) == 3005
}
test "specialized five" {
    assert pmm_specialized(5) == 3002
}
test "caller two five" {
    assert pmm_caller_two(5) == 3002
}
"""
        (out / "port.blood").write_text(port)
        check = subprocess.run(
            ["blood", "check", "port.blood"], cwd=out, env=blood_env(), capture_output=True, text=True,
        )
        self.assertIn("ok", check.stdout + check.stderr, check.stdout + check.stderr)
        result = subprocess.run(
            ["blood", "--db", str(out / "blooddb"), "test", "--engine", "native", "port.blood"],
            cwd=out, env=blood_env(), capture_output=True, text=True,
        )
        self.assertIn("passed=7", result.stdout + result.stderr, result.stdout + result.stderr)
        self.assertIn("failed=0", result.stdout + result.stderr, result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
