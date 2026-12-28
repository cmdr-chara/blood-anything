"""position_minmax shape: wildcard closure params and enumerated pair comparisons."""
import json
import pathlib
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent

SRC = """
pub enum MMR<T> { NoE, One(T), MM(T, T) }

pub fn mm_impl<I, K, F, L>(mut it: I, mut key_for: F, mut lt: L) -> MMR<I::Item>
where
    I: Iterator,
    F: FnMut(&I::Item) -> K,
    L: FnMut(&I::Item, &I::Item, &K, &K) -> bool,
{
    match it.next() {
        None => MMR::NoE,
        Some(x) => {
            let xk = key_for(&x);
            let _ = lt(&x, &x, &xk, &xk);
            MMR::One(x)
        }
    }
}

pub fn position_mm<I: Iterator>(it: I) -> Option<usize>
where I::Item: PartialOrd {
    match mm_impl(it.enumerate(), |_| (), |x, y, _, _| x.1 < y.1) {
        MMR::NoE => None,
        MMR::One(x) => Some(x.0),
        MMR::MM(x, _) => Some(x.0),
    }
}
"""


def translate(src: str):
    tmp = pathlib.Path(tempfile.mkdtemp())
    source = tmp / "input.rs"
    source.write_text(src)
    out = tmp / "out"
    subprocess.run(
        ["python3", str(ROOT / "skills/blood-anything/scripts/ba.py"), "translate", "--rustc", str(source), str(out)],
        capture_output=True,
    )
    return json.load(open(out / "translation.json"))


def entry(data, name):
    for f in data["functions"]:
        if f["rust"].startswith(name):
            return f
    raise AssertionError(f"missing {name}")


class PositionMinmaxShapeTest(unittest.TestCase):
    def test_wildcard_closure_params_do_not_block(self):
        data = translate(SRC)
        self.assertIsNone(entry(data, "mm_impl")["todo"])
        self.assertIsNone(entry(data, "position_mm")["todo"])


if __name__ == "__main__":
    unittest.main()
