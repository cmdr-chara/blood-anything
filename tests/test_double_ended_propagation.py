"""Propagation of DoubleEndedIterator witnesses through composite Item types.

The witness `I: DoubleEndedIterator` with `I::Item = Result<T, E>` must
write `BaTrait_std_iter_DoubleEndedIterator<std.Result<T, E>>` in the
signature: the composite rendering is writable whenever its leaf
parameters are signature heads, exactly as the generic propagation path
treats non-leaf arguments.
"""
import json
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

import sys

SKILL = Path(__file__).resolve().parent.parent / "skills" / "blood-anything"
CLI = [sys.executable, str(SKILL / "scripts" / "ba.py"), "translate", "--rustc"]


def translate_fixture(source, name="probe"):
    tmp = Path(tempfile.mkdtemp(prefix="ba-de-"))
    src = tmp / f"{name}.rs"
    src.write_text(source)
    out = tmp / "port"
    result = subprocess.run(
        CLI + [str(src), str(out)],
        capture_output=True,
        text=True,
    )
    if result.returncode != 0:
        raise AssertionError(result.stderr[-2000:])
    shutil.rmtree(tmp / "check-db", ignore_errors=True)
    return out


DOUBLE_ENDED_FLATTEN = """
pub struct Fl<I, T>
where
    T: IntoIterator,
{
    iter: std::iter::Fuse<I>,
    inner: Option<T::IntoIter>,
}
impl<I, T> Iterator for Fl<I, T>
where
    I: Iterator<Item = Result<T, u64>>,
    T: IntoIterator<Item = u32>,
{
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if let Some(inner) = &mut self.inner {
            if let Some(item) = inner.next() {
                return Some(item);
            }
            self.inner = None;
        }
        match self.iter.next() {
            Some(Ok(ok)) => {
                self.inner = Some(ok.into_iter());
                self.next()
            }
            Some(Err(_)) => None,
            None => None,
        }
    }
}
impl<I, T> DoubleEndedIterator for Fl<I, T>
where
    I: DoubleEndedIterator<Item = Result<T, u64>>,
    T: IntoIterator<Item = u32>,
    T::IntoIter: DoubleEndedIterator,
{
    fn next_back(&mut self) -> Option<u32> {
        if let Some(inner) = &mut self.inner {
            if let Some(item) = inner.next_back() {
                return Some(item);
            }
            self.inner = None;
        }
        match self.iter.next_back() {
            Some(Ok(ok)) => {
                self.inner = Some(ok.into_iter());
                self.next_back()
            }
            Some(Err(_)) => None,
            None => None,
        }
    }
}
pub fn drive_back<I, T>(mut fl: Fl<I, T>) -> Option<u32>
where
    I: DoubleEndedIterator<Item = Result<T, u64>>,
    T: IntoIterator<Item = u32>,
    T::IntoIter: DoubleEndedIterator,
{
    fl.next_back()
}
pub fn drive_back2<I, T>(fl: Fl<I, T>) -> Option<u32>
where
    I: DoubleEndedIterator<Item = Result<T, u64>>,
    T: IntoIterator<Item = u32>,
    T::IntoIter: DoubleEndedIterator,
{
    drive_back(fl)
}
"""


# The outer Item embeds a NESTED projection: the composite rendering
# would spell a synthetic name whose owner trait cannot be proven
# (homonymous projections collapse to one name), so the propagation
# must refuse conservatively.
NESTED_PROJECTION = """
pub struct Fl<I, T>
where
    T: IntoIterator,
{
    iter: std::iter::Fuse<I>,
    inner: Option<T::IntoIter>,
}
impl<I, T> Iterator for Fl<I, T>
where
    I: Iterator<Item = Result<T::IntoIter, u64>>,
    T: IntoIterator<Item = u32>,
    T::IntoIter: IntoIterator<Item = u32>,
{
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        match self.iter.next() {
            Some(Ok(_ok)) => None,
            Some(Err(_)) => None,
            None => None,
        }
    }
}
impl<I, T> DoubleEndedIterator for Fl<I, T>
where
    I: DoubleEndedIterator<Item = Result<T::IntoIter, u64>>,
    T: IntoIterator<Item = u32>,
    T::IntoIter: IntoIterator<Item = u32> + DoubleEndedIterator,
{
    fn next_back(&mut self) -> Option<u32> {
        match self.iter.next_back() {
            Some(Ok(_ok)) => None,
            Some(Err(_)) => None,
            None => None,
        }
    }
}
"""


class DoubleEndedPropagation(unittest.TestCase):
    def test_next_back_translates_with_exact_witness(self):
        out = translate_fixture(DOUBLE_ENDED_FLATTEN)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        key = next(k for k in items if "next_back" in k)
        self.assertIsNone(items[key]["todo"])
        port = (out / "port.blood").read_text()
        self.assertIn(
            "I: BaTrait_std_iter_DoubleEndedIterator<std.Result<T, u64>>",
            port,
        )

    def test_two_level_generic_caller_chain(self):
        out = translate_fixture(DOUBLE_ENDED_FLATTEN)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNone(items["drive_back"]["todo"])
        self.assertIsNone(items["drive_back2"]["todo"])


    def test_nested_projection_item_refused(self):
        # `Result<T::IntoIter, u64>` embeds a nested projection: no
        # witness may be written for it, not even a wrong one.
        out = translate_fixture(NESTED_PROJECTION)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        key = next(k for k in items if "next_back" in k)
        self.assertIsNotNone(items[key]["todo"])


if __name__ == "__main__":
    unittest.main()
