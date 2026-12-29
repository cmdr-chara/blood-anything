"""Cross-crate instantiation of generic bodies through MIR inlining.

A local generic calling another crate's generic reuses the external MIR
body with the substitution rustc proves. The soundness gate is destruction:
a drop of the parametric value is inert only when T: Copy is proven in the
caller's environment (Copy and Drop are mutually exclusive in Rust), while
Clone without Copy leaves the destruction unproven and the refusal
propagates to every dependent.
"""
import json
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

DEP_LIB = """
pub fn duplicate<T: Copy>(x: T) -> T {
    x.clone()
}

pub fn duplicate_clone<T: Clone>(x: T) -> T {
    x.clone()
}

// The input moves in and is cloned exactly once inside: any implicit
// duplication of the moved value would apply the custom clone twice.
pub fn pair_clone<T: Clone>(x: T) -> (T, T) {
    let y = x.clone();
    (x, y)
}
"""

APP_LIB = """
pub fn gen_dup<T: Copy>(x: T) -> T {
    dep::duplicate(x)
}

pub fn gen_dup_two<T: Copy>(x: T) -> T {
    dep::duplicate(dep::duplicate(x))
}

pub fn gen_clone_only<T: Clone>(x: T) -> T {
    dep::duplicate_clone(x)
}

pub fn entry(x: u32) -> u32 {
    let r = gen_dup((x % 50) as u64);
    (r % 50) as u32
}

pub fn entry_two(x: u32) -> u32 {
    let r = gen_dup_two((x % 50) as u64);
    (r % 50) as u32
}

#[derive(Copy)]
pub struct Cp(pub u64);
impl Clone for Cp {
    fn clone(&self) -> Self { Cp(self.0 + 1) }
}

pub fn gen_dup_cp(x: u64) -> u64 {
    let r = gen_dup(Cp(x % 50));
    r.0
}

pub struct Nc(pub u64);
impl Clone for Nc {
    fn clone(&self) -> Self { Nc(self.0 + 1) }
}

// Exactly one custom clone runs: a = original, b = clone — 2x+1.
pub fn pair_nc(x: u64) -> u64 {
    let (a, b) = dep::pair_clone(Nc(x % 50));
    a.0 + b.0
}

pub struct Dropped(pub u64);
impl Clone for Dropped {
    fn clone(&self) -> Self { Dropped(self.0) }
}
impl Drop for Dropped {
    fn drop(&mut self) {}
}

pub fn neg_nested_drop(x: u64) -> u64 {
    let v = vec![Dropped(x % 50)];
    let r = gen_clone_only(v);
    r[0].0
}

pub fn neg_clone_only_direct(x: u64) -> u64 {
    let r = gen_clone_only(vec![x % 50]);
    r[0]
}
"""


def translate_workspace(temporary):
    root = Path(temporary)
    dep = root / "dep"
    app = root / "app"
    for crate, name in ((dep, "dep"), (app, "app")):
        (crate / "src").mkdir(parents=True)
        (crate / "Cargo.toml").write_text(
            f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n'
        )
    (dep / "src/lib.rs").write_text(DEP_LIB)
    (app / "src/lib.rs").write_text(APP_LIB)
    with open(app / "Cargo.toml", "a") as handle:
        handle.write('\n[dependencies]\ndep = { path = "../dep" }\n')
    out = root / "out"
    subprocess.run(
        ["python3", "skills/blood-anything/scripts/ba.py", "translate",
         "--rustc", str(app / "Cargo.toml"), str(out)],
        cwd=Path(__file__).parent.parent, capture_output=True, text=True,
        check=True, timeout=240,
    )
    return out


class CrossCrateInstantiation(unittest.TestCase):
    def test_copy_proven_generic_inlines_and_refuses_clone_only(self):
        with tempfile.TemporaryDirectory() as temporary:
            out = translate_workspace(temporary)
            blood = (out / "port.blood").read_text()
            data = json.loads((out / "translation.json").read_text())
            by_name = {f["name"]: f for f in data["functions"]}

            # The generic survives with the witness dispatch preserved:
            # even for a Copy type the custom clone runs, never a copy.
            self.assertIn(
                "pub fn gen_dup<T: Copy + BaTrait_std_clone_Clone>", blood)
            self.assertIn("BaTrait_std_clone_Clone.clone_op(baMirArg4_0)", blood)
            self.assertIsNone(by_name["gen_dup"]["todo"])
            self.assertIsNone(by_name["gen_dup_two"]["todo"])

            # Clone without Copy cannot prove destruction inert: the
            # refusal propagates transitively to the concrete instance and
            # its caller, and the port stays type-valid.
            # The demanded external body refuses Clone without Copy, and
            # the refusal reaches the generic dependent transitively.
            self.assertIn("blocked by", by_name["gen_clone_only"]["todo"] or "")
            self.assertIn("blocked by", by_name["neg_clone_only_direct"]["todo"] or "")
            self.assertNotIn("pub fn neg_clone_only_direct", blood)
            self.assertNotIn("pub fn neg_nested_drop", blood)

            # Observable user drop glue makes the type itself unsupported:
            # no model may erase it, not even nested inside a container.
            self.assertNotIn("pub struct Dropped", blood)

            subprocess.run(
                ["blood", "check", "port.blood"], cwd=out,
                capture_output=True, text=True, check=True,
            )

            # Direct calls to the generic itself, the two-level caller, the
            # concrete specialization, and the custom clone on a Copy type
            # — all against rustc's own behavior (clone of Cp adds one).
            (out / "direct_test.blood").write_text(
                "namespace baport\n\n"
                'test "cross crate" {\n'
                "    assert gen_dup(7u64) == 7u64\n"
                "    assert gen_dup_two(9u64) == 9u64\n"
                "    assert entry(42u32) == 42u32\n"
                "    assert entry_two(42u32) == 42u32\n"
                "    assert gen_dup_cp(0u64) == 1u64\n"
                "    assert gen_dup_cp(42u64) == 43u64\n"
                "    assert pair_nc(0u64) == 1u64\n"
                "    assert pair_nc(10u64) == 21u64\n"
                "    assert pair_nc(42u64) == 85u64\n"
                "}\n")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", Path(temporary) / "db"],
                cwd=out, capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
