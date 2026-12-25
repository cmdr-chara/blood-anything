import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]


def translate(source_text, root, *flags):
    src = Path(root) / "probe.rs"
    src.write_text(source_text)
    out = Path(root) / "out"
    subprocess.run([*CLI, str(src), str(out), *flags], cwd=ROOT, check=True, capture_output=True)
    report = json.loads((out / "translation.json").read_text())
    return report, {f["name"]: f for f in report["functions"]}, out


# Literal copy of the serde_core impossible.rs / serde_json ser.rs shape: an
# empty enum Void, a struct Impossible carrying it, and serializer methods
# whose compound-key bodies are constant errors. Rust can never construct the
# Ok value, so the Blood fail-only shape is exact.
IMPOSSIBLE = '''
pub struct Error;
impl Error {
    pub fn key_must_be_a_string() -> Error { Error }
}
enum Void {}
pub struct Impossible<Ok, Err> {
    void: Void,
    ok: std::marker::PhantomData<Ok>,
    error: std::marker::PhantomData<Err>,
}
pub struct KeySer;
impl KeySer {
    pub fn serialize_seq(self, _len: Option<usize>) -> Result<Impossible<(), Error>, Error> {
        Err(Error::key_must_be_a_string())
    }
    pub fn serialize_map(self, _len: Option<usize>) -> Result<Impossible<(), Error>, Error> {
        Err(Error::key_must_be_a_string())
    }
}
pub fn probe(len: u64) -> u64 {
    match (KeySer).serialize_map(Some(len as usize)) {
        Ok(_) => 0,
        Err(_) => len,
    }
}
'''

# An enum whose variants each carry an uninhabited field is itself
# uninhabited; tuples with an uninhabited element too.
NESTED = '''
enum Void {}
pub enum Never2 { A(Void), B(u8, Void) }
pub struct Box2 { pub v: (u8, Never2) }
pub fn takes() -> u64 { 7 }
pub fn probe(x: u64) -> u64 { x + takes() }
'''


class TestUninhabited(unittest.TestCase):
    def test_constant_error_bodies_over_uninhabited_ok(self):
        with tempfile.TemporaryDirectory() as tmp:
            report, byname, out = translate(IMPOSSIBLE, tmp)
            for name in ("serialize_seq", "serialize_map", "probe"):
                hit = [n for n in byname if n.endswith(name)]
                self.assertTrue(hit, f"{name} missing")
                for h in hit:
                    self.assertIsNone(byname[h].get("todo"), f"{h}: {byname[h].get('todo')}")
            port = (out / "port.blood").read_text()
            self.assertIn("fails", port)
            # probe picks the error arm, returning its input unchanged
            test_src = (out / "port.blood").read_text() + (
                '\ntest "uninhabited constant errors" {\n'
                "    assert probe(41) == 41\n"
                "    assert probe(0) == 0\n"
                "}\n"
            )
            (out / "zz_test.blood").write_text(test_src.split("test \"uninhabited")[0] if False else "")
            probe_file = out / "probe_test.blood"
            probe_file.write_text(
                'namespace baport\n\ntest "uninhabited constant errors" {\n'
                "    assert probe(41) == 41\n"
                "    assert probe(0) == 0\n"
                "}\n"
            )
            run = subprocess.run(
                ["blood", "test"], cwd=out, capture_output=True, text=True,
            )
            self.assertIn("failed=0", run.stdout + run.stderr, run.stdout[-400:] + run.stderr[-400:])

    def test_nested_uninhabited_shapes_translate(self):
        with tempfile.TemporaryDirectory() as tmp:
            _, byname, _ = translate(NESTED, tmp)
            probe = byname.get("probe")
            self.assertIsNotNone(probe)
            self.assertIsNone(probe.get("todo"), probe.get("todo"))


if __name__ == "__main__":
    unittest.main()
