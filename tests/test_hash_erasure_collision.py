"""Same-named types in distinct modules erase to disambiguated Blood names:
the Hash witnesses must forward to the correct bodies even when the erased
implementor names collide up to the numeric suffix."""
import json
import os
import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest

REAL = pathlib.Path(
    os.environ.get("BA_ALGORITHMS_CHECKOUT", "clones/Rust")
) / "src/data_structures/probabilistic/bloom_filter.rs"


@unittest.skipUnless(
    shutil.which("cargo") and REAL.exists(), "cargo and TheAlgorithms checkout required"
)
class HashErasureCollision(unittest.TestCase):
    def test_colliding_witnesses_forward_correctly(self):
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        crate = tmp / "c"
        (crate / "src").mkdir(parents=True)
        shutil.copy(REAL, crate / "src/bloom_filter.rs")
        # two distinct modules each defining a type named Item with its own
        # handwritten Hash impl: after erasure both are "Item"-like, so the
        # witnesses must not mix up the forwarding targets
        (crate / "src/lib.rs").write_text(
            "pub mod bloom_filter;\npub mod alpha;\npub mod beta;\n"
        )
        body = """
pub struct Item {
    pub key: u32,
}
impl std::hash::Hash for Item {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        state.write_u32(self.key.wrapping_add(MAGIC));
    }
}
pub fn hash_item(x: u32) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    let item = Item { key: x };
    let mut hasher = DefaultHasher::new();
    std::hash::Hash::hash(&item, &mut hasher);
    std::hash::Hasher::finish(&hasher)
}
"""
        (crate / "src/alpha.rs").write_text("const MAGIC: u32 = 11;\n" + body)
        (crate / "src/beta.rs").write_text("const MAGIC: u32 = 977;\n" + body)
        (crate / "Cargo.toml").write_text(
            '[package]\nname = "ec"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        out = tmp / "out"
        subprocess.run(
            ["python3", "ba.py", "translate", str(crate / "Cargo.toml"), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True,
        )
        self.assertTrue((out / "translation.json").exists(), "translation must succeed")
        text = (out / "port.blood").read_text()
        impls = sorted(set(re.findall(r"impl BaTrait_std_hash_Hash for (Item\w*)", text)))
        self.assertEqual(len(impls), 2, f"both erased items need witnesses: {impls}")
        # the two forwarding targets must differ and match the module bodies
        forward = re.findall(
            r"impl BaTrait_std_hash_Hash for (Item\w*) \{\s*fn hash_std__hash__DefaultHasher\(arg0: Self, mut arg1: BaSip\) -> \(\) \{\s*(\w+)\(", text)
        self.assertEqual(len(forward), 2)
        targets = dict(forward)
        names = sorted(targets.values())
        self.assertNotEqual(names[0], names[1], "forwarding targets must differ")
        self.assertTrue(any("alpha" in n for n in names), names)
        self.assertTrue(any("beta" in n for n in names), names)


if __name__ == "__main__":
    unittest.main()
