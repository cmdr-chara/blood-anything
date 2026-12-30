"""Exercise the generic local adapters with dependency items from pinned Rust."""
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

from test_typed import CLI, ROOT, TOOLCHAIN, installed


KINDS = ("Split", "SplitN")
CASES = [(mode, kind) for mode in ("bytes", "string") for kind in KINDS] + [("bytes", "Matches")]

SUPPORT = """
namespace baport

fn row(lo: u64, hi: u64) -> Ext_regex_automata__Span {
    Ext_regex_automata__Span { start: lo, end: hi }
}
"""


def provider(kind):
    dependency = "FindMatches" if kind == "Matches" else kind
    payload = "Ext_regex_automata__Match" if kind == "Matches" else "Ext_regex_automata__Span"
    item = "cursor.rows[i]"
    if kind == "Matches":
        item = """Ext_regex_automata__Match {
            pattern: Ext_regex_automata__PatternID {
                field0: Ext_regex_automata__util__primitives__SmallIndex { field0: 0 }
            },
            span: cursor.rows[i]
        }"""
    return f"""
struct Rows{kind} {{ rows: Vec<Ext_regex_automata__Span>, position: u64, calls: u64 }}

impl BaCursorNext_Ext_regex_automata__meta__{dependency} for Rows{kind} {{
    fn advance(mut cursor: Rows{kind}) -> Option<{payload}> {{
        cursor.calls += 1
        let i = cursor.position
        if i >= cursor.rows.len() {{ return .None }}
        cursor.position += 1
        .Some({item})
    }}
}}
"""


def literal(mode, data):
    if mode == "bytes":
        return str(data)
    return json.dumps(bytes(data).decode(), ensure_ascii=False)


METHOD = {"Matches": "find_iter", "CaptureMatches": "captures_iter", "Split": "split", "SplitN": "splitn"}


def factory(mode, kind):
    view, data, label = ("str", "str", "Text") if mode == "string" else ("[u8]", "Vec<u8>", "Bytes")
    engine = f"Engine{label}{kind}"
    cursor = "CaptureRows" if kind == "CaptureMatches" else f"Rows{kind}"
    if kind == "CaptureMatches":
        fields = "rows: this.script.rows.clone(), count: this.script.count, calls: 0"
    else:
        fields = "rows: this.script.rows.clone(), position: 0, calls: 0"
    extra = ", limit: u64" if kind == "SplitN" else ""
    check = "assert limit == this.limit" if extra else ""
    return f"""
struct {engine} {{ data: {data}, script: {cursor}, limit: u64 }}
impl BaStart_{label}_Ext_regex_automata__meta__Regex__{METHOD[kind]}<{cursor}> for {engine} {{
    fn start(this: {engine}, data: {view}{extra}) -> {cursor} {{
        assert data == this.data
        {check}
        {cursor} {{ {fields} }}
    }}
}}
"""


def construct(mode, kind, script, limit=0):
    label, view = ("Text", "data") if mode == "string" else ("Bytes", "data[..]")
    engine = f"Engine{label}{kind}"
    cursor = "CaptureRows" if kind == "CaptureMatches" else f"Rows{kind}"
    extra = f", {limit}" if kind == "SplitN" else ""
    return [
        f"let engine = [{engine} {{ data: data.clone(), script: {script}, limit: {limit} }}]",
        f"let state = regex__{mode}__Regex_{METHOD[kind]}<{engine}, {cursor}>(engine, {view}{extra})",
        "assert state.data == data && state.engine.len() == 1",
    ]


def capture_case(number, mode, data, rows, count):
    # A retained capture nested under a view str would also borrow
    # the engine in Blood. Pass the original text to the next adapter.
    arg = "data" if mode == "string" else "state.data"
    ty = "str" if mode == "string" else "Vec<u8>"
    length = f"Option<u64>.Some({count})" if count else "Option<u64>.None"
    lines = [
        f'test "capture cursor {number}" {{',
        f"let data: {ty} = {literal(mode, data)}",
        *construct(mode, "CaptureMatches", f"CaptureRows {{ rows: {rows}, count: {length}, calls: 0 }}"),
    ]
    for i in range(len(rows) + 2):
        lines.append(f"let hit{i} = regex__{mode}__CaptureMatches__r___h__next<CaptureRows>(mut state.it, {arg})")
        lines.append(f"assert state.it.calls == {i + 1}")
    for i, slots in enumerate(rows):
        lines.append(f"match hit{i} {{ .Some(v) => {{")
        lines.append(f"assert v.haystack == data && v.static_captures_len == {length}")
        if mode == "string":
            lines.append(f"assert v.caps.slots.len() == {len(slots)}")
            for j, slot in enumerate(slots):
                if slot:
                    lines.append(f"assert match v.caps.slots[{j}] {{ .Some(n) => n.field0 == {slot}, _ => false }}")
                else:
                    lines.append(f"assert v.caps.slots[{j}].is_none()")
        else:
            lines.append(f"assert regex__bytes__Captures__h__len(v) == {len(slots) // 2}")
            for j in range(len(slots) // 2 + 1):
                get = f"regex__bytes__Captures__h__get(v, {j})"
                if j * 2 == len(slots) or slots[j * 2] == 0:
                    lines.append(f"assert {get}.is_none()")
                else:
                    lo, hi = (n - 1 for n in slots[j * 2:j * 2 + 2])
                    lines.append(f"assert match {get} {{ .Some(m) => m.start == {lo} && m.end == {hi}, _ => false }}")
        lines.append("}, _ => { assert false } }")
    lines.append(f"assert hit{len(rows)}.is_none() && hit{len(rows) + 1}.is_none()")
    return "\n    ".join(lines) + "\n}\n"


def case(number, mode, kind, data, spans, expected, limit=0):
    if kind == "CaptureMatches":
        return capture_case(number, mode, data, spans, expected)
    rows = ", ".join(f"row({a},{b})" for a, b in spans)
    ty = "Vec<u8>" if mode == "bytes" else "str"
    step = f"regex__{mode}__{kind}__r___h__next<Rows{kind}>(mut state.it, state.data)"
    lines = [
        f'test "cursor {number} {mode} {kind}" {{',
        f"let data: {ty} = {literal(mode, data)}",
        *construct(mode, kind, f"Rows{kind} {{ rows: [{rows}], position: 0, calls: 0 }}", limit),
    ]
    # Keep all returned views alive across subsequent advances.
    for i in range(len(spans) + 2):
        lines.append(f"let result{i} = {step}")
        lines.append(f"assert state.it.position == {min(i + 1, len(spans))} && state.it.calls == {i + 1}")
    for i, value in enumerate(expected):
        lines.append(f"let expected{i}: {ty} = {literal(mode, value)}")
        check = f"v == expected{i}"
        if kind == "Matches":
            lo, hi = spans[i]
            value = "regex__bytes__Match__h__as_bytes(v)" if mode == "bytes" else "v.haystack[v.start..v.end]"
            check = f"v.start == {lo} && v.end == {hi} && v.haystack == data && {value} == expected{i}"
        lines.append(f"assert match result{i} {{ .Some(v) => {check}, _ => false }}")
    for i in (len(spans), len(spans) + 1):
        lines.append(f"assert result{i}.is_none()")
    return "\n    ".join(lines) + "\n}\n"


def remaining(number, mode, kind, data, spans, expected):
    if kind not in ("Matches", "CaptureMatches"):
        return ""
    ty, view = ("str", "data") if mode == "string" else ("Vec<u8>", "data[..]")
    if kind == "Matches":
        rows = ", ".join(f"row({a},{b})" for a, b in spans)
        cursor = "RowsMatches"
        fields = f"rows: [{rows}], position: 0, calls: 0"
    else:
        cursor = "CaptureRows"
        count = f".Some({expected})" if expected else ".None"
        fields = f"rows: {spans}, count: {count}, calls: 0"
    method = f"regex__{mode}__{kind}__r___h"
    lines = [f'test "remaining {number} {mode} {kind}" {{',
             f"let data: {ty} = {literal(mode, data)}"]
    for n in range(len(spans) + 2):
        lines.append(f"let c{n} = {cursor} {{ {fields} }}")
        for i in range(n):
            lines.append(f"assert {method}__next<{cursor}>(mut c{n}, {view}).is_some() == {str(i < len(spans)).lower()}")
        lines.append(f"assert {method}__count<{cursor}>(move c{n}) == {max(0, len(spans)-n)}")
    return "\n    ".join(lines) + "\n}\n"


def render(records, capture):
    providers = "".join(provider(kind) for kind in (*KINDS, "Matches"))
    counts = """
impl BaConsume_Ext_regex_automata__meta__FindMatches_Ext_core__iter__Iterator__count for RowsMatches {
    fn invoke(move cursor: RowsMatches) -> u64 { cursor.rows.len() - cursor.position }
}
impl BaConsume_Ext_regex_automata__meta__CapturesMatches_Ext_core__iter__Iterator__count for CaptureRows {
    fn invoke(move cursor: CaptureRows) -> u64 {
        if cursor.calls >= cursor.rows.len() { return 0 }
        cursor.rows.len() - cursor.calls
    }
}
"""
    providers += "".join(factory(mode, kind) for mode in ("bytes", "string") for kind in METHOD)
    return SUPPORT + capture + providers + counts + "".join(
        case(i, *record) + remaining(i, *record[:5]) for i, record in enumerate(records)
    )


def backing_probe(capture):
    code = render([], capture) + """
extern service Trace {
    fn compare(original: [u8], part: [u8], offset: u64, upper: u64) -> u64 = "compare"
}

@export("backing")
pub fn backing(mode: u8, x: [u8], lo: u64, hi: u64) -> u64 {
    let text = match (try std.text.from_utf8_slice(x)) { .Ok(s) => s, _ => return 9 }
    provide { Trace } {
"""
    for i, (mode, kind) in enumerate(CASES):
        haystack = 'x' if mode == "bytes" else 'text'
        output = "v"
        extra = ""
        if kind == "Matches":
            output = "regex__bytes__Match__h__as_bytes(v)"
            extra = """
                    let exhausted = regex__bytes__Matches__r___h__next<RowsMatches>(mut cursor, x)
                    assert exhausted.is_none() && cursor.calls == 2
                    assert v.start == lo && v.end == hi
                    assert Trace.compare(input, v.haystack, 0, x.len()) == 1"""
        code += f"""
        if mode == {i} {{
            let cursor = Rows{kind} {{ rows: [row(lo, hi)], position: 0, calls: 0 }}
            let hit = regex__{mode}__{kind}__r___h__next<Rows{kind}>(mut cursor, {haystack})
            let input: [u8] = {haystack}
            return match hit {{
                .Some(v) => {{{extra}
                    let output: [u8] = {output}
                    Trace.compare(input, output, lo, hi)
                }},
                _ => 3
            }}
        }}
"""
    code += """
        if mode == 6 {
            let matches = RowsMatches { rows: [row(lo, hi)], position: 0, calls: 0 }
            let script = CaptureRows { rows: [[lo + 1, hi + 1]], count: .Some(1), calls: 0 }
            let engine = [EngineTextCaptureMatches { data: text.clone(), script: move script, limit: 0 }]
            let groups = regex__string__Regex_captures_iter<EngineTextCaptureMatches, CaptureRows>(engine, text)
            let retained: [u8] = groups.data
            let original: [u8] = text
            assert Trace.compare(original, retained, 0, original.len()) == 1
            let hit = regex__string__Matches__r___h__next<RowsMatches>(mut matches, text)
            let caps = regex__string__CaptureMatches__r___h__next<CaptureRows>(mut groups.it, text)
            let input: [u8] = text
            assert match caps { .Some(c) => Trace.compare(input, c.haystack, 0, x.len()) == 1, _ => false }
            return match hit {
                .Some(m) => Trace.compare(input, m.haystack, 0, x.len()),
                _ => 3
            }
        }
        if mode == 5 {
            let cursor = CaptureRows { rows: [[lo + 1, hi + 1]], count: .Some(1), calls: 0 }
            let hit = regex__bytes__CaptureMatches__r___h__next<CaptureRows>(mut cursor, x)
            let exhausted = regex__bytes__CaptureMatches__r___h__next<CaptureRows>(mut cursor, x)
            assert exhausted.is_none() && cursor.calls == 2
            return match hit {
                .Some(v) => {
                    assert Trace.compare(x, v.haystack, 0, x.len()) == 1
                    let group = regex__bytes__Captures__h__get(v, 0)
                    assert match group { .Some(m) => m.start == lo && m.end == hi, _ => false }
                    Trace.compare(x, v.haystack[lo..hi], lo, hi)
                },
                _ => 3
            }
        }
        0
    }
}
"""
    return code


def conflict(mode, kind, capture):
    data = 'let data: Vec<u8> = [97]' if mode == "bytes" else 'let data = "a"'
    arg = 'data[..]' if mode == "bytes" else 'data'
    write = 'data.push(98)' if mode == "bytes" else 'std.text.push(mut data, "b")'
    if kind == "CaptureMatches":
        return render([], capture) + f"""
test "conflict" {{
    {data}
    let cursor = CaptureRows {{ rows: [[1, 2]], count: .Some(1), calls: 0 }}
    let hit = regex__{mode}__CaptureMatches__r___h__next<CaptureRows>(mut cursor, {arg})
    {write}
    assert match hit {{ .Some(v) => v.haystack.len() == 1, _ => false }}
}}
"""
    length = "v.haystack.len()" if kind == "Matches" else "v.len()"
    return render([], capture) + f"""
test "conflict" {{
    {data}
    let cursor = Rows{kind} {{ rows: [row(0,1)], position: 0, calls: 0 }}
    let hit = regex__{mode}__{kind}__r___h__next<Rows{kind}>(mut cursor, {arg})
    {write}
    assert match hit {{ .Some(v) => {length} == 1, _ => false }}
}}
"""


def wrappers():
    source = """
#![allow(dead_code)]
use regex_automata::meta::Split;
struct Local<'r,'h>(Split<'r,'h>);
impl Iterator for Local<'_, '_> {
    type Item = regex_automata::Span;
    fn next(&mut self) -> Option<Self::Item> { panic!() }
}
"""
    cases = {
        "Other": ("", "", "self.source.next()"),
        "HasDrop": ("", "", "self.source.next()"),
        "Extra": (", spare: String", "", "self.source.next()"),
        "Replace": ("", 'self.data = b"";', "self.source.next()"),
        "Alias": ("", "let alias = &mut self.source;", "alias.next()"),
        "Twice": ("", "let _ = self.source.next();", "self.source.next()"),
        "Closure": ("", "let mut f = || self.source.next();", "f()"),
        "Unrelated": ("", "", "self.source.next()"),
        "Effect": ("", "", "self.source.next()"),
        "Custom": ("", "", "self.source.next()"),
    }
    for name, (extra, setup, call) in cases.items():
        cursor = "Local" if name == "Custom" else "Split"
        result = {
            "Unrelated": '&b"unrelated"[bounds]',
            "Effect": '{ assert!(bounds.start == 1); &self.data[bounds] }',
        }.get(name, "&self.data[bounds]")
        source += f"""
struct {name}<'r, 'h> {{ source: {cursor}<'r, 'h>, data: &'h [u8]{extra} }}
impl<'h> Iterator for {name}<'_, 'h> {{
    type Item = &'h [u8];
    fn next(&mut self) -> Option<Self::Item> {{
        {setup}
        {call}.map(|bounds| {result})
    }}
}}
"""
    source += "impl Drop for HasDrop<'_, '_> { fn drop(&mut self) { panic!() } }"
    source += """
#[derive(Clone, Copy)]
struct RangeRef<'h> { data: &'h [u8], begin: usize, limit: usize }
impl<'h> RangeRef<'h> {
    fn wrap(data: &'h [u8], begin: usize, limit: usize) -> Self {
        Self { data, begin, limit }
    }
    fn effect(data: &'h [u8], begin: usize, limit: usize) -> Self {
        assert!(begin < limit);
        Self { data, begin, limit }
    }
    fn substitute(data: &'h [u8], begin: usize, limit: usize) -> Self {
        Self { data: b"other", begin, limit }
    }
}
"""
    expr = "RangeRef::wrap(self.data, hit.start(), hit.end())"
    records = {
        "Ranges": expr,
        "Replaced": expr.replace("self.data", 'b"replacement"'),
        "Narrowed": expr.replace("self.data", "&self.data[1..]"),
        "LocalEffect": expr.replace("::wrap", "::effect"),
        "Substituted": expr.replace("::wrap", "::substitute"),
        "Computed": expr.replace("hit.start()", "hit.start() + 1"),
        "ExtraAccess": expr.replace("hit.end()", "self.data.len()"),
    }
    for name, body in records.items():
        source += f"""
struct {name}<'r, 'h> {{ source: regex_automata::meta::FindMatches<'r, 'h>, data: &'h [u8] }}
impl<'h> Iterator for {name}<'_, 'h> {{
    type Item = RangeRef<'h>;
    fn next(&mut self) -> Option<Self::Item> {{
        self.source.next().map(|hit| {body})
    }}
}}
"""
    source += """
struct Hit<'h> {
    text: &'h [u8],
    groups: regex_automata::util::captures::Captures,
    size: Option<usize>,
}
"""
    body = """
        let size = self.it.regex().static_captures_len();
        self.it.next().map(|g| Hit { text: self.text, groups: g, size })
    """
    captures = {
        "Groups": body,
        "DoubleRead": "let _ = self.it.regex().static_captures_len();" + body,
        "LocalLoan": "let it = &mut self.it;" + body.replace("self.it", "it"),
        "Consumed": "let _ = self.it.next();" + body,
        "Constant": body.replace("self.it.regex().static_captures_len()", "Some(1)"),
        "Adjusted": body.replace(", size }", ", size: size.map(|n| n + 1) }"),
        "Cloned": body.replace("groups: g", "groups: g.clone()"),
        "OtherSlice": body.replace("text: self.text", "text: &self.text[1..]"),
        "WrongGroups": body.replace("groups: g", "groups: self.it.regex().create_captures()"),
    }
    for name, expr in captures.items():
        source += f"""
struct {name}<'r, 'h> {{ it: regex_automata::meta::CapturesMatches<'r, 'h>, text: &'h [u8] }}
impl<'h> Iterator for {name}<'_, 'h> {{
    type Item = Hit<'h>;
    fn next(&mut self) -> Option<Self::Item> {{ {expr} }}
}}
"""
    for name, body in [
        ("Forward", "self.inner.count()"),
        ("Offset", "self.inner.count() + 1"),
        ("Inspect", "assert!(self.text.is_empty()); self.inner.count()"),
        ("Skip", "self.inner.skip(1).count()"),
        ("Alternate", "self.inner.size_hint().0"),
    ]:
        source += f"""
struct {name}<'r, 'h> {{ inner: regex_automata::meta::FindMatches<'r, 'h>, text: &'h str }}
impl Iterator for {name}<'_, '_> {{
    type Item = ();
    fn next(&mut self) -> Option<()> {{ None }}
    fn count(self) -> usize {{ {body} }}
}}
"""
    source += """
struct Factory { query: regex_automata::meta::Regex }
struct Built<'r, 'h> { data: &'h str, state: regex_automata::meta::SplitN<'r, 'h> }
impl Factory {
"""
    for name, saved, query, limit in [
        ("start", "data", "data", "n"),
        ("shift", "&data[1..]", "data", "n"),
        ("replace", "data", "data.trim()", "n"),
        ("incr", "data", "data", "n + 1"),
        ("effect", "data", "data", "{ assert!(n != 0); n }"),
    ]:
        source += f"""
    fn {name}<'r,'h>(&'r self, data: &'h str, n: usize) -> Built<'r,'h> {{
        Built {{ data: {saved}, state: self.query.splitn({query}, {limit}) }}
    }}
"""
    source += "}"
    return source, cases.keys() | records.keys() | captures.keys()


@unittest.skipUnless(os.getenv("BA_REGEX_SOURCE") and installed(), "requires pinned regex and Blood")
class RegexCursor(unittest.TestCase):
    def test_next(self):
        source = Path(os.environ["BA_REGEX_SOURCE"]).resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())["rust-lang/regex"]
        sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=source, text=True)
        self.assertEqual(sha.strip(), pinned)
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            env["CARGO_TARGET_DIR"] = str(root / "target")
            (root / "Cargo.toml").write_text(
                '[package]\nname="cursor_oracle"\nversion="0.1.0"\nedition="2024"\n'
                f'[dependencies]\nregex={{path={json.dumps(str(source))}}}\n'
                f'regex-automata={{path={json.dumps(str(source / "regex-automata"))}}}\n'
            )
            (root / "src").mkdir()
            main = root / "src/main.rs"
            main.write_text(Path(__file__).with_name("regex_cursor_oracle.rs").read_text())
            data = subprocess.check_output(
                ["cargo", "+" + TOOLCHAIN, "run", "--quiet"], cwd=root, env=env, text=True,
            )
            records = list(map(json.loads, data.splitlines()))
            self.assertEqual(len(records), 108)
            self.assertEqual(sum(len(row[3]) + 2 for row in records if row[0] == "bytes" or row[1] in KINDS), 382)
            port = root / "port"
            subprocess.run([*CLI, source / "Cargo.toml", port], check=True, env=env, stdout=subprocess.PIPE)
            code = (port / "port.blood").read_text()
            adapters = [f for f in code.split("\n\n") if "__next<BaIter:" in f]
            self.assertEqual(len(adapters), 8)
            for adapter in adapters:
                self.assertIn("from { baView }", adapter)
                self.assertNotIn(".clone()", adapter)
                self.assertNotIn("Match__h__new", adapter)
            cases = port / "cursor.blood"
            adapter, other = [a for a in adapters if "CaptureMatches__" in a]
            self.assertLess(other.index(".metadata("), other.index(".advance("))
            self.assertLess(adapter.index(".metadata("), adapter.index(".advance("))
            self.assertIn("caps: move ", adapter)
            witness = re.search(r"<BaIter: (\w+)>", adapter).group(1)
            capture = Path(__file__).with_name("regex_capture_cursor.blood").read_text()
            capture = capture.replace("CAPTURE_WITNESS", witness)
            cases.write_text(render(records, capture))
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "fresh.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            print(result.stdout.strip())
            self.assertIn("executed=141 passed=141 failed=0 skipped=0 refused=0", result.stdout)
            for mode, kind in [*CASES, ("bytes", "CaptureMatches"), ("string", "Matches"), ("string", "CaptureMatches")]:
                cases.write_text(conflict(mode, kind, capture))
                rejected = subprocess.run(
                    ["blood", "check", "--db", root / f"{kind}-{mode}.db"],
                    cwd=port, env=env, capture_output=True, text=True,
                )
                self.assertNotEqual(rejected.returncode, 0)
                self.assertIn("live_view", rejected.stdout + rejected.stderr)
            cases.write_text(backing_probe(capture))
            package = port / "package.blood"
            package.write_text(package.read_text().replace(
                "\n}", '\n    ffi: Ffi { symbols: ["backing", "compare"] }\n}'))
            subprocess.run(["blood", "build", "baport", "--db", root / "backing.db", "--release",
                            "--emit", "staticlib", "-o", root / "libcursor.a"],
                           check=True, cwd=port, env=env)
            main.write_text(Path(__file__).with_name("regex_cursor_backing.rs").read_text())
            subprocess.run(["cargo", "+" + TOOLCHAIN, "rustc", "--quiet", "--", "-L", root],
                           check=True, cwd=root, env=env)
            subprocess.run([root / "target/debug/cursor_oracle", str(len(KINDS))], check=True)
            main.unlink()
            fixture, names = wrappers()
            (root / "src/lib.rs").write_text(fixture)
            out = root / "negative"
            subprocess.run([*CLI, root / "Cargo.toml", out], check=True, env=env, stdout=subprocess.PIPE)
            code = (out / "port.blood").read_text()
            self.assertRegex(code, r"fn Other_+h__next<BaIter:")
            self.assertRegex(code, r"fn Ranges_+h__next<BaIter:")
            self.assertRegex(code, r"fn Groups_+h__next<BaIter:")
            self.assertIn("fn Factory_start<BaEngine:", code)
            for name in ("shift", "replace", "incr", "effect"):
                self.assertIn(f"// TODO Factory::{name} ", code)
            self.assertRegex(code, r"fn Forward_+.*__count<BaIter:")
            for name in ("Offset", "Inspect", "Skip", "Alternate"):
                self.assertRegex(code, rf"// TODO <{name}<.*>::count ")
            for name in names - {"Other", "Ranges", "Groups"}:
                self.assertRegex(code, rf"// TODO <{name}<.*>::next ")
            subprocess.run(["blood", "check", "--db", root / "negative.db"], cwd=out, check=True, env=env)
