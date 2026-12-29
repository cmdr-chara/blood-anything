"""Confined Vec/VecDeque front/back/get loan with affine element: in-place view."""
import json
import pathlib
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent

SRC = """
use std::collections::VecDeque;
pub struct MP<I: Iterator> {
    iter: I,
    buf: VecDeque<I::Item>,
}
impl<I: Iterator> MP<I> {
    pub fn peeking<F>(&mut self, accept: F) -> Option<I::Item>
    where F: FnOnce(&I::Item) -> bool {
        if let Some(r) = self.buf.front() {
            if !accept(r) {
                return None;
            }
        }
        match self.buf.pop_front() {
            Some(x) => Some(x),
            None => self.iter.next(),
        }
    }
}
"""

CLONEABLE_SRC = """
pub fn first_or_zero(v: &Vec<u32>) -> u32 {
    match v.get(0) {
        Some(x) => *x,
        None => 0,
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
    data = json.load(open(out / "translation.json"))
    text = (out / "port.blood").read_text()
    return data, text


class VecLoanAffineTest(unittest.TestCase):
    def test_affine_front_translates(self):
        data, _ = translate(SRC)
        body = {f["rust"].split("(")[0]: f["todo"] for f in data["functions"]}
        key = [k for k in body if "peeking" in k][0]
        self.assertIsNone(body[key], body[key])

    def test_in_place_view_shape(self):
        _, text = translate(SRC)
        self.assertIn("this.buf[0u64]", text)
        start = text.index("peeking<")
        end = text.index("pub fn", start + 8) if "pub fn" in text[start + 8:] else len(text)
        self.assertNotIn("clone", text[start:end])

    def test_copy_elements_keep_existing_path(self):
        data, _ = translate(CLONEABLE_SRC)
        body = {f["rust"].split("(")[0]: f["todo"] for f in data["functions"]}
        key = [k for k in body if "first_or_zero" in k][0]
        self.assertIsNone(body[key], body[key])


CELL_SRC = """
use std::collections::VecDeque;
use std::cell::Cell;
pub struct It { c: Cell<u32> }
impl It {
    pub fn bump(&self) { self.c.set(self.c.get() + 1) }
}
pub struct MP {
    buf: VecDeque<It>,
}
impl MP {
    pub fn mutate_through_view(&mut self) {
        if let Some(r) = self.buf.front() {
            r.bump();
        }
    }
}
"""


class VecLoanMutationRefusalTest(unittest.TestCase):
    def test_mutation_through_view_refused(self):
        # Blood silently drops writes through affine indexed views, so any
        # mutation use of the confined payload must refuse the body.
        data, _ = translate(CELL_SRC)
        body = {f["rust"].split("(")[0]: f["todo"] for f in data["functions"]}
        key = [k for k in body if "mutate_through_view" in k][0]
        self.assertEqual(body[key], "vector loan payload mutation", body[key])

INDIRECT_SRC = """
use std::collections::VecDeque;
use std::cell::Cell;
pub struct It { c: Cell<u32> }
impl It {
    pub fn bump(&self) { self.c.set(self.c.get() + 1) }
}
pub fn touch(x: &It) { x.bump() }
pub struct MP {
    buf: VecDeque<It>,
}
impl MP {
    pub fn via_helper(&mut self) {
        if let Some(r) = self.buf.front() {
            touch(r);
        }
    }
    pub fn via_alias(&mut self) {
        if let Some(r) = self.buf.front() {
            let y = r;
            y.bump();
        }
    }
    pub fn via_nested_closure(&mut self) {
        if let Some(r) = self.buf.front() {
            let f = || r.bump();
            f();
        }
    }
}
"""


class VecLoanIndirectMutationTest(unittest.TestCase):
    def test_indirect_mutations_refused(self):
        data, _ = translate(INDIRECT_SRC)
        body = {f["rust"].split("(")[0]: f["todo"] for f in data["functions"]}
        for name in ("via_helper", "via_alias", "via_nested_closure"):
            key = [k for k in body if name in k][0]
            self.assertEqual(body[key], "vector loan payload mutation", (name, body[key]))


ALIAS_SRC = """
use std::collections::VecDeque;
use std::cell::Cell;
pub struct It { c: Cell<u32> }
impl It {
    pub fn bump(&self) { self.c.set(self.c.get() + 1) }
}
pub struct MP {
    buf: VecDeque<It>,
    other: It,
}
impl MP {
    pub fn via_deref_alias(&mut self) {
        if let Some(r) = self.buf.front() {
            let y = &*r;
            y.bump();
        }
    }
    pub fn via_reassign(&mut self) {
        if let Some(r) = self.buf.front() {
            let mut y = &self.other;
            y = r;
            y.bump();
        }
    }
    pub fn via_fnptr(&mut self) {
        if let Some(r) = self.buf.front() {
            let f: fn(&It) = It::bump;
            f(r);
        }
    }
    pub fn via_cell_set(&mut self) {
        if let Some(r) = self.buf.front() {
            r.c.set(5);
        }
    }
}
"""


class VecLoanAliasMutationTest(unittest.TestCase):
    def test_alias_and_cell_mutations_refused(self):
        data, _ = translate(ALIAS_SRC)
        body = {f["rust"].split("(")[0]: f["todo"] for f in data["functions"]}
        for name in ("via_deref_alias", "via_reassign", "via_cell_set", "via_fnptr"):
            key = [k for k in body if name in k][0]
            self.assertIsNotNone(body[key], (name, "must refuse"))


if __name__ == "__main__":
    unittest.main()
