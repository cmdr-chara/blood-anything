"""Demanded external MIR bodies: positional generics from another crate.

A non-workspace dependency's generic bodies are rendered on demand when
inlining cannot express them, with recursion refused transitively. The
probe exercises dispatch through the witness bound, both Result arms in
the fail channel, direct calls to the generic itself, specializations
and two-level callers — all checked natively against rustc's behavior.
"""
import json
import subprocess
import tempfile
import unittest
from pathlib import Path

DEP_LIB = """
pub trait Source {
    type Out;
    fn produce(&self) -> Self::Out;
}

pub struct Carrier<E> {
    pub base: u64,
    pub marker: core::marker::PhantomData<E>,
}

impl<E> Source for Carrier<E> {
    type Out = u64;
    fn produce(&self) -> u64 {
        self.base
    }
}

pub fn make<E>(base: u64) -> Carrier<E> {
    Carrier { base, marker: core::marker::PhantomData }
}

pub fn consume<D: Source<Out = u64>>(d: &D, n: u64) -> u64 {
    if n == 0 { d.produce() } else { d.produce() + n }
}

pub fn consume_rec<D: Source<Out = u64>>(d: &D, n: u64) -> u64 {
    if n == 0 { d.produce() } else { consume_rec(d, n - 1) + d.produce() }
}

pub fn consume_result<D: Source<Out = u64>>(d: &D, n: u64) -> Result<u64, u64> {
    if n == 0 {
        Err(d.produce())
    } else {
        Ok(d.produce() + n)
    }
}

pub fn consume_counted<D: Source<Out = u64>>(d: &D, n: u64) -> u64 {
    let mut total = 0u64;
    let mut i = 0u64;
    while i < n {
        total += d.produce();
        i += 1;
    }
    total
}
"""

APP_LIB = """
pub fn harvest<E>(base: u64) -> u64 {
    dep::consume(&dep::make::<E>(base % 90), 2)
}

pub fn harvest_rec<E>(base: u64) -> u64 {
    dep::consume_rec(&dep::make::<E>(base % 90), 2)
}

pub struct Marker;

pub fn entry(x: u64) -> u64 {
    harvest::<Marker>(x)
}

pub fn entry_rec(x: u64) -> u64 {
    harvest_rec::<Marker>(x)
}

pub fn harvest_result<E>(base: u64) -> u64 {
    match dep::consume_result(&dep::make::<E>(base % 90), 2) {
        Ok(v) => v + 1000,
        Err(e) => e + 2000,
    }
}

pub fn harvest_result_zero<E>(base: u64) -> u64 {
    match dep::consume_result(&dep::make::<E>(base % 90), 0) {
        Ok(v) => v + 1000,
        Err(e) => e + 2000,
    }
}

pub fn harvest_counted<E>(base: u64) -> u64 {
    dep::consume_counted(&dep::make::<E>(base % 90), 3)
}

pub fn entry_result(x: u64) -> u64 {
    harvest_result::<Marker>(x)
}

pub fn entry_result_zero(x: u64) -> u64 {
    harvest_result_zero::<Marker>(x)
}

pub fn entry_counted(x: u64) -> u64 {
    harvest_counted::<Marker>(x)
}

pub fn entry_counted_two(x: u64) -> u64 {
    entry_counted(x) + harvest_counted::<Marker>(x)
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


class ExternalMirDemand(unittest.TestCase):
    def test_result_arms_generic_direct_and_recursive_refusal(self):
        with tempfile.TemporaryDirectory() as temporary:
            out = translate_workspace(temporary)
            data = json.loads((out / "translation.json").read_text())
            blood = (out / "port.blood").read_text()
            by_name = {f["name"]: f for f in data["functions"]}

            # Linear, Result and loop-carried bodies all translate: the
            # generic itself, its specialization and both caller levels.
            for name in (
                "harvest", "entry", "harvest_result", "harvest_result_zero",
                "harvest_counted", "entry_result", "entry_result_zero",
                "entry_counted", "entry_counted_two",
            ):
                self.assertIsNone(by_name[name]["todo"], name)

            # The direct generic forms survive rather than only the
            # concrete specializations.
            self.assertIn("pub fn harvest_result<E>", blood)
            self.assertIn("pub fn harvest_counted<E>", blood)

            # Recursion the machine evaluator cannot expand is refused,
            # and the refusal propagates transitively through both levels.
            self.assertIn("blocked by", by_name["harvest_rec"]["todo"] or "")
            self.assertIn("blocked by", by_name["entry_rec"]["todo"] or "")
            self.assertNotIn("pub fn harvest_rec<E>", blood)

            subprocess.run(
                ["blood", "check", "port.blood"], cwd=out,
                capture_output=True, text=True, check=True,
            )

            # rustc oracles with base 42 (produce = 42): the Ok arm of
            # consume_result adds 2 then 1000, the Err arm adds 2000, the
            # counted loop multiplies by 3, the two-level caller doubles.
            (out / "direct_test.blood").write_text(
                "namespace baport\n\n"
                'test "external demand" {\n'
                "    assert entry(42u64) == 44u64\n"
                "    assert entry_result(42u64) == 1044u64\n"
                "    assert entry_result_zero(42u64) == 2042u64\n"
                "    assert entry_counted(42u64) == 126u64\n"
                "    assert entry_counted_two(42u64) == 252u64\n"
                "    assert harvest_result<Marker>(42u64) == 1044u64\n"
                "    assert harvest_counted<Marker>(7u64) == 21u64\n"
                "}\n")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", Path(temporary) / "db"],
                cwd=out, capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
