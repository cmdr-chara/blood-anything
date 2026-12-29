"""usize vs fixed-width integer collision through generic dispatch.

On x86-64 usize and u64 erase to the same Blood type. Distinct Rust impls
with different behavior cannot share one witness row: the translator must
either keep dispatch exact through rustc-resolved specialization or refuse
the dependents, in every source order. Statically resolved concrete calls
are already exact and need no witness at all.
"""
import itertools
import subprocess
import tempfile
import unittest
from pathlib import Path

CLI = [
    "/usr/bin/python3",
    Path(__file__).parent.parent / "skills/blood-anything/scripts/ba.py",
    "translate",
    "--rustc",
]

def target_fixed_int():
    """The fixed-width integer erasing to the same Blood type as usize."""
    cfg = subprocess.run(
        ["rustc", "--print", "cfg"], capture_output=True, text=True
    ).stdout
    width = "64"
    for line in cfg.splitlines():
        if line.startswith("target_pointer_width="):
            width = line.split('"')[1]
    return {"64": "u64", "32": "u32", "16": "u16"}[width]


FIXED = target_fixed_int()

HEADER = (
    """
pub trait Token {
    fn token(&self) -> u64;
}

// usize and %s erase to the same Blood type on this target but are
// distinct Rust types with genuinely different behavior here.
impl Token for usize {
    fn token(&self) -> u64 { 11 }
}
impl Token for %s {
    fn token(&self) -> u64 { 22 }
}

pub fn call_token<T: Token>(v: &T) -> u64 {
    v.token()
}
"""
    % (FIXED, FIXED)
)

CALLERS = {
    "use_usize": """
pub fn use_usize(x: u32) -> u32 {
    let v: usize = (x % 7) as usize;
    (call_token(&v) % 50) as u32
}
""",
    "use_u64": """
pub fn use_u64(x: u32) -> u32 {
    let v: FIXEDTY = (x % 7) as FIXEDTY;
    (call_token(&v) % 50) as u32
}
""".replace("FIXEDTY", FIXED),
    "use_both": """
pub fn use_both(x: u32) -> u32 {
    let a: usize = (x % 7) as usize;
    let b: FIXEDTY = (x % 7) as FIXEDTY;
    ((call_token(&a) + call_token(&b)) % 50) as u32
}
""".replace("FIXEDTY", FIXED),
}

def rust_oracle():
    """Run the callers under rustc itself: the ground truth dispatch."""
    source = (
        HEADER
        + "".join(CALLERS.values())
        + """
fn main() {
    for x in [0u32, 5] {
        println!("{} {} {}", use_usize(x), use_u64(x), use_both(x));
    }
}
"""
    )
    with tempfile.TemporaryDirectory() as temporary:
        src = Path(temporary) / "oracle.rs"
        src.write_text(source)
        binary = Path(temporary) / "oracle"
        result = subprocess.run(
            ["rustc", str(src), "-o", str(binary)],
            capture_output=True, text=True,
        )
        if result.returncode != 0:
            return None
        lines = subprocess.check_output([str(binary)], text=True).splitlines()
    oracle = {}
    for line in lines:
        a, b, c = line.split()
        oracle.setdefault("use_usize", int(a))
        oracle.setdefault("use_u64", int(b))
        oracle.setdefault("use_both", int(c))
    return oracle


EXPECTED = rust_oracle() or {"use_usize": 11, "use_u64": 22, "use_both": 33}


def translate(temporary, source):
    crate = Path(temporary) / "crate"
    (crate / "src").mkdir(parents=True)
    (crate / "Cargo.toml").write_text(
        '[package]\nname = "coltest"\nversion = "0.1.0"\nedition = "2021"\n'
    )
    (crate / "src/lib.rs").write_text(source)
    port = Path(temporary) / "port"
    subprocess.run(
        [*CLI, crate / "Cargo.toml", port],
        capture_output=True, text=True, check=True,
    )
    return port


class ErasedTypeCollision(unittest.TestCase):
    def test_dispatch_exact_in_every_order(self):
        # All six permutations of the three callers: dispatch must be
        # exact — usize yields 11, u64 yields 22 — or the dependents must
        # fall. Source order must never change the outcome.
        outcomes = set()
        for order in itertools.permutations(CALLERS):
            with tempfile.TemporaryDirectory() as temporary:
                source = HEADER + "".join(CALLERS[name] for name in order)
                port = translate(temporary, source)
                blood = (port / "port.blood").read_text()
                subprocess.run(
                    ["blood", "check", "port.blood"], cwd=port,
                    capture_output=True, text=True, check=True,
                )
                present = tuple(
                    name for name in CALLERS if f"pub fn {name}" in blood
                )
                # Either everyone dispatches or the ambiguous dependents
                # fall: a partial outcome would mean order-dependent luck.
                outcome = []
                if len(present) == 3:
                    lines = []
                    for x in [0, 5]:
                        for name, expect in EXPECTED.items():
                            lines.append(f"assert {name}({x}u32) == {expect}u32")
                    (port / "direct_test.blood").write_text(
                        "namespace baport\n\ntest \"collision\" {\n    "
                        + "\n    ".join(lines)
                        + "\n}\n")
                    result = subprocess.run(
                        ["blood", "test", "--engine", "native",
                         "--db", Path(temporary) / "db"],
                        cwd=port, capture_output=True, text=True,
                    )
                    self.assertEqual(
                        result.returncode, 0,
                        f"order {order}: " + result.stdout + result.stderr)
                    outcome.append("dispatched")
                else:
                    outcome.append(f"refused:{present}")
                outcomes.add(tuple(outcome))
        self.assertEqual(
            len(outcomes), 1,
            f"order-dependent outcomes across permutations: {outcomes}")

    def test_no_witness_row_for_erased_type(self):
        # The genuinely ambiguous witness rows must never exist: two impls
        # for the same Blood type with different behavior cannot merge.
        with tempfile.TemporaryDirectory() as temporary:
            source = HEADER + "".join(CALLERS.values())
            port = translate(temporary, source)
            blood = (port / "port.blood").read_text()
            self.assertNotIn("impl BaTrait_Token for", blood)


if __name__ == "__main__":
    unittest.main()
