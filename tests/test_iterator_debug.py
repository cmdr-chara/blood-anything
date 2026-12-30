import itertools
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_structural_clone import (
    CHECKOUT,
    CLI,
    INTOITER_WITNESS,
    NUMS_DEBUG,
    NUMS_WITNESS,
    TOOLCHAIN,
    check_and_native,
    installed,
)


ORACLE = r'''
use itertools::Itertools;
use std::fmt;

// A non-fused iterator makes the transition from Some to None observable.
struct Numbers(std::ops::Range<u64>);
impl fmt::Debug for Numbers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl Iterator for Numbers {
    type Item = u64;
    fn next(&mut self) -> Option<u64> { self.0.next() }
}

struct Outer(u64);
impl fmt::Debug for Outer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl Iterator for Outer {
    type Item = Result<Numbers, u64>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.0 != 0 { return None; }
        self.0 += 1;
        Some(Ok(Numbers(0..3)))
    }
}

fn main() {
    for end in 0..=6u64 {
        let mut positions = Numbers(0..end).positions(|_| true);
        let mut padded = Numbers(0..end).pad_using(4, |_| 9);
        let mut multi = Numbers(0..end).multipeek();
        for step in 0..=end + 2 {
            println!("positions|{end}|{step}|{positions:?}");
            println!("pad|{end}|{step}|{padded:?}");
            println!("multi|{end}|{step}|{multi:?}");
            positions.next();
            padded.next();
            multi.peek();
        }
        for k in 0..=end as usize {
            let mut combinations = Numbers(0..end).combinations(k);
            let mut repeats = Numbers(0..end).combinations_with_replacement(k);
            let mut permutations = Numbers(0..end).permutations(k);
            for step in 0..=1 {
                println!("combinations|{end}|{k},{step}|{combinations:?}");
                println!("repeats|{end}|{k},{step}|{repeats:?}");
                println!("permutations|{end}|{k},{step}|{permutations:?}");
                combinations.next();
                repeats.next();
                permutations.next();
            }
        }
    }
    let mut flat = Outer(0).flatten_ok();
    for step in 0..=5 {
        println!("flat|3|{step}|{flat:?}");
        flat.next();
    }
    for lengths in [vec![], vec![0], vec![1], vec![4], vec![2, 0, 3],
                    vec![2, 3], vec![3, 2, 4], vec![2, 1, 3, 2]] {
        let mut product = lengths.iter().map(|&end| 0..end).multi_cartesian_product();
        for step in 0..lengths.iter().product::<u64>() + 3 {
            println!("product|{lengths:?}|{step}|{product:?}");
            product.next();
        }
    }
    for width in 0..=8u64 {
        let mut merge = (0..width).map(|i| i * 10..i * 10 + 9).kmerge();
        for step in 0..9 {
            println!("merge|{width}|{step}|{merge:?}");
            merge.next();
        }
    }
}
'''

INDICES_DEBUG = r'''
priv struct Indices { items: Vec<u64> }
impl BaTrait_std_fmt_Debug for Indices {
    fn debug_text(value: Self) -> str {
        let text = "[".clone()
        for i in 0..value.items.len() {
            if i != 0 { text.push(", ") }
            std.text.push_u64(mut text, value.items[i])
        }
        text.push("]")
        text
    }
}
'''


def debug_call(kind, end, state):
    step = int(state.split(",")[-1])
    index = min(step, end)
    nums = f"Nums {{ index: {index}, end: {end} }}"
    inner = f".Some({nums})" if step <= end else ".None"
    fused = f"Ext_std__iter__Fuse<Nums> {{ iter: {inner} }}"
    if kind == "merge":
        # Disjoint sorted ranges keep the first iterator at the root
        # until its ninth item is consumed.
        heap = []
        for i in range(end):
            head = i * 10 + (step if i == 0 else 0)
            tail = f"Nums {{ index: {head + 1}, end: {i * 10 + 9} }}"
            heap.append(f"HeadTail<Nums, u64> {{ head: {head}, tail: {tail} }}")
        return ("kmerge_impl__KMergeBy_I__F__fmt_debug<u64, Nums, u64>",
                f"KMergeBy<Nums, u64, u64> {{ heap: [{', '.join(heap)}], less_than: 0 }}")
    if kind == "positions":
        it = f"Ext_std__iter__Enumerate<Nums> {{ iter: {nums}, count: {index} }}"
        return ("adaptors__Positions_I__F__fmt_debug<Nums, u64>",
                f"Positions<Nums, u64> {{ iter: {it}, f: 0 }}")
    if kind == "pad":
        return ("pad_tail__PadUsing_I__F__fmt_debug<Nums, u64>",
                f"PadUsing<Nums, u64> {{ iter: {fused}, elements_from_next: {min(step, 4)}, "
                "elements_from_next_back: 0, elements_required: 4, filler: 0 }")
    if kind == "multi":
        return ("multipeek_impl__MultiPeek_I__fmt_debug<u64, Nums>",
                f"MultiPeek<Nums, u64> {{ iter: {fused}, buf: {list(range(index))}, index: {index} }}")
    if kind == "flat":
        outer = f".Some({min(step, 1)})" if step <= end else ".None"
        front = f".Some({nums})" if 0 < step <= end else ".None"
        return ("flatten_ok__FlattenOk_I__T__E__fmt_debug<u64, u64, Nums, Nums, u64>",
                f"FlattenOk<u64, Nums, u64, Nums> {{ iter: Ext_std__iter__Fuse<u64> {{ "
                f"iter: {outer} }}, inner_front: {front}, inner_back: .None }}")

    k = int(state.split(",")[0])
    consumed = step * (min(k, 1) if kind == "repeats" else k)
    pool = (f"LazyBuffer<Nums, u64> {{ it: Ext_std__iter__Fuse<Nums> {{ "
            f"iter: .Some(Nums {{ index: {consumed}, end: {end} }}) }}, "
            f"buffer: {list(range(consumed))} }}")
    if kind == "permutations":
        phase = f".Start {{ k: {k} }}"
        if step:
            phase = f".Buffered {{ k: {k}, min_n: {k} }}" if k else ".End"
        return ("permutations__Permutations_I__fmt_debug<u64, Nums>",
                f"Permutations<Nums, u64> {{ vals: {pool}, state: {phase} }}")
    if kind == "repeats":
        name = "CombinationsWithReplacementGeneric"
        module = "combinations_with_replacement"
        indices = [0] * k
    else:
        name = "CombinationsGeneric"
        module = "combinations"
        indices = list(range(k))
    return (f"{module}__{name}_I__Idx__fmt_debug<u64, Nums, Indices>",
            f"{name}<Nums, Indices, u64> {{ indices: Indices {{ items: {indices} }}, "
            f"pool: {pool}, first: {str(step == 0).lower()} }}")


def product_comparison(number, lengths, step, expected):
    # The first call populates the current row. Empty products return one
    # empty row and discard their state immediately.
    rows = list(itertools.product(*(range(end) for end in lengths)))
    body = []
    state = ".None"
    if step == 0 or (lengths and step <= len(rows)):
        current = rows[step - 1] if step else None
        iters = []
        for i, end in enumerate(lengths):
            index = current[i] + 1 if current else 0
            iters.append(f"MultiProductIter<Nums> {{ iter: Nums {{ index: {index}, end: {end} }}, "
                         f"iter_orig: Nums {{ index: 0, end: {end} }} }}")
        cur = f".Some({list(current)})" if current else ".None"
        inner = (f"MultiProductInner<Nums, u64> {{ iters: [{', '.join(iters)}], "
                 f"cur: {cur} }}")
        inner_text = expected.removeprefix("MultiProduct { 0: Some(").removesuffix(") }")
        body.append(f"let inner = {inner}")
        body.append("assert adaptors__multi_product__MultiProductInner_I__fmt_debug<u64, Nums>"
                    f"(inner) == {json.dumps(inner_text)}")
        state = ".Some(move inner)"
    body.append(f"let adapter = MultiProduct<Nums, u64> {{ field0: {state} }}")
    assertion = ("assert adaptors__multi_product__MultiProduct_I__fmt_debug<u64, Nums>"
                 f"(adapter) == {json.dumps(expected)}")
    body.extend([assertion, assertion])
    return f'test "debug product {number}" {{\n    ' + "\n    ".join(body) + "\n}\n"


def comparisons(rows):
    for number, row in enumerate(rows):
        kind, end, state, expected = row.split("|")
        if kind == "product":
            yield product_comparison(number, json.loads(end), int(state), expected)
            continue
        function, value = debug_call(kind, int(end), state)
        yield f'''test "debug {kind} {number}" {{
    let adapter = {value}
    assert {function}(adapter) == {json.dumps(expected)}
    assert {function}(adapter) == {json.dumps(expected)}
}}
'''


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").is_file(), "requires Blood, rustc-dev and itertools")
class IteratorDebug(unittest.TestCase):
    def test_borrowed_adapters_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="debug-oracle"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nitertools={{ path={json.dumps(str(CHECKOUT.resolve()))} }}\n'
            )
            (root / "src/main.rs").write_text(ORACLE)
            rows = subprocess.check_output(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root, text=True,
            ).splitlines()
            self.assertEqual(len(rows), 453)
            port = root / "port"
            subprocess.run([*CLI, CHECKOUT / "Cargo.toml", port], check=True, capture_output=True)
            test = port / "iterator_debug_test.blood"
            test.write_text("namespace baport\n" + NUMS_WITNESS + INTOITER_WITNESS
                            + NUMS_DEBUG + INDICES_DEBUG + "".join(comparisons(rows)))
            native, check = check_and_native(port, root, test)
            self.assertEqual(check.returncode, 0, check.stdout[:2000] + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            self.assertEqual(native.returncode, 0, native.stdout[:1500] + native.stderr[:1500])
            self.assertIn("picked=453 executed=453 passed=453 failed=0 skipped=0 refused=0",
                          native.stdout + native.stderr)
