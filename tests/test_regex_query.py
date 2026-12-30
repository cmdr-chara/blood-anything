"""An external shared operation with a complete borrowed request."""
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

from test_typed import CLI, ROOT, TOOLCHAIN, installed


def fixture(name):
    return Path(__file__).with_name("regex_query_" + name).read_text()


def table(values):
    names = ("first", "later", "width", "classes", "edges", "accepting", "count", "matches")
    fields = [f"{k}: {json.dumps(v)}" for k, v in zip(names, values, strict=True)]
    return "Dfa { " + ", ".join(fields) + " }"


def render(records, dfa):
    lines = [dfa]
    for index, (utf8, data, single, many, rows, exact) in enumerate(records):
        mode = "string" if utf8 else "bytes"
        ty = "str" if utf8 else "Vec<u8>"
        value = json.dumps(bytes(data).decode(), ensure_ascii=False) if utf8 else str(data)
        arg = "source" if utf8 else "source[..]"
        lines.extend([
            f'test "query {index} {mode}" {{',
            f"let source: {ty} = {value}",
            f"let single = {table(single)}",
            f"let many = {table(many)}",
        ])
        lines.append(f"let exact = {table(exact)}")
        if utf8:
            lines.append("let locations = CaptureLocations_2 { field0: new_locations(exact).field0 }")
        else:
            lines.append("let locations = new_locations(exact)")
        for offset, hit, end, any_hit, flags, initial, written, span in rows:
            for method in ("matches_read_at", "read_matches_at"):
                dest = f"dst{method}{offset}"
                view = "view" + dest
                lines.append(f"let {dest}: Vec<bool> = {json.dumps(initial)}")
                lines.append(f"let {view} = {dest}.slice_mut(0, {len(initial)})")
                call = f"regexset__{mode}__RegexSet_{method}<Dfa>(many, mut {view}, {arg}, {offset})"
                lines.append(f"assert {call} == {json.dumps(any_hit)}")
                for i, slot in enumerate(written):
                    lines.append(f"assert {dest}[{i}] == {json.dumps(slot)}")
            variants = [("_at", f", {offset}")]
            if offset == 0:
                variants.append(("", ""))
            for suffix, start in variants:
                methods = ("captures_read_at", "read_captures_at") if suffix else ("captures_read",)
                for method in methods:
                    read = f"regex__{mode}__Regex_{method}<Dfa>(exact, mut locations, {arg}{start})"
                    if span is None:
                        lines.append(f"assert {read}.is_none()")
                    else:
                        lo, hi = span
                        lines.append(f"assert match {read} {{ .Some(m) => m.start == {lo} && m.end == {hi}, _ => false }}")
                    lines.append(f"assert regex__{mode}__CaptureLocations_len(locations) == 2")
                    for group in range(3):
                        get = f"regex__{mode}__CaptureLocations_get(locations, {group})"
                        if span is None or group == 2:
                            lines.append(f"assert {get}.is_none()")
                        else:
                            lines.append(f"assert match {get} {{ .Some(p) => p.0 == {lo} && p.1 == {hi}, _ => false }}")
                caps = f"regex__{mode}__Regex_captures{suffix}<Dfa>(exact, {arg}{start})"
                if span is None:
                    lines.append(f"assert {caps}.is_none()")
                else:
                    lo, hi = span
                    lines.append(f"match {caps} {{ .Some(v) => {{")
                    lines.append("assert v.haystack == source && v.static_captures_len == Option<u64>.Some(2)")
                    if utf8:
                        for i, slot in enumerate([lo, hi, lo, hi]):
                            lines.append(f"assert match v.caps.slots[{i}] {{ .Some(n) => n.field0 == {slot+1}, _ => false }}")
                    else:
                        lines.append("assert regex__bytes__Captures__h__len(v) == 2")
                        for group in (0, 1):
                            get = f"regex__bytes__Captures__h__get(v, {group})"
                            lines.append(f"assert match {get} {{ .Some(m) => m.start == {lo} && m.end == {hi}, _ => false }}")
                        lines.append("assert regex__bytes__Captures__h__get(v, 2).is_none()")
                    lines.append("}, _ => { assert false } }")
                find = f"regex__{mode}__Regex_find{suffix}<Dfa>(exact, {arg}{start})"
                if span is None:
                    lines.append(f"assert {find}.is_none()")
                else:
                    lo, hi = span
                    lines.append(f"assert match {find} {{ .Some(m) => m.start == {lo} && m.end == {hi} "
                                 f"&& m.haystack.len() == {len(data)}, _ => false }}")
                search = f"regex__{mode}__Regex_is_match{suffix}<Dfa>(single, {arg}{start})"
                shortest = f"regex__{mode}__Regex_shortest_match{suffix}<Dfa>(single, {arg}{start})"
                multiple = f"regexset__{mode}__RegexSet_is_match{suffix}<Dfa>(many, {arg}{start})"
                lines.append(f"assert {search} == {json.dumps(hit)}")
                lines.append(f"assert {multiple} == {json.dumps(any_hit)}")
                result = f"seen{offset}{suffix}"
                prefix = f"regexset__{mode}__SetMatches"
                lines.append(f"let {result} = regexset__{mode}__RegexSet_matches{suffix}<Dfa>(many, {arg}{start})")
                lines.append(f"assert {prefix}_len({result}) == {len(flags)}")
                lines.append(f"assert {result}.field0.len == {sum(flags)}")
                lines.append(f"assert {prefix}_matched_any({result}) == {json.dumps(any(flags))}")
                lines.append(f"assert {prefix}_matched_all({result}) == {json.dumps(all(flags))}")
                for pattern, matched in enumerate(flags):
                    lines.append(f"assert {prefix}_matched({result}, {pattern}) == {json.dumps(matched)}")
                if end is None:
                    lines.append(f"assert {shortest}.is_none()")
                else:
                    lines.append(f"assert match {shortest} {{ .Some(n) => n == {end}, _ => false }}")
        lines.append("}")
    return "\n".join(lines)


def instrument(code):
    # Instrument only the call boundary in a second build. Trait methods
    # are pure, so the address observer must run before provider dispatch.
    code, annotations = re.subn(
        r"^(pub fn .*<BaQuery:.*) \{$", r"\1 needs { Trace } {", code, flags=re.M,
    )
    code, sites = re.subn(
        r"BaQuery_Ext_regex_automata__meta__Regex__(is_match|search_half)_"
        r"Ext_regex_automata__Input\.invoke\(this,",
        r"trace_\1<BaQuery>(haystack, this,", code,
    )
    code, fills = re.subn(
        r"BaQuery_\w+__which_overlapping_matches_\w+\.invoke\(this,",
        "trace_fill<BaQuery>(haystack, this,", code,
    )
    code, sizes = re.subn(
        r"BaQuery_\w+__which_overlapping_matches_\w+\.capacity\(this\)",
        "trace_size<BaQuery>(this)", code,
    )
    assert annotations == 34 and sites == 6 and fills == sizes == 4
    for original, trace in (("allocate", "trace_allocate"), ("metadata", "trace_metadata"), ("invoke", "trace_retained")):
        args = "haystack, this" if original == "invoke" else "this"
        code, count = re.subn(rf"BaQuery_\w+__Regex__captures_\w+\.{original}\(this", f"{trace}<BaQuery>({args}", code)
        assert count == 1
    code, count = re.subn(r"BaQuery_\w+__Regex__search_captures_Ext_regex_automata__Input\.invoke\(this,",
                          "trace_in_place<BaQuery>(haystack, this,", code)
    assert count == 2
    return code


def wrappers():
    source = """
#![allow(dead_code, unused_variables)]
use regex_automata::{Input, meta};
struct Local(meta::Regex);
impl Local {
    fn matches(&self, _: Input<'_>) -> bool { panic!() }
}
"""
    valid = "self.engine.is_match(Input::new(text).span(offset..text.len()))"
    cases = {
        "Renamed": valid,
        "ImplicitPayload": ("let req = Input::new(text).span(offset..text.len()); "
                            "self.engine.search_half(&req).is_some()"),
        "HasDrop": valid,
        "Alias": "let alias = &self.engine; " + valid.replace("self.engine", "alias"),
        "Twice": "let _ = " + valid + "; " + valid,
        "Effect": "assert!(offset > 0); " + valid,
        "Substitute": valid.replace("text).span", 'b\"other\").span'),
        "OtherField": valid.replace("offset..", "self.offset.."),
        "Ambiguous": valid,
        "Captured": ("let request = Input::new(text).span(offset..text.len()); "
                     "self.engine.search_half(&request).map(|m| m.offset() == self.offset).is_some()"),
        "Custom": valid.replace("is_match", "matches"),
        "UnprovedCaller": "self.run_query(text,offset)",
    }
    for name, expr in cases.items():
        engine = "Local" if name == "Custom" else "meta::Regex"
        extra = ", second: meta::Regex" if name == "Ambiguous" else ""
        helper = ""
        if name == "UnprovedCaller":
            helper = "fn run_query(&self,text:&[u8],offset:usize)->bool { " + valid + " }"
        source += f"""
struct {name} {{ engine: {engine}, offset: usize{extra} }}
impl {name} {{
    fn probe(&self, text:&[u8], offset:usize)->bool {{ {expr} }}
    {helper}
}}
"""
    source += "impl Drop for HasDrop { fn drop(&mut self) { panic!() } }"
    return source, cases


def fill_wrappers():
    source = """
use regex_automata::PatternSet;
struct Output(PatternSet);
struct Guard(PatternSet);
impl Drop for Guard { fn drop(&mut self) { panic!() } }
"""
    body = """
        let req = Input::new(text).span(offset..text.len());
        let mut dst = PatternSet::new(self.engine.pattern_len());
        self.engine.which_overlapping_matches(&req, &mut dst);
        Output(dst)
    """
    cases = {
        "Collect": body,
        "SizeFromAlias": body.replace("self.engine.pattern_len()", "self.other.pattern_len()"),
        "ExternalSize": body.replace("self.engine.pattern_len()", "offset"),
        "UnrelatedOutput": body.replace("Output(dst)", "Output(PatternSet::new(1))"),
        "TwiceFilled": body.replace("Output(dst)",
            "self.engine.which_overlapping_matches(&req, &mut dst); Output(dst)"),
        "MutatedRequest": body.replace("let req", "let mut req").replace(
            "let mut dst", "req.set_start(0); let mut dst"),
        "OutputDrop": body.replace("Output(dst)", "Guard(dst)"),
        "OwnerDrop": body,
        "Shadowed": body.replace("Output(dst)", "let dst = PatternSet::new(1); Output(dst)"),
        "Aliased": body.replace("self.engine.which", "let alias = &mut dst; self.engine.which")
                       .replace("&req, &mut dst", "&req, alias"),
    }
    for name, statements in cases.items():
        other = ", other: meta::Regex" if name == "SizeFromAlias" else ""
        result = "Guard" if name == "OutputDrop" else "Output"
        source += f"""
struct {name} {{ engine: meta::Regex{other} }}
impl {name} {{
    fn collect(&self, text: &[u8], offset: usize) -> {result} {{ {statements} }}
}}
"""
    source += "impl Drop for OwnerDrop { fn drop(&mut self) { panic!() } }"
    return source, cases


def flag_wrappers():
    body = """
        let mut hits = PatternSet::new(self.engine.pattern_len());
        let mut q = Input::new(text);
        q.set_start(offset);
        self.engine.which_overlapping_matches(&q, &mut hits);
        for id in hits.iter() {
            dst[id] = true;
        }
        !hits.is_empty()
    """
    cases = {
        "Mark": body,
        "AliasDest": body.replace("for id", "let alias = &mut *dst; for id")
                         .replace("dst[id]", "alias[id]"),
        "ReplacedKey": body.replace("dst[id]", "dst[regex_automata::PatternID::ZERO]"),
        "ReplacedOffset": body.replace("set_start(offset)", "set_start(self.offset)"),
        "ExtraEffect": body.replace("dst[id]", "dst[0] = true; dst[id]"),
        "NewSource": body.replace("hits.iter()", "PatternSet::new(0).iter()"),
        "WrongResult": body.replace("!hits.is_empty()", "dst[0]"),
        "WrongForward": "self.original(dst, text, 0)",
        "AlteredForward": "self.original(&mut dst[1..], text, offset)",
    }
    source = ""
    for name, statements in cases.items():
        params = "&self, dst: &mut [bool], text: &[u8], offset: usize"
        helper = ""
        if name.endswith("Forward"):
            helper = f"fn original({params}) -> bool {{ {body} }}"
        source += f"""
struct {name} {{ engine: meta::Regex, offset: usize }}
impl {name} {{
    fn store({params}) -> bool {{ {statements} }}
    {helper}
}}
"""
    return source, cases


def match_wrappers():
    source = """
#[derive(Clone, Copy)]
struct Window<'a> { source: &'a [u8], left: usize, right: usize }
impl<'a> Window<'a> {
    fn wrap(source: &'a [u8], left: usize, right: usize) -> Self {
        Self { source, left, right }
    }
    fn side_effect(source: &'a [u8], left: usize, right: usize) -> Self {
        assert!(right > left);
        Self { source, left, right }
    }
    fn replacement(source: &'a [u8], left: usize, right: usize) -> Self {
        Self { source: b"other", left, right }
    }
}
"""
    body = """
        let req = Input::new(text).span(offset..text.len());
        self.engine.find(req).map(|p| Window::wrap(text, p.start(), p.end()))
    """
    cases = {
        "WindowReader": body,
        "CustomWrap": body.replace("::wrap", "::side_effect"),
        "OtherSource": body.replace("::wrap", "::replacement"),
        "Narrowed": body.replace("wrap(text", "wrap(&text[1..]"),
        "Unrelated": body.replace("p.start()", "self.offset"),
        "ExtraRead": body.replace("p.end()", "{ assert!(offset == 0); p.end() }"),
    }
    for name, expr in cases.items():
        source += f"""
struct {name} {{ engine: meta::Regex, offset: usize }}
impl {name} {{
    fn locate<'a>(&self, text: &'a [u8], offset: usize) -> Option<Window<'a>> {{ {expr} }}
}}
"""
    return source, cases


def retained_wrappers():
    source = """
use regex_automata::util::captures::Captures;
struct Answer<'h> { original: &'h [u8], data: Captures, count: Option<usize> }
struct Dropped<'h> { original: &'h [u8], data: Captures, count: Option<usize> }
impl Drop for Dropped<'_> { fn drop(&mut self) { panic!() } }
"""
    body = """
        let req = Input::new(text).span(offset..text.len());
        let mut data = self.engine.create_captures();
        self.engine.captures(req, &mut data);
        if data.is_match() {
            let count = self.count();
            Some(Answer { original: text, data, count })
        } else {
            None
        }
    """
    cases = {
        "Fresh": body,
        "FreshDrop": body.replace("Answer", "Dropped"),
        "FreshAlias": body.replace("if data", "let data = data; if data"),
        "FreshClone": body.replace("data, count", "data: data.clone(), count"),
        "FreshPartial": body.replace("original: text", "original: &text[1..]"),
        "FreshStorage": body.replace("&mut data", "&mut self.engine.create_captures()").replace("let mut data", "let data"),
        "FreshFallback": body.replace("None", "panic!()"),
        "FreshProbe": body.replace("if data", "if self.engine.create_captures()"),
        "FreshRepeat": body.replace("if data", "self.engine.captures(text, &mut data); if data"),
        "FreshStatic": body.replace("self.count()", "Some(2)"),
        "FreshTwice": body.replace("let count", "let _ = self.count(); let count"),
        "FreshEffect": body,
        "FreshForeign": body.replace("self.engine.create_captures()", "self.second.create_captures()"),
    }
    for name, expr in cases.items():
        result = "Dropped" if name == "FreshDrop" else "Answer"
        extra = "second: meta::Regex," if name == "FreshForeign" else ""
        effect = "assert!(self.offset == 0);" if name == "FreshEffect" else ""
        source += f"""
struct {name} {{ engine: meta::Regex, {extra} offset: usize }}
impl {name} {{
    fn count(&self) -> Option<usize> {{ {effect} self.engine.static_captures_len() }}
    fn retain<'a>(&self, text: &'a [u8], offset: usize) -> Option<{result}<'a>> {{ {expr} }}
}}
"""
    source += "struct Storage(Captures, Captures);"
    store = """
        let req = Input::new(text).span(offset..text.len());
        self.engine.search_captures(&req, &mut dst.0);
        dst.0.get_match().map(|m| Window::wrap(text, m.start(), m.end()))
    """
    for name, expr in {
        "Store": store,
        "OtherRead": store.replace("dst.0.get_match()", "dst.1.get_match()"),
        "OtherWrite": store.replace("&mut dst.0", "&mut dst.1"),
        "ReplacedInput": store.replace("&req,", "&Input::new(text),"),
        "StoreEffect": "assert!(offset == 0);" + store,
        "ReplacedText": store.replace("wrap(text,", "wrap(&text[1..],"),
    }.items():
        source += f"""
struct {name} {{ engine: meta::Regex }}
impl {name} {{
    fn query<'a>(&self, dst: &mut Storage, text: &'a [u8], offset: usize) -> Option<Window<'a>> {{ {expr} }}
}}
"""
    return source, cases


@unittest.skipUnless(os.getenv("BA_REGEX_SOURCE") and installed(), "requires pinned regex and Blood")
class RegexQuery(unittest.TestCase):
    def test_search(self):
        source = Path(os.environ["BA_REGEX_SOURCE"]).resolve()
        pins = json.loads((ROOT / "benchmarks/sources.json").read_text())
        sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=source, text=True)
        self.assertEqual(sha.strip(), pins["rust-lang/regex"])
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1", CARGO_TARGET_DIR=str(root / "target"))
            manifest = root / "Cargo.toml"
            manifest.write_text(
                '[package]\nname="query_oracle"\nversion="0.1.0"\nedition="2024"\n'
                f'[dependencies]\nregex={{path={json.dumps(str(source))}}}\n'
                f'regex-automata={{path={json.dumps(str(source / "regex-automata"))}}}\n'
            )
            (root / "src").mkdir()
            main = root / "src/main.rs"
            main.write_text(fixture("oracle.rs"))
            cargo = ["cargo", "+" + TOOLCHAIN]
            data = subprocess.check_output([*cargo, "run", "--quiet"], cwd=root, env=env, text=True)
            records = list(map(json.loads, data.splitlines()))
            self.assertEqual(len(records), 23)
            self.assertEqual(sum(6 * len(row[4]) + 4 for row in records), 968)
            port = root / "port"
            subprocess.run([*CLI, source / "Cargo.toml", port], check=True, env=env, stdout=subprocess.PIPE)
            translated = port / "port.blood"
            code = translated.read_text()
            self.assertEqual(len(re.findall("^pub fn .*<BaQuery:", code, re.M)), 34)
            self.assertEqual(sum(len(row[4]) + 1 for row in records if not row[0]), 88)
            finders = [f for f in code.split("\n\n") if re.match(
                r"pub fn regex__(bytes|string)__Regex_(find(_at)?|captures(_at)?)<BaQuery:", f)]
            self.assertEqual(len(finders), 8)
            for method in ("captures_read", "captures_read_at", "read_captures_at"):
                self.assertIn(f"pub fn regex__bytes__Regex_{method}<BaQuery:", code)
            self.assertIn("BaQuery_Ext_regex_automata__meta__Regex__search_captures_", code)
            for finder in finders:
                self.assertIn("from { haystack }", finder)
                self.assertNotIn("Match__h__new", finder)
                self.assertNotIn("(haystack).clone()", finder)
            cases = port / "dfa.blood"
            witness, = re.findall(r"^pub trait (BaQuery_\w+__Regex__captures_\w+) ", code, re.M)
            text_witness, = re.findall(r"^pub trait (BaQuery_\w+__Regex__search_captures_\w+__Input_\w+) ", code, re.M)
            dfa = fixture("dfa.blood").replace("RetainedQuery", witness).replace("TextQuery", text_witness)
            cases.write_text(render(records, dfa))
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "fresh.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            print(result.stdout.strip())
            self.assertIn("executed=23 passed=23 failed=0 skipped=0 refused=0", result.stdout)

            for method in ("find", "find_at", "captures", "captures_at"):
                arguments = ", 0" if method.endswith("_at") else ""
                cases.write_text(dfa + f"""
pub fn conflict(provider: Dfa) -> u8 {{
    let text: Vec<u8> = [3, 2, 1]
    let result = regex__bytes__Regex_{method}<Dfa>(provider, text[..]{arguments})
    text[0] = 7
    match result {{ .Some(m) => m.haystack[0], .None => 0 }}
}}
""")
                rejected = subprocess.run(["blood", "check", "--db", root / f"{method}.db"],
                                          cwd=port, env=env, capture_output=True, text=True)
                self.assertNotEqual(rejected.returncode, 0)
                self.assertIn("live_view", rejected.stdout + rejected.stderr)

            # Reuse the tables compiled for a+ and the set [a+, b$].
            single, many, exact = next((s, m, t) for utf8, value, s, m, _, t in records
                                if not utf8 and bytes(value) == b"aaxaaab")
            cases.write_text(
                dfa + f"\nfn single_table() -> Dfa {{ {table(single)} }}\n"
                f"fn exact_table() -> Dfa {{ {table(exact)} }}\n"
                f"fn many_table() -> Dfa {{ {table(many)} }}\n"
            )
            translated.write_text(instrument(code))
            (port / "observe.blood").write_text(fixture("backing.blood").replace("RetainedQuery", witness))
            package = port / "package.blood"
            package.write_text(package.read_text().replace(
                "\n}", '\n    ffi: Ffi { symbols: ["inspect_query", "inspect_text", "compare", "sizing", "inspect_flags", "inspect_match", "inspect_retained", "inspect_locations", "metadata_seen", "same"] }\n}'))
            subprocess.run(["blood", "build", "baport", "--db", root / "backing.db", "--release",
                            "--emit", "staticlib", "-o", root / "libquery.a"],
                           check=True, cwd=port, env=env)
            main.write_text(fixture("backing.rs"))
            subprocess.run([*cargo, "rustc", "--quiet", "--", "-L", root],
                           check=True, cwd=root, env=env)
            subprocess.run([root / "target/debug/query_oracle"], check=True)
            main.unlink()
            negative, names = wrappers()
            fills, outputs = fill_wrappers()
            flags, stores = flag_wrappers()
            windows, readers = match_wrappers()
            retained, allocations = retained_wrappers()
            (root / "src/lib.rs").write_text(negative + fills + flags + windows + retained)
            out = root / "negative"
            subprocess.run([*CLI, manifest, out], check=True, env=env, stdout=subprocess.PIPE)
            code = (out / "port.blood").read_text()
            self.assertIn("fn Store_query<BaQuery:", code)
            for name in ("OtherRead", "OtherWrite", "ReplacedInput", "StoreEffect", "ReplacedText"):
                self.assertIn(f"// TODO {name}::query ", code)
            self.assertIn("fn Fresh_retain<BaQuery:", code)
            for name in allocations.keys() - {"Fresh"}:
                self.assertIn(f"// TODO {name}::retain ", code)
            self.assertIn("fn WindowReader_locate<BaQuery:", code)
            for name in readers.keys() - {"WindowReader"}:
                self.assertIn(f"// TODO {name}::locate ", code)
            self.assertIn("fn Mark_store<BaQuery:", code)
            for name in stores.keys() - {"Mark"}:
                self.assertIn(f"// TODO {name}::store ", code)
            self.assertIn("fn Collect_collect<BaQuery:", code)
            for name in outputs.keys() - {"Collect"}:
                self.assertIn(f"// TODO {name}::collect ", code)
            self.assertIn("fn Renamed_probe<BaQuery:", code)
            self.assertIn("fn Custom_probe(this: CustomView,", code)
            self.assertIn("Local_matches(this.engine, move", code)
            self.assertIn("fn ImplicitPayload_probe<BaQuery:", code)
            self.assertIn("struct Ext_regex_automata__HalfMatch ", code)
            for name in names.keys() - {"Renamed", "Custom", "ImplicitPayload"}:
                self.assertIn(f"// TODO {name}::probe ", code)
            subprocess.run(["blood", "check", "--db", root / "negative.db"], cwd=out, check=True, env=env)
