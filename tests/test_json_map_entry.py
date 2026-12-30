"""Differential tests for the entries and exclusive iterators of a JSON map."""
import json
import os
from pathlib import Path
import random
import subprocess
import tempfile
import unittest

import test_json_io_poll as poll
from test_json_mapkey_bool import CLI, JSON_ROOT, blood_string, installed

KEYS = ["", "a", "aa", "b", "\u00e9", "z"]
OPS = ["insert", "or_insert", "or_insert_with", "and_modify", "chain", "slot", "slot_replace", "slot_mut",
       "slot_into_mut", "slot_remove", "slot_remove_entry", "iter_mut", "ref_into_iter", "values_mut"]
PROGRAMS = 40
STEPS = 14

ORACLE = r"""
use serde_json::{map::Entry, Map, Value};
fn text(v: &Value) -> String { v.as_str().unwrap().to_string() }
fn push(v: &mut Value, tail: &str) { if let Value::String(s) = v { s.push_str(tail) } }
macro_rules! walk {
    ($iter:expr, $path:expr, $out:expr, $item:pat => $key:expr, $value:expr) => {{
        let mut it = $iter;
        for (i, back) in $path.chars().map(|c| c == '1').enumerate() {
            let (low, high) = it.size_hint();
            $out.push_str(&format!("[{},{},{}]", it.len(), low, high.unwrap()));
            match if back { it.next_back() } else { it.next() } {
                Some($item) => { $out.push_str($key); $out.push_str(&text($value)); push($value, &format!("i{i}")); }
                None => $out.push('-'),
            }
        }
    }};
}
fn run(m: &mut Map<String, Value>, op: &str, k: &str, v: &str, out: &mut String) {
    let value = Value::String(v.into());
    match op {
        "insert" => { out.push_str(&m.insert(k.into(), value).map_or("-".into(), |v| text(&v))); }
        "or_insert" => { let e = m.entry(k); out.push_str(e.key()); let r = e.or_insert(value); out.push_str(&text(r)); push(r, "+"); }
        "or_insert_with" => {
            let mut calls = 0;
            let r = m.entry(k).or_insert_with(|| { calls += 1; value });
            push(r, "w");
            out.push_str(&calls.to_string());
        }
        "and_modify" => {
            let mut calls = 0;
            let e = m.entry(k).and_modify(|x| { calls += 1; push(x, v) });
            out.push_str(e.key());
            out.push_str(&calls.to_string());
        }
        "chain" => {
            let mut calls = 0;
            let e = m.entry(k).and_modify(|x| { calls += 1; push(x, v) });
            out.push_str(e.key());
            push(e.or_insert(value), "c");
            out.push_str(&calls.to_string());
        }
        "iter_mut" => walk!(m.iter_mut(), v, out, (key, value) => key, value),
        "ref_into_iter" => walk!((&mut *m).into_iter(), v, out, (key, value) => key, value),
        "values_mut" => walk!(m.values_mut(), v, out, value => "", value),
        _ => match m.entry(k) {
            Entry::Vacant(e) => { out.push('V'); out.push_str(e.key()); push(e.insert(value), "n"); }
            Entry::Occupied(mut e) => {
                out.push('O');
                out.push_str(e.key());
                out.push_str(&text(e.get()));
                match op {
                    "slot" => {}
                    "slot_replace" => { out.push_str(&text(&e.insert(value))); out.push_str(&text(e.get())); }
                    "slot_mut" => { push(e.get_mut(), v); out.push_str(&text(e.get())); }
                    "slot_into_mut" => push(e.into_mut(), v),
                    "slot_remove" => out.push_str(&text(&e.remove())),
                    "slot_remove_entry" => { let (k, v) = e.remove_entry(); out.push_str(&k); out.push_str(&text(&v)); }
                    _ => unreachable!(),
                }
            }
        },
    }
}
fn main() {
    let programs: &[&[(&str, &str, &str)]] = &[PROGRAMS];
    for steps in programs {
        let mut m = Map::new();
        for (op, k, v) in *steps {
            let mut out = String::new();
            run(&mut m, op, k, v, &mut out);
            out.push('|');
            for (k, v) in &m { out.push_str(k); out.push('='); out.push_str(&text(v)); out.push(';'); }
            println!("{out}");
        }
    }
}
"""

PRELUDE = """
impl BaTrait_core_convert_Into<str> for str { fn into_T(move arg0: str) -> str { move arg0 } }
fn mtext(v: Value) -> str { match v { .String { field0: s } => s.clone(), _ => { assert false } } }
fn mpush(mut v: Value, tail: str) { v = Value.String { field0: "${mtext(v)}$tail" } }
fn mdump(m: Map<str, Value>) -> str {
    let out: str = "|".clone()
    for pair in m.map { out.push("${pair.0}=${mtext(pair.1)};") }
    out
}
"""
M = "map__Map_alloc__string__String__value__Value__"


def programs():
    rng = random.Random(149)
    result = []
    for index in range(PROGRAMS):
        steps = []
        for step in range(STEPS):
            op = OPS[index % len(OPS)] if step == 0 else rng.choice(OPS)
            path = "".join(rng.choice("01") for _ in range(rng.randrange(1, 8)))
            steps.append((op, rng.choice(KEYS), path if "iter" in op or op == "values_mut" else f"v{index}_{step}"))
        result.append(steps)
    return result


def oracle(root, cases):
    rows = ",".join("&[" + ",".join(f"({json.dumps(o)},{json.dumps(k, ensure_ascii=False)},{json.dumps(v)})" for o, k, v in steps) + "]" for steps in cases)
    (root / "Cargo.toml").write_text(
        '[package]\nname="entry_probe"\nversion="0.1.0"\nedition="2021"\n'
        f'[dependencies]\nserde_json={{path={json.dumps(str(JSON_ROOT))}}}\n'
    )
    (root / "src").mkdir()
    (root / "src/main.rs").write_text(ORACLE.replace("PROGRAMS", rows))
    return subprocess.check_output(["cargo", "+" + poll.TOOLCHAIN, "run", "--quiet"], cwd=root, text=True).splitlines()


def statement(op, k, v):
    key, value = blood_string(k), "Value.String { field0: " + blood_string(v) + ".clone() }"
    tail = blood_string(v)
    # Blood moves a lent record into a call only once it is rebuilt in place.
    entry = f"let opened = {M}entry<str>(mut m, {key}.clone())\nlet e = Entry {{ slot: move opened.slot }}"
    if op == "insert":
        return [f"match {M}insert(mut m[0], {key}.clone(), {value}) {{ .Some(old) => out.push(mtext(old)), .None => out.push(\"-\") }}"]
    if op == "or_insert":
        return [entry, "out.push(map__Entry__a__key(e))", f"let r = map__Entry__a__or_insert(move e, {value})",
                "out.push(mtext(r[0].1))", 'mpush(mut r[0].1, "+")']
    if op == "or_insert_with":
        return ["let calls: u64 = 0", entry,
                f"let r = map__Entry__a__or_insert_with(move e, {{ () -> Value => {{ calls += 1\n {value} }} }})",
                'mpush(mut r[0].1, "w")', 'out.push("$calls")']
    if op in ("and_modify", "chain"):
        chain = [f"let r = map__Entry__a__or_insert(move e, {value})", 'mpush(mut r[0].1, "c")']
        return ["let calls: u64 = 0", entry,
                f"map__Entry__a__and_modify(mut e, {{ (mut x: Value) -> () => {{ calls += 1\n mpush(mut x, {tail}) }} }})",
                "out.push(map__Entry__a__key(e))", 'out.push("$calls")', *(chain if op == "chain" else [])]
    if op in ("iter_mut", "ref_into_iter", "values_mut"):
        make = "__a_mut_" + M + "into_iter" if op == "ref_into_iter" else M + op
        name = "map__ValuesMut__a__" if op == "values_mut" else "map__IterMut__a__"
        lines = [f"let it = {make}(mut m[0])"]
        for i, back in enumerate(v):
            step = "next_back" if back == "1" else "next"
            label = "" if op == "values_mut" else "out.push(s[0].0)\n "
            lines += [f"let h{i} = {name}size_hint(it)", f'out.push("[${{{name}len(it)}},${{h{i}.0}},${{h{i}.1 ?? 99}}]")',
                      f'match {name}{step}(mut it) {{ .Some(s) => {{ {label}out.push(mtext(s[0].1))\n mpush(mut s[0].1, "i{i}") }}, .None => out.push("-") }}']
        return lines
    o = "map__OccupiedEntry__a__"
    action = {
        "slot": [],
        "slot_replace": [f"out.push(mtext({o}insert(mut o, {value})))", f"out.push(mtext({o}get(o)))"],
        "slot_mut": [f"{{ let r = {o}get_mut(mut o)\n mpush(mut r[0].1, {tail}) }}", f"out.push(mtext({o}get(o)))"],
        "slot_into_mut": [f"let r = {o}into_mut(move o)", f"mpush(mut r[0].1, {tail})"],
        "slot_remove": [f"out.push(mtext({o}remove(move o)))"],
        "slot_remove_entry": [f"let p = {o}remove_entry(move o)", "out.push(p.0)", "out.push(mtext(p.1))"],
    }[op]
    vacant = ["let w = VacantEntry { vacant: move e.slot }", 'out.push("V")', "out.push(map__VacantEntry__a__key(w))",
              f"let r = map__VacantEntry__a__insert(move w, {value})", 'mpush(mut r[0].1, "n")']
    occupied = ["let o = OccupiedEntry { occupied: move e.slot }", 'out.push("O")', f"out.push({o}key(o))",
                f"out.push(mtext({o}get(o)))", *action]
    return [entry, "if e.slot.key is .Some(_) {\n" + "\n".join(vacant) + "\n} else {\n" + "\n".join(occupied) + "\n}"]


@unittest.skipUnless((JSON_ROOT / "Cargo.toml").is_file() and installed(), "requires JSON and Blood")
class MapEntry(unittest.TestCase):
    def test_entries_match_serde_json(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            cases = programs()
            rows = iter(oracle(root, cases))
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, JSON_ROOT / "Cargo.toml", port], check=True, env=env, stdout=subprocess.DEVNULL)
            tests = [PRELUDE]
            for index, steps in enumerate(cases):
                lines = [f"let m: [Map<str, Value>; 1] = [{M}new()]"]
                for op, k, v in steps:
                    body = "\n".join(statement(op, k, v))
                    lines.append(f'{{ let out: str = "".clone()\n{{ {body} }}\nout.push(mdump(m[0]))\nassert out == {blood_string(next(rows))} }}')
                tests.append(f'test "map entry {index}" {{\n' + "\n".join(lines) + "\n}")
            self.assertEqual(list(rows), [])
            (port / "entry_test.blood").write_text("namespace baport\n" + "\n".join(tests))
            result = subprocess.run(
                ["blood", "test", "--json", "--db", root / "native.db", "--engine", "native"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout[:4000] + result.stderr[:800])
            report = json.loads(result.stdout)
            self.assertEqual(report["executed"], PROGRAMS)
            self.assertEqual(report["passed"], report["executed"])


if __name__ == "__main__":
    unittest.main()
