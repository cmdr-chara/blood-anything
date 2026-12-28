import json
import pathlib
import shutil
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent

FILTER_SRC = """
pub struct PeekIt<I: Iterator> {
    iter: I,
    buf: Option<I::Item>,
}
impl<I: Iterator> PeekIt<I> {
    pub fn peeking<F>(&mut self, accept: F) -> Option<I::Item>
    where F: FnOnce(&I::Item) -> bool, I::Item: Copy {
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

NO_COPY_SRC = FILTER_SRC.replace(", I::Item: Copy", "")


def translate(src: str) -> dict:
    tmp = pathlib.Path(tempfile.mkdtemp())
    source = tmp / "input.rs"
    source.write_text(src)
    out = tmp / "out"
    subprocess.run(
        ["python3", str(ROOT / "skills/blood-anything/scripts/ba.py"), "translate", "--rustc", str(source), str(out)],
        capture_output=True,
    )
    shutil.rmtree(tmp / "input.rs", ignore_errors=True)
    return json.load(open(out / "translation.json"))


class FilterInplaceLoanTest(unittest.TestCase):
    def test_filter_loan_translates_with_copy_proof(self):
        report = translate(FILTER_SRC)
        body = {f["rust"].split("(")[0]: f["todo"] for f in report["functions"]}
        key = [k for k in body if "peeking" in k][0]
        self.assertIsNone(body[key], body[key])

    def test_filter_loan_refused_without_copy_proof(self):
        report = translate(NO_COPY_SRC)
        body = {f["rust"].split("(")[0]: f["todo"] for f in report["functions"]}
        key = [k for k in body if "peeking" in k][0]
        self.assertIsNotNone(body[key], "filter loan must require the Copy+Freeze proof")


if __name__ == "__main__":
    unittest.main()
