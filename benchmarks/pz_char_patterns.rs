//! Rust-oracle proofs for private XML entity and exception text helpers.
use pz_scripts::ScriptError;
use std::fmt::Write;
use std::path::Path;

use super::{Element, Node, Parser, decode_entities};
include!("unescape_extracted.rs");
include!("exception_message_extracted.rs");

fn q(text: &str) -> String {
    format!("{text:?}").replace('$', r"\u{24}")
}

fn option_text(value: Option<&str>) -> String {
    match value {
        Some(text) => format!("Option<str>.Some({})", q(text)),
        None => "Option<str>.None".into(),
    }
}

fn entity_tests(namespace: &str, name: &str, decode: fn(&str) -> String) -> String {
    let mut tests = format!("namespace {namespace}\n");
    for (case, input) in [
        "",
        "plain text",
        "&lt;&gt;&amp;&quot;&apos;",
        "a&lt;b&gt;c&amp;d&quot;e&apos;f",
        "&#65;&#x41;&#X42;",
        "&#x41;",
        "&#X41;",
        "&#0;&#x0;",
        "&#55295;&#xD7FF;&#57344;&#xE000;",
        "&#1114111;&#x10FFFF;&#128578;&#x1F642;",
        "&#55296;&#xD800;&#1114112;&#x110000;",
        "&#4294967295;&#4294967296;&#xFFFFFFFF;&#x100000000;",
        "&bogus;&incomplete&;#65;",
        "&;&amp;&amp amp;",
        "end&unterminated",
        "cat&cat&amp",
        "猫&amp;🙂",
        "dollar${value}&amp;end",
    ]
    .iter()
    .enumerate()
    {
        writeln!(tests, "test \"{name} {case}\" {{").unwrap();
        writeln!(
            tests,
            "    assert {name}({}) == {}",
            q(input),
            q(&decode(input))
        )
        .unwrap();
        writeln!(tests, "}}").unwrap();
    }
    tests
}

fn blood_element(element: &Element) -> String {
    let attrs = element
        .attrs
        .iter()
        .map(|(name, value)| format!("({}, {})", q(name), q(value)))
        .collect::<Vec<_>>()
        .join(", ");
    let children = element
        .children
        .iter()
        .map(|child| match child {
            Node::Text(text) => format!("Node.Text {{ field0: {} }}", q(text)),
            Node::Element(value) => format!("Node.Element {{ field0: {} }}", blood_element(value)),
            Node::Other => "Node.Other".to_owned(),
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "Element {{ tag: {}, attrs: [{attrs}], children: [{children}] }}",
        q(&element.tag)
    )
}

fn element_tests() -> String {
    let mut tests = String::new();
    for (case, text) in [
        "<a/>",
        "<a x=\"&lt;&amp;&#65;\">text &amp; &#x1F642;</a>",
        "<a x='line\n\tquote&quot;'>x</a>",
        "<r><a/>text<!--c--><![CDATA[z]]><?pi?></r>",
        "<猫 属性=\"&bogus;&#55296;\">猫&amp;🙂</猫>",
        "x",
        "<",
        "<a x=1/>",
        "<x>",
        "<x></y>",
        "<x><b/></x>",
    ]
    .iter()
    .enumerate()
    {
        let mut parser = Parser {
            s: text.as_bytes(),
            i: 0,
        };
        writeln!(tests, "test \"anim XML element {case}\" {{").unwrap();
        writeln!(tests, "    let bytes: Vec<u8> = {:?}", parser.s).unwrap();
        writeln!(tests, "    let p = Parser {{ s: bytes, i: 0u64 }}").unwrap();
        let expected = match parser.element() {
            Ok(element) => format!(
                ".Ok(v) => xml__Element_eq_derived(v, {})",
                blood_element(&element)
            ),
            Err(error) => format!(".Err(e) => e.value.field0 == {}", q(&error.0)),
        };
        writeln!(
            tests,
            "    assert match (try xml__Parser_____element(mut p)) {{ {expected}, _ => false }}"
        )
        .unwrap();
        writeln!(tests, "    assert p.i == {}u64", parser.i).unwrap();
        writeln!(tests, "}}").unwrap();
    }
    tests
}

fn exception_tests() -> String {
    let mut tests = String::from("namespace ba_pz_scripts\n");
    for (case, input) in [
        "",
        "java.lang.NullPointerException",
        "java.lang.NullPointerException: bad",
        "java.lang.Exception: ",
        "notaclass: x",
        "foo:bar",
        "foo bar",
        "猫.Exception: 猫🙂",
        "a:  b",
        "a:  b: c",
        " :leading",
        ": ",
    ]
    .iter()
    .enumerate()
    {
        let error = ScriptError::new(*input);
        writeln!(tests, "test \"exception message {case}\" {{").unwrap();
        writeln!(tests, "    let e = ScriptError {{ field0: {} }}", q(input)).unwrap();
        writeln!(
            tests,
            "    assert exception_message(e) == {}",
            option_text(exception_message(&error))
        )
        .unwrap();
        writeln!(tests, "}}").unwrap();
    }
    tests
}

pub(crate) fn generate(output: &Path) -> std::io::Result<()> {
    std::fs::write(
        output.join("anim_entities_test.blood"),
        entity_tests("ba_pz_anim", "decode_entities", decode_entities) + &element_tests(),
    )?;
    std::fs::write(
        output.join("input_entities_test.blood"),
        entity_tests("ba_pz_input", "unescape", unescape),
    )?;
    std::fs::write(
        output.join("exception_message_test.blood"),
        exception_tests(),
    )
}
