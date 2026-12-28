"""Executable counterproofs for the iterator override dispatch chain of the
position_* family: demonstrates on the real rust toolchain which of
fold/try_fold/size_hint/next overrides on the inner iterator are actually
invoked by the map-consumer chains. Cargo is the oracle at test time;
sources are embedded; no /tmp fixtures, no skips.
"""
import os
import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent


def toolchain():
    text = (REPO / "skills" / "blood-anything" / "rustc" / "rust-toolchain.toml").read_text()
    match = re.search(r'channel\s*=\s*"([^"]+)"', text)
    return match.group(1) if match else "nightly-2026-10-01"


def itertools_checkout():
    candidates = [
        pathlib.Path(os.environ["BA_ITERTOOLS_CHECKOUT"]) if os.environ.get("BA_ITERTOOLS_CHECKOUT") else None,
        REPO.parent / "clones" / "itertools",
        pathlib.Path.home() / "repos" / "clones" / "itertools",
    ]
    for candidate in candidates:
        if candidate is not None and (candidate / "Cargo.toml").is_file():
            return candidate
    return None


MAIN = r"""
#![feature(try_trait_v2)]

use itertools::Itertools;
use std::sync::atomic::{AtomicUsize, Ordering};

static FOLD_CALLS: AtomicUsize = AtomicUsize::new(0);
static TRY_FOLD_CALLS: AtomicUsize = AtomicUsize::new(0);
static NEXT_CALLS: AtomicUsize = AtomicUsize::new(0);
static SIZE_HINT_CALLS: AtomicUsize = AtomicUsize::new(0);

struct Probe { inner: std::vec::IntoIter<u64> }
impl Probe { fn new(v: Vec<u64>) -> Self { Probe { inner: v.into_iter() } } }
impl Iterator for Probe {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        NEXT_CALLS.fetch_add(1, Ordering::SeqCst);
        self.inner.next()
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        SIZE_HINT_CALLS.fetch_add(1, Ordering::SeqCst);
        self.inner.size_hint()
    }
    fn fold<B, F>(self, init: B, mut f: F) -> B where F: FnMut(B, u64) -> B {
        FOLD_CALLS.fetch_add(1, Ordering::SeqCst);
        self.inner.fold(init, |acc, x| f(acc, x))
    }
    fn try_fold<B, F, R>(&mut self, init: B, mut f: F) -> R
    where
        F: FnMut(B, u64) -> R,
        R: std::ops::Try<Output = B>,
    {
        TRY_FOLD_CALLS.fetch_add(1, Ordering::SeqCst);
        self.inner.try_fold(init, |acc, x| f(acc, x))
    }
}

fn reset() {
    FOLD_CALLS.store(0, Ordering::SeqCst);
    TRY_FOLD_CALLS.store(0, Ordering::SeqCst);
    NEXT_CALLS.store(0, Ordering::SeqCst);
    SIZE_HINT_CALLS.store(0, Ordering::SeqCst);
}
fn report(tag: &str) {
    println!("{tag} fold={} try_fold={} next={} size_hint={}",
        FOLD_CALLS.load(Ordering::SeqCst), TRY_FOLD_CALLS.load(Ordering::SeqCst),
        NEXT_CALLS.load(Ordering::SeqCst), SIZE_HINT_CALLS.load(Ordering::SeqCst));
}

fn main() {
    let v = vec![3u64, 1, 4, 1, 5, 9, 2, 6];
    // Positive control: any() short-circuits through try_fold in core,
    // proving the counter observes a real dispatch.
    reset();
    let r = Probe::new(v.clone()).map(|x| x).any(|x| x == 5);
    println!("anyctrl_result {:?}", r);
    report("anyctrl");
    reset();
    let r = Probe::new(v.clone()).position_max_by_key(|x| x);
    println!("pmbk_result {:?}", r);
    report("pmbk");
    reset();
    let r = Probe::new(v.clone()).position_min_by_key(|x| x);
    println!("pminbk_result {:?}", r);
    report("pminbk");
    reset();
    let r = Probe::new(v.clone()).position_minmax_by_key(|x| x);
    println!("pmmbk_result {:?}", r);
    report("pmmbk");
    reset();
    let r = Probe::new(v.clone()).position_max();
    println!("pmax_result {:?}", r);
    report("pmax");
    reset();
    let r = Probe::new(v.clone()).position_minmax();
    println!("pmm_result {:?}", r);
    report("pmm");
}
"""


class TestPositionDispatchCounterproofs(unittest.TestCase):
    def test_override_dispatch_chain(self):
        checkout = itertools_checkout()
        self.assertIsNotNone(checkout, "itertools checkout missing")
        cargo = shutil.which("cargo")
        self.assertIsNotNone(cargo)
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname = "probe"\nversion = "0.1.0"\nedition = "2021"\n'
                '[dependencies]\nitertools = { path = "%s" }\n' % checkout
            )
            (root / "src" / "main.rs").write_text(MAIN)
            result = subprocess.run(
                ["rustup", "run", toolchain(), cargo, "run", "--release"],
                cwd=root, capture_output=True, text=True, timeout=600,
                env=dict(os.environ),
            )
            self.assertEqual(result.returncode, 0, result.stderr[-2000:])
            out = result.stdout
        lines = {}
        for line in out.splitlines():
            parts = line.split()
            if len(parts) >= 2 and "=" in line:
                lines[parts[0]] = line
        self.assertIn("anyctrl_result true", out)
        self.assertIn("anyctrl fold=0 try_fold=1", lines.get("anyctrl", ""), lines.get("anyctrl"))
        self.assertIn("pmbk_result Some(5)", out)
        self.assertIn("pminbk_result Some(1)", out)
        self.assertIn("pmmbk_result MinMax(1, 5)", out)
        self.assertIn("pmax_result Some(5)", out)
        self.assertIn("pmm_result MinMax(1, 5)", out)
        # The max/min family consumes through the inner fold override exactly
        # once and never through a next loop; the minmax family consumes
        # purely through next pulls.
        for tag in ("pmbk", "pminbk", "pmax"):
            self.assertIn("%s fold=1 " % tag, lines.get(tag, ""), lines.get(tag))
            self.assertIn("try_fold=0", lines[tag])
            self.assertIn("next=1 ", lines[tag])
        for tag in ("pmmbk", "pmm"):
            self.assertIn("%s fold=0 " % tag, lines.get(tag, ""), lines.get(tag))
            self.assertIn("try_fold=0", lines[tag])
            self.assertIn("next=9 ", lines[tag])
        # size_hint is never consulted by any of these consumption chains.
        for tag in ("anyctrl", "pmbk", "pminbk", "pmax", "pmmbk", "pmm"):
            self.assertIn("size_hint=0", lines[tag])


if __name__ == "__main__":
    unittest.main()
