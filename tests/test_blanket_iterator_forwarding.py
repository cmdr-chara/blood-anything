"""Blanket extension-trait forwarding through iterator adapters.

A local extension trait with a single blanket impl over every Iterator
(the itertools pattern) holds of a type exactly when Iterator does.
The witness is forwarded structurally: `Map<I, F>: Trait` reduces to
the structural Iterator proof, and param-self callers prove the trait
through their own Iterator bound.
"""
import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SKILL = Path(__file__).resolve().parent.parent / "skills" / "blood-anything"
CLI = [sys.executable, str(SKILL / "scripts" / "ba.py"), "translate", "--rustc"]


def translate_fixture(source, name="probe"):
    tmp = Path(tempfile.mkdtemp(prefix="ba-blanket-"))
    src = tmp / f"{name}.rs"
    src.write_text(source)
    out = tmp / "port"
    result = subprocess.run(CLI + [str(src), str(out)], capture_output=True, text=True)
    if result.returncode != 0:
        raise AssertionError(result.stderr[-2000:])
    shutil.rmtree(tmp / "check-db", ignore_errors=True)
    return out


BLANKET = """
pub trait PosMax: Iterator {
    fn position_max(self) -> Option<usize>
    where
        Self: Sized,
        Self::Item: Ord,
    {
        self.enumerate()
            .max_by(|x, y| Ord::cmp(&x.1, &y.1))
            .map(|x| x.0)
    }
}
impl<I: Iterator> PosMax for I {}

pub fn pos_max<I>(it: I) -> Option<usize>
where
    I: Iterator,
    I::Item: Ord,
{
    it.position_max()
}

pub fn pos_max2<I>(it: I) -> Option<usize>
where
    I: Iterator,
    I::Item: Ord,
{
    pos_max(it)
}
"""

MAP_CHAIN = """
pub trait PosMax: Iterator {
    fn position_max(self) -> Option<usize>
    where
        Self: Sized,
        Self::Item: Ord,
    {
        self.enumerate()
            .max_by(|x, y| Ord::cmp(&x.1, &y.1))
            .map(|x| x.0)
    }
}
impl<I: Iterator> PosMax for I {}

pub fn pos_max_by_key<I, K, F>(it: I, key: F) -> Option<usize>
where
    I: Iterator,
    K: Ord,
    F: FnMut(I::Item) -> K,
{
    it.map(key).position_max()
}
"""


class BlanketIteratorForwarding(unittest.TestCase):
    def test_blanket_method_on_param_translates(self):
        # The caller proves PosMax for the bare parameter I through its
        # own Iterator bound: the blanket impl is the only one possible.
        out = translate_fixture(BLANKET)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNone(items["pos_max"]["todo"])

    def test_two_level_caller_chain(self):
        out = translate_fixture(BLANKET)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNone(items["pos_max2"]["todo"])

    def test_map_chain_reaches_callback_wall_not_proof_wall(self):
        # The adapter chain proof now passes; what remains is the closure
        # storage wall (`generic trait operation`), not the witness proof.
        out = translate_fixture(MAP_CHAIN)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertEqual(items["pos_max_by_key"]["todo"], "generic trait operation")


if __name__ == "__main__":
    unittest.main()
