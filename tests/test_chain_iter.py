import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

STACK_RS = r"""
pub struct Stack<T> {
    head: Link<T>,
}

type Link<T> = Option<Box<Node<T>>>;

struct Node<T> {
    elem: T,
    next: Link<T>,
}

impl<T> Stack<T> {
    pub fn new() -> Self {
        Self { head: None }
    }

    pub fn push(&mut self, elem: T) {
        let new_node = Box::new(Node {
            elem,
            next: self.head.take(),
        });
        self.head = Some(new_node);
    }
}

impl<T> Drop for Stack<T> {
    fn drop(&mut self) {
        let mut cur_link = self.head.take();
        while let Some(mut boxed_node) = cur_link {
            cur_link = boxed_node.next.take();
        }
    }
}

pub struct Iter<'a, T> {
    next: Option<&'a Node<T>>,
}

impl<T> Stack<T> {
    pub fn iter(&self) -> Iter<'_, T> {
        Iter {
            next: self.head.as_deref(),
        }
    }
}

impl<'a, T> Iterator for Iter<'a, T> {
    type Item = &'a T;

    fn next(&mut self) -> Option<Self::Item> {
        self.next.map(|node| {
            self.next = node.next.as_deref();
            &node.elem
        })
    }
}

pub fn cursor<T>(s: &Stack<T>) -> Iter<'_, T> { s.iter() }
pub fn forward<T>(s: &Stack<T>) -> Iter<'_, T> { cursor(s) }
pub fn bytes(s: &Stack<u8>) -> Iter<'_, u8> { forward(s) }
pub fn text(s: &Stack<String>) -> Iter<'_, String> { forward(s) }
pub fn cells<'a>(s: &'a Stack<&'a std::cell::Cell<u32>>) -> Iter<'a, &'a std::cell::Cell<u32>> {
    forward(s)
}

pub fn empty<T>(i: &Iter<'_, T>) -> bool { i.next.is_none() }
pub fn clear<T>(i: &mut Iter<'_, T>) { i.next = None; }
pub fn make_empty<'a, T>() -> Iter<'a, T> { Iter { next: None } }
pub fn forwarded_empty<T>(i: &Iter<'_, T>) -> bool { empty(i) }

pub fn sum_stack(s: &Stack<u32>) -> u32 {
    let mut total = 0;
    for x in s.iter() {
        total += x;
    }
    total
}

pub fn caller() -> u32 {
    let mut s: Stack<u32> = Stack::new();
    s.push(3);
    s.push(5);
    s.push(7);
    sum_stack(&s)
}

pub fn sum_empty() -> u32 {
    let s: Stack<u32> = Stack::new();
    sum_stack(&s) + 1000
}

pub fn sum_two_cursors() -> u32 {
    let mut s: Stack<u32> = Stack::new();
    s.push(3);
    s.push(5);
    s.push(7);
    let mut a = 0u32;
    for x in s.iter() {
        a += x;
    }
    let mut b = 0u32;
    for y in s.iter() {
        b += 2 * y;
    }
    a + b
}

pub fn sum_exhaustion() -> u32 {
    let mut s: Stack<u32> = Stack::new();
    s.push(4);
    let mut it = s.iter();
    let mut total = 0u32;
    while let Some(x) = it.next() {
        total += x;
    }
    if it.next().is_none() {
        total += 100;
    }
    if it.next().is_none() {
        total += 200;
    }
    total
}
"""

NEGATIVE_INTERPOSED = r"""
fn side_effect<T>(n: &Node<T>) -> &Node<T> {
    panic!("side effect")
}

impl<'a, T> Iterator for Iter<'a, T> {
    type Item = &'a T;

    fn next(&mut self) -> Option<Self::Item> {
        self.next.map(|node| {
            self.next = node.next.as_deref();
            &side_effect(node).elem
        })
    }
}
"""

NEGATIVE_INTERPOSED_DEREF = r"""
impl<'a, T> Iterator for Iter<'a, T> {
    type Item = &'a T;

    fn next(&mut self) -> Option<Self::Item> {
        self.next.map(|node| {
            self.next = node.next.as_deref();
            &node.next.as_deref().unwrap().elem
        })
    }
}
"""


NEGATIVE_DROP = r"""
impl<'a, T> Iterator for Iter<'a, T> {
    type Item = &'a T;

    fn next(&mut self) -> Option<Self::Item> {
        self.next.map(|node| {
            self.next = node.next.as_deref();
            &node.elem
        })
    }
}

impl<'a, T> Drop for Iter<'a, T> {
    fn drop(&mut self) {}
}
"""

# A struct with the same single-field shape but no Iterator impl must never
# be recognized as a chain machine.
NO_ITERATOR_PROBE = r"""
pub struct Stack<T> {
    head: Link<T>,
}

type Link<T> = Option<Box<Node<T>>>;

struct Node<T> {
    elem: T,
    next: Link<T>,
}

impl<T> Stack<T> {
    pub fn new() -> Self {
        Self { head: None }
    }

    pub fn push(&mut self, elem: T) {
        let new_node = Box::new(Node {
            elem,
            next: self.head.take(),
        });
        self.head = Some(new_node);
    }
}

impl<T> Drop for Stack<T> {
    fn drop(&mut self) {
        let mut cur_link = self.head.take();
        while let Some(mut boxed_node) = cur_link {
            cur_link = boxed_node.next.take();
        }
    }
}

pub struct Cursor<'a, T> {
    next: Option<&'a Node<T>>,
}

impl<T> Stack<T> {
    pub fn cursor(&self) -> Cursor<'_, T> {
        Cursor {
            next: self.head.as_deref(),
        }
    }
}
"""

# The node payload is the tuple (B, A): any representation keyed by cursor
# parameter positions would invert or misrepresent the element type.
REORDERED_PROBE = r"""
pub struct Stack<T> {
    head: Link<T>,
}

type Link<T> = Option<Box<Node<T>>>;

struct Node<T> {
    elem: T,
    next: Link<T>,
}

impl<T> Stack<T> {
    pub fn new() -> Self {
        Self { head: None }
    }

    pub fn push(&mut self, elem: T) {
        let new_node = Box::new(Node {
            elem,
            next: self.head.take(),
        });
        self.head = Some(new_node);
    }
}

impl<T> Drop for Stack<T> {
    fn drop(&mut self) {
        let mut cur_link = self.head.take();
        while let Some(mut boxed_node) = cur_link {
            cur_link = boxed_node.next.take();
        }
    }
}

pub struct PairCursor<'a, A, B> {
    next: Option<&'a Node<(B, A)>>,
}

impl<A, B> Stack<(B, A)> {
    pub fn cursor(&self) -> PairCursor<'_, A, B> {
        PairCursor {
            next: self.head.as_deref(),
        }
    }
}

impl<'a, A, B> Iterator for PairCursor<'a, A, B> {
    type Item = &'a (B, A);

    fn next(&mut self) -> Option<Self::Item> {
        self.next.map(|node| {
            self.next = node.next.as_deref();
            &node.elem
        })
    }
}
"""

# The node payload is Option<T>: nested inside the node rather than the
# cursor parameter itself.
NESTED_PROBE = r"""
pub struct Stack<T> {
    head: Link<T>,
}

type Link<T> = Option<Box<Node<T>>>;

struct Node<T> {
    elem: T,
    next: Link<T>,
}

impl<T> Stack<T> {
    pub fn new() -> Self {
        Self { head: None }
    }

    pub fn push(&mut self, elem: T) {
        let new_node = Box::new(Node {
            elem,
            next: self.head.take(),
        });
        self.head = Some(new_node);
    }
}

impl<T> Drop for Stack<T> {
    fn drop(&mut self) {
        let mut cur_link = self.head.take();
        while let Some(mut boxed_node) = cur_link {
            cur_link = boxed_node.next.take();
        }
    }
}

pub struct NestCursor<'a, T> {
    next: Option<&'a Node<Option<T>>>,
}

impl<T> Stack<Option<T>> {
    pub fn cursor(&self) -> NestCursor<'_, T> {
        NestCursor {
            next: self.head.as_deref(),
        }
    }
}

impl<'a, T> Iterator for NestCursor<'a, T> {
    type Item = &'a Option<T>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next.map(|node| {
            self.next = node.next.as_deref();
            &node.elem
        })
    }
}
"""


def disjoint_probe(first_impl, second_impl):
    return (
        r"""
pub struct Stack<T> {
    head: Link<T>,
}

type Link<T> = Option<Box<Node<T>>>;

struct Node<T> {
    elem: T,
    next: Link<T>,
}

impl<T> Stack<T> {
    pub fn new() -> Self {
        Self { head: None }
    }

    pub fn push(&mut self, elem: T) {
        let new_node = Box::new(Node {
            elem,
            next: self.head.take(),
        });
        self.head = Some(new_node);
    }
}

impl<T> Drop for Stack<T> {
    fn drop(&mut self) {
        let mut cur_link = self.head.take();
        while let Some(mut boxed_node) = cur_link {
            cur_link = boxed_node.next.take();
        }
    }
}

pub struct Cursor<'a, T> {
    next: Option<&'a Node<T>>,
}

impl<T> Stack<T> {
    pub fn cursor(&self) -> Cursor<'_, T> {
        Cursor {
            next: self.head.as_deref(),
        }
    }
}
"""
        + first_impl
        + second_impl
    )


IMPL_U8 = r"""
impl<'a> Iterator for Cursor<'a, u8> {
    type Item = &'a u8;

    fn next(&mut self) -> Option<Self::Item> {
        self.next.map(|node| {
            self.next = node.next.as_deref();
            &node.elem
        })
    }
}
"""

IMPL_U16 = r"""
impl<'a> Iterator for Cursor<'a, u16> {
    type Item = u16;

    fn next(&mut self) -> Option<Self::Item> {
        self.next.map(|node| {
            self.next = node.next.as_deref();
            node.elem
        })
    }
}
"""


CONDITIONAL_IMPL = r"""
impl<'a, T> Iterator for Iter<'a, T>
where
    T: Copy,
{
    type Item = &'a T;

    fn next(&mut self) -> Option<Self::Item> {
        self.next.map(|node| {
            self.next = node.next.as_deref();
            &node.elem
        })
    }
}
"""


PROJECTION_IMPL = r"""
pub trait Tag {
    type Kind;
}

impl<'a, T> Iterator for Iter<'a, T>
where
    T: Tag<Kind = u8>,
{
    type Item = &'a T;

    fn next(&mut self) -> Option<Self::Item> {
        self.next.map(|node| {
            self.next = node.next.as_deref();
            &node.elem
        })
    }
}
"""

ADT_BOUND_LIB = r"""
pub struct Node<T: Copy> {
    pub elem: T,
    pub next: Option<Box<Node<T>>>,
}

pub struct Stack<T: Copy> {
    head: Option<Box<Node<T>>>,
}

pub struct Iter<'a, T: Copy> {
    next: Option<&'a Node<T>>,
}

impl<'a, T: Copy> Iterator for Iter<'a, T> {
    type Item = &'a T;

    fn next(&mut self) -> Option<Self::Item> {
        self.next.map(|node| {
            self.next = node.next.as_deref();
            &node.elem
        })
    }
}

impl<T: Copy> Drop for Stack<T> {
    fn drop(&mut self) {
        let mut cur = self.head.take();
        while let Some(mut boxed) = cur {
            cur = boxed.next.take();
        }
    }
}

impl<T: Copy> Stack<T> {
    pub fn new() -> Self {
        Stack { head: None }
    }

    pub fn push(&mut self, elem: T) {
        let node = Box::new(Node {
            elem,
            next: self.head.take(),
        });
        self.head = Some(node);
    }

    pub fn cursor(&self) -> Iter<'_, T> {
        Iter {
            next: self.head.as_deref(),
        }
    }
}
"""


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


def installed():
    return shutil.which("blood") is not None and shutil.which("rustup") is not None


def build_probe(tmp, name, lib_rs, oracle):
    main = tmp / "main"
    (main / "src").mkdir(parents=True)
    (main / "Cargo.toml").write_text(
        f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n\n'
        f'[lib]\nname = "{name}"\npath = "src/lib.rs"\n'
    )
    (main / "src/lib.rs").write_text(lib_rs)
    bin_src = main / "src/main.rs"
    bin_src.write_text(oracle)
    built = subprocess.run(
        ["rustup", "run", TOOLCHAIN, "cargo", "build", "--quiet", "--offline"],
        cwd=main, capture_output=True, text=True,
    )
    assert built.returncode == 0, built.stderr[-1500:]
    run = subprocess.run([str(main / f"target/debug/{name}")], capture_output=True, text=True)
    assert run.returncode == 0, run.stderr
    rows = {}
    for line in run.stdout.splitlines():
        label, _, value = line.partition(" ")
        rows[label] = value
    bin_src.unlink()
    return main, rows


@unittest.skipUnless(installed(), "blood/rustup missing")
class ChainIter(unittest.TestCase):
    def test_chain_iter_matches_rust(self):
        tmp = Path(tempfile.mkdtemp(prefix="ba-chainiter-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        oracle = (
            'fn main() {\n'
            '    println!("c {}", chainprobe::caller());\n'
            '    println!("e {}", chainprobe::sum_empty());\n'
            '    println!("t {}", chainprobe::sum_two_cursors());\n'
            '    println!("x {}", chainprobe::sum_exhaustion());\n'
            '    let mut s = chainprobe::Stack::new();\n'
            '    for b in [0, 255, 11] { s.push(b); }\n'
            '    for (i, v) in chainprobe::bytes(&s).enumerate() { println!("b{i} {v}"); }\n'
            '}\n'
        )
        main, rows = build_probe(tmp, "chainprobe", STACK_RS, oracle)
        port = tmp / "port"
        result = subprocess.run(
            [*CLI, str(main / "Cargo.toml"), str(port), "--rustc"],
            capture_output=True, text=True, env=blood_env(),
        )
        self.assertEqual(result.returncode, 0, result.stderr[-1500:])
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        # The iterator machine itself must translate generically, and every
        # consumer body with it.
        self.assertIsNone(items["<Iter<'a, T> as std::iter::Iterator>::next"]["todo"])
        for name in ["Stack::<T>::iter", "cursor", "forward", "bytes",
                     "sum_stack", "caller", "sum_empty", "sum_two_cursors", "sum_exhaustion"]:
            self.assertIsNone(items[name]["todo"], f"{name}: {items[name]['todo']}")
        for name in ["text", "cells", "empty", "clear", "make_empty", "forwarded_empty"]:
            self.assertIsNotNone(items[name]["todo"])
        checked = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
            cwd=port, capture_output=True, text=True, env=blood_env(),
        )
        reportc = json.loads(checked.stdout)
        self.assertEqual(reportc["diagnostics"], [], checked.stdout[-1200:])
        constructors = [
            "Stack_T__iter<u8>", "cursor<u8>", "forward<u8>", "bytes",
            "Stack_T__iter__u8", "cursor__u8", "forward__u8",
        ]
        cursors = []
        for index, constructor in enumerate(constructors):
            cursor = f"it{index}"
            cursors.append(f"    let {cursor} = {constructor}(s)")
            next_call = f"Iter__a__T__next<u8>(mut {cursor})"
            for i in range(3):
                cursors.append(
                    f"    assert match {next_call} {{ .Some(v) => v == {rows[f'b{i}']}u8, _ => false }}"
                )
            cursors.append(f"    assert match {next_call} {{ .None => true, _ => false }}")
            cursors.append("    assert s.head.len() == 3u64")
        test = port / "chain_test.blood"
        test.write_text(
            "namespace baport\n\n"
            'test "generic and specialized cursors" {\n'
            "    let s: Stack<u8> = Stack<u8> { head: [0u8, 255u8, 11u8] }\n"
            + "\n".join(cursors) + "\n}\n\n"
            'test "caller oracle" {\n'
            f"    assert caller() == {rows['c']}u32\n"
            "}\n\n"
            'test "empty stack oracle" {\n'
            f"    assert sum_empty() == {rows['e']}u32\n"
            "}\n\n"
            'test "two independent cursors oracle" {\n'
            f"    assert sum_two_cursors() == {rows['t']}u32\n"
            "}\n\n"
            'test "exhaustion oracle" {\n'
            f"    assert sum_exhaustion() == {rows['x']}u32\n"
            "}\n"
        )
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", port / "native-db", test.name],
            cwd=port, capture_output=True, text=True, env=blood_env(),
        )
        output = native.stdout + native.stderr
        self.assertEqual(native.returncode, 0, output[-2500:])
        self.assertIn(
            "listed=0 picked=5 executed=5 passed=5 failed=0 skipped=0 refused=0", output
        )

    def test_chain_iter_negatives_refuse(self):
        tmp = Path(tempfile.mkdtemp(prefix="ba-chainneg-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        head = STACK_RS[: STACK_RS.index("impl<'a, T> Iterator for Iter<'a, T> {")]
        for label, impl_block in [
            ("interposed panicking call", NEGATIVE_INTERPOSED),
            ("interposed deref yield", NEGATIVE_INTERPOSED_DEREF),
            ("drop on the cursor", NEGATIVE_DROP),
            ("conditional copy predicate", CONDITIONAL_IMPL),
            ("projection bound", PROJECTION_IMPL),
        ]:
            sub = tmp / label.replace(" ", "_")
            sub.mkdir()
            lib = head + impl_block
            (sub / "src").mkdir()
            (sub / "Cargo.toml").write_text(
                '[package]\nname = "negprobe"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[lib]\nname = "negprobe"\npath = "src/lib.rs"\n'
            )
            (sub / "src/lib.rs").write_text(lib)
            port = sub / "port"
            result = subprocess.run(
                [*CLI, str(sub / "Cargo.toml"), str(port), "--rustc"],
                capture_output=True, text=True, env=blood_env(),
            )
            self.assertEqual(result.returncode, 0, f"{label}: {result.stderr[-800:]}")
            report = json.loads((port / "translation.json").read_text())
            items = {f["rust"]: f for f in report["functions"]}
            self.assertIsNotNone(
                items["<Iter<'a, T> as std::iter::Iterator>::next"]["todo"],
                f"{label} must refuse the machine",
            )

    def test_chain_iter_shape_negatives_refuse(self):
        tmp = Path(tempfile.mkdtemp(prefix="ba-chainshapes-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        cases = [
            ("no Iterator impl", NO_ITERATOR_PROBE, "Stack::<T>::cursor"),
            ("reordered tuple payload", REORDERED_PROBE, "Stack::<(B, A)>::cursor"),
            ("nested option payload", NESTED_PROBE, "Stack::<std::option::Option<T>>::cursor"),
        ]
        for label, lib, ctor in cases:
            sub = tmp / label.replace(" ", "_")
            (sub / "src").mkdir(parents=True)
            (sub / "Cargo.toml").write_text(
                '[package]\nname = "negshape"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[lib]\nname = "negshape"\npath = "src/lib.rs"\n'
            )
            (sub / "src/lib.rs").write_text(lib)
            port = sub / "port"
            result = subprocess.run(
                [*CLI, str(sub / "Cargo.toml"), str(port), "--rustc"],
                capture_output=True, text=True, env=blood_env(),
            )
            self.assertEqual(result.returncode, 0, f"{label}: {result.stderr[-800:]}")
            report = json.loads((port / "translation.json").read_text())
            items = {f["rust"]: f for f in report["functions"]}
            self.assertIsNotNone(
                items[ctor]["todo"],
                f"{label} must refuse the machine erasure",
            )
            # The wrongly ordered representation must never appear: if the
            # next machine exists at all, its element follows the node field
            # order exactly. Construction of non-scalar payloads is refused.
            blood = (port / "port.blood").read_text()
            self.assertNotIn("Vec<(A, B)>", blood, label)
            self.assertNotIn("Vec<T>", blood.split("pub struct Node")[1] if "pub struct Node" in blood else "", label)


    def test_chain_iter_adt_bound_universal_accepts(self):
        tmp = Path(tempfile.mkdtemp(prefix="ba-chainadtbound-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        (tmp / "src").mkdir()
        (tmp / "Cargo.toml").write_text(
            '[package]\nname = "adtbound"\nversion = "0.1.0"\nedition = "2021"\n\n'
            '[lib]\nname = "adtbound"\npath = "src/lib.rs"\n'
        )
        (tmp / "src/lib.rs").write_text(ADT_BOUND_LIB)
        port = tmp / "port"
        result = subprocess.run(
            [*CLI, str(tmp / "Cargo.toml"), str(port), "--rustc"],
            capture_output=True, text=True, env=blood_env(),
        )
        self.assertEqual(result.returncode, 0, result.stderr[-800:])
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        # The T: Copy bound is required by the cursor type itself, so the
        # universal impl proof stands and the machine exists.
        self.assertIsNone(
            items["<Iter<'a, T> as std::iter::Iterator>::next"]["todo"],
            "ADT-bound universal impl must prove",
        )

    def test_chain_iter_disjoint_impls_refuse(self):
        tmp = Path(tempfile.mkdtemp(prefix="ba-chaindisjoint-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        for label, first, second in [
            ("u8 impl first", IMPL_U8, IMPL_U16),
            ("u16 impl first", IMPL_U16, IMPL_U8),
        ]:
            sub = tmp / label.replace(" ", "_")
            (sub / "src").mkdir(parents=True)
            (sub / "Cargo.toml").write_text(
                '[package]\nname = "negdisj"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (sub / "src/lib.rs").write_text(disjoint_probe(first, second))
            port = sub / "port"
            result = subprocess.run(
                [*CLI, str(sub / "Cargo.toml"), str(port), "--rustc"],
                capture_output=True, text=True, env=blood_env(),
            )
            self.assertEqual(result.returncode, 0, f"{label}: {result.stderr[-800:]}")
            blood = (port / "port.blood").read_text()
            self.assertNotIn("(try this.pop()).ok()", blood, label)
            report = json.loads((port / "translation.json").read_text())
            items = {f["rust"]: f for f in report["functions"]}
            cursor = items.get("Stack::<T>::cursor")
            self.assertIsNotNone(cursor["todo"], f"{label} must refuse construction")



if __name__ == "__main__":
    unittest.main()
