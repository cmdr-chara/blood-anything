"""Reproducible iterator-witness fixtures, embedded in the repo.

The originals lived in /tmp/iterwit and /tmp/itpos and were lost to a tmp
cleanup. The shapes are recovered from the pinned test assertions and the
session design diary:

- iterwit: a copy of the pinned itertools checkout, patched with mm_*
  methods inserted into the Itertools trait after position_minmax plus a
  `bawit` module carrying the CopyIt/NcU64 drivers.
- itpos: the same patch reduced to the positive fixtures only (no cv_*,
  no mm_*, no manual/negatives), plus nu_direct and copyit_direct.

Nothing is vendored: the itertools copy is taken from the pinned checkout
at test time and patched in memory.
"""
import pathlib
import shutil

MM_METHODS = '''
    // Verbatim the position_minmax body: the receiver is consumed exactly
    // once by the enumerate constructor — the positive control.
    fn mm_pos_control(self) -> MinMaxResult<usize>
    where
        Self: Sized,
        Self::Item: PartialOrd,
    {
        use crate::MinMaxResult::{MinMax, NoElements, OneElement};
        match crate::minmax::minmax_impl(self.enumerate(), |_| (), |x, y, _, _| x.1 < y.1) {
            NoElements => NoElements,
            OneElement(x) => OneElement(x.0),
            MinMax(x, y) => MinMax(x.0, y.0),
        }
    }

    // Negative control: a borrow of the receiver exists before the move,
    // outside the demonstrated single-move shape — the Copy bound stays.
    fn mm_neg_borrow(self) -> MinMaxResult<usize>
    where
        Self: Sized,
        Self::Item: PartialOrd,
    {
        let _r = &self;
        use crate::MinMaxResult::{MinMax, NoElements, OneElement};
        match crate::minmax::minmax_impl(self.enumerate(), |_| (), |x, y, _, _| x.1 < y.1) {
            NoElements => NoElements,
            OneElement(x) => OneElement(x.0),
            MinMax(x, y) => MinMax(x.0, y.0),
        }
    }

    // Negative control: a closure borrows the receiver before the move.
    fn mm_neg_capture(self) -> MinMaxResult<usize>
    where
        Self: Sized,
        Self::Item: PartialOrd,
    {
        let f = || {
            let _ = &self;
        };
        f();
        use crate::MinMaxResult::{MinMax, NoElements, OneElement};
        match crate::minmax::minmax_impl(self.enumerate(), |_| (), |x, y, _, _| x.1 < y.1) {
            NoElements => NoElements,
            OneElement(x) => OneElement(x.0),
            MinMax(x, y) => MinMax(x.0, y.0),
        }
    }

    // Negative control: `other` is used only in a wildcard match, which
    // never moves the scrutinee — the proof must refuse and keep Copy.
    fn mm_neg_wildcard(self, other: Self) -> MinMaxResult<usize>
    where
        Self: Sized,
        Self::Item: PartialOrd,
    {
        match other {
            _ => {}
        }
        use crate::MinMaxResult::{MinMax, NoElements, OneElement};
        match crate::minmax::minmax_impl(self.enumerate(), |_| (), |x, y, _, _| x.1 < y.1) {
            NoElements => NoElements,
            OneElement(x) => OneElement(x.0),
            MinMax(x, y) => MinMax(x.0, y.0),
        }
    }
'''

BAWIT_RS = '''
use crate::Itertools;

#[derive(Copy, Clone)]
pub struct CopyIt { pub pos: u32, pub len: u32 }
impl Iterator for CopyIt {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.pos < self.len {
            self.pos += 1;
            Some([5u64, 3, 9, 1, 8, 9][(self.pos - 1) as usize % 6])
        } else {
            None
        }
    }
}

pub struct HintFx { pub pos: u32, pub len: u32 }
impl Iterator for HintFx {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.pos < self.len {
            self.pos += 1;
            Some(self.pos as u64)
        } else {
            None
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        panic!("observable size_hint")
    }
}

// Direct generic body: positions of min and max encoded as one integer.
// NoElements -> -1, OneElement(x) -> 1000 + x, MinMax(a, b) -> a*1000 + b.
// The Copy bound is fixture-imposed: it exercises the witness paths.
pub fn pmm_generic<I: Iterator<Item = u64> + Copy>(it: I) -> i64 {
    match crate::Itertools::position_minmax(it) {
        crate::MinMaxResult::NoElements => -1,
        crate::MinMaxResult::OneElement(x) => 1000 + x as i64,
        crate::MinMaxResult::MinMax(a, b) => a as i64 * 1000 + b as i64,
    }
}

pub fn pmm_specialized(len: u32) -> i64 {
    pmm_generic(CopyIt { pos: 0, len })
}

pub fn pmm_drive(len: u32) -> i64 {
    pmm_specialized(len)
}

// Non-Copy regression driver: bounded by the unified Itertools trait, so
// no Copy bound may appear on the emitted generic signature.
pub fn pmm_nu_generic<I: Itertools<Item = u64>>(it: I) -> i64 {
    match it.position_minmax() {
        crate::MinMaxResult::NoElements => -1,
        crate::MinMaxResult::OneElement(x) => 1000 + x as i64,
        crate::MinMaxResult::MinMax(a, b) => a as i64 * 1000 + b as i64,
    }
}

pub struct NcU64 { pub pos: u32, pub len: u32, pub tag: core::num::NonZeroU32 }
impl Iterator for NcU64 {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.pos < self.len {
            self.pos += 1;
            Some([5u64, 3, 9, 1, 8, 9][(self.pos - 1) as usize % 6])
        } else {
            None
        }
    }
}

pub fn pmm_nu_specialized(len: u32) -> i64 {
    pmm_nu_generic(NcU64 { pos: 0, len, tag: core::num::NonZeroU32::new(1).unwrap() })
}

pub fn pmm_nu_drive(len: u32) -> i64 {
    pmm_nu_specialized(len)
}

'''

ITPOS_EXTRA = '''
pub fn nu_direct(len: u32) -> i64 {
    let it = NcU64 { pos: 0, len, tag: core::num::NonZeroU32::new(1).unwrap() };
    match it.position_minmax()
    {
        crate::MinMaxResult::NoElements => -1,
        crate::MinMaxResult::OneElement(x) => 1000 + x as i64,
        crate::MinMaxResult::MinMax(a, b) => a as i64 * 1000 + b as i64,
    }
}
'''


def itertools_checkout():
    for candidate in (
        pathlib.Path.home() / "repos" / "clones" / "itertools",
        pathlib.Path("/home/ubuntu/repos/clones/itertools"),
    ):
        if candidate.exists():
            return candidate
    return None


def patch_itertools(itdir: pathlib.Path, with_mm: bool, itpos: bool) -> None:
    """Apply the iterwit patch in place: insert the mm_* methods into the
    Itertools trait after position_minmax and register the bawit module."""
    lib = itdir / "src" / "lib.rs"
    source = lib.read_text()
    if "pub mod bawit" not in source:
        # register the module beside the other crate modules, after the
        # inner attributes: the adaptors group is unconditional.
        anchor = "mod adaptors;"
        if anchor in source:
            source = source.replace(anchor, "pub mod bawit;\n" + anchor, 1)
        else:
            raise RuntimeError("adaptors anchor missing in itertools lib.rs")
    if with_mm and "mm_pos_control" not in source:
        # insert the negative/positive controls inside the Itertools trait,
        # right after the position_minmax method body closes: the insertion
        # anchor is the first doc comment following position_minmax.
        idx = source.find("fn position_minmax(self)")
        if idx < 0:
            raise RuntimeError("position_minmax anchor missing")
        close = source.find("\n    ///", idx)
        if close < 0:
            raise RuntimeError("insertion point after position_minmax missing")
        source = source[:close + 1] + MM_METHODS + source[close + 1:]
    lib.write_text(source)
    bawit = BAWIT_RS
    if itpos:
        bawit = bawit + "\n" + ITPOS_EXTRA
    (itdir / "src" / "bawit.rs").write_text(bawit)


def materialize_iterwit(root: pathlib.Path) -> pathlib.Path:
    checkout = itertools_checkout()
    if checkout is None:
        raise RuntimeError("pinned itertools checkout missing")
    itcopy = root / "itertools"
    shutil.copytree(checkout, itcopy, ignore=shutil.ignore_patterns("target"))
    patch_itertools(itcopy, with_mm=True, itpos=False)
    return itcopy


def materialize_itpos(root: pathlib.Path) -> pathlib.Path:
    checkout = itertools_checkout()
    if checkout is None:
        raise RuntimeError("pinned itertools checkout missing")
    itcopy = root / "itertools"
    shutil.copytree(checkout, itcopy, ignore=shutil.ignore_patterns("target"))
    patch_itertools(itcopy, with_mm=False, itpos=True)
    return itcopy
