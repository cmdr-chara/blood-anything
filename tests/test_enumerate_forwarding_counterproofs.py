"""Enumerate blanket forwarding counterproofs: the proof that a unique
blanket trait forwards through the enumerate cursor must evaluate the
whole obligation on Enumerate<I> in the caller environment and must
reject blanket impls overriding any trait item.

Shapes where the obligation genuinely fails (an Iterator+Clone blanket
consumed through a non-Clone caller, an unconstrained item type) are
rejected by rustc itself and can never reach the translator, so the
counterexamples here are the shapes that DO compile in Rust yet must
stay honest TODOs: an override inside the blanket (rustc dispatches to
the override, forwarding rows can only reproduce the default) and a
bound carried by another parameter of the trait (the trait reference
can no longer be written with the receiver alone). The exact provable
shapes — a plain blanket and an item constraint the caller satisfies —
must keep translating.
"""
import json
import pathlib
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent

FIXTURE = """
fn count_default<I: Iterator>(it: &mut I) -> u32 {
    let mut n = 0u32;
    loop {
        match it.next() {
            Some(_) => n += 1,
            None => return n,
        }
    }
}

pub trait PlainTools: Iterator {
    fn pt(mut self) -> u32 where Self: Sized {
        let mut this = self;
        count_default(&mut this)
    }
}
impl<T: Iterator> PlainTools for T {}

pub trait OvrTools: Iterator {
    fn ov(mut self) -> u32 where Self: Sized {
        let mut this = self;
        count_default(&mut this)
    }
}
impl<T: Iterator> OvrTools for T {
    fn ov(mut self) -> u32 where Self: Sized {
        let mut this = self;
        count_default(&mut this) + 100
    }
}

pub trait MultiB<T: Clone>: Iterator {
    fn mb(mut self) -> u32 where Self: Sized {
        let mut this = self;
        count_default(&mut this)
    }
}
impl<U: Iterator, T: Clone> MultiB<T> for U {}

pub trait ItemTools: Iterator {
    fn itt(mut self) -> u32 where Self: Sized {
        let mut this = self;
        count_default(&mut this)
    }
}
impl<T: Iterator<Item = (usize, u64)>> ItemTools for T {}

pub fn plain_drive<I: Iterator<Item = u64>>(i: I) -> u32 {
    i.enumerate().pt()
}

pub fn ovr_drive<I: Iterator<Item = u64>>(i: I) -> u32 {
    i.enumerate().ov()
}

pub fn multib_drive<I: Iterator<Item = u64>>(i: I) -> u32 {
    MultiB::<u64>::mb(i.enumerate())
}

pub fn item_ok_drive<I: Iterator<Item = u64>>(i: I) -> u32 {
    i.enumerate().itt()
}

pub fn use_pt<W: PlainTools>(w: W) -> u32 where W: Sized {
    w.pt()
}

pub fn use_ovw<W: OvrTools>(w: W) -> u32 where W: Sized {
    w.ov()
}

pub fn plain_fwd<I: Iterator<Item = u64>>(i: I) -> u32 {
    use_pt(i.enumerate())
}

pub fn ovr_fwd<I: Iterator<Item = u64>>(i: I) -> u32 {
    use_ovw(i.enumerate())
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
    return json.load(open(out / "translation.json")), out


def entry(data, name):
    for f in data["functions"]:
        if f["rust"].startswith(name):
            return f
    raise AssertionError(f"missing {name}")


class EnumerateForwardingCounterproofsTest(unittest.TestCase):
    def test_provable_shapes_translate(self):
        data, _ = translate(FIXTURE)
        for name in ["plain_drive", "item_ok_drive", "ovr_drive", "plain_fwd"]:
            self.assertIsNone(entry(data, name)["todo"], name)

    def test_poisonous_shapes_refuse(self):
        data, _ = translate(FIXTURE)
        for name in ["ovr_fwd", "multib_drive"]:
            self.assertIsNotNone(entry(data, name)["todo"], name)


if __name__ == "__main__":
    unittest.main()
