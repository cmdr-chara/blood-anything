"""Compare the pinned itertools ArrayBuilder with Rust, including affine items."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_const_param_arrays import CLI, TOOLCHAIN, installed

ITERTOOLS = Path(os.environ.get("ITERTOOLS_REPO", Path.home() / "repos/clones/itertools"))

RUST = r"""
#![allow(dead_code)]
#[path = "@SOURCE@"]
mod next_array;
"""

ORACLE = r"""

pub fn ba_oracle() {
    fn run<T: Clone, const N: usize>(ty: &str, items: &[T], show: fn(&T) -> String) {
        for count in 0..=N {
            for again in 0..=N {
                let mut b = ArrayBuilder::<T, N>::new();
                for v in &items[..count] { b.push(v.clone()); }
                let first = b.take();
                let kept = b.len;
                let rest = if first.is_some() { again } else { again.min(N - count) };
                for v in &items[4..4 + rest] { b.push(v.clone()); }
                let second = b.take();
                println!("test \"{ty} {N} {count} {again}\" {{");
                println!("    let b = next_array__ArrayBuilder_T__N__new<{ty}, K{N}>()");
                for v in &items[..count] { println!("    next_array__ArrayBuilder_T__N__push<{ty}, K{N}>(mut b, {})", show(v)); }
                check(ty, N, "first", &first, show);
                println!("    assert b.len == {kept}u64");
                for v in &items[4..4 + rest] { println!("    next_array__ArrayBuilder_T__N__push<{ty}, K{N}>(mut b, {})", show(v)); }
                check(ty, N, "second", &second, show);
                println!("    assert b.len == {}u64\n}}", b.len);
            }
        }
    }
    fn check<T, const N: usize>(ty: &str, n: usize, name: &str, got: &Option<[T; N]>, show: fn(&T) -> String) {
        println!("    let {name}: Option<Vec<{ty}>> = next_array__ArrayBuilder_T__N__take<{ty}, K{n}>(mut b)");
        match got {
            None => println!("    assert {name}.is_none()"),
            Some(values) => {
                println!("    match move {name} {{ .Some(got) => {{\n        assert got.len() == {N}u64");
                for (i, v) in values.iter().enumerate() { println!("        assert got[{i}] == {}", show(v)); }
                println!("    }}, .None => {{ assert false }} }}");
            }
        }
    }
    let texts: Vec<String> = (0..8).map(|i| "x".repeat(i) + "è").collect();
    let nums: Vec<u32> = (0..8).map(|i| i * 536870911).collect();
    let text = |v: &String| format!("(\"{v}\").clone()");
    let num = |v: &u32| format!("{v}u32");
    run::<_, 0>("str", &texts, text);
    run::<_, 1>("str", &texts, text);
    run::<_, 4>("str", &texts, text);
    run::<_, 0>("u32", &nums, num);
    run::<_, 3>("u32", &nums, num);
}
"""


@unittest.skipUnless(installed() and ITERTOOLS.exists(), "requires Blood, pinned rustc and the pinned itertools checkout")
class ArrayBuilder(unittest.TestCase):
    def test_new_push_take(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run([*CLI, ITERTOOLS / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            items = {f["name"]: f for f in json.loads((port / "translation.json").read_text())["functions"]}
            for name in ["new", "push", "take"]:
                self.assertIsNone(items[f"next_array__ArrayBuilder_T__N__{name}"]["todo"], name)
            source = root / "next_array.rs"
            source.write_text((ITERTOOLS / "src/next_array.rs").read_text() + ORACLE)
            (root / "main.rs").write_text(RUST.replace("@SOURCE@", source.name) + "fn main() { next_array::ba_oracle() }\n")
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2021", "-Awarnings", root / "main.rs", "-o", root / "oracle"], check=True)
            cases = subprocess.check_output([root / "oracle"], text=True)
            keys = "".join(
                f"struct K{n} {{}}\nimpl BaConst_usize for K{n} {{ fn value() -> u64 {{ {n} }} }}\n" for n in [0, 1, 3, 4]
            )
            (port / "builder.blood").write_text("namespace baport\n" + keys + cases)
            (port / "overflow.blood").write_text("""namespace baport
struct K9 {}
impl BaConst_usize for K9 { fn value() -> u64 { 1 } }
test "push past the end traps" {
    let b = next_array__ArrayBuilder_T__N__new<u32, K9>()
    next_array__ArrayBuilder_T__N__push<u32, K9>(mut b, 1u32)
    next_array__ArrayBuilder_T__N__push<u32, K9>(mut b, 2u32)
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            run = lambda name: subprocess.run(
                ["blood", "--db", str(root / f"{name}-db"), "test", "--engine", "native", f"{name}.blood"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            good, count = run("builder"), cases.count('test "')
            output = good.stdout + good.stderr
            self.assertIn(f"executed={count} passed={count} failed=0 skipped=0 refused=0", output, output[-4000:])
            bad = run("overflow")
            self.assertIn("executed=1 passed=0 failed=1", bad.stdout + bad.stderr)


if __name__ == "__main__":
    unittest.main()
