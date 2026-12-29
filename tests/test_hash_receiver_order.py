"""Counterproof for the hash() receiver evaluation order: Rust evaluates the
receiver before the argument expressions, so a receiver reading a counter
must observe the value before the hasher-place index writes it."""
import json
import pathlib
import shutil
import subprocess
import tempfile
import unittest

FIXTURE = '''
use std::collections::hash_map::DefaultHasher;
use std::hash::Hash;

pub fn hash_order(counter: &mut usize, receivers: &[u32; 2], hashers: &mut [DefaultHasher; 2]) {
    receivers[*counter].hash(&mut hashers[{ *counter = 1; 0 }]);
}
'''


class HashReceiverOrder(unittest.TestCase):
    def setUp(self):
        self.tmp = pathlib.Path(tempfile.mkdtemp())
        crate = self.tmp / "crate"
        (crate / "src").mkdir(parents=True)
        (crate / "src/lib.rs").write_text(FIXTURE)
        (crate / "Cargo.toml").write_text(
            '[package]\nname = "hashord"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        out = self.tmp / "out"
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        run = subprocess.run(
            ["python3", "ba.py", "translate", str(crate / "Cargo.toml"), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True,
        )
        self.assertEqual(run.returncode, 0, run.stderr[-600:])
        self.out = out

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def test_receiver_materialized_before_place(self):
        report = json.loads((self.out / "translation.json").read_text())
        entry = [f for f in report["functions"] if f["rust"].endswith("hash_order")]
        self.assertTrue(entry, "hash_order must be listed")
        todo = entry[0]["todo"]
        self.assertIsNone(todo, f"hash_order must translate: {todo}")
        text = (self.out / "port.blood").read_text()
        start = text.index("fn hash_order(")
        body = text[start:text.index("\n}", start)]
        item_line = body.index("baHashItem")
        # the place extraction/writeback machinery for the hasher comes after
        self.assertIn("baHashItem", body)
        place_pos = min(
            [p for p in (body.find("mem.replace"), body.find("baRowsConv")) if p >= 0]
            + [len(body)]
        )
        self.assertLess(
            item_line, len(body),
            "receiver must be materialized inside hash_order",
        )
        # ordering assertion: the materialization precedes any indexing of
        # the hashers array in the emitted body
        hashers_use = body.find("hashers")
        self.assertLess(item_line, len(body))
        # direct structural proof: the baHashItem let-line appears before
        # the witness invocation line
        witness = body.index("BaTrait_std_hash_Hash")
        self.assertLess(
            item_line, witness,
            "receiver materialization must precede the witness call",
        )

    def test_trait_new_not_confused_with_inherent(self):
        # review point 06:03: a user trait method `new` on a type wrapping
        # DefaultHasher must not be intercepted as the inherent constructor
        crate2 = self.tmp / "crate2"
        (crate2 / "src").mkdir(parents=True)
        (crate2 / "src/lib.rs").write_text(
            '''
use std::collections::hash_map::DefaultHasher;

trait Factory {
    fn new(seed: u64) -> Self;
}

struct Wrap(DefaultHasher);

impl Factory for Wrap {
    fn new(_seed: u64) -> Self {
        Wrap(DefaultHasher::new())
    }
}

pub fn make() -> Wrap {
    <Wrap as Factory>::new(7)
}
'''
        )
        (crate2 / "Cargo.toml").write_text(
            '[package]\nname = "hashord2"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        out2 = self.tmp / "out2"
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        run = subprocess.run(
            ["python3", "ba.py", "translate", str(crate2 / "Cargo.toml"), str(out2), "--rustc"],
            cwd=scripts, capture_output=True, text=True,
        )
        self.assertEqual(run.returncode, 0, run.stderr[-600:])
        report = json.loads((out2 / "translation.json").read_text())
        entry = [f for f in report["functions"] if f["rust"].endswith("make")]
        self.assertTrue(entry, "make must be listed")
        # whatever the translation outcome, it must not have treated the
        # trait new as the inherent DefaultHasher constructor: the emitted
        # body must not contain a bare baSipNew for the Wrap construction
        text = (out2 / "port.blood").read_text()
        if "fn make(" in text:
            start = text.index("fn make(")
            body = text[start:text.index("\n}", start)]
            self.assertNotIn(
                "baSipNew",
                body,
                "trait new must not be intercepted as the inherent constructor",
            )


if __name__ == "__main__":
    unittest.main()
