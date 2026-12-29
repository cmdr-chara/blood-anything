"""State-purity proof for the trait operation fallback: a method call whose
witness translation fails (and which the inline rescue then attempts and
declines) must not alter the translation of anything else in the crate.
The same crate is translated with and without the failing generic and the
shared output is compared byte for byte. Embedded sources, cargo check as
oracle, TemporaryDirectory, no skips.
"""
import json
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


SHARED = """use itertools::Itertools;

pub fn concrete_user(v: Vec<u64>) -> Option<u64> {
    v.into_iter().max()
}
"""

FAILING = """
pub fn failing_generic<I, K, F>(it: I, key: F) -> Option<(usize, usize)>
where
    I: Iterator<Item = u64>,
    K: PartialOrd,
    F: FnMut(u64) -> K,
{
    match it.position_minmax_by_key(key) {
        itertools::MinMaxResult::NoElements => None,
        itertools::MinMaxResult::OneElement(i) => Some((i, i)),
        itertools::MinMaxResult::MinMax(a, b) => Some((a, b)),
    }
}
"""


def translate(root, source, checkout):
    cargo = shutil.which("cargo")
    probe = root / "probe"
    (probe / "src").mkdir(parents=True, exist_ok=True)
    (probe / "Cargo.toml").write_text(
        '[package]\nname = "probe"\nversion = "0.1.0"\nedition = "2021"\n'
        '[dependencies]\nitertools = { path = "%s" }\n' % checkout
    )
    (probe / "src" / "lib.rs").write_text(source)
    check = subprocess.run(
        ["rustup", "run", toolchain(), cargo, "check"],
        cwd=probe, capture_output=True, text=True, timeout=600, env=dict(os.environ),
    )
    assert check.returncode == 0, check.stderr[-2000:]
    target = root / "out"
    ba = REPO / "skills" / "blood-anything" / "scripts" / "ba.py"
    subprocess.run(
        [shutil.which("python3"), str(ba), "translate", "--rustc", str(probe / "Cargo.toml"), str(target)],
        cwd=REPO, capture_output=True, text=True, timeout=600, env=dict(os.environ),
    )
    return target


class TestTraitOperationState(unittest.TestCase):
    def test_failed_witness_does_not_dirty_state(self):
        checkout = itertools_checkout()
        self.assertIsNotNone(checkout, "itertools checkout missing")
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            solo = translate(root / "a", SHARED, checkout)
            both = translate(root / "b", SHARED + FAILING, checkout)
            solo_data = json.loads((solo / "translation.json").read_text())
            both_data = json.loads((both / "translation.json").read_text())
            # The generic fails on both the witness path and the inline
            # rescue today; the test pins the purity property regardless of
            # when the rescue starts succeeding.
            self.assertIsNotNone(
                {f["name"]: f["todo"] for f in both_data["functions"]}.get("failing_generic")
            )
            def blood_without(path, excluded):
                text = (path / "port.blood").read_text()
                # drop the failing function body wholesale, plus the TODO
                # bookkeeping comments that legitimately mention it
                pattern = re.compile(r"pub fn %s\b.*?\n\}\n" % excluded, re.S)
                text = pattern.sub("", text)
                return "\n".join(
                    line for line in text.splitlines()
                    if not (line.startswith("// TODO") and excluded in line)
                ).strip()
            self.assertEqual(
                blood_without(solo, "failing_generic"),
                blood_without(both, "failing_generic"),
                "shared output differs: trait operation dirtied state before the fallback",
            )


if __name__ == "__main__":
    unittest.main()
