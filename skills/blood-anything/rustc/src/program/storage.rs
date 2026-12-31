// Ownership normalization of the generated module. Blood 0.0.28 lets a value
// of generic type be written or moved only when its type is std.Storable, and
// a returned view be written only when it is a loan of a mutable place.
use std::collections::{BTreeSet, HashMap, HashSet};

const STORABLE: &str = "std.Storable";
const KEYWORDS: [&str; 13] = [
    "if", "match", "move", "mut", "while", "for", "panic", "return", "let", "fail", "true",
    "false", "try",
];

fn word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn identifier(text: &str) -> &str {
    let end = text
        .bytes()
        .position(|b| !word_byte(b))
        .unwrap_or(text.len());
    if text.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        ""
    } else {
        &text[..end]
    }
}

// Words with their byte offset, excluding text literals.
pub(super) fn words(text: &str) -> Vec<(usize, &str)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'"' {
            at = literal_end(bytes, at);
        } else if word_byte(bytes[at]) {
            let start = at;
            while at < bytes.len() && word_byte(bytes[at]) {
                at += 1;
            }
            out.push((start, &text[start..at]));
        } else {
            at += 1;
        }
    }
    out
}

fn literal_end(bytes: &[u8], open: usize) -> usize {
    let mut at = open + 1;
    while at < bytes.len() && bytes[at] != b'"' {
        at += if bytes[at] == b'\\' { 2 } else { 1 };
    }
    (at + 1).min(bytes.len())
}

pub(super) fn mentions(text: &str, name: &str) -> bool {
    words(text).iter().any(|(_, word)| *word == name)
}

fn replace_words(text: &str, change: impl Fn(usize, &str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut last = 0;
    for (at, word) in words(text) {
        if let Some(new) = change(at, word) {
            out.push_str(&text[last..at]);
            out.push_str(&new);
            last = at + word.len();
        }
    }
    out.push_str(&text[last..]);
    out
}

// The matching closer. Angle brackets count only inside types.
fn closing(text: &str, open: usize, angles: bool) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut at = open;
    while at < bytes.len() {
        match bytes[at] {
            b'"' => {
                at = literal_end(bytes, at);
                continue;
            }
            b'(' | b'[' | b'{' => depth += 1,
            b'<' if angles => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            b'>' if angles && bytes[at - 1] != b'-' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => (),
        }
        at += 1;
    }
    None
}

fn split(text: &str, angles: bool) -> Vec<&str> {
    let bytes = text.as_bytes();
    let (mut out, mut depth, mut start, mut at) = (Vec::new(), 0i32, 0, 0);
    while at < bytes.len() {
        match bytes[at] {
            b'"' => {
                at = literal_end(bytes, at);
                continue;
            }
            b'(' | b'[' | b'{' => depth += 1,
            b'<' if angles => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'>' if angles && at > 0 && bytes[at - 1] != b'-' => depth -= 1,
            b',' if depth == 0 => {
                out.push(&text[start..at]);
                start = at + 1;
            }
            _ => (),
        }
        at += 1;
    }
    out.push(&text[start..]);
    out.into_iter()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect()
}

#[derive(Clone)]
struct Generic {
    name: String,
    bounds: Vec<String>,
}

impl Generic {
    fn parse(text: &str) -> Self {
        let (name, bounds) = text.split_once(':').unwrap_or((text, ""));
        let bounds = bounds
            .split(" + ")
            .map(|b| b.trim().to_owned())
            .filter(|b| !b.is_empty())
            .collect();
        Self {
            name: name.trim().into(),
            bounds,
        }
    }

    fn storable(&self) -> bool {
        self.bounds.iter().any(|bound| bound == STORABLE)
    }

    fn require(&mut self) -> bool {
        let missing = !self.storable();
        if missing {
            self.bounds.push(STORABLE.into());
        }
        missing
    }

    fn show(&self) -> String {
        if self.bounds.is_empty() {
            self.name.clone()
        } else {
            format!("{}: {}", self.name, self.bounds.join(" + "))
        }
    }
}

#[derive(Clone)]
struct Input {
    mode: &'static str,
    name: String,
    ty: String,
}

impl Input {
    fn parse(text: &str) -> Self {
        let (mode, rest) = ["mut ", "move "]
            .into_iter()
            .find_map(|mode| text.strip_prefix(mode).map(|rest| (mode, rest)))
            .unwrap_or(("", text));
        let (name, ty) = rest.split_once(':').unwrap_or((rest, ""));
        Self {
            mode,
            name: name.trim().into(),
            ty: ty.trim().into(),
        }
    }
}

struct Item {
    prefix: String,
    name: String,
    generics: Vec<Generic>,
    params: String,
    inputs: Vec<Input>,
    result: String,
    // Text between the outer braces.
    body: String,
    // Root of the loan and the body before its tail became a loan.
    projection: Option<(String, String)>,
}

impl Item {
    fn parse(text: &str) -> Option<Self> {
        let open = text.find(" {\n")?;
        let (head, body) = text.split_at(open);
        let mut name_at = head.find("fn ")? + 3;
        if head[name_at..].starts_with("r#") {
            name_at += 2;
        }
        let name = identifier(&head[name_at..]).to_owned();
        let mut at = name_at + name.len();
        let prefix = head[..at].to_owned();
        let mut generics = Vec::new();
        if head[at..].starts_with('<') {
            let end = closing(head, at, true)?;
            generics = split(&head[at + 1..end], true)
                .into_iter()
                .map(Generic::parse)
                .collect();
            at = end + 1;
        }
        if !head[at..].starts_with('(') {
            return None;
        }
        let end = closing(head, at, false)?;
        let params = head[at + 1..end].to_owned();
        Some(Self {
            prefix,
            name,
            generics,
            inputs: split(&params, true).into_iter().map(Input::parse).collect(),
            params,
            result: head[end + 1..].to_owned(),
            body: body[2..body.rfind('}')?].to_owned(),
            projection: None,
        })
    }

    fn show(&self) -> String {
        let generics = if self.generics.is_empty() {
            String::new()
        } else {
            let list: Vec<_> = self.generics.iter().map(Generic::show).collect();
            format!("<{}>", list.join(", "))
        };
        format!(
            "{}{generics}({}){} {{{}}}",
            self.prefix, self.params, self.result, self.body
        )
    }
}

enum Piece {
    Text(String),
    Item(usize),
}

struct Record {
    generics: Vec<String>,
    fields: HashMap<String, String>,
}

fn visible<'a>(line: &'a str, keyword: &str) -> Option<&'a str> {
    ["pub ", "priv ", ""]
        .into_iter()
        .find_map(|v| line.strip_prefix(v)?.strip_prefix(keyword))
}

// Top-level declarations start in column zero and end at a bare brace.
fn pieces(text: &str, items: &mut Vec<Item>) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut raw = 0;
    let mut at = 0;
    while at < text.len() {
        let end = text[at..].find('\n').map_or(text.len(), |end| at + end);
        let line = &text[at..end];
        if visible(line, "fn ").is_some()
            && line.ends_with(" {")
            && let Some(close) = text[end..].find("\n}")
            && let Some(item) = Item::parse(&text[at..end + close + 2])
        {
            out.push(Piece::Text(text[raw..at].into()));
            out.push(Piece::Item(items.len()));
            items.push(item);
            raw = end + close + 2;
            at = raw;
        } else {
            at = end + 1;
        }
    }
    out.push(Piece::Text(text[raw..].into()));
    out
}

fn place(text: &str) -> bool {
    let root = identifier(text);
    if root.is_empty() || KEYWORDS.contains(&root) {
        return false;
    }
    let mut at = root.len();
    while at < text.len() {
        match text.as_bytes()[at] {
            b'.' => {
                let size = text[at + 1..].bytes().take_while(|&b| word_byte(b)).count();
                if size == 0 {
                    return false;
                }
                at += size + 1;
            }
            b'[' => match closing(text, at, false) {
                Some(end) => at = end + 1,
                None => return false,
            },
            _ => return false,
        }
    }
    true
}

fn range(text: &str) -> Option<(&str, &str)> {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    for at in 0..bytes.len() {
        match bytes[at] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'.' if depth == 0 && bytes.get(at + 1) == Some(&b'.') => {
                return Some((&text[..at], &text[at + 2..]));
            }
            _ => (),
        }
    }
    None
}

#[derive(Default)]
struct Helpers {
    chunk: bool,
    arrays: BTreeSet<String>,
}

fn field_type(records: &HashMap<String, Record>, ty: &str, path: &[&str]) -> Option<String> {
    let mut ty = ty.to_owned();
    for field in path {
        let name = identifier(&ty);
        let record = records.get(name)?;
        let arguments: Vec<_> = ty[name.len()..]
            .strip_prefix('<')
            .and_then(|rest| rest.strip_suffix('>'))
            .map(|rest| split(rest, true))
            .unwrap_or_default();
        let declared = record.fields.get(*field)?;
        ty = replace_words(declared, |_, word| {
            let index = record.generics.iter().position(|name| name == word)?;
            arguments.get(index).map(|&argument| argument.to_owned())
        });
    }
    Some(ty)
}

// A loan of the place. A generic Vec or array needs the loan of its own type.
fn loan(
    text: &str,
    generic: bool,
    inputs: &[Input],
    records: &HashMap<String, Record>,
    helpers: &mut Helpers,
) -> Option<String> {
    if generic {
        let stem = text.split('[').next()?;
        let path: Vec<_> = stem.split('.').collect();
        let mut indexes = Vec::new();
        let mut at = stem.len();
        while at < text.len() {
            if text.as_bytes()[at] != b'[' {
                return None;
            }
            let end = closing(text, at, false)?;
            indexes.push(text[at + 1..end].trim());
            at = end + 1;
        }
        let input = inputs.iter().find(|input| input.name == path[0])?;
        let ty = field_type(records, &input.ty, &path[1..])?;
        if slice_type(&ty).is_some() && indexes.iter().all(|&index| index == "..") {
            return Some(stem.into());
        }
        if ty.starts_with("Vec<") {
            indexes.retain(|&index| index != "..");
            return match indexes.as_slice() {
                [] => Some(format!("{stem}.view_of_mut()")),
                [index] => {
                    let (start, end) = range(index)?;
                    let start = if start.trim().is_empty() { "0" } else { start };
                    let end = if end.trim().is_empty() {
                        format!("{stem}.len()")
                    } else {
                        end.into()
                    };
                    Some(format!("{stem}.slice_mut({start}, {end})"))
                }
                _ => None,
            };
        }
        let (_, length) = ty.strip_prefix('[')?.strip_suffix(']')?.rsplit_once("; ")?;
        if !indexes.is_empty() || !length.bytes().all(word_byte) {
            return None;
        }
        helpers.arrays.insert(length.into());
        return Some(format!("baArrayMut{length}(mut {stem})"));
    }
    helpers.chunk = true;
    Some(format!("baChunkMut(mut {text})"))
}

// Rewrite the place in tail position, through blocks and both if branches.
fn map_tail(text: &str, change: &mut dyn FnMut(&str) -> Option<String>) -> String {
    let bytes = text.as_bytes();
    let (mut depth, mut start, mut fresh, mut at) = (0i32, None, true, 0);
    while at < bytes.len() {
        if fresh && depth == 0 && !bytes[at].is_ascii_whitespace() {
            start = Some(at);
            fresh = false;
        }
        match bytes[at] {
            b'"' => {
                at = literal_end(bytes, at);
                continue;
            }
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'\n' if depth == 0 => fresh = true,
            _ => (),
        }
        if depth < 0 {
            return text.into();
        }
        at += 1;
    }
    let Some(start) = start else {
        return text.into();
    };
    let tail = text[start..].trim_end();
    format!(
        "{}{}{}",
        &text[..start],
        map_value(tail, change),
        &text[start + tail.len()..]
    )
}

fn map_value(text: &str, change: &mut dyn FnMut(&str) -> Option<String>) -> String {
    if place(text) {
        return change(text).unwrap_or_else(|| text.into());
    }
    if text.starts_with('{') && closing(text, 0, false) == Some(text.len() - 1) {
        return format!("{{{}}}", map_tail(&text[1..text.len() - 1], change));
    }
    if text.starts_with("if ") {
        let bytes = text.as_bytes();
        let (mut out, mut last, mut at) = (String::new(), 0, 3);
        loop {
            let mut depth = 0i32;
            while at < bytes.len() && !(depth == 0 && bytes[at] == b'{') {
                match bytes[at] {
                    b'(' | b'[' => depth += 1,
                    b')' | b']' => depth -= 1,
                    _ => (),
                }
                at += 1;
            }
            let Some(end) = (at < bytes.len())
                .then(|| closing(text, at, false))
                .flatten()
            else {
                break;
            };
            out.push_str(&text[last..=at]);
            out.push_str(&map_tail(&text[at + 1..end], change));
            last = end;
            if !text[end..].starts_with("} else") {
                break;
            }
            at = end + 6;
        }
        out.push_str(&text[last..]);
        return out;
    }
    text.into()
}

fn slice_type(text: &str) -> Option<&str> {
    let element = text.trim().strip_prefix('[')?.strip_suffix(']')?;
    (!element.contains(';') && !element.contains(']')).then_some(element)
}

// Generic values that Blood sees written, moved or stored.
fn seed(item: &mut Item, producers: &HashSet<String>) {
    let all = item.generics.clone();
    for generic in &mut item.generics {
        let name = &generic.name;
        let argument = all.iter().flat_map(|other| &other.bounds).any(|bound| {
            let Some(open) = bound.find('<').filter(|_| bound.ends_with('>')) else {
                return false;
            };
            let arguments = split(&bound[open + 1..bound.len() - 1], true);
            // Only the error of a loan witness is moved out of its call.
            let kept = if bound.starts_with("BaLoan_") {
                arguments.len().saturating_sub(1)
            } else {
                0
            };
            arguments[kept..]
                .iter()
                .any(|argument| mentions(argument, name))
        });
        let own = generic.bounds.iter().any(|bound| {
            bound == "Copy"
                || bound == "BaTrait_std_marker_Copy"
                || producers.contains(bound.split('<').next().unwrap_or(bound))
        });
        let returned = item.params.match_indices(") -> ").any(|(at, arrow)| {
            let rest = &item.params[at + arrow.len()..];
            let end = rest.find([',', '{']).unwrap_or(rest.len());
            mentions(&rest[..end], name)
        });
        if argument || own || returned {
            generic.require();
        }
    }
}

fn returned_view(item: &mut Item, records: &HashMap<String, Record>, helpers: &mut Helpers) {
    let Some(output) = item.result.strip_prefix(" -> ") else {
        return;
    };
    let owners: Vec<_> = item
        .inputs
        .iter()
        .filter(|i| i.mode == "mut ")
        .map(|i| i.name.clone())
        .collect();
    let view = output.split(" from ").next().unwrap_or(output);
    let Some(element) = slice_type(view).filter(|_| !owners.is_empty()) else {
        return;
    };
    let generic = item
        .generics
        .iter()
        .position(|generic| mentions(element, &generic.name));
    if let Some(index) = generic {
        item.generics[index].require();
        if let [owner] = owners.as_slice() {
            item.projection = Some((owner.clone(), item.body.clone()));
        }
    }
    let inputs = item.inputs.clone();
    let body = item.body.clone();
    item.body = map_tail(&body, &mut |text| {
        let root = identifier(text);
        (owners.iter().any(|owner| owner == root) || body.contains(&format!("let {root}: [")))
            .then(|| loan(text, generic.is_some(), &inputs, records, helpers))
            .flatten()
    });
    if !item.result.contains(" from ")
        && let [owner] = owners.as_slice()
    {
        item.result.push_str(&format!(" from {{ {owner} }}"));
    }
}

// Blood 0.0.28 treats a slice returned through a generic array field as
// read-only. Expose a scoped edit alongside the ordinary read projection,
// just as inline_projection keeps a local edit inside the owner's scope.
// Accept only a complete field or the exact unit view built by the lowerer.
fn array_edit(item: &Item, records: &HashMap<String, Record>) -> Option<String> {
    let (root, body) = item.projection.as_ref()?;
    let [generic] = item.generics.as_slice() else {
        return None;
    };
    let element = &generic.name;
    let owner = item.inputs.first()?;
    if item.prefix != format!("pub fn {}", item.name)
        || item.result != format!(" -> [{element}] from {{ {root} }}")
        || owner.name != *root
        || owner.mode != "mut "
        || element == "BaOutput"
        || mentions(&item.params, "baVisit")
        || mentions(&item.params, "BaOutput")
    {
        return None;
    }
    let lines: Vec<_> = body.trim().lines().map(str::trim).collect();
    let (base, range) = match (lines.as_slice(), item.inputs.as_slice()) {
        ([field], [_]) => (*field, String::new()),
        (["{", view, at, slice, "}"], [_, index]) if index.ty == "u64" => {
            let (alias, field) = view
                .strip_prefix("let ")?
                .split_once(&format!(": [{element}] = "))?;
            let (offset, value) = at.strip_prefix("let ")?.split_once(": u64 = ")?;
            if !alias.starts_with("baUnitView")
                || !offset.starts_with("baUnitAt")
                || index.name != value
                || *slice != format!("{alias}[{offset}..{offset} + 1]")
            {
                return None;
            }
            (field, format!("[{value}..{value} + 1]"))
        }
        _ => return None,
    };
    let (source, field) = base.split_once('.')?;
    if source != root || identifier(field) != field {
        return None;
    }
    let ty = field_type(records, &owner.ty, &[field])?;
    if !ty.starts_with(&format!("[{element}; ")) {
        return None;
    }
    Some(format!(
        "pub fn baWithMut_{}<{}, BaOutput: std.Storable>({}, baVisit: (mut [{element}]) -> BaOutput) -> BaOutput {{\n    baVisit(mut {base}{range})\n}}",
        item.name,
        generic.show(),
        item.params
    ))
}

fn written(text: &str, view: &str) -> bool {
    words(text).iter().any(|&(at, word)| {
        if word != view || text[..at].ends_with('.') {
            return false;
        }
        if text[..at].ends_with("mut ") {
            return true;
        }
        let mut end = at + word.len();
        if !text[end..].starts_with('[') {
            return false;
        }
        while end < text.len() {
            match text.as_bytes()[end] {
                b'[' => match closing(text, end, false) {
                    Some(close) => end = close + 1,
                    None => return false,
                },
                b'.' => {
                    end += 1 + text[end + 1..]
                        .bytes()
                        .take_while(|&b| word_byte(b))
                        .count()
                }
                _ => break,
            }
        }
        let Some(rest) = text[end..].strip_prefix(' ') else {
            return false;
        };
        let operator = rest.trim_start_matches(['-', '+', '*', '/', '|', '&', '^', '%', '<', '>']);
        operator.starts_with("= ")
    })
}

struct Projection {
    generics: Vec<String>,
    inputs: Vec<Input>,
    root: String,
    body: String,
}

// Splice a projection into its caller: a returned generic view loses its loan.
fn inline_projection(
    call: &str,
    projections: &HashMap<String, Projection>,
    helpers: &mut Helpers,
) -> Option<String> {
    let name = identifier(call);
    let target = projections.get(name)?;
    if !call[name.len()..].starts_with('<') {
        return None;
    }
    let types = closing(call, name.len(), true)?;
    if !call[types + 1..].starts_with('(') || closing(call, types + 1, false)? != call.len() - 1 {
        return None;
    }
    let arguments = split(&call[name.len() + 1..types], true);
    let values = split(&call[types + 2..call.len() - 1], false);
    if arguments.len() != target.generics.len() || values.len() != target.inputs.len() {
        return None;
    }
    let index = target
        .inputs
        .iter()
        .position(|input| input.name == target.root)?;
    let owner = values[index]
        .strip_prefix("mut ")
        .filter(|owner| place(owner))?;
    let mut locals: HashSet<&str> = target
        .body
        .match_indices("let ")
        .map(|(at, _)| identifier(&target.body[at + 4..]))
        .collect();
    locals.extend(
        target
            .inputs
            .iter()
            .map(|input| input.name.as_str())
            .filter(|name| *name != target.root),
    );
    if words(owner).iter().any(|(_, word)| locals.contains(word)) {
        return None;
    }
    let specialize = |text: &str| {
        replace_words(text, |_, word| {
            let index = target.generics.iter().position(|name| name == word)?;
            Some(arguments[index].to_owned())
        })
    };
    let mut lines: Vec<String> = Vec::new();
    let mut aliases: Vec<(String, String)> = Vec::new();
    for line in target.body.lines() {
        if let Some(rest) = line.trim_start().strip_prefix("let ")
            && let Some((head, value)) = rest.split_once(" = ")
            && let Some((alias, ty)) = head.split_once(": ")
            && ty.starts_with('[')
            && identifier(value) == target.root
            && !value.contains('[')
            && place(value)
        {
            aliases.push((alias.into(), value.into()));
        } else {
            lines.push(line.into());
        }
    }
    let mut body = lines.join("\n");
    for (alias, value) in aliases {
        body = replace_words(&body, |_, word| (word == alias).then(|| value.clone()));
    }
    let mut changed = false;
    body = map_tail(&body, &mut |text| {
        changed = true;
        helpers.chunk = true;
        Some(format!("baChunkMut(mut {text})"))
    });
    if !changed {
        return None;
    }
    let body = specialize(&body);
    let body = replace_words(&body, |at, word| {
        (word == target.root && !body[..at].ends_with('.')).then(|| owner.to_owned())
    });
    let prologue: String = target
        .inputs
        .iter()
        .zip(&values)
        .enumerate()
        .filter(|(at, _)| *at != index)
        .map(|(_, (input, value))| {
            let value = value.strip_prefix("move ").unwrap_or(value);
            format!("\nlet {}: {} = {value}", input.name, specialize(&input.ty))
        })
        .collect();
    Some(format!(
        "{{{prologue}\n{}\n}}",
        body.trim_matches('\n').trim_end()
    ))
}

fn local_views(item: &mut Item, projections: &HashMap<String, Projection>, helpers: &mut Helpers) {
    let mut at = 0;
    while let Some(found) = item.body[at..].find("let ") {
        let start = at + found + 4;
        at = start;
        let end = item.body[start..]
            .find('\n')
            .map_or(item.body.len(), |end| start + end);
        let Some((head, value)) = item.body[start..end].split_once(" = ") else {
            continue;
        };
        let Some((view, ty)) = head.split_once(": ") else {
            continue;
        };
        if identifier(view) != view || slice_type(ty).is_none() || !written(&item.body[end..], view)
        {
            continue;
        }
        let new = if place(value) {
            helpers.chunk = true;
            Some(format!("baChunkMut(mut {value})"))
        } else {
            inline_projection(value, projections, helpers)
        };
        if let Some(new) = new {
            item.body.replace_range(end - value.len()..end, &new);
        }
    }
}

// A mutable view returned by a witness is read only. Address its elements
// through the witness instead of keeping the view.
fn witness_views(item: &mut Item, used: &mut BTreeSet<(String, String, String)>) {
    let mut at = 0;
    while let Some(found) = item.body[at..].find("let ") {
        let start = at + found;
        at = start + 4;
        let end = item.body[start..]
            .find('\n')
            .map_or(item.body.len(), |end| start + end);
        let Some((head, value)) = item.body[start + 4..end].split_once(" = ") else {
            continue;
        };
        let Some((view, ty)) = head.split_once(": ") else {
            continue;
        };
        let Some(element) = slice_type(ty) else {
            continue;
        };
        let Some(open) = value
            .strip_prefix("baLoan_")
            .and_then(|_| value.find("(mut "))
        else {
            continue;
        };
        let Some(owner) = value[open + 5..]
            .strip_suffix(')')
            .filter(|owner| place(owner))
        else {
            continue;
        };
        let Some((tr, method)) = value["baLoan_".len()..open].split_once("_borrow_mut__") else {
            continue;
        };
        let method = format!("borrow_mut__{method}");
        let mut rest = item.body[end..].to_owned();
        if !written(&rest, view) {
            continue;
        }
        let positions: Vec<_> = words(&rest)
            .into_iter()
            .filter(|&(at, word)| word == view && !rest[..at].ends_with('.'))
            .map(|(at, _)| at)
            .collect();
        let mut supported = true;
        for position in positions.into_iter().rev() {
            let after = position + view.len();
            if rest[after..].starts_with(".len()") {
                rest.replace_range(position..after + 6, &format!("{tr}.{method}_len({owner})"));
                continue;
            }
            if rest[after..].starts_with(".is_empty()") {
                rest.replace_range(
                    position..after + 11,
                    &format!("({tr}.{method}_len({owner}) == 0)"),
                );
                continue;
            }
            let Some(close) = rest[after..]
                .starts_with('[')
                .then(|| closing(&rest, after, false))
                .flatten()
            else {
                supported = false;
                break;
            };
            let index = rest[after + 1..close].to_owned();
            let read = format!("{tr}.{method}_get({owner}, {index})");
            let tail = rest[close + 1..].to_owned();
            let operator = tail
                .strip_prefix(' ')
                .and_then(|tail| tail.split_once("= "))
                .map(|(operator, _)| operator)
                .filter(|operator| operator.bytes().all(|b| b"+-*/%&|^<>".contains(&b)));
            let Some(operator) = operator else {
                rest.replace_range(position..=close, &read);
                continue;
            };
            let value_at = close + 1 + 1 + operator.len() + 2;
            let mut depth = 0i32;
            let mut end = value_at;
            for (offset, byte) in rest[value_at..].bytes().enumerate() {
                end = value_at + offset;
                match byte {
                    b'(' | b'[' | b'{' => depth += 1,
                    b')' | b']' | b'}' => depth -= 1,
                    _ => (),
                }
                if depth < 0 || (depth == 0 && matches!(byte, b'\n' | b';')) {
                    break;
                }
            }
            let value = rest[value_at..end].trim_end().to_owned();
            let value_end = value_at + value.len();
            let value = if operator.is_empty() {
                value
            } else {
                format!("({read} {operator} {value})")
            };
            rest.replace_range(
                position..value_end,
                &format!("{tr}.{method}_put(mut {owner}, {index}, {value})"),
            );
        }
        if supported {
            used.insert((tr.into(), method, element.into()));
            // BorrowMut may have side effects. Run it once before using the
            // address operations, even if the resulting slice is empty.
            item.body.replace_range(end.., &rest);
            at = end;
        }
    }
}

fn witness_rows(texts: &mut [String], used: &BTreeSet<(String, String, String)>) {
    for (tr, method, element) in used {
        for text in texts.iter_mut() {
            let implementation = text.starts_with(&format!("impl {tr} for "));
            if !implementation && !text.starts_with(&format!("pub trait {tr} {{")) {
                continue;
            }
            let Some(end) = text.rfind("\n}") else {
                continue;
            };
            let rows = [
                (
                    format!("fn {method}_get(arg0: Self, at: u64) -> {element}"),
                    "arg0[at]",
                ),
                (format!("fn {method}_len(arg0: Self) -> u64"), "arg0.len()"),
                (
                    format!(
                        "fn {method}_put(mut arg0: Self, at: u64, move value: {element}) -> ()"
                    ),
                    "arg0[at] = value",
                ),
            ];
            let rows: String = rows
                .into_iter()
                .map(|(row, body)| {
                    if implementation {
                        format!("\n    {row} {{ {body} }}")
                    } else {
                        format!("\n    {row}")
                    }
                })
                .collect();
            text.insert_str(end, &rows);
        }
    }
}

const SCALARS: [&str; 13] = [
    "bool", "char", "u8", "u16", "u32", "u64", "i8", "i16", "i32", "i64", "f32", "f64", "str",
];

// A value lent out mutably cannot hold a shared view. Its scalar views own
// their elements instead: the data is immutable, so the copy is unobservable.
fn own_lent_fields(
    layout: &mut [Vec<Piece>],
    items: &mut [Item],
    records: &mut HashMap<String, Record>,
) {
    let mut lent = BTreeSet::new();
    for item in items.iter() {
        for (at, word) in words(&item.body) {
            let open = at + word.len();
            if !word.starts_with("BaLoan_")
                || !(word.ends_with("_owned") || word.ends_with("_restore"))
                || !item.body[open..].starts_with('<')
            {
                continue;
            }
            let Some(end) = closing(&item.body, open, true) else {
                continue;
            };
            let arguments = split(&item.body[open + 1..end], true);
            let Some(local) = arguments.get(1) else {
                continue;
            };
            for (_, name) in words(local) {
                for (field, ty) in records
                    .get(name)
                    .into_iter()
                    .flat_map(|record| &record.fields)
                {
                    if slice_type(ty).is_some_and(|element| SCALARS[..12].contains(&element)) {
                        lent.insert((name.to_owned(), field.clone()));
                    }
                }
            }
        }
    }
    for (name, field) in lent {
        let record = records.get_mut(&name).unwrap();
        let view = record.fields[&field].clone();
        let owned = format!("Vec<{}>", slice_type(&view).unwrap());
        for piece in layout.iter_mut().flatten() {
            let Piece::Text(text) = piece else { continue };
            let Some(at) = text.find(&format!("struct {name}")) else {
                continue;
            };
            if identifier(&text[at + 7..]) != name {
                continue;
            }
            let Some(end) = text[at..].find('}').map(|end| at + end) else {
                continue;
            };
            let new =
                text[at..end].replace(&format!("{field}: {view}"), &format!("{field}: {owned}"));
            text.replace_range(at..end, &new);
        }
        record.fields.insert(field.clone(), owned);
        for item in items.iter_mut() {
            for (at, _) in words(&item.body.clone())
                .into_iter()
                .rev()
                .filter(|(_, word)| *word == name)
            {
                let mut open = at + name.len();
                if item.body[open..].starts_with('<')
                    && let Some(end) = closing(&item.body, open, true)
                {
                    open = end + 1;
                }
                if !item.body[open..].starts_with(" {") {
                    continue;
                }
                let Some(end) = closing(&item.body, open + 1, false) else {
                    continue;
                };
                let fields: Vec<_> = split(&item.body[open + 2..end], false)
                    .into_iter()
                    .map(|part| match part.split_once(": ") {
                        Some((label, value)) if label == field => {
                            format!("{label}: ({value}).to_vec()")
                        }
                        _ => part.to_owned(),
                    })
                    .collect();
                item.body
                    .replace_range(open + 2..end, &format!(" {} ", fields.join(", ")));
            }
        }
    }
}

// Operands of the records and variants a function builds, with the type of
// each record field. Variants keep the slice their place selects.
fn operands(body: &str, records: &HashMap<String, Record>) -> Vec<(usize, usize, Option<String>)> {
    let mut out = Vec::new();
    for (at, word) in words(body) {
        let mut open = at + word.len();
        if matches!(word, "Some" | "Ok")
            && body[..at].ends_with('.')
            && body[open..].starts_with('(')
        {
            if let Some(end) = closing(body, open, false) {
                let payload = &body[open + 1..end];
                if payload.starts_with('(') && closing(payload, 0, false) == Some(payload.len() - 1)
                {
                    for element in split(&payload[1..payload.len() - 1], false) {
                        let start = element.as_ptr() as usize - body.as_ptr() as usize;
                        out.push((start, start + element.len(), None));
                    }
                } else {
                    out.push((open + 1, end, None));
                }
            }
            continue;
        }
        if !records.contains_key(word) {
            continue;
        }
        if body[open..].starts_with('<') {
            let Some(end) = closing(body, open, true) else {
                continue;
            };
            open = end + 1;
        }
        if !body[open..].starts_with(" {") {
            continue;
        }
        let Some(end) = closing(body, open + 1, false) else {
            continue;
        };
        let fields = &body[open + 2..end];
        for part in split(fields, false) {
            let Some((label, value)) = part.split_once(": ") else {
                continue;
            };
            let start = value.as_ptr() as usize - body.as_ptr() as usize;
            if let Some(ty) = field_type(records, &body[at..open], &[label]) {
                out.push((start, start + value.len(), Some(ty)));
            }
        }
    }
    out
}

// A view of a mutable parameter returned inside a value lends that place.
fn lent_operands(item: &mut Item, records: &HashMap<String, Record>, helpers: &mut Helpers) {
    let Some(output) = item
        .result
        .strip_prefix(" -> ")
        .and_then(|result| result.split(" from ").next())
    else {
        return;
    };
    let owners: Vec<_> = item
        .inputs
        .iter()
        .filter(|input| input.mode == "mut ")
        .map(|input| input.name.clone())
        .collect();
    if slice_type(output).is_some() || owners.is_empty() {
        return;
    }
    let owned = |text: &str| owners.iter().any(|owner| owner == identifier(text)) && place(text);
    let ranged = |text: &str| {
        text.ends_with(']')
            && text
                .rfind('[')
                .is_some_and(|open| range(&text[open + 1..text.len() - 1]).is_some())
    };
    let mut edits = Vec::new();
    for (start, end, ty) in operands(&item.body, records) {
        let value = &item.body[start..end];
        let view = ty.as_deref().and_then(slice_type);
        if owned(value) && (view.is_some() || (ty.is_none() && ranged(value))) {
            edits.push((start, end, view.unwrap_or(output).to_owned()));
        } else if identifier(value) == value && (view.is_some() || ty.is_none()) {
            // The operand is a local view of the parameter.
            for (at, _) in item.body.match_indices(&format!("let {value}: [")) {
                let line = at + item.body[at..].find('\n').unwrap_or(item.body.len() - at);
                if let Some((head, source)) = item.body[at..line].split_once(" = ")
                    && let Some(element) = head.split_once(": ").and_then(|(_, ty)| slice_type(ty))
                    && owned(source)
                {
                    edits.push((line - source.len(), line, element.to_owned()));
                }
            }
        }
    }
    edits.sort();
    edits.dedup();
    for (start, end, element) in edits.into_iter().rev() {
        let generic = item
            .generics
            .iter()
            .position(|generic| mentions(&element, &generic.name));
        let value = item.body[start..end].to_owned();
        if let Some(new) = loan(&value, generic.is_some(), &item.inputs, records, helpers) {
            if let Some(index) = generic {
                item.generics[index].require();
            }
            item.body.replace_range(start..end, &new);
        }
    }
}

fn calls(item: &Item, by_name: &HashMap<String, usize>) -> Vec<(usize, Vec<String>)> {
    words(&item.body)
        .into_iter()
        .filter_map(|(at, word)| {
            let &target = by_name.get(word)?;
            let open = at + word.len();
            if !item.body[open..].starts_with('<') {
                return None;
            }
            let end = closing(&item.body, open, true)?;
            item.body[end + 1..].starts_with('(').then(|| {
                let arguments = split(&item.body[open + 1..end], true);
                (target, arguments.into_iter().map(str::to_owned).collect())
            })
        })
        .collect()
}

// A generic function that receives a view and returns it inside a value loses
// write access. Its concrete callers need a concrete copy.
fn specialize_views(items: &mut Vec<Item>) {
    let by_name: HashMap<_, _> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            let carries = |text: &str| {
                item.generics
                    .iter()
                    .any(|generic| text.contains(&format!("[{}]", generic.name)))
            };
            carries(item.result.split(" from ").next().unwrap_or(""))
                && item
                    .inputs
                    .iter()
                    .any(|input| input.mode == "move " && carries(&input.ty))
        })
        .map(|(index, item)| (item.name.clone(), index))
        .collect();
    let mut taken: HashSet<_> = items.iter().map(|item| item.name.clone()).collect();
    let mut copies: HashMap<(usize, Vec<String>), String> = HashMap::new();
    let mut at = 0;
    while at < items.len() {
        if items[at].generics.is_empty() {
            for (target, arguments) in calls(&items[at], &by_name) {
                let source = &items[target];
                if source.generics.len() != arguments.len() {
                    continue;
                }
                let call = format!("{}<{}>(", source.name, arguments.join(", "));
                let key = (target, arguments);
                let name = if let Some(name) = copies.get(&key) {
                    name.clone()
                } else {
                    let suffix = key
                        .1
                        .join("_")
                        .replace(|c: char| !c.is_ascii_alphanumeric(), "_");
                    let mut name = format!("{}__{suffix}", source.name);
                    while !taken.insert(name.clone()) {
                        name.push('_');
                    }
                    let concrete = |text: &str| {
                        replace_words(text, |_, word| {
                            let index = source
                                .generics
                                .iter()
                                .position(|generic| generic.name == word)?;
                            Some(key.1[index].clone())
                        })
                    };
                    let params = concrete(&source.params);
                    let copy = Item {
                        prefix: format!(
                            "{}{name}",
                            &source.prefix[..source.prefix.len() - source.name.len()]
                        ),
                        name: name.clone(),
                        generics: Vec::new(),
                        inputs: split(&params, true).into_iter().map(Input::parse).collect(),
                        params,
                        result: concrete(&source.result),
                        body: concrete(&source.body),
                        projection: None,
                    };
                    items.push(copy);
                    copies.insert(key, name.clone());
                    name
                };
                items[at].body = items[at].body.replace(&call, &format!("{name}("));
            }
        }
        at += 1;
    }
}

// Generic arguments of a target that the caller's own argument types fix.
fn unify(target: &str, given: &str, generics: &[Generic], found: &mut [String]) {
    if let Some(at) = generics.iter().position(|generic| generic.name == target) {
        found[at] = given.to_owned();
    } else if let (Some(target), Some(given)) = (slice_type(target), slice_type(given)) {
        unify(target, given, generics, found);
    } else if let (Some(a), Some(b)) = (target.find('<'), given.find('<'))
        && target[..a] == given[..b]
        && target.ends_with('>')
        && given.ends_with('>')
    {
        let given = split(&given[b + 1..given.len() - 1], true);
        for (target, given) in split(&target[a + 1..target.len() - 1], true)
            .into_iter()
            .zip(given)
        {
            unify(target.trim(), given.trim(), generics, found);
        }
    }
}

// Calls that leave their generic arguments to Blood.
fn inferred_calls(
    item: &Item,
    items: &[Item],
    by_name: &HashMap<String, usize>,
) -> Vec<(usize, Vec<String>)> {
    words(&item.body)
        .into_iter()
        .filter_map(|(at, word)| {
            let &target = by_name.get(word)?;
            let open = at + word.len();
            if !item.body[open..].starts_with('(') || item.body[..at].ends_with('.') {
                return None;
            }
            let callee = &items[target];
            let mut found = vec![String::new(); callee.generics.len()];
            let end = closing(&item.body, open, false)?;
            for (input, argument) in callee
                .inputs
                .iter()
                .zip(split(&item.body[open + 1..end], false))
            {
                let argument = argument.trim();
                let argument = argument
                    .strip_prefix("mut ")
                    .or(argument.strip_prefix("move "))
                    .unwrap_or(argument);
                let root = identifier(argument);
                let whole = argument.len() == root.len()
                    || range(argument).is_some_and(|(base, _)| base == root);
                if whole && let Some(given) = item.inputs.iter().find(|input| input.name == root) {
                    unify(&input.ty, &given.ty, &callee.generics, &mut found);
                }
            }
            Some((target, found))
        })
        .collect()
}

fn propagate(items: &mut [Item]) {
    let by_name: HashMap<_, _> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| !item.generics.is_empty())
        .map(|(index, item)| (item.name.clone(), index))
        .collect();
    let sites: Vec<_> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| !item.generics.is_empty())
        .flat_map(|(caller, item)| {
            calls(item, &by_name)
                .into_iter()
                .chain(inferred_calls(item, items, &by_name))
                .map(move |(t, a)| (caller, t, a))
        })
        .filter(|(_, target, arguments)| items[*target].generics.len() == arguments.len())
        .collect();
    loop {
        let mut changed = false;
        for (caller, target, arguments) in &sites {
            for (index, argument) in arguments.iter().enumerate() {
                if !items[*target].generics[index].storable() {
                    continue;
                }
                for generic in &mut items[*caller].generics {
                    if mentions(argument, &generic.name) {
                        changed |= generic.require();
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
}

fn records(texts: &[String]) -> HashMap<String, Record> {
    let mut out = HashMap::new();
    for text in texts {
        let mut at = 0;
        for line in text.split_inclusive('\n') {
            let start = at;
            at += line.len();
            let Some(rest) = visible(line, "struct ") else {
                continue;
            };
            let name = identifier(rest);
            let mut open = start + (line.len() - rest.len()) + name.len();
            let mut generics = Vec::new();
            if text[open..].starts_with('<')
                && let Some(end) = closing(text, open, true)
            {
                generics = split(&text[open + 1..end], true)
                    .into_iter()
                    .map(|generic| generic.split(':').next().unwrap_or("").trim().to_owned())
                    .collect();
                open = end + 1;
            }
            let Some(body) = text[open..].find('{').map(|found| open + found) else {
                continue;
            };
            let Some(end) = closing(text, body, false) else {
                continue;
            };
            let fields = split(&text[body + 1..end], true)
                .into_iter()
                .filter_map(|field| {
                    let field = field
                        .strip_prefix("pub ")
                        .or(field.strip_prefix("priv "))
                        .unwrap_or(field);
                    let (name, ty) = field.split_once(':')?;
                    Some((name.trim().to_owned(), ty.trim().to_owned()))
                })
                .collect();
            out.insert(name.to_owned(), Record { generics, fields });
        }
    }
    out
}

// Traits with an operation that returns the implementor.
fn producers(texts: &[String]) -> HashSet<String> {
    let mut out = HashSet::new();
    for text in texts {
        let mut current = None;
        for line in text.lines() {
            if let Some(rest) = visible(line, "trait ") {
                current = Some(identifier(rest).to_owned());
            } else if line == "}" {
                current = None;
            } else if let Some(name) = &current
                && line.trim_start().starts_with("fn ")
                && let Some(open) = line.find('(')
                && let Some(end) = closing(line, open, false)
                && line[end..].starts_with(") -> ")
                && mentions(line[end..].split(" from ").next().unwrap_or(""), "Self")
            {
                out.insert(name.clone());
            }
        }
    }
    out
}

// `lenders` names the functions whose Rust result holds a mutable borrow.
pub(super) fn normalize(texts: &mut [String], lenders: &HashSet<String>) -> Vec<String> {
    let mut records = records(texts);
    let producers = producers(texts);
    let mut items = Vec::new();
    let mut layout: Vec<_> = texts.iter().map(|text| pieces(text, &mut items)).collect();
    own_lent_fields(&mut layout, &mut items, &mut records);
    let translated = items.len();
    specialize_views(&mut items);
    let mut helpers = Helpers::default();
    for item in &mut items {
        if lenders.contains(&item.name) {
            lent_operands(item, &records, &mut helpers);
        }
        seed(item, &producers);
        returned_view(item, &records, &mut helpers);
    }
    let projections: HashMap<_, _> = items
        .iter()
        .filter_map(|item| {
            let (root, body) = item.projection.clone()?;
            Some((
                item.name.clone(),
                Projection {
                    generics: item
                        .generics
                        .iter()
                        .map(|generic| generic.name.clone())
                        .collect(),
                    inputs: item.inputs.clone(),
                    root,
                    body,
                },
            ))
        })
        .collect();
    let mut witnesses = BTreeSet::new();
    for item in &mut items {
        witness_views(item, &mut witnesses);
        local_views(item, &projections, &mut helpers);
    }
    propagate(&mut items);
    for (text, layout) in texts.iter_mut().zip(layout) {
        *text = layout
            .iter()
            .map(|piece| match piece {
                Piece::Text(text) => text.clone(),
                Piece::Item(index) => items[*index].show(),
            })
            .collect();
    }
    witness_rows(texts, &witnesses);
    let mut added: Vec<String> = items[translated..].iter().map(Item::show).collect();
    let names: HashSet<_> = items.iter().map(|item| item.name.as_str()).collect();
    for item in &items[..translated] {
        if lenders.contains(&item.name)
            && !names.contains(format!("baWithMut_{}", item.name).as_str())
            && let Some(edit) = array_edit(item, &records)
        {
            added.push(edit);
        }
    }
    if helpers.chunk && !texts.iter().any(|text| text.contains("fn baChunkMut<")) {
        added.extend(crate::helpers::sources("baChunkMut"));
    }
    for length in helpers.arrays {
        added.push(format!(
            "priv fn baArrayMut{length}<T>(mut source: [T; {length}]) -> [T] from {{ source }} {{ source }}"
        ));
    }
    added
}
