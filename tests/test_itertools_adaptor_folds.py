"""Folds of the itertools adaptors against Rust.

The translator emits the iterators and the adaptor bodies. An app cannot build
an adaptor that stores a closure yet, so the calls below are written in Blood.
"""
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest
from tests.fold_witness import folded, streamed

REPO = pathlib.Path(__file__).resolve().parent.parent
ITERTOOLS = pathlib.Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", REPO.parent / "clones/itertools"))
CARGO = ["rustup", "run", "nightly-2026-10-01", "cargo"]
CASES = [[], [4], [3, 1, 2], [8, 6, 9, 5, 5], [1, 3, 3, 2, 4], [2, 2, 2], [12, 8, 7, 4, 1, 16],
    [1, 2, 3, 4, 5, 6, 7, 8, 1, 2, 3, 9]]

RES = "std.Result<u64, u64>"
FOLD_RES = "|a, r| a * 31 + match r { Ok(v) => v, Err(e) => e + 7 }"
RES_LAMBDA = "{ (move a: u64, move r: " + RES + ") -> u64 => a * 31 + (match move r { .Ok(v) => v, .Err(e) => e + 7 }) }"

# name: item is Result, Rust adaptor, Rust reducer, Blood call
FOLDS = {
    "Positions": (False, "positions(|v| v % 2 == 1)", "|a, i| a * 31 + i as u64",
        "adaptors__Positions_I__F__fold(move Positions<IT, Odd> { iter: Ext_std__iter__Enumerate<IT> { iter: SRC, count: 0 }, f: Odd {} }, 1u64, { (move a: u64, i: u64) -> u64 => a * 31 + i })"),
    "FilterOk": (True, "filter_ok(|v| v % 4 == 0)", FOLD_RES,
        "adaptors__FilterOk_I__F__fold(move FilterOk<IT, Fourth> { iter: SRC, f: Fourth {} }, 1u64, " + RES_LAMBDA + ")"),
    "FilterMapOk": (True, "filter_map_ok(|v| if v % 4 == 0 { Some(v + 1) } else { None })", FOLD_RES,
        "adaptors__FilterMapOk_I__F__fold(move FilterMapOk<IT, FourthNext> { iter: SRC, f: FourthNext {} }, 1u64, " + RES_LAMBDA + ")"),
    "MapOk": (True, "map_ok(|v| v + 3)", FOLD_RES,
        "adaptors__map__MapSpecialCase_I__R__fold(move MapSpecialCase<IT, AddThree> { iter: SRC, f: AddThree {} }, 1u64, HashRes {})"),
    "Coalesce": (False, "coalesce(|a, b| if a % 2 == b % 2 { Ok(a + b) } else { Err((a, b)) })", "|a, v| a * 31 + v",
        "adaptors__coalesce__CoalesceBy_I__F__C__fold<u64, IT, Parity, u64, Same, u64, Hash>(move CoalesceBy<IT, Parity, Same, u64, u64> { iter: SRC, last: .None, f: Parity {} }, 1u64, Hash {})"),
    "One": (False, "tuple_combinations::<(u64,)>()", "|a, t| a * 31 + t.0",
        "adaptors__Tuple1Combination_I__fold(move Tuple1Combination<IT> { iter: SRC }, 1u64, { (move a: u64, move t: BaTuple1<u64>) -> u64 => a * 31 + t.field0 })"),
    "Pairs": (False, "cartesian_product(vec![5u64, 6, 7])", "|a, t| (a * 31 + t.0 * 17 + t.1) % 1000003",
        "adaptors__Product_I__J__fold(move Product<IT, IT, u64> { a: SRC, a_cur: .None, b: pairIT(), b_orig: pairIT() }, 1u64, HashPair {})"),
}

for arity in range(2, 13):
    row = "(" + ", ".join(["u64"] * arity) + ")"
    total = "(a * 31 + " + " + ".join(f"t.{i} * {i + 2}" for i in range(arity)) + ") % 1000003"
    FOLDS[f"Tuple{arity}"] = (False, f"tuple_combinations::<{row}>()", f"|a, t| {total}",
        f"adaptors__Tuple{arity}Combination_I__fold(move tuple{arity}IT(SRC), 1u64, {{ (move a: u64, move t: {row}) -> u64 => {total} }})")

# next stays on next, even when the iterator has its own fold.
NEXTS = {
    "Positions": ("Positions", "u64", "a * 31 + v"),
    "FilterMapOk": ("FilterMapOk", RES, "a * 31 + (match move v { .Ok(x) => x, .Err(e) => e + 7 })"),
    "FilterOk": ("FilterOk", RES, "a * 31 + (match move v { .Ok(x) => x, .Err(e) => e + 7 })"),
}

STEPS = """/// c
#[derive(Clone, Copy)]
pub struct Steps { pub at: u64, pub end: u64 }
impl Iterator for Steps {
    type Item = Result<u64, u64>;
    fn next(&mut self) -> Option<Result<u64, u64>> {
        if self.at < self.end { self.at += 1; let v = self.at * 7 % 12; Some(if v % 2 == 0 { Ok(v) } else { Err(v + 100) }) } else { None }
    }
    fn fold<B, F: FnMut(B, Result<u64, u64>) -> B>(self, init: B, mut f: F) -> B { f(init, Ok(500)) }
}
/// d
pub fn use_steps(end: u64) -> bool { Steps { at: 0, end }.find_or_last(|_| false).is_some() }
"""

HELPERS = r'''namespace baport

pub struct Odd {}
@derive(Copy)
pub struct Fourth {}
pub struct FourthNext {}
pub struct HashRes {}
pub struct AddThree {}
pub struct Parity {}
pub struct Same {}
pub struct Hash {}
pub struct HashPair {}

impl BaFnMutV<u64, bool> for Odd { fn invoke(mut this: Self, move arg0: u64) -> bool { arg0 % 2 == 1 } }
impl BaFnMutR<u64, bool> for Fourth { fn invoke(mut this: Self, arg0: u64) -> bool { arg0 % 4 == 0 } }
impl BaFnMutV<u64, Option<u64>> for FourthNext {
    fn invoke(mut this: Self, move arg0: u64) -> Option<u64> { if arg0 % 4 == 0 { .Some(arg0 + 1) } else { .None } }
}
impl BaFnMutVV<u64, std.Result<u64, u64>, u64> for HashRes {
    fn invoke(mut this: Self, move arg0: u64, move arg1: std.Result<u64, u64>) -> u64 {
        arg0 * 31 + (match move arg1 { .Ok(v) => v, .Err(e) => e + 7 })
    }
}
impl BaTrait_adaptors_map_MapSpecialCaseFn<std.Result<u64, u64>, std.Result<u64, u64>> for AddThree {
    fn call_T(mut arg0: Self, move arg1: std.Result<u64, u64>) -> std.Result<u64, u64> {
        match move arg1 { .Ok(v) => .Ok(v + 3), .Err(e) => .Err(e) }
    }
}
impl BaTrait_adaptors_coalesce_CoalescePredicate<u64, u64> for Parity {
    fn coalesce_pair_Item_T(mut arg0: Self, move arg1: u64, move arg2: u64) -> std.Result<u64, (u64, u64)> {
        if arg1 % 2 == arg2 % 2 { .Ok(arg1 + arg2) } else { .Err((arg1, arg2)) }
    }
}
impl BaTrait_adaptors_coalesce_CountItem<u64, u64> for Same { fn new_T(move arg0: u64) -> u64 { arg0 } }
impl BaFnMutVV<u64, (u64, u64), u64> for HashPair {
    fn invoke(mut this: Self, move arg0: u64, move arg1: (u64, u64)) -> u64 { (arg0 * 31 + arg1.0 * 17 + arg1.1) % 1000003 }
}
impl BaFnMutVV<u64, u64, u64> for Hash { fn invoke(mut this: Self, move arg0: u64, move arg1: u64) -> u64 { arg0 * 31 + arg1 } }
'''


def rust_iterator(name, result, reverse):
    item = "Result<u64, u64>" if result else "u64"
    value = "if v % 2 == 0 { Ok(v) } else { Err(v + 100) }" if result else "v"
    fold = f"""    fn fold<B, F: FnMut(B, {item}) -> B>(self, init: B, mut f: F) -> B {{
        let mut acc = init;
        let mut i = self.items.len();
        while i > self.at {{ i -= 1; let v = self.items[i]; if v != 9 {{ acc = f(acc, {value}); }} }}
        acc
    }}
""" if reverse else ""
    return f"""/// i
#[derive(Clone)]
pub struct {name} {{ pub items: Vec<u64>, pub at: usize }}
impl Iterator for {name} {{
    type Item = {item};
    fn next(&mut self) -> Option<{item}> {{
        if self.at < self.items.len() {{ let v = self.items[self.at]; self.at += 1; Some({value}) }} else {{ None }}
    }}
{fold}}}
/// d
pub fn use_{name.lower()}(items: Vec<u64>) -> bool {{ {name} {{ items, at: 0 }}.find_or_last(|_| false).is_some() }}
"""


def blood_fold(name, result, reverse):
    item = RES if result else "u64"
    return folded(name, item, f"local_probe__{name}_fold", view=True) if reverse else streamed(name, item)


def combinations(name, arity):
    clone = lambda value: f"BaTrait_std_clone_Clone.clone_op({value})"
    if arity == 0:
        return f"""
impl BaTrait_std_clone_Clone for {name} {{
    fn clone_op(arg0: Self) -> Self {{ {name} {{ items: arg0.items.clone(), at: arg0.at }} }}
}}

pub fn pair{name}() -> {name} {{
    let items: Vec<u64> = [5, 6, 7]
    {name} {{ items: items, at: 0 }}
}}
"""
    text = f"""
impl BaTrait_std_clone_Clone for {name} {{
    fn clone_op(arg0: Self) -> Self {{ {name} {{ items: arg0.items.clone(), at: arg0.at }} }}
}}

pub fn tuple1{name}(move iter: {name}) -> Tuple1Combination<{name}> {{ Tuple1Combination<{name}> {{ iter: iter }} }}
"""
    for size in range(2, arity + 1):
        text += f"""
pub fn tuple{size}{name}(move iter: {name}) -> Tuple{size}Combination<{name}, u64> {{
    let first: Option<u64> = BaTrait_std_iter_Iterator.next(mut iter)
    let copy: {name} = {clone("iter")}
    Tuple{size}Combination<{name}, u64> {{ item: first, iter: copy, c: tuple{size - 1}{name}(move iter) }}
}}
"""
    return text


@unittest.skipUnless(ITERTOOLS.is_dir() and shutil.which("blood"), "requires Blood and pinned itertools")
class ItertoolsAdaptorFolds(unittest.TestCase):
    def test_adaptor_folds_match_rust(self):
        with tempfile.TemporaryDirectory(prefix="ba-adaptor-folds-") as holder:
            root = pathlib.Path(holder)
            crate = root / "itertools"
            shutil.copytree(ITERTOOLS, crate, ignore=shutil.ignore_patterns("target", ".git"))
            probe, helpers = "//! probe\nuse crate::Itertools;\n", HELPERS
            main, checks = [], []
            for kind in ("Rev", "Fwd"):
                for fold, (result, adaptor, reducer, call) in FOLDS.items():
                    name = kind + fold
                    probe += rust_iterator(name, result, kind == "Rev")
                    helpers += blood_fold(name, result, kind == "Rev")
                    if fold == "Pairs" or fold.startswith("Tuple"):
                        helpers += combinations(name, 0 if fold == "Pairs" else int(fold[5:]))
                    source = f"move {name} {{ items: items, at: 0 }}"
                    helpers += f"\npub fn run_{name}(move items: Vec<u64>) -> u64 {{\n    {call.replace('SRC', source).replace('IT', name)}\n}}\n"
                    for case in CASES:
                        adaptor = adaptor.replace("(vec![5u64, 6, 7])", f"({name} {{ items: vec![5, 6, 7], at: 0 }})")
                        main.append(f'    println!("{{}}", {name} {{ items: vec!{case}, at: 0 }}.{adaptor}.fold(1u64, {reducer}));')
                        checks.append((kind, fold, case))
            probe += STEPS
            for kind in ("Rev", "Fwd"):
                for fold, (adaptor_type, item, step) in NEXTS.items():
                    _, adaptor, reducer, call = FOLDS[fold]
                    copied = fold == "FilterOk"
                    name = "Steps" if copied else kind + fold
                    built = call[call.index("(move ") + 6:call.index(", 1u64")]
                    source = "move Steps { at: 0, end: items.len() * 5 }" if copied else f"move {name} {{ items: items, at: 0 }}"
                    built = built.replace("SRC", source).replace("IT", name)
                    helpers += f"""
pub fn run_{kind}Next{fold}(move items: Vec<u64>) -> u64 {{
    let it = {built}
    let a: u64 = 1
    while true {{
        let got: Option<{item}> = adaptors__{adaptor_type}_I__F__next(mut it)
        match move got {{ .Some(v) => {{ a = ({step}) % 1000003 }}, .None => break }}
    }}
    a
}}
"""
                    for case in CASES:
                        start = f"Steps {{ at: 0, end: {len(case) * 5} }}" if copied else f"{name} {{ items: vec!{case}, at: 0 }}"
                        main.append(f'    {{ let f = {reducer.replace("|a, ", "|a: u64, ")}; let mut it = {start}.{adaptor}; let mut a = 1u64; while let Some(v) = it.next() {{ a = f(a, v) % 1000003; }} println!("{{}}", a); }}')
                        checks.append((kind, "Next" + fold, case))
            (crate / "src/local_probe.rs").write_text(probe)
            library = crate / "src/lib.rs"
            library.write_text(library.read_text() + "\n/// probe\npub mod local_probe;\n")

            app = root / "app"
            (app / "src").mkdir(parents=True)
            (app / "Cargo.toml").write_text(
                '[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\n'
                '[dependencies]\nitertools = { path = "../itertools" }\n[workspace]\n')
            (app / "src/main.rs").write_text(
                "use itertools::{Itertools, local_probe::*};\nfn main() {\n" + "\n".join(main) + "\n}\n")
            run = subprocess.run([*CARGO, "run", "--quiet"], cwd=app, capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stderr[-3000:])
            answers = dict(zip(((k, f, tuple(c)) for k, f, c in checks), run.stdout.split(), strict=True))
            for fold in FOLDS:
                self.assertTrue(any(answers["Rev", fold, tuple(c)] != answers["Fwd", fold, tuple(c)] for c in CASES), fold)

            port = root / "port"
            done = subprocess.run(
                ["python3", str(REPO / "skills/blood-anything/scripts/ba.py"), "translate", "--rustc",
                 str(crate / "Cargo.toml"), str(port)], cwd=REPO, capture_output=True, text=True)
            self.assertEqual(done.returncode, 0, done.stderr[-3000:])
            (port / "helpers.blood").write_text(helpers)
            tests = []
            for kind in ("Rev", "Fwd"):
                for fold in [*FOLDS, *("Next" + name for name in NEXTS)]:
                    lines = [f'test "{kind}{fold}" {{']
                    for index, case in enumerate(CASES):
                        lines.append(f"    let items{index}: Vec<u64> = {case}")
                        lines.append(f"    assert baport.run_{kind}{fold}(move items{index}) == {answers[kind, fold, tuple(case)]}u64")
                    tests.append("\n".join(lines + ["}"]))
            (port / "folds_test.blood").write_text("\n\n".join(tests) + "\n")
            native = subprocess.run(["blood", "--db", "fdb", "test", "--engine", "native"], cwd=port,
                capture_output=True, text=True, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"))
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-6000:])
            self.assertIn(f"passed={len(tests)}", output)
            self.assertIn("failed=0", output)


if __name__ == "__main__":
    unittest.main()
