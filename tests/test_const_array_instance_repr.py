import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest


PROBE = r'''
pub fn local_repeat<const N: usize>(x: u32) -> u32 {
    let mut sums = [0u32; N];
    sums[0] = x;
    sums[0]
}

pub fn call3(x: u32) -> u32 {
    local_repeat::<3>(x)
}

pub struct Holder<const N: usize> {
    pub data: [u32; N],
}

impl<const N: usize> Default for Holder<N> {
    fn default() -> Self {
        Self { data: [0u32; N] }
    }
}

pub fn default3() -> Holder<3> {
    Holder::<3>::default()
}

pub fn replace3() -> Holder<3> {
    let mut h = Holder::<3>::default();
    h.data = [1u32; 3];
    h
}

pub fn holder_first(h: Holder<3>) -> u32 {
    h.data[0]
}
'''

ORACLE = PROBE + r'''
fn main() {
    println!("call={}", call3(9));
    println!("direct={}", local_repeat::<3>(11));
    println!("default={}", holder_first(default3()));
    println!("replace={}", holder_first(replace3()));
}
'''


def blood_env():
    env = dict(os.environ)
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
    return env


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup"), "blood/rustup missing")
class ConstArrayInstanceRepresentation(unittest.TestCase):
    def test_instance_arrays_and_shared_vec_fields(self):
        root = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root, True)
        crate = root / "crate"
        (crate / "src").mkdir(parents=True)
        (crate / "Cargo.toml").write_text(
            '[package]\nname = "constarray"\nversion = "0.1.0"\nedition = "2024"\n'
            '[lib]\npath = "src/lib.rs"\n'
        )
        (crate / "src/lib.rs").write_text(PROBE)
        oracle_src = root / "oracle.rs"
        oracle_src.write_text(ORACLE)
        built = subprocess.run(
            ["rustup", "run", "nightly-2026-10-01", "rustc", "--edition=2024",
             str(oracle_src), "-o", str(root / "oracle")],
            capture_output=True, text=True,
        )
        self.assertEqual(built.returncode, 0, built.stderr[-500:])
        oracle = subprocess.run([str(root / "oracle")], capture_output=True, text=True).stdout
        expected = dict(line.split("=") for line in oracle.strip().splitlines())
        self.assertEqual(expected, {
            "call": "9", "direct": "11", "default": "0", "replace": "1",
        })

        out = root / "out"
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        translated = subprocess.run(
            ["python3", "ba.py", "translate", str(crate / "Cargo.toml"), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True,
        )
        self.assertEqual(translated.returncode, 0, translated.stderr[-500:])
        report = json.loads((out / "translation.json").read_text())
        for item in report["functions"] + report["instances"]:
            self.assertIsNone(item.get("todo"), item["name"] + ": " + str(item.get("todo")))
        port = (out / "port.blood").read_text()
        instance = port.split("pub fn local_repeat__3", 1)[1].split("\npub fn", 1)[0]
        self.assertIn("let sums: [u32; 3]", instance)
        self.assertIn("[baElement", instance)
        self.assertNotIn("Vec.filled(3u64", instance)
        generic = port.split("pub fn local_repeat<N:", 1)[1].split("\npub fn", 1)[0]
        self.assertIn("let sums: Vec<u32>", generic)
        self.assertIn("Vec.filled(BaConst_usize.value<N>()", generic)
        self.assertIn("}).to_vec() }", port)

        checked = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", str(root / "check-db")],
            cwd=out, capture_output=True, text=True, env=blood_env(),
        )
        self.assertEqual(checked.returncode, 0, checked.stderr[-500:])
        self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])
        (out / "const_array_test.blood").write_text(
            f'''
namespace baport
test "const-generic array instances" {{
    assert call3(9u32) == {expected["call"]}u32
    assert local_repeat__3(11u32) == {expected["direct"]}u32
    assert local_repeat<BaConst_usize_3>(11u32) == {expected["direct"]}u32
    assert holder_first(default3()) == {expected["default"]}u32
    assert holder_first(replace3()) == {expected["replace"]}u32
}}
'''
        )
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", str(root / "test-db"), "const_array_test.blood"],
            cwd=out, capture_output=True, text=True, env=blood_env(),
        )
        self.assertEqual(run.returncode, 0, run.stdout[-300:] + run.stderr[-500:])
        self.assertIn("passed=1", run.stdout)


if __name__ == "__main__":
    unittest.main()
