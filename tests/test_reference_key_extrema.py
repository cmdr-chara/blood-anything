import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", "/tmp/ba-clones/Rust"))

SOURCE = r'''
pub fn max_ref<T: Ord + Clone>(xs: &[T]) -> Option<usize> {
    xs.iter().enumerate().max_by_key(|&(_, elem)| elem).map(|(idx, _)| idx)
}
pub fn min_ref<T: Ord + Clone>(xs: &[T]) -> Option<usize> {
    xs.iter().enumerate().min_by_key(|&(_, elem)| elem).map(|(idx, _)| idx)
}
pub fn max_u8(xs: &[u8]) -> Option<usize> { max_ref(xs) }
#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub struct Key(pub u8);
pub fn max_struct(xs: &[(u8, Key)]) -> Option<usize> {
    xs.iter().enumerate().max_by_key(|&(_, (_, key))| key).map(|(idx, _)| idx)
}
'''

ORACLE_MAIN = r'''
fn emit(name: &str, value: Option<usize>) {
    match value {
        Some(index) => println!("{name} some {index}"),
        None => println!("{name} none"),
    }
}
fn main() {
    let keys = [2u8, 1, 3, 3, 1];
    emit("max", max_ref(&keys));
    emit("min", min_ref(&keys));
    emit("maxempty", max_ref::<u8>(&[]));
    emit("minempty", min_ref::<u8>(&[]));
    let single = [7u8];
    emit("singlemax", max_ref(&single));
    emit("singlemin", min_ref(&single));
}
'''

SORT_CASES = [
    [],
    [3],
    [1, 2, 3],
    [6, 5, -8, 3, 2, 3],
    [5, 4, 3, 2, 1],
    [2, 2, 1, 1, 3, 3],
]


def option_assert(call, row):
    if row[0] == "none":
        return f"assert {call} == .None"
    return f"assert {call} == .Some({row[1]}u64)"


def blood_i32_list(values):
    if not values:
        return "[]"
    return "[" + ", ".join(f"{value}i32" for value in values) + "]"


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class ReferenceKeyExtrema(unittest.TestCase):
    def translate(self, source, port):
        result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def check_and_native(self, root, port, test):
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            ["blood", "--db", str(root / (test.stem + "-check-db")), "check", "--json", "--all-errors"],
            cwd=port,
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertTrue(json.loads(check.stdout)["ok"])
        self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
        native = subprocess.run(
            ["blood", "--db", str(root / (test.stem + "-test-db")), "test", "--engine", "native", test.name],
            cwd=port,
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        output = native.stdout + native.stderr
        self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)

    def test_reference_keys_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "reference_keys.rs"
            source.write_text(SOURCE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = {}
            for row in subprocess.check_output([binary], text=True).splitlines():
                rows[row.split()[0]] = row.split()[1:]

            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["max_ref", "min_ref", "max_u8"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["max_struct"]["todo"], "iterator key")

            keys = "[2u8, 1u8, 3u8, 3u8, 1u8]"
            assertions = [
                option_assert(f"max_ref<u8>({keys})", rows["max"]),
                option_assert(f"min_ref<u8>({keys})", rows["min"]),
                option_assert(f"max_ref__u8({keys})", rows["max"]),
                option_assert(f"max_u8({keys})", rows["max"]),
                option_assert("max_ref<u8>([])", rows["maxempty"]),
                option_assert("min_ref<u8>([])", rows["minempty"]),
                option_assert("max_ref<u8>([7u8])", rows["singlemax"]),
                option_assert("min_ref<u8>([7u8])", rows["singlemin"]),
            ]
            test = port / "reference_key_test.blood"
            test.write_text("namespace baport\n\ntest \"reference keys\" {\n    " + "\n    ".join(assertions) + "\n}\n")
            self.check_and_native(root, port, test)

    def test_rebound_shared_scalar_matches_rust(self):
        real = CHECKOUT / "src/searching/moore_voting.rs"
        if not real.exists():
            self.skipTest("TheAlgorithms checkout unavailable")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "ballots.rs"
            source.write_text(real.read_text() + r"""
pub fn majority(xs: &[u32]) -> Option<u32> {
    moore_voting_2pass(xs).copied()
}
pub fn saved(a: &u32, b: &u32) -> (u32, u32) {
    let mut candidate = a;
    let prior = candidate;
    candidate = b;
    (*prior, *candidate)
}
""")
            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + r"""
fn main() {
    assert_eq!(saved(&4, &9), (4, 9));
    for len in 0..=6 {
        for bits in 0..1 << len {
            let xs: Vec<u32> = (0..len).map(|i| (bits >> i) & 1u32).collect();
            println!("{xs:?} {}", majority(&xs).unwrap_or(2));
        }
    }
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", binary], check=True)
            rows = subprocess.check_output([binary], text=True).splitlines()
            self.assertEqual(len(rows), 127)
            port = root / "port"
            self.translate(source, port)
            assertions = ["assert saved(4u32, 9u32) == (4u32, 9u32)"]
            for row in rows:
                values, vote = row.rsplit(" ", 1)
                expected = ".None" if vote == "2" else f".Some({vote}u32)"
                for fn in ("moore_voting_2pass<u32>", "moore_voting_2pass__u32", "majority"):
                    assertions.append(f"assert {fn}({values}) == Option<u32>{expected}")
            test = port / "votes_test.blood"
            test.write_text('namespace baport\n\ntest "rebound references" {\n    '
                            + "\n    ".join(assertions) + "\n}\n")
            self.check_and_native(root, port, test)

    def test_owned_enumerate_checks_fold_dispatch(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "positions.rs"
            source.write_text(r"""
pub struct Steps(pub u32, pub u32);
impl Iterator for Steps {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.0 >= self.1 { return None; }
        let old = self.0;
        self.0 += 1;
        Some(old % 3)
    }
}
pub fn maximum<I: Iterator<Item = u32>>(it: I) -> Option<usize> {
    it.enumerate().max_by(|x, y| x.1.cmp(&y.1)).map(|x| x.0)
}
pub fn outer(n: u32) -> Option<usize> { maximum(Steps(0, n)) }
pub fn projected<I: Iterator>(it: I) -> Option<usize> where I::Item: Ord {
    it.enumerate().max_by(|x, y| Ord::cmp(&x.1, &y.1)).map(|x| x.0)
}
pub fn via_projection(n: u32) -> Option<usize> { projected(Steps(0, n)) }
pub fn forward<I: Iterator>(it: I) -> Option<usize> where I::Item: Ord {
    projected(it)
}
pub struct Words(pub bool);
impl Iterator for Words {
    type Item = String;
    fn next(&mut self) -> Option<String> {
        if self.0 { return None; }
        self.0 = true;
        Some(String::new())
    }
}
pub fn missing() -> Option<usize> { forward(Words(false)) }
pub fn indirect(n: u32) -> Option<usize> { forward(Steps(0, n)) }
pub struct Override(pub bool);
impl Iterator for Override {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.0 { return None; }
        self.0 = true;
        Some(0)
    }
    fn fold<B, F: FnMut(B, u32) -> B>(self, val: B, mut f: F) -> B { f(val, 1) }
}
pub fn custom() -> Option<usize> { maximum(Override(false)) }
""")
            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + r"""
fn main() {
    assert_eq!(custom(), Some(1));
    assert_eq!(missing(), Some(0));
    for n in 0..12 {
        assert_eq!(outer(n), via_projection(n));
        assert_eq!(outer(n), indirect(n));
        println!("{n} {}", outer(n).unwrap_or(99));
    }
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", binary], check=True)
            rows = subprocess.check_output([binary], text=True).splitlines()
            self.assertEqual(len(rows), 12)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            blocked = {item["name"]: item["todo"] for item in report["functions"] if item["todo"]}
            self.assertEqual(blocked, {
                "missing": "concrete trait witness",
            })
            lines = ['namespace baport', '', 'test "owned cursor positions" {']
            for row in rows:
                n, index = row.split()
                want = "Option<u64>.None" if index == "99" else f"Option<u64>.Some({index}u64)"
                cursor = f"Steps {{ field0: 0, field1: {n} }}"
                lines.append(f"    assert maximum<Steps>(move {cursor}) == {want}")
                lines.append(f"    assert outer({n}) == {want}")
                lines.append(f"    assert projected<u32, Steps>(move {cursor}) == {want}")
                lines.append(f"    assert via_projection({n}) == {want}")
                lines.append(f"    assert forward<u32, Steps>(move {cursor}) == {want}")
                lines.append(f"    assert indirect({n}) == {want}")
            lines.append("    assert custom() == Option<u64>.Some(1u64)")
            lines.append("}")
            test = port / "positions_test.blood"
            test.write_text("\n".join(lines) + "\n")
            self.check_and_native(root, port, test)

    def test_boxed_ranges_and_rainwater_match_rust(self):
        real = CHECKOUT / "src/dynamic_programming/trapped_rainwater.rs"
        if not real.exists():
            self.skipTest("TheAlgorithms checkout unavailable")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "rain.rs"
            source.write_text(real.read_text() + r"""
pub fn range(start: i32, end: i32, backwards: bool) -> Box<dyn Iterator<Item = i32>> {
    if backwards { Box::new((start..end).rev()) } else { Box::new(start..end) }
}
pub fn indices(len: usize, reverse: bool) -> Vec<usize> {
    let mut result = Vec::new();
    for index in create_iter(len, reverse) {
        result.push(index);
    }
    result
}
pub fn tracked(log: &mut i32) -> Box<dyn Iterator<Item = i32>> {
    Box::new(({ *log = *log * 10 + 1; 2 }..{ *log = *log * 10 + 2; 5 }).rev())
}
pub fn first() -> (i32, i32) {
    let mut log = 0;
    for item in tracked(&mut log) { return (log, item); }
    (log, -1)
}
pub fn visit(start: i32, end: i32, backwards: bool) -> i32 {
    let mut total = 0;
    for n in range(start, end, backwards) {
        if n == 0 { continue; }
        total = total * 10 + n;
        if n == 2 { break; }
    }
    total
}
pub fn mixed(flag: bool) -> Box<dyn Iterator<Item = i32>> {
    if flag { Box::new(0..4) } else { Box::new((0..4).map(|v| v + 1)) }
}
pub fn unsupported(flag: bool) -> i32 {
    for n in mixed(flag) { return n; }
    -1
}
pub fn arbitrary(source: Box<dyn Iterator<Item = i32>>) -> i32 {
    for n in source { return n; }
    -1
}
""")
            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + r"""
fn main() {
    println!("tracked {:?}", first());
    for (lo, hi) in [(-2, 4), (3, 1), (1, 1), (1, 3), (0, 2147483647)] {
        for rev in [false, true] {
            if rev && hi == i32::MAX { continue; }
            println!("visit {lo} {hi} {rev} {}", visit(lo, hi, rev));
        }
    }
    for xs in [vec![], vec![1], vec![1, 2, 3], vec![3, 2, 1], vec![5, 0, 5],
               vec![4, 2, 0, 3, 2, 5], vec![0, 1, 0, 2, 1, 0, 1, 3, 2, 1, 2, 1]] {
        println!("water {xs:?} {}", trapped_rainwater(&xs));
        for rev in [false, true] {
            println!("max {rev} {xs:?}|{:?}", calculate_max_values(&xs, rev));
            println!("iter {rev} {}|{:?}", xs.len(), create_iter(xs.len(), rev).collect::<Vec<_>>());
        }
    }
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", binary], check=True)
            rows = subprocess.check_output([binary], text=True).splitlines()
            self.assertEqual(len(rows), 45)
            port = root / "port"
            self.translate(source, port)
            items = json.loads((port / "translation.json").read_text())["functions"]
            blocked = {item["name"] for item in items if item["todo"]}
            self.assertEqual(blocked, {"mixed", "unsupported", "arbitrary"})
            assertions = []
            for index, row in enumerate(rows):
                kind, data = row.split(" ", 1)
                if kind == "tracked":
                    assertions.append(f"assert first() == {data}")
                elif kind == "visit":
                    lo, hi, rev, expected = data.split()
                    assertions.append(f"assert visit({lo}, {hi}, {rev}) == {expected}")
                elif kind == "water":
                    xs, expected = data.rsplit(" ", 1)
                    assertions.append(f"assert trapped_rainwater({xs}) == {expected}u32")
                elif kind == "max":
                    rev, data = data.split(" ", 1)
                    xs, expected = data.split("|")
                    assertions.append(f"let values{index} = calculate_max_values({xs}, {rev})")
                    maxima = json.loads(expected)
                    assertions.append(f"assert values{index}.len() == {len(maxima)}u64")
                    for offset, value in enumerate(maxima):
                        assertions.append(f"assert values{index}[{offset}] == {value}u32")
                elif kind == "iter":
                    rev, data = data.split(" ", 1)
                    length, expected = data.split("|")
                    order = json.loads(expected)
                    assertions.append(f"assert create_iter({length}, {rev}) == (0u64, {length}u64, {rev})")
                    assertions.append(f"let order{index} = indices({length}, {rev})")
                    assertions.append(f"assert order{index}.len() == {len(order)}u64")
                    for offset, value in enumerate(order):
                        assertions.append(f"assert order{index}[{offset}] == {value}u64")
                else:
                    self.fail(row)
            test = port / "rain_test.blood"
            test.write_text('namespace baport\n\ntest "range cursors" {\n    '
                            + "\n    ".join(assertions) + "\n}\n")
            self.check_and_native(root, port, test)

    def test_real_patience_sort_matches_rust(self):
        real = CHECKOUT / "src/sorting/patience_sort.rs"
        if not real.exists():
            self.skipTest("TheAlgorithms checkout unavailable")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "sort.rs"
            source.write_text(real.read_text() + """
pub fn ints(xs: &mut [i32]) { patience_sort(xs) }
""")
            cases = SORT_CASES + [[-2147483647, 0, 2147483647, -1, 0], [4] * 12]
            oracle = root / "oracle.rs"
            inputs = ", ".join(f"vec!{case}" for case in cases)
            oracle.write_text(source.read_text() + f"""
fn main() {{
    for mut values in [{inputs}] {{
        ints(&mut values);
        println!("{{values:?}}");
    }}
}}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", binary], check=True)
            rows = subprocess.check_output([binary], text=True).splitlines()
            port = root / "port"
            self.translate(source, port)
            assertions = []
            for index, (case, row) in enumerate(zip(cases, rows, strict=True)):
                expected = blood_i32_list(json.loads(row))
                for variant, fn in enumerate(("patience_sort<i32>", "patience_sort__i32", "ints")):
                    local = f"case{index}_{variant}"
                    assertions.extend([
                        f"let {local}: Vec<i32> = {blood_i32_list(case)}",
                        f"{fn}(mut {local})",
                        f"assert {local} == {expected}",
                    ])
            test = port / "sort_test.blood"
            test.write_text('namespace baport\n\ntest "real patience sort" {\n    '
                            + "\n    ".join(assertions) + "\n}\n")
            self.check_and_native(root, port, test)

    def test_real_pancake_sort_matches_rust(self):
        real = CHECKOUT / "src/sorting/pancake_sort.rs"
        if not real.exists():
            self.skipTest("TheAlgorithms checkout unavailable")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rust_source = real.read_text()
            emitter = r'''
fn emit(name: &str, input: &mut [i32]) {
    let out = pancake_sort(input);
    print!("{name} arr");
    for x in input.iter() { print!(" {x}"); }
    print!(" out");
    for x in out.iter() { print!(" {x}"); }
    println!();
}
fn main() {
'''
            for index, case in enumerate(SORT_CASES):
                emitter += f"    let mut case{index}: [i32; {len(case)}] = {case!r};\n".replace("'", "")
                emitter += f"    emit(\"case{index}\", &mut case{index});\n"
            emitter += "}\n"
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(rust_source + emitter)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = {}
            for row in subprocess.check_output([binary], text=True).splitlines():
                rows[row.split()[0]] = row.split()[1:]

            source = root / "pancake_sort.rs"
            source.write_text(rust_source)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(len(report["functions"]), 1)
            self.assertIsNone(report["functions"][0]["todo"])

            assertions = []
            for index, case in enumerate(SORT_CASES):
                row = rows[f"case{index}"]
                split = row.index("out")
                arr = [int(x) for x in row[1:split]]
                out = [int(x) for x in row[split + 1:]]
                local = f"case{index}"
                literal = blood_i32_list(case)
                assertions.extend([
                    f"let {local}: Vec<i32> = {literal}",
                    f"let out{index}: Vec<i32> = pancake_sort<i32>(mut {local})",
                    f"assert {local} == {blood_i32_list(arr)}",
                    f"assert out{index} == {blood_i32_list(out)}",
                ])
            test = port / "pancake_test.blood"
            test.write_text("namespace baport\n\ntest \"real pancake sort\" {\n    " + "\n    ".join(assertions) + "\n}\n")
            self.check_and_native(root, port, test)


if __name__ == "__main__":
    unittest.main()
