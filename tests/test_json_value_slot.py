"""Differential tests for exclusive lookups into a JSON value."""
import json
import os
from pathlib import Path
import random
import subprocess
import tempfile
import unittest

import test_json_io_poll as poll
from test_json_mapkey_bool import CLI, JSON_ROOT, blood_string, installed

PROGRAMS = 40
STEPS = 12
KEYS = ["a", "b", "\u00e9", "", 0, 1, 2]

ORACLE = r"""
use serde_json::{json, value::Index, Value};
use std::panic::{catch_unwind, AssertUnwindSafe};
fn dump(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push('n'),
        Value::String(s) => { out.push('"'); out.push_str(s); }
        Value::Array(a) => { out.push('['); for v in a { dump(v, out); out.push(','); } out.push(']'); }
        Value::Object(m) => { out.push('{'); for (k, v) in m { out.push_str(k); out.push(':'); dump(v, out); out.push(','); } out.push('}'); }
        _ => unreachable!(),
    }
}
fn one<'a, I: Index>(v: &'a mut Value, mode: char, key: I) -> Option<&'a mut Value> {
    match mode { 'g' => v.get_mut(key), 'r' => v.get_mut(&key), 'i' => Some(&mut v[key]), _ => Some(&mut v[&key]) }
}
fn run(v: &mut Value, path: &[(char, &str)], leaf: &Value) -> &'static str {
    let Some(((mode, key), rest)) = path.split_first() else { *v = leaf.clone(); return "s" };
    let slot = match key.strip_prefix('#') {
        Some(at) => one(v, *mode, at.parse::<usize>().unwrap()),
        None => match mode { 'g' => v.get_mut(*key), 'r' => v.get_mut(key.to_string()), 'i' => Some(&mut v[*key]), _ => Some(&mut v[key.to_string()]) },
    };
    match slot { Some(v) => run(v, rest, leaf), None => "-" }
}
fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let leaves = [json!("x"), json!(null), json!([null, "p"]), json!({"b": ["q"], "a": null})];
    let programs: &[&[(&[(char, &str)], usize)]] = &[PROGRAMS];
    for steps in programs {
        let mut v = json!({"a": [null, {"b": "s"}], "\u{e9}": null});
        for (path, leaf) in *steps {
            let before = v.clone();
            let done = catch_unwind(AssertUnwindSafe(|| run(&mut v, path, &leaves[*leaf])));
            if done.is_err() { v = before; }
            let mut out = String::from(done.unwrap_or("!"));
            dump(&v, &mut out);
            println!("{out}");
        }
    }
}
"""

PRELUDE = """
fn vdump(v: Value) -> str {
    let out: str = "".clone()
    match v {
        .Null => out.push("n"),
        .String { field0: s } => out.push("\\"${s}"),
        .Array { field0: a } => { out.push("[")
            for x in a { out.push(vdump(x))
                out.push(",") }
            out.push("]") },
        .Object { field0: m } => { out.push("\\u{7b}")
            for p in m.map { out.push(p.0)
                out.push(":")
                out.push(vdump(p.1))
                out.push(",") }
            out.push("\\u{7d}") },
        _ => { assert false }
    }
    out
}
fn vtext(s: str) -> Value { Value.String { field0: s.clone() } }
fn vmap(move rows: Vec<(str, Value)>) -> Value { Value.Object { field0: Map<str, Value> { map: move rows } } }
fn vset(mut v: Value, at: u64) {
    if at == 0 { v = vtext("x") } else { if at == 1 { v = Value.Null } else { if at == 2 {
        v = Value.Array { field0: [Value.Null, vtext("p")] }
    } else { v = vmap([("a", Value.Null), ("b", Value.Array { field0: [vtext("q")] })]) } } }
}
"""
POINTER_ORACLE = ORACLE[:ORACLE.index("fn one<")] + r"""
fn main() {
    let leaves = [json!("x"), json!(null), json!([null, "p"]), json!({"b": ["q"], "a": null})];
    let programs: &[&[(&str, usize)]] = &[PROGRAMS];
    for steps in programs {
        let mut v = json!({"a": [null, {"b": "s", "a/b": null, "~1": ["t"]}], "\u{e9}": null, "": {"": "e"}});
        for (path, leaf) in *steps {
            let mut out = String::from(match v.pointer_mut(path) {
                Some(slot) => { *slot = leaves[*leaf].clone(); "s" }
                None => "-",
            });
            dump(&v, &mut out);
            println!("{out}");
        }
    }
}
"""
POINTER_START = ('vmap([("", vmap([("", vtext("e"))])), ("a", Value.Array { field0: [Value.Null, '
                 'vmap([("a/b", Value.Null), ("b", vtext("s")), ("~1", Value.Array { field0: [vtext("t")] })])] }), ("\u00e9", Value.Null)])')
POINTERS = ["", "/", "//", "a", "a/1", "/a", "/a/0", "/a/1", "/a/01", "/a/+1", "/a/-1", "/a/00", "/a/2", "/a/1/b", "/a/1/a~1b",
            "/a/1/~01", "/a/1/~01/0", "/a/1/~1", "/a/18446744073709551616", "/a/1/b/", "/\u00e9", "/\u00e9/a", "/b", "/b/0",
            "/a/", "/a/1/a", "/a/1/b/0", "/x/y"]


def pointers():
    rng = random.Random(151)
    cases = [[(path, index % 4)] for index, path in enumerate(POINTERS)]
    return cases + [[(rng.choice(POINTERS), rng.randrange(4)) if rng.random() < .8 else (rng.choice(POINTERS[2:]), 3)
                     for _ in range(STEPS)] for _ in range(PROGRAMS)]


START = 'vmap([("a", Value.Array { field0: [Value.Null, vmap([("b", vtext("s"))])] }), ("\u00e9", Value.Null)])'


def programs():
    rng = random.Random(150)
    return [[([(rng.choice("griv"), rng.choice(KEYS)) for _ in range(rng.randrange(1, 4))], rng.randrange(4))
             for _ in range(STEPS)] for _ in range(PROGRAMS)]


def oracle(root, cases, template=ORACLE):
    def path(steps):
        if isinstance(steps, str):
            return json.dumps(steps, ensure_ascii=False)
        return "&[" + ",".join(f"('{m}',{json.dumps(f'#{k}' if isinstance(k, int) else k, ensure_ascii=False)})" for m, k in steps) + "]"
    rows = ",".join("&[" + ",".join(f"({path(p)},{leaf})" for p, leaf in steps) + "]" for steps in cases)
    (root / "Cargo.toml").write_text(
        '[package]\nname="slot_probe"\nversion="0.1.0"\nedition="2021"\n'
        f'[dependencies]\nserde_json={{path={json.dumps(str(JSON_ROOT))}}}\n'
    )
    (root / "src").mkdir()
    (root / "src/main.rs").write_text(template.replace("PROGRAMS", rows))
    return subprocess.check_output(["cargo", "+" + poll.TOOLCHAIN, "run", "--quiet"], cwd=root, text=True).splitlines()


def descend(place, path, leaf):
    if not path:
        return f'vset(mut {place}, {leaf})\nout.push("s")'
    (mode, key), rest = path[0], path[1:]
    ty, key = ("u64", str(key)) if isinstance(key, int) else ("str", blood_string(key))
    call = {
        "g": f"value__Value_get_mut<{ty}>(mut {place}, {key})",
        "r": f"_T_index_into_mut<{ty}>({key}, mut {place})",
        "i": f"value__Value_index_mut<{ty}>(mut {place}, {key})",
        "v": f"_T_index_or_insert<{ty}>({key}, mut {place})",
    }[mode]
    n = len(path)
    use = (f"let slot{n} = s{n}.clone()\n"
           f"defer {{ baStore_Value(mut {place}, slot{n}.path[..], 0u64, move slot{n}.value) }}\n"
           f"{descend(f'slot{n}.value', rest, leaf)}")
    if mode in "gr":
        return f'match {call} {{ .Some(s{n}) => {{ {use} }}, .None => out.push("-") }}'
    return f"let s{n} = {call}\n{use}"


@unittest.skipUnless((JSON_ROOT / "Cargo.toml").is_file() and installed(), "requires JSON and Blood")
class ValueSlot(unittest.TestCase):
    def test_exclusive_lookups_match_serde_json(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            cases = programs()
            rows = iter(oracle(root, cases))
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, JSON_ROOT / "Cargo.toml", port], check=True, env=env, stdout=subprocess.DEVNULL)
            tests, traps = [PRELUDE], []
            for index, steps in enumerate(cases):
                lines = [f"let v: Value = {START}"]
                for path, leaf in steps:
                    row = next(rows)
                    body = f'{{ let out: str = "".clone()\n{{ {descend("v", path, leaf)} }}\nout.push(vdump(v))\n'
                    if row.startswith("!"):
                        traps.append("\n".join([*lines, body + "}"]))
                    else:
                        lines.append(body + f"assert out == {blood_string(row)} }}")
                tests.append(f'test "value slot {index}" {{\n' + "\n".join(lines) + "\n}")
            self.assertEqual(list(rows), [])
            self.assertGreater(len(traps), 20)
            traps = traps[:20]
            tests += [f'test "value trap {index}" {{\n{code}\n}}' for index, code in enumerate(traps)]
            (port / "slot_test.blood").write_text("namespace baport\n" + "\n".join(tests))
            result = subprocess.run(
                ["blood", "test", "--json", "--db", root / "native.db", "--engine", "native"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            report = json.loads(result.stdout)
            detail = result.stdout[:3500] + result.stderr[:800]
            self.assertEqual(report["executed"], PROGRAMS + len(traps), detail)
            self.assertEqual(report["passed"], PROGRAMS, detail)
            self.assertEqual(report["failed"], len(traps), detail)
            rows = next(value for value in report.values()
                        if isinstance(value, list) and value and isinstance(value[0], dict) and "name" in value[0])
            self.assertEqual(len(rows), report["executed"])
            for row in rows:
                self.assertEqual("trap" in row["name"], "trap" in json.dumps(row).replace(row["name"], ""), row)

    def test_pointer_mut_matches_serde_json(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            cases = pointers()
            rows = iter(oracle(root, cases, POINTER_ORACLE))
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, JSON_ROOT / "Cargo.toml", port], check=True, env=env, stdout=subprocess.DEVNULL)
            tests, hits = [PRELUDE], 0
            for index, steps in enumerate(cases):
                lines = [f"let v: [Value; 1] = [{POINTER_START}]"]
                for path, leaf in steps:
                    row = next(rows)
                    hits += row.startswith("s")
                    lines.append(
                        f'{{ let out: str = "".clone()\nmatch value__Value_pointer_mut(mut v, {blood_string(path)}) {{ '
                        f'.Some(s) => {{ let slot = s.clone()\n'
                        f'defer {{ baStore_Value(mut v[0], slot.path[..], 0u64, move slot.value) }}\n'
                        f'vset(mut slot.value, {leaf})\nout.push("s") }}, .None => out.push("-") }}\n'
                        f'out.push(vdump(v[0]))\nassert out == {blood_string(row)} }}')
                tests.append(f'test "value pointer {index}" {{\n' + "\n".join(lines) + "\n}")
            self.assertEqual(list(rows), [])
            self.assertGreater(hits, 100)
            (port / "slot_test.blood").write_text("namespace baport\n" + "\n".join(tests))
            result = subprocess.run(
                ["blood", "test", "--json", "--db", root / "native.db", "--engine", "native"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            report = json.loads(result.stdout)
            detail = result.stdout[:3500] + result.stderr[:800]
            self.assertEqual((report["executed"], report["passed"], report["failed"]), (len(cases), len(cases), 0), detail)


if __name__ == "__main__":
    unittest.main()
