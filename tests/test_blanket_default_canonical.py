"""The blanket-default rewrite is canonical to the pinned SpecReadByte.

External blanket implementations are not interchangeable with overrides:
`impl<T: Marker> ReadLike for T` must never be inlined for a parametric
dispatch when implementors outside the marker provide their own body. The
rewrite that inlines a blanket `default` body is restricted to the verified
`alloc::io::util::SpecReadByte` of nightly-2026-10-01, whose complete
implementor set is semantics-equivalent by construction.

Pinned behaviors:

- the parametric `generic_read` dispatches through the witness operation,
  never through the blanket body;
- the concrete instance for the marker type renders the blanket body
  (rustc's own resolution proves it applies);
- the concrete instance for the overriding type calls its own impl;
- direct and two-level callers agree with the Rust oracle values
  inside=8 outside=43 direct=42 two=85.
"""

import json
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_typed import installed  # noqa: E402

SCRIPTS = Path(__file__).parent.parent / "skills" / "blood-anything" / "scripts"
BA = SCRIPTS / "ba.py"

DEP = """pub trait Marker {}

pub trait ReadLike {
    fn read_one(&mut self) -> u8;
}

impl<T: Marker> ReadLike for T {
    fn read_one(&mut self) -> u8 {
        7
    }
}
"""

MAIN = """use deplib::{Marker, ReadLike};

pub struct InsideMarker;
impl Marker for InsideMarker {}

pub struct OutsideMarker;
impl ReadLike for OutsideMarker {
    fn read_one(&mut self) -> u8 {
        42
    }
}

pub fn generic_read<T: ReadLike>(t: &mut T) -> u8 {
    t.read_one() + 1
}

pub fn call_inside() -> u8 {
    let mut x = InsideMarker;
    generic_read(&mut x)
}

pub fn call_outside() -> u8 {
    let mut x = OutsideMarker;
    generic_read(&mut x)
}

pub fn direct_outside() -> u8 {
    let mut x = OutsideMarker;
    x.read_one()
}

pub fn two_level() -> u8 {
    call_outside() + direct_outside()
}
"""

ORACLE = """fn main() {
    println!("inside={} outside={} direct={} two={}", mainlib::call_inside(), mainlib::call_outside(), mainlib::direct_outside(), mainlib::two_level());
}
"""


def write_workspace(root: Path) -> Path:
    dep = root / "dep"
    main = root / "main"
    (dep / "src").mkdir(parents=True)
    (main / "src").mkdir(parents=True)
    (main / "examples").mkdir()
    (dep / "Cargo.toml").write_text('[package]\nname = "deplib"\nversion = "0.1.0"\nedition = "2021"\n')
    (dep / "src" / "lib.rs").write_text(DEP)
    (main / "Cargo.toml").write_text(
        '[package]\nname = "mainlib"\nversion = "0.1.0"\nedition = "2021"\n'
        "[dependencies]\ndeplib = { path = \"../dep\" }\n"
    )
    (main / "src" / "lib.rs").write_text(MAIN)
    (main / "examples" / "oracle.rs").write_text(ORACLE)
    return main / "Cargo.toml"


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class BlanketDefaultCanonical(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def test_parametric_dispatch_never_inlines_the_blanket(self):
        manifest = write_workspace(self.root)
        oracle = subprocess.run(
            ["cargo", "run", "--quiet", "--example", "oracle"],
            cwd=manifest.parent,
            capture_output=True,
            text=True,
        )
        self.assertEqual(oracle.returncode, 0, oracle.stderr)
        self.assertIn("inside=8 outside=43 direct=42 two=85", oracle.stdout)

        out = self.root / "port"
        subprocess.run(
            ["python3", str(BA), "translate", "--rustc", str(manifest), str(out)],
            check=True,
        )
        subprocess.run(["blood", "check"], cwd=out, check=True)
        port = (out / "port.blood").read_text()
        report = json.loads((out / "translation.json").read_text())
        todos = {f["name"]: f["todo"] for f in report["functions"]}
        for name in ["generic_read", "call_inside", "call_outside", "direct_outside", "two_level"]:
            self.assertIsNone(todos.get(name), name)

        # The parametric body uses the witness operation only.
        parametric = port.split("pub fn generic_read<T:", 1)[1].split("pub fn", 1)[0]
        self.assertIn("BaTrait_deplib_ReadLike.read_one", parametric)
        self.assertNotIn("7u8", parametric)

        # rustc resolves the marker instance to the blanket: rendering its
        # body is exact for InsideMarker, and the overriding instance must
        # dispatch to its own impl instead.
        inside = port.split("pub fn generic_read__InsideMarker", 1)[1].split("pub fn", 1)[0]
        self.assertIn("7u8", inside)
        outside = port.split("pub fn generic_read__OutsideMarker", 1)[1].split("pub fn", 1)[0]
        self.assertIn("OutsideMarker_read_one", outside)
        self.assertNotIn("7u8", outside)


if __name__ == "__main__":
    unittest.main()
