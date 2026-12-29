"""Discarded try on an Option filter over as_ref: boolean loan test."""
import json
import pathlib
import shutil
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent

SRC = """
pub struct PeekIt<I: Iterator> {
    iter: I,
    buf: Option<I::Item>,
}
impl<I: Iterator> PeekIt<I> {
    pub fn peeking<F>(&mut self, accept: F) -> Option<I::Item>
    where F: FnOnce(&I::Item) -> bool {
        if self.buf.is_none() {
            self.buf = self.iter.next();
        }
        self.buf.as_ref().filter(|item| accept(item))?;
        self.next()
    }
    pub fn next(&mut self) -> Option<I::Item> {
        match self.buf.take() {
            Some(x) => Some(x),
            None => self.iter.next(),
        }
    }
}
"""


def translate(src: str) -> dict:
    tmp = pathlib.Path(tempfile.mkdtemp())
    source = tmp / "input.rs"
    source.write_text(src)
    out = tmp / "out"
    subprocess.run(
        ["python3", str(ROOT / "skills/blood-anything/scripts/ba.py"), "translate", "--rustc", str(source), str(out)],
        capture_output=True,
    )
    return json.load(open(out / "translation.json"))


def body(data: dict, name: str) -> str:
    port = (pathlib.Path(tempfile.mkdtemp()))
    for f in data["functions"]:
        if f["rust"].startswith(name):
            return f
    raise AssertionError(f"missing {name}")


class FilterTryLoanTest(unittest.TestCase):
    def test_translates_without_copy_bound(self):
        data = translate(SRC)
        peeking = body(data, "PeekIt::<I>::peeking")
        self.assertIsNone(peeking["todo"], peeking["todo"])

    def test_bool_test_shape_no_clone(self):
        data = translate(SRC)
        tmp = pathlib.Path(tempfile.mkdtemp())
        source = tmp / "input.rs"
        source.write_text(SRC)
        out = tmp / "out"
        subprocess.run(
            ["python3", str(ROOT / "skills/blood-anything/scripts/ba.py"), "translate", "--rustc", str(source), str(out)],
            capture_output=True,
        )
        text = (out / "port.blood").read_text()
        self.assertIn(".None => false", text)
        self.assertIn("return .None", text)
        # No clone of the loan payload anywhere in the peeking body.
        start = text.index("peeking<")
        end = text.index("pub fn", start + 8) if "pub fn" in text[start + 8:] else len(text)
        self.assertNotIn("clone", text[start:end])


if __name__ == "__main__":
    unittest.main()
