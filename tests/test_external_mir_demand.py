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

// Mutable state through a reference input: the writeback must reach the
// caller exactly once per iteration, never snapshotted or dropped.
pub fn consume_accumulate<D: Source<Out = u64>>(d: &D, acc: &mut u64, n: u64) {
    let mut i = 0u64;
    while i < n {
        *acc += d.produce();
        i += 1;
    }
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

// Direct concrete call to the external generic, no local generic in
// between: the substitution rustc proves is fully monomorphic here.
pub fn entry_direct(x: u64) -> u64 {
    dep::consume(&dep::make::<Marker>(x % 90), 2)
}

pub fn entry_accumulate(x: u64) -> u64 {
    let mut acc = x % 7;
    dep::consume_accumulate(&dep::make::<Marker>(x % 90), &mut acc, 3);
    acc
}

pub fn harvest_accumulate<E>(base: u64) -> u64 {
    let mut acc = base % 7;
    dep::consume_accumulate(&dep::make::<E>(base % 90), &mut acc, 3);
    acc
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


ORACLE_MAIN = """
fn main() {
    let base = 42u64;
    println!("entry={}", app::entry(base));
    println!("entry_result={}", app::entry_result(base));
    println!("entry_result_zero={}", app::entry_result_zero(base));
    println!("entry_counted={}", app::entry_counted(base));
    println!("entry_counted_two={}", app::entry_counted_two(base));
    println!("entry_direct={}", app::entry_direct(base));
    println!("entry_accumulate={}", app::entry_accumulate(base));
    println!("harvest_result={}", app::harvest_result::<app::Marker>(base));
    println!("harvest_counted={}", app::harvest_counted::<app::Marker>(7));
    println!("harvest_accumulate={}", app::harvest_accumulate::<app::Marker>(base));
}
"""


def cargo_oracle(temporary):
    root = Path(temporary)
    oracle = root / "oracle"
    (oracle / "src").mkdir(parents=True)
    (oracle / "Cargo.toml").write_text(
        '[package]\nname = "oracle"\nversion = "0.1.0"\nedition = "2021"\n'
        '\n[dependencies]\napp = { path = "../app" }\n'
    )
    (oracle / "src/main.rs").write_text(ORACLE_MAIN)
    run = subprocess.run(
        ["cargo", "+nightly-2026-10-01", "run", "--offline", "--quiet"],
        cwd=oracle, capture_output=True, text=True, timeout=240,
    )
    assert run.returncode == 0, run.stderr[-400:]
    return dict(
        line.split("=", 1) for line in run.stdout.strip().splitlines()
    )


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
                "entry_counted", "entry_counted_two", "entry_direct",
                "entry_accumulate", "harvest_accumulate",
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

            # Every expectation is rustc's own output on the same inputs,
            # including the Err arm, the &mut writeback accumulation, the
            # direct concrete call and the direct generic invocations.
            oracle = cargo_oracle(temporary)
            cases = [
                ("entry(42u64)", oracle["entry"]),
                ("entry_result(42u64)", oracle["entry_result"]),
                ("entry_result_zero(42u64)", oracle["entry_result_zero"]),
                ("entry_counted(42u64)", oracle["entry_counted"]),
                ("entry_counted_two(42u64)", oracle["entry_counted_two"]),
                ("entry_direct(42u64)", oracle["entry_direct"]),
                ("entry_accumulate(42u64)", oracle["entry_accumulate"]),
                ("harvest_result<Marker>(42u64)", oracle["harvest_result"]),
                ("harvest_counted<Marker>(7u64)", oracle["harvest_counted"]),
                ("harvest_accumulate<Marker>(42u64)", oracle["harvest_accumulate"]),
            ]
            assertions = "".join(
                f"    assert {call} == {value}u64\n" for call, value in cases
            )
            (out / "direct_test.blood").write_text(
                "namespace baport\n\n"
                'test "external demand" {\n'
                + assertions
                + "}\n")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", Path(temporary) / "db"],
                cwd=out, capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


    def test_declaration_order_independence(self):
        # Reversing the dependency declarations changes neither which
        # bodies translate nor the drain of the demand queue: inventory
        # composition must be a function of use, not of declaration order.
        import re

        def blocks(source):
            parts = re.split(r"\n\n(?=pub )", source)
            return [p for p in parts if p.strip()]

        with tempfile.TemporaryDirectory() as forward, tempfile.TemporaryDirectory() as backward:
            outs = []
            for temporary, reverse in ((forward, False), (backward, True)):
                root = Path(temporary)
                dep = root / "dep"
                app = root / "app"
                for crate, name in ((dep, "dep"), (app, "app")):
                    (crate / "src").mkdir(parents=True)
                    (crate / "Cargo.toml").write_text(
                        f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n'
                    )
                dep_parts = blocks(DEP_LIB)
                if reverse:
                    dep_parts = list(reversed(dep_parts))
                (dep / "src/lib.rs").write_text("\n\n".join(dep_parts))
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
                outs.append(out)
            statuses = []
            for out in outs:
                data = json.loads((out / "translation.json").read_text())
                statuses.append({
                    f["name"]: bool(f.get("todo")) for f in data["functions"]
                })
            self.assertEqual(statuses[0], statuses[1])


if __name__ == "__main__":
    unittest.main()
