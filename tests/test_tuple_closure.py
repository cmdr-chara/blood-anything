"""Compare the outlined tuple closures, including custom Clone and moves."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from tests.fold_witness import streamed

from test_itertools_tuple_windows import CLI, ITERTOOLS, TOOLCHAIN, installed


def oracle(root):
    src = ITERTOOLS / "src"
    module = (src / "adaptors/mod.rs").read_text()
    start = module.index("type CurrTuple<A>")
    factory = module[start:module.index("let Self { c, item", start)]
    code = [
        f'#[macro_use] #[path={json.dumps(str(src / "impl_macros.rs"))}] mod impl_macros;',
        "struct Item(u32);",
        "impl Clone for Item { fn clone(&self) -> Self { Item(self.0 + 100) } }",
        "macro_rules! run { ($($X:ident)*) => {{",
        factory,
        "let source = Item(42); let mut cb = map_fn(&source);",
        "for base in [1, 20, 50] {",
        "let mut index = base; $(let $X = Item(index); index += 1;)*",
        "let (head, $($X,)*) = cb(($($X,)*));",
        'print!("{}", head.0); $(print!(" {}", $X.0);)* println!();',
        "}",
        "}}; }",
        "fn main() {",
    ]
    for n in range(1, 12):
        code.append("run!(" + " ".join("abcdefghijk"[:n]) + ");")
    (root / "oracle.rs").write_text("\n".join(code + ["}"]))
    subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", "-Awarnings",
                    "oracle.rs"], cwd=root, check=True)
    return subprocess.check_output([root / "oracle"], text=True).splitlines()


def fold_rows(root):
    src = ITERTOOLS / "src"
    module = (src / "adaptors/mod.rs").read_text()
    trait = module.index("pub trait HasCombination")
    start = module.rindex("#[derive", 0, module.index("pub struct Tuple1Combination"))
    end = module.index("\n}", module.index("pub fn checked_binomial")) + 2
    source = [
        f'#[macro_use] #[path={json.dumps(str(src / "impl_macros.rs"))}] mod impl_macros;',
        f'#[path={json.dumps(str(src / "size_hint.rs"))}] mod size_hint;',
        "use size_hint::SizeHint; use std::iter::Fuse;",
        module[trait:module.index("\n}", trait) + 2],
        module[start:end],
        """
struct Probe { values: std::ops::Range<i32>, cloned: i32 }
impl Clone for Probe {
    fn clone(&self) -> Self {
        Self { values: self.values.clone(), cloned: self.cloned + 1 }
    }
}
impl Iterator for Probe {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        self.values.next().map(|x| x + 100 * self.cloned)
    }
}
fn main() {
""",
    ]
    for n in range(2, 13):
        source.extend([
            f"for (len, skip) in [(0,0), ({n-1},0), ({n},0), ({n+1},0), ({n+1},1)] {{",
            f"let mut cursor = Tuple{n}Combination::<Probe>::from(Probe {{ values: 1..len+1, cloned: 0 }});",
            "if skip == 1 { cursor.next().unwrap(); }",
            "let mut count = 0;",
            "let out = cursor.fold(vec![99], |mut values, tuple| {",
            "count += 1; values.push(count);",
            *(f"values.push(tuple.{i});" for i in range(n)),
            "values });",
            'println!("{:?}", out); }',
        ])
    (root / "fold.rs").write_text("\n".join(source + ["}"]))
    subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", "-Awarnings",
                    "fold.rs"], cwd=root, check=True)
    return subprocess.check_output([root / "fold"], text=True).splitlines()


def fold_tests(rows):
    fixtures = (Path(__file__).resolve().parents[1] / "benchmarks/iterator_tests.append.blood").read_text()
    start = fixtures.index("@derive(Copy)\npub struct CloneProbe")
    end = fixtures.index("impl baport.BaTrait_std_iter_ExactSizeIterator for CloneProbe", start)
    probe = fixtures[start:end].replace("baport.", "")
    probe = probe.replace("let out = arg0.at\n", "let out = arg0.at + 100 * arg0.cloned\n")
    tests = ["namespace baport", probe, streamed("CloneProbe", "i32")]
    for n in range(2, 13):
        prefix = f"adaptors__Tuple{n}Combination_I__"
        tuple_ty = "(" + ", ".join(["i32"] * n) + ")"
        for i, length in enumerate([0, n-1, n, n+1, n+1]):
            tests.extend([f'test "arity {n} case {i}" {{',
                          f"let cursor = {prefix}from<i32, CloneProbe>(move clone_probe(1, {length+1}))"])
            if i == 4:
                tests.append(f"assert {prefix}next<CloneProbe, i32>(mut cursor).is_some()")
            tests.extend([
                "let seed: Vec<i32> = [99]",
                "let count: i32 = 0",
                f"let out = {prefix}fold<CloneProbe, i32, Vec<i32>>(move cursor, move seed, "
                f"{{ (move acc: Vec<i32>, move row: {tuple_ty}) -> Vec<i32> => {{",
                "count += 1",
                "acc.push(count)",
                *(f"acc.push(row.{j})" for j in range(n)),
                "acc } })",
                f"let expected: Vec<i32> = {rows[(n-2)*5+i]}",
                "assert out.len() == expected.len()",
                f"assert count == {(len(json.loads(rows[(n-2)*5+i]))-1)//(n+1)}",
                "for at in 0..out.len() { assert out[at] == expected[at] }",
                "}",
            ])
    return tests


def check(root, port, tests, count):
    env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
    (port / "closure_test.blood").write_text("\n".join(tests))
    subprocess.run(["blood", "check", "--all-errors", "--db", root / "check.db"],
                   cwd=port, env=env, check=True)
    output = subprocess.check_output(["blood", "test", "--engine", "native", "--db",
                                      root / "native.db"], cwd=port, env=env, text=True)
    assert f"executed={count} passed={count} failed=0 skipped=0 refused=0" in output, output


@unittest.skipUnless(installed(), "requires pinned itertools, rustc and Blood")
class TupleClosure(unittest.TestCase):
    def test_combinations(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            rows = oracle(root)
            self.assertEqual(len(rows), 33)
            port = root / "port"
            subprocess.run([*CLI, ITERTOOLS / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            factories = [f for f in report["functions"] if f["rust"].endswith("::fold::map_fn")]
            self.assertEqual(len(factories), 11)
            tests = ["""namespace baport
struct Item { value: u32 }
impl BaTrait_std_clone_Clone for Item {
    fn clone_op(arg0: Item) -> Item { Item { value: arg0.value + 100 } }
}"""]
            for n, factory in enumerate(factories, 1):
                self.assertIsNone(factory["todo"])
                name = factory["name"]
                tests.extend([f'test "closure {n}" {{', "let source = Item { value: 42 }",
                              f"let cb = {name}<Item>(source)"])
                for i, base in enumerate((1, 20, 50)):
                    values = [f"Item {{ value: {base+j} }}" for j in range(n)]
                    arg = ("BaTuple1<Item> { field0: " + values[0] + " }"
                           if n == 1 else "(" + ", ".join(values) + ")")
                    tests.append(f"let row{i} = baInvoke_BaTupleClosure_{name}<Item>(cb, move {arg})")
                    expected = rows[3*(n-1)+i].split()
                    self.assertEqual(len(expected), n+1)
                    for j, value in enumerate(expected):
                        tests.append(f"assert row{i}.{j}.value == {value}")
                tests.extend(["assert source.value == 42", "}"])
            check(root, port, tests, 11)

    def test_mapped_folds(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            rows = fold_rows(root)
            self.assertEqual(len(rows), 55)
            port = root / "port"
            subprocess.run([*CLI, ITERTOOLS / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            check(root, port, fold_tests(rows), len(rows))

    def test_prefix_provenance(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "input.rs"
            code = ["""
pub struct Rows<I> { iter: I }
impl<I: Iterator> Iterator for Rows<I> {
    type Item = (I::Item,);
    fn next(&mut self) -> Option<Self::Item> { self.iter.next().map(|x| (x,)) }
    fn fold<B, F: FnMut(B, Self::Item) -> B>(self, init: B, f: F) -> B {
        self.iter.map(|x| (x,)).fold(init, f)
    }
}
"""]
            for name, extra in [("Prefix", ""), ("Reuse", "let _again = item.is_some();"),
                                ("Effect", "drop(item);")]:
                code.append(f"""
pub struct {name}<I: Iterator> {{ item: Option<I::Item>, rows: Rows<I> }}
impl<I: Iterator<Item = A>, A: Clone> Iterator for {name}<I> {{
    type Item = (A, A);
    fn next(&mut self) -> Option<Self::Item> {{ None }}
    fn fold<B, F: FnMut(B, Self::Item) -> B>(self, mut init: B, mut f: F) -> B {{
        fn prepend<T: Clone>(head: &T) -> impl FnMut((T,)) -> (T,T) + '_ {{
            move |(x,)| (head.clone(), x)
        }}
        let Self {{ item, rows }} = self;
        if let Some(head) = item.as_ref() {{
            init = rows.map(prepend(head)).fold(init, &mut f);
        }}
        {extra}
        init
    }}
}}
""")
            source.write_text("\n".join(code))
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            functions = json.loads((port / "translation.json").read_text())["functions"]
            folds = {row["rust"].split("<")[1]: row["todo"] for row in functions
                     if row["rust"].endswith(">::fold")}
            self.assertIsNone(folds["Prefix"])
            self.assertTrue(folds["Reuse"])
            self.assertTrue(folds["Effect"])
            subprocess.run(["blood", "check", "--db", root / "proof.db", "--all-errors"],
                           cwd=port, check=True)

    def test_permutation_and_rejections(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "input.rs"
            source.write_text("""
pub fn alternate<T: Clone>(v: &T) -> impl FnMut((T,T)) -> (T,T,T) + '_ {
    move |(a,b)| (v.clone(),b,a)
}
pub fn effect<T: Clone>(v: &T) -> impl FnMut((T,T)) -> (T,T,T) + '_ {
    move |(a,b)| { drop(v.clone()); (v.clone(),b,a) }
}
pub fn duplicate<T: Copy>(v: &T) -> impl FnMut((T,T)) -> (T,T,T) + '_ {
    move |(a,_)| (v.clone(),a,a)
}
pub fn wrong<T: Clone>(_v: &T) -> impl FnMut((T,T)) -> (T,T,T) + '_ {
    move |(a,b)| (a.clone(),b,a)
}
pub trait Other: Sized { fn clone(&self) -> Self; }
pub fn custom<T: Other>(v: &T) -> impl FnMut((T,T)) -> (T,T,T) + '_ {
    move |(a,b)| (v.clone(),b,a)
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(todos["alternate"])
            for name in ("effect", "duplicate", "wrong", "custom"):
                self.assertTrue(todos[name], name)
            check(root, port, ["""namespace baport
test "permutation" {
    let value = "start".clone()
    let cb = alternate<str>(value)
    let result = baInvoke_BaTupleClosure_alternate<str>(cb, move ("a".clone(),"b".clone()))
    assert result.0 == value && result.1 == "b" && result.2 == "a"
}"""], 1)
            path = port / "closure_test.blood"
            path.write_text(path.read_text().replace("let result =", 'value = "changed".clone()\n    let result ='))
            result = subprocess.run(["blood", "check", "--db", root / "lender.db"],
                                    cwd=port, text=True, capture_output=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("live_view", result.stdout + result.stderr)
