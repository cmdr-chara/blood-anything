// Blood functions emitted only when a translated body calls them. They follow
// the standard library where the closest Blood builtin behaves differently.

// A real callback keeps return and the Option residual inside the
// successor computation, without storing a capturing closure.
const SUCCESSOR: &str =
    "fn baSuccessor<T>(item: T, advance: (T) -> Option<T>) -> Option<T> { advance(item) }";

const OPTION_SLICE: &str =
    "fn baOptionSlice<T>(source: Option<Vec<T>>) -> Option<[T]> from { source } {
    match source { .Some(items) => .Some(items[..]), .None => .None }
}";

// Remaining elements of a finite ordered cursor. Consumption uses Vec::remove
// so ownership moves out instead of copying a generic element out of a view.
const SEQ_CURSOR: &str = "pub struct BaSeqCursor<T> { items: Vec<T> }";

const WIDE_MUL_U128: &str = r#"fn baWideMulU128(x: (u64, u64), y: (u64, u64)) -> ((u64, u64), bool) {
    let a: u64 = x.0 & 4294967295u64
    let b: u64 = x.0 >> 32
    let c: u64 = y.0 & 4294967295u64
    let d: u64 = y.0 >> 32
    let mid: u64 = b * c + ((a * c) >> 32)
    let upper: u64 = a * d + (mid & 4294967295u64)
    let carry: u64 = b * d + (mid >> 32) + (upper >> 32)
    let low: u64 = x.0.wrapping_mul(y.0)
    let cross_low_a: u64 = x.1.wrapping_mul(y.0)
    let cross_low_b: u64 = x.0.wrapping_mul(y.1)
    let high_partial: u64 = carry.wrapping_add(cross_low_a)
    let high: u64 = high_partial.wrapping_add(cross_low_b)

    let caa: u64 = x.1 & 4294967295u64
    let cba: u64 = x.1 >> 32
    let cca: u64 = y.0 & 4294967295u64
    let cda: u64 = y.0 >> 32
    let cmida: u64 = cba * cca + ((caa * cca) >> 32)
    let cuppera: u64 = caa * cda + (cmida & 4294967295u64)
    let chigha: u64 = cba * cda + (cmida >> 32) + (cuppera >> 32)

    let cab: u64 = x.0 & 4294967295u64
    let cbb: u64 = x.0 >> 32
    let ccb: u64 = y.1 & 4294967295u64
    let cdb: u64 = y.1 >> 32
    let cmidb: u64 = cbb * ccb + ((cab * ccb) >> 32)
    let cupperb: u64 = cab * cdb + (cmidb & 4294967295u64)
    let chighb: u64 = cbb * cdb + (cmidb >> 32) + (cupperb >> 32)

    let overflow = (x.1 != 0 && y.1 != 0) || chigha != 0 || chighb != 0
        || high_partial < carry || high < high_partial
    ((low, high), overflow)
}"#;

const WIDE_NEG128: &str = r#"fn baWideNeg128(x: (u64, u64)) -> (u64, u64) {
    let low: u64 = 0u64.wrapping_sub(x.0)
    let high: u64 = 0u64.wrapping_sub(x.1)
    (low, if low == 0 { high } else { high.wrapping_sub(1) })
}"#;

const WIDE_ABS_I128: &str = r#"fn baWideAbsI128(x: (u64, u64)) -> (u64, u64) {
    if (x.1 >> 63) == 1 { baWideNeg128(x) } else { x }
}"#;

const WIDE_MUL_I128: &str = r#"fn baWideMulI128(x: (u64, u64), y: (u64, u64)) -> ((u64, u64), bool) {
    let negative = ((x.1 >> 63) == 1) != ((y.1 >> 63) == 1)
    let ax: (u64, u64) = baWideAbsI128(x)
    let ay: (u64, u64) = baWideAbsI128(y)
    let product = baWideMulU128(ax, ay)
    let magnitude: (u64, u64) = product.0
    let exact_min = magnitude.0 == 0 && magnitude.1 == 9223372036854775808u64
    let overflow = product.1 || (((magnitude.1 >> 63) != 0) && (!negative || !exact_min))
    let out: (u64, u64) = if negative { baWideNeg128(magnitude) } else { magnitude }
    (out, overflow)
}"#;

// Mirror core::num::checked_pow: multiply into the accumulator for each set
// bit, square between bits, and skip the unnecessary final square.
const WIDE_POW128: &str = r#"fn baWidePow128(x: (u64, u64), exponent: u32, signed: bool, checked: bool) -> (u64, u64) {
    let base: (u64, u64) = x
    let acc: (u64, u64) = (1u64, 0u64)
    let remaining: u32 = exponent
    while remaining > 0 {
        if (remaining & 1) == 1 {
            let product = if signed { baWideMulI128(acc, base) } else { baWideMulU128(acc, base) }
            if checked { assert !product.1 }
            acc = product.0
        }
        remaining = remaining >> 1
        if remaining > 0 {
            let square = if signed { baWideMulI128(base, base) } else { baWideMulU128(base, base) }
            if checked { assert !square.1 }
            base = square.0
        }
    }
    acc
}"#;

// Blood's own trim stops at ASCII. Rust removes the Unicode White_Space set.
const WHITESPACE: &str = "fn baWhitespace(c: u32) -> bool {
    (c >= 9 && c <= 13) || c == 32 || c == 133 || c == 160 || c == 5760
        || (c >= 8192 && c <= 8202) || c == 8232 || c == 8233 || c == 8239
        || c == 8287 || c == 12288
}";

// Path::file_name skips trailing separators and current-directory components,
// but a parent component stops the search. An initial dot alone is not a split.
const UNIX_PATH_EXTENSION: &str = "fn baUnixPathExtension(bytes: [u8]) -> Option<Vec<u8>> {
    let end = bytes.len()
    while end > 0 {
        let start = end
        while start > 0 && bytes[start - 1] != 47u8 { start -= 1 }
        let size = end - start
        if size > 0 && !(size == 1 && bytes[start] == 46u8) {
            if size == 2 && bytes[start] == 46u8 && bytes[start + 1] == 46u8 {
                return .None
            }
            let i = end
            while i > start + 1 {
                if bytes[i - 1] == 46u8 { return .Some(bytes[i..end].to_vec()) }
                i -= 1
            }
            return .None
        }
        if start == 0 { break }
        end = start - 1
    }
    .None
}";

// The last component, unless it is the root or "..". A "." is only a
// component at the start of a relative path, and is not a name either.
const UNIX_PATH_FILE_NAME: &str = "fn baUnixPathFileName(bytes: [u8]) -> Option<Vec<u8>> {
    let end = bytes.len()
    while end > 0 {
        let start = end
        while start > 0 && bytes[start - 1] != 47u8 { start -= 1 }
        let size = end - start
        if size > 0 && !(size == 1 && bytes[start] == 46u8) {
            if size == 2 && bytes[start] == 46u8 && bytes[start + 1] == 46u8 { return .None }
            return .Some(bytes[start..end].to_vec())
        }
        if start == 0 { break }
        end = start - 1
    }
    .None
}";

// Rust's Path::iter: repeated separators and inner "." parts vanish, a
// leading "." and the root stay.
const UNIX_PATH_PARTS: &str = "fn baUnixPathParts(bytes: [u8]) -> Vec<Vec<u8>> {
    let parts: Vec<Vec<u8>> = []
    let rooted = bytes.len() > 0 && bytes[0] == 47u8
    if rooted { parts.push(bytes[0..1].to_vec()) }
    let start = 0u64
    while start < bytes.len() {
        let end = start
        while end < bytes.len() && bytes[end] != 47u8 { end += 1 }
        let dot = end - start == 1 && bytes[start] == 46u8
        if end > start && (!dot || (start == 0 && !rooted)) { parts.push(bytes[start..end].to_vec()) }
        start = end + 1
    }
    parts
}";

const UNIX_PATH_RANK: &str = "fn baUnixPathRank(part: [u8]) -> i32 {
    if part.len() == 1 && part[0] == 47u8 { return 0 }
    if part.len() == 1 && part[0] == 46u8 { return 1 }
    if part.len() == 2 && part[0] == 46u8 && part[1] == 46u8 { return 2 }
    3
}";

// The bounds of the component at or after a byte offset, empty at the end.
const UNIX_PATH_NEXT: &str = "fn baUnixPathNext(bytes: [u8], from_at: u64) -> (u64, u64) {
    if from_at == 0 && bytes.len() > 0 && bytes[0] == 47u8 { return (0, 1) }
    let start = from_at
    while start < bytes.len() {
        let end = start
        while end < bytes.len() && bytes[end] != 47u8 { end += 1 }
        if end > start && (start == 0 || end - start != 1 || bytes[start] != 46u8) { return (start, end) }
        start = end + 1
    }
    (bytes.len(), bytes.len())
}";

// Path orders by component kind, then by the bytes of a normal component.
const UNIX_PATH_CMP: &str = "fn baUnixPathCmp(left: [u8], right: [u8]) -> i32 {
    let a: (u64, u64) = baUnixPathNext(left, 0)
    let b: (u64, u64) = baUnixPathNext(right, 0)
    while a.0 < a.1 && b.0 < b.1 {
        let x = baUnixPathRank(left[a.0..a.1])
        let y = baUnixPathRank(right[b.0..b.1])
        if x != y { return if x < y { -1 } else { 1 } }
        let i: u64 = a.0
        let j: u64 = b.0
        while i < a.1 && j < b.1 {
            if left[i] != right[j] { return if left[i] < right[j] { -1 } else { 1 } }
            i += 1
            j += 1
        }
        if i < a.1 { return 1 }
        if j < b.1 { return -1 }
        a = baUnixPathNext(left, a.1)
        b = baUnixPathNext(right, b.1)
    }
    if a.0 < a.1 { 1 } else if b.0 < b.1 { -1 } else { 0 }
}";

const UNIX_PATH_JOIN: &str = "fn baUnixPathJoin(base: Vec<u8>, suffix: [u8]) -> Vec<u8> {
    if suffix.len() > 0 && suffix[0] == 47u8 {
        return suffix.to_vec()
    }
    let path = base.clone()
    if path.len() > 0 && path[path.len() - 1] != 47u8 {
        path.push(47u8)
    }
    let i = 0u64
    while i < suffix.len() {
        path.push(suffix[i])
        i += 1
    }
    path
}";

// Windows path parsing follows the Rust target's prefix and Component ordering.
const WIN_PATH_HELPERS: &str = r###"
fn baWinSep(b: u8, verbatim: bool) -> bool { b == 92u8 || (!verbatim && b == 47u8) }
fn baWinComponentEnd(b: [u8], from_at: u64, verbatim: bool) -> u64 {
    let end = from_at
    while end < b.len() && !baWinSep(b[end],verbatim) { end += 1u64 }
    end
}
fn baWinDrive(b: [u8], at: u64) -> u8 {
    if at+1u64 >= b.len() || b[at+1u64] != 58u8 { return 0u8 }
    let c = b[at]
    if c >= 65u8 && c <= 90u8 { return c }
    if c >= 97u8 && c <= 122u8 { return c-32u8 }
    0u8
}
// Prefix discriminants mirror Rust Prefix's declaration order; 255 = absent.
// The two component values are separate so UNC comparisons ignore separators.
fn baWinPrefix(b: [u8]) -> (u8,u64,Vec<u8>,Vec<u8>) {
    if b.len() >= 2u64 && baWinSep(b[0u64],false) && baWinSep(b[1u64],false) {
        if b.len() >= 4u64 && b[0u64] == 92u8 && b[1u64] == 92u8 && b[2u64] == 63u8 && b[3u64] == 92u8 {
            if b.len() >= 8u64 && b[4u64] == 85u8 && b[5u64] == 78u8 && b[6u64] == 67u8 && baWinSep(b[7u64],false) {
                let x = baWinComponentEnd(b,8u64,true)
                let y = if x < b.len() { x+1u64 } else { x }
                let z = baWinComponentEnd(b,y,true)
                let end = if z > y { z } else { x }
                return (1u8,end,b[8u64..x].to_vec(),b[y..z].to_vec())
            }
            let drive = baWinDrive(b,4u64)
            if drive != 0u8 && (b.len() == 6u64 || b[6u64] == 92u8) { return (2u8,6u64,[drive],[]) }
            let end = baWinComponentEnd(b,4u64,true)
            return (0u8,end,b[4u64..end].to_vec(),[])
        }
        if b.len() >= 4u64 && b[2u64] == 46u8 && baWinSep(b[3u64],false) {
            let end = baWinComponentEnd(b,4u64,false)
            return (3u8,end,b[4u64..end].to_vec(),[])
        }
        let x = baWinComponentEnd(b,2u64,false)
        let y = if x < b.len() { x+1u64 } else { x }
        let z = baWinComponentEnd(b,y,false)
        if x > 2u64 && z > y { return (4u8,z,b[2u64..x].to_vec(),b[y..z].to_vec()) }
        return (255u8,0u64,[],[])
    }
    let drive = baWinDrive(b,0u64)
    if drive != 0u8 { return (5u8,2u64,[drive],[]) }
    (255u8,0u64,[],[])
}
// Component records: discriminant, original byte spelling, prefix kind,
// parsed prefix first/second pieces. Root always exposes the Windows "\".
fn baWinPathComponents(b: [u8]) -> Vec<(u8,Vec<u8>,u8,Vec<u8>,Vec<u8>)> {
    let p = baWinPrefix(b)
    let out: Vec<(u8,Vec<u8>,u8,Vec<u8>,Vec<u8>)> = []
    let at = p.1
    let has_prefix = p.0 != 255u8
    let verbatim = p.0 <= 2u8
    if has_prefix { out.push((0u8,b[0u64..at].to_vec(),p.0,p.2.clone(),p.3.clone())) }
    if at < b.len() && baWinSep(b[at],false) {
        out.push((1u8,[92u8],0u8,[],[]))
        at += 1u64
    } else if has_prefix {
        if p.0 != 5u8 && !verbatim { out.push((1u8,[92u8],0u8,[],[])) }
    } else if at < b.len() && b[at] == 46u8 && (at+1u64 == b.len() || baWinSep(b[at+1u64],false)) {
        out.push((2u8,[46u8],0u8,[],[]))
        at += 1u64
    }
    while at < b.len() {
        let end = baWinComponentEnd(b,at,verbatim)
        let size = end-at
        if size == 1u64 && b[at] == 46u8 {
            if verbatim { out.push((2u8,[46u8],0u8,[],[])) }
        } else if size == 2u64 && b[at] == 46u8 && b[at+1u64] == 46u8 {
            out.push((3u8,[46u8,46u8],0u8,[],[]))
        } else if size > 0u64 {
            out.push((4u8,b[at..end].to_vec(),0u8,[],[]))
        }
        at = end+1u64
    }
    out
}
fn baWinPathParts(b: [u8]) -> Vec<Vec<u8>> {
    let out: Vec<Vec<u8>> = []
    for c in baWinPathComponents(b) { out.push(c.1.clone()) }
    out
}
fn baWinByteCmp(a: [u8], b: [u8]) -> i32 {
    let i = 0u64
    while i < a.len() && i < b.len() {
        if a[i] != b[i] { return if a[i] < b[i] { -1 } else { 1 } }
        i += 1u64
    }
    if a.len() < b.len() { -1 } else if a.len() > b.len() { 1 } else { 0 }
}
fn baWinPathCmp(left: [u8], right: [u8]) -> i32 {
    let a = baWinPathComponents(left)
    let b = baWinPathComponents(right)
    let i = 0u64
    while i < a.len() && i < b.len() {
        let x = a[i]
        let y = b[i]
        if x.0 != y.0 { return if x.0 < y.0 { -1 } else { 1 } }
        if x.0 == 0u8 {
            if x.2 != y.2 { return if x.2 < y.2 { -1 } else { 1 } }
            let cmp = baWinByteCmp(x.3[..],y.3[..])
            if cmp != 0 { return cmp }
            let cmp = baWinByteCmp(x.4[..],y.4[..])
            if cmp != 0 { return cmp }
        } else if x.0 == 4u8 {
            let cmp = baWinByteCmp(x.1[..],y.1[..])
            if cmp != 0 { return cmp }
        }
        i += 1u64
    }
    if a.len() < b.len() { -1 } else if a.len() > b.len() { 1 } else { 0 }
}
fn baWinPathFileName(bytes: [u8]) -> Option<Vec<u8>> {
    let c = baWinPathComponents(bytes)
    if c.len() == 0u64 || c[c.len()-1u64].0 != 4u8 { return .None }
    .Some(c[c.len()-1u64].1.clone())
}
fn baWinPathExtension(bytes: [u8]) -> Option<Vec<u8>> {
    match baWinPathFileName(bytes) {
        .Some(name) => {
            let i = name.len()
            while i > 1u64 {
                if name[i-1u64] == 46u8 { return .Some(name[i..].to_vec()) }
                i -= 1u64
            }
            .None
        }
        .None => .None
    }
}

"###;

fn join_text(name: &str, item: &str, read: &str) -> String {
    format!(r#"fn {name}(parts: [{item}], separator: str) -> str {{
    let text: str = ""
    let i: u64 = 0
    while i < parts.len() {{
        if i != 0 {{ text.push(separator) }}
        text.push({read})
        i += 1
    }}
    text
}}"#)
}

const TRIM_START: &str = "fn baTrimStart(s: str) -> u64 {
    let at: u64 = 0
    for c in s.chars() {
        if !baWhitespace(c) {
            break
        }
        at += baCharWidth(c)
    }
    at
}";

const TRIM_END: &str = "fn baTrimEnd(s: str) -> u64 {
    let at: u64 = 0
    let end: u64 = 0
    for c in s.chars() {
        at += baCharWidth(c)
        if !baWhitespace(c) {
            end = at
        }
    }
    end
}";

const TRIM: &str = "fn baTrim(s: str) -> str {
    let start: u64 = baTrimStart(s)
    let end: u64 = baTrimEnd(s)
    if start >= end {
        return \"\"
    }
    (s[start..end]).clone()
}";

// Only total, side-effect-free predicates can be scanned from left to right
// for a suffix. Both offsets are byte positions at scalar boundaries.
const TRIM_BY: &str = "fn baTrimBy(s: str, left: bool, right: bool, by: u32 -> bool) -> str {
    let at: u64 = 0
    let start: u64 = 0
    let end: u64 = if right { 0 } else { s.len() }
    for c in s.chars() {
        let next: u64 = at + baCharWidth(c)
        if by(c) {
            if left && start == at { start = next }
        } else {
            if !right { break }
            end = next
        }
        at = next
    }
    if start >= end { return \"\" }
    (s[start..end]).clone()
}";

const CHAR_IN: &str = "fn baCharIn(set: [u32], c: u32) -> bool {
    for x in set {
        if x == c { return true }
    }
    false
}";

const TRIM_TEXT: &str = "fn baTrimText(s: str, by: str, left: bool) -> str {
    if by.len() == 0 { return s.clone() }
    let start: u64 = 0
    let end: u64 = s.len()
    if left {
        while s[start..].starts_with(by) { start += by.len() }
    } else {
        while s[0..end].ends_with(by) { end -= by.len() }
    }
    (s[start..end]).clone()
}";

const SPLIT_ONCE_BY: &str = "fn baSplitOnceBy(s: str, last: bool, by: u32 -> bool) -> Option<(str, str)> {
    let at: u64 = 0
    let start: u64 = 0
    let end: u64 = 0
    for c in s.chars() {
        let next: u64 = at + baCharWidth(c)
        if by(c) {
            start = at
            end = next
            if !last { break }
        }
        at = next
    }
    if end == 0 { return .None }
    .Some(((s[0..start]).clone(), (s[end..]).clone()))
}";

// For rsplitn leave all but the last limit - 1 matches in the prefix.
const SPLIT_BY: &str = "fn baSplitBy(s: str, limit: u64, reverse: bool, inclusive: bool, terminator: bool, words: bool, by: u32 -> bool) -> Vec<str> {
    let parts: Vec<str> = []
    if limit == 0 { return parts }
    let skip: u64 = 0
    if reverse && limit <= s.len() {
        for c in s.chars() {
            if by(c) { skip += 1 }
        }
        skip = if skip >= limit { skip - (limit - 1) } else { 0 }
    }
    let at: u64 = 0
    let start: u64 = 0
    for c in s.chars() {
        if parts.len() == limit - 1 { break }
        let next: u64 = at + baCharWidth(c)
        if by(c) {
            if skip > 0 {
                skip -= 1
            } else {
                let end: u64 = if inclusive { next } else { at }
                if !words || start < end { parts.push((s[start..end]).clone()) }
                start = next
            }
        }
        at = next
    }
    if !terminator || start < s.len() { parts.push((s[start..]).clone()) }
    if reverse { parts.reverse() }
    parts
}";

const SPLIT_ONCE: &str = "fn baSplitOnce(s: str, by: str) -> Option<(str, str)> {
    let at: u64 = match (try s.find(by)) { .Ok(i) => i, .Err(_) => return .None }
    .Some(((s[0..at]).clone(), (s[at + by.len()..]).clone()))
}";

// Divide in base 2^32 by 10^9. Each carried remainder is below 10^9,
// so adjoining the next limb fits in a u64. At most three recursive steps.
const DECIMAL_DIGITS: &str = r#"fn baDecimalDigits(mut out: str, low: u64, high: u64) {
    if high == 0 {
        std.text.push_u64(mut out, low)
    } else {
        let base: u64 = 1000000000u64
        let mid: u64 = ((high % base) << 32) | (low >> 32)
        let last: u64 = ((mid % base) << 32) | (low & 4294967295u64)
        let quotient: u64 = ((mid / base) << 32) | (last / base)
        baDecimalDigits(mut out, quotient, high / base)
        std.text.push_u64_pad_start(mut out, last % base, 9u64, std.text.Char(48u32))
    }
}"#;

const DECIMAL_128: &str = r#"fn baDecimal128(x: (u64, u64), signed: bool) -> str {
    let out = "".clone()
    let negative = signed && (x.1 >> 63) == 1
    if negative { out.push("-") }
    let magnitude = if negative { baWideNeg128(x) } else { x }
    baDecimalDigits(mut out, magnitude.0, magnitude.1)
    out
}"#;

// Blood's Ryu chooses the even shortest decimal at a tie. Rust chooses
// the one farther from zero. For x = odd * 2^e, x / 10^scale is exactly
// a half-integer iff e = scale - 1 and any denominator 5^scale divides
// odd. Powers of five are 1 mod 4, so odd mod 4 tells which side is even.
const FMT_FLOAT_DIGITS: &str = r#"fn baFmtFloatDigits(mut out: str, shortest: str, marker: str, significand: u64, exponent: i64) {
    let digits: u64 = 0
    let scale: i64 = 0
    let fraction = false
    let at: u64 = 0
    while at < shortest.len() {
        let c = std.text.scalar_at(shortest, at)
        at += 1
        if c == 101 {
            let exponent: Option<i64> = try std.num.parse_i64(shortest[at..])
            scale += match exponent { .Some(n) => n, .None => { assert false } }
            break
        }
        if c == 46 {
            fraction = true
        } else {
            digits = digits * 10 + (c - 48).to_u64()
            if fraction { scale -= 1 }
        }
    }
    while digits % 10 == 0 { digits /= 10; scale += 1 }
    let zeros = significand.trailing_zeros()
    let odd = significand >> zeros
    let binary = exponent + zeros.to_i64()
    // At a power of two the narrower lower interval can force Ryu to
    // choose the odd upper candidate already.
    if binary == scale - 1 && odd % 4 == 1 && digits % 2 == 0 {
        let fives = scale
        while fives > 0 && odd % 5 == 0 { odd /= 5; fives -= 1 }
        if fives <= 0 { digits += 1 }
    }
    let mantissa: str = ""
    std.text.push_u64(mut mantissa, digits)
    // Display uses the same shortest digits as LowerExp and UpperExp,
    // with an empty marker selecting fixed-point notation.
    if marker.is_empty() || marker == "?" {
        let point = mantissa.len().to_i64() + scale
        if point <= 0 {
            out.push("0.")
            while point < 0 { out.push("0"); point += 1 }
            out.push(mantissa)
        } else if scale >= 0 {
            out.push(mantissa)
            while scale > 0 { out.push("0"); scale -= 1 }
            if marker == "?" { out.push(".0") }
        } else {
            out.push(mantissa[0..point.to_u64()])
            out.push(".")
            out.push(mantissa[point.to_u64()..])
        }
        return
    }
    out.push(mantissa[0..1])
    if mantissa.len() > 1 { out.push("."); out.push(mantissa[1..]) }
    out.push(marker)
    std.text.push_i64(mut out, scale + mantissa.len().to_i64() - 1)
}"#;

const FMT_FLOAT: &str = r#"fn baFmtFloat(mut out: str, x: f64, marker: str) {
    if x.is_nan() { out.push("NaN"); return }
    let bits = x.to_bits()
    if (bits >> 63) != 0 { out.push("-") }
    if x.is_infinite() { out.push("inf"); return }
    if x == 0.0 {
        out.push("0")
        if marker == "?" { out.push(".0") } else if !marker.is_empty() { out.push(marker); out.push("0") }
        return
    }

    // Rust selects Debug notation at the original precision before rounding.
    let mode = if marker == "?" && (x.abs() < 0.0001f64 || x.abs() >= 10000000000000000.0f64) { "e" } else { marker }
    let shortest: str = ""
    std.text.push_f64_shortest_compact(mut shortest, x.abs())
    let exp = ((bits >> 52) & 2047).to_i64()
    let significand = bits & 0x000fffffffffffffu64
    if exp != 0 { significand |= 1u64 << 52 }
    let exponent = (if exp == 0 { 1i64 } else { exp }) - 1075
    baFmtFloatDigits(mut out, shortest, mode, significand, exponent)
}"#;

const FMT_FLOAT32: &str = r#"fn baFmtFloat32(mut out: str, x: f32, marker: str) {
    if x.is_nan() { out.push("NaN"); return }
    let bits = x.to_bits()
    if (bits >> 31) != 0 { out.push("-") }
    if x.is_infinite() { out.push("inf"); return }
    if x == 0.0 {
        out.push("0")
        if marker == "?" { out.push(".0") } else if !marker.is_empty() { out.push(marker); out.push("0") }
        return
    }

    // Rust selects Debug notation at the original precision before rounding.
    let mode = if marker == "?" && (x.abs() < 0.0001f32 || x.abs() >= 10000000000000000.0f32) { "e" } else { marker }
    let shortest: str = ""
    std.text.push_f32_shortest(mut shortest, x.abs())
    let exp = ((bits >> 23) & 255).to_i64()
    let significand = bits & 0x007fffffu32
    if exp != 0 { significand |= 1u32 << 23 }
    let exponent = (if exp == 0 { 1i64 } else { exp }) - 150
    baFmtFloatDigits(mut out, shortest, mode, significand.to_u64(), exponent)
}"#;

// Blood 0.0.19 canonicalizes -NaN to positive NaN. Rust preserves the sign.
const PARSE_F32: &str = "fn baParseF32(s: str) -> Option<f32> {
    let x = (try std.num.parse_f32(s)).ok()?
    if x.is_nan() && s.starts_with(\"-\") {
        return .Some(f32.from_bits(x.to_bits() | 0x80000000u32))
    }
    .Some(x)
}";

const PARSE_F64: &str = "fn baParseF64(s: str) -> Option<f64> {
    let x = (try std.num.parse_f64(s)).ok()?
    if x.is_nan() && s.starts_with(\"-\") {
        return .Some(f64.from_bits(x.to_bits() | 0x8000000000000000u64))
    }
    .Some(x)
}";

const PARSE_SIGNED: &str = "fn baParseSigned(s: str, max: i64) -> Option<i64> {
    let bytes: [u8] = s
    let at: u64 = 0
    let negative: bool = false
    if bytes.len() > 0 && (bytes[0] == 43 || bytes[0] == 45) {
        negative = bytes[0] == 45
        at = 1
    }
    if at == bytes.len() {
        return .None
    }
    let low: i64 = if negative { -max - 1 } else { -max }
    let value: i64 = 0
    while at < bytes.len() {
        if bytes[at] < 48 || bytes[at] > 57 {
            return .None
        }
        let digit: i64 = (bytes[at] - 48).to_i64()
        if value < (low + digit) / 10 {
            return .None
        }
        value = value * 10 - digit
        at += 1
    }
    .Some(if negative { value } else { -value })
}";

const PARSE_UNSIGNED: &str = "priv fn baParseUnsigned(s: str, max: u64) -> Option<u64> {
    match baParseUnsignedResult<u8>(s, max, 0, 0, 0) {
        .Ok(value) => .Some(value),
        .Err(_) => .None
    }
}";

const PARSE_UNSIGNED_RESULT: &str = "priv fn baParseUnsignedResult<E>(s: str, max: u64, move empty: E, move invalid: E, move overflow: E) -> std.Result<u64, E> {
    let bytes: [u8] = s
    if bytes.len() == 0 {
        return .Err(move empty)
    }
    let at: u64 = 0
    if bytes[0] == 43 {
        at = 1
    }
    if at == bytes.len() {
        return .Err(move invalid)
    }
    let value: u64 = 0
    while at < bytes.len() {
        if bytes[at] < 48 || bytes[at] > 57 {
            return .Err(move invalid)
        }
        let digit: u64 = (bytes[at] - 48).to_u64()
        if digit > max || value > (max - digit) / 10 {
            return .Err(move overflow)
        }
        value = value * 10 + digit
        at += 1
    }
    .Ok(value)
}";

// Base 2^32 limbs keep each decimal multiply and carry within u64.
const PARSE_WIDE: &str = "fn baParseWide(s: str, signed: bool) -> Option<(u64, u64)> {
    let bytes: [u8] = s
    let at: u64 = 0
    let negative: bool = false
    if bytes.len() > 0 && (bytes[0] == 43 || (signed && bytes[0] == 45)) {
        negative = bytes[0] == 45
        at = 1
    }
    if at == bytes.len() {
        return .None
    }
    let l0: u64 = 0
    let l1: u64 = 0
    let l2: u64 = 0
    let l3: u64 = 0
    while at < bytes.len() {
        if bytes[at] < 48 || bytes[at] > 57 {
            return .None
        }
        let carry: u64 = (bytes[at] - 48).to_u64()
        let cur0: u64 = l0 * 10 + carry
        l0 = cur0 & 4294967295u64
        carry = cur0 >> 32
        let cur1: u64 = l1 * 10 + carry
        l1 = cur1 & 4294967295u64
        carry = cur1 >> 32
        let cur2: u64 = l2 * 10 + carry
        l2 = cur2 & 4294967295u64
        carry = cur2 >> 32
        let cur3: u64 = l3 * 10 + carry
        l3 = cur3 & 4294967295u64
        carry = cur3 >> 32
        if carry != 0 {
            return .None
        }
        at += 1
    }
    let low: u64 = l0 | (l1 << 32)
    let high: u64 = l2 | (l3 << 32)
    if negative {
        if high > 9223372036854775808u64 || (high == 9223372036854775808u64 && low != 0) {
            return .None
        }
        let out_low: u64 = 0u64.wrapping_sub(low)
        let out_high: u64 = 0u64.wrapping_sub(high)
        if low != 0 {
            out_high = out_high.wrapping_sub(1)
        }
        return .Some((out_low, out_high))
    }
    if signed && high > 9223372036854775807u64 {
        return .None
    }
    .Some((low, high))
}";

// The error core's integer parsers store for a text they rejected: 0 Empty,
// 1 InvalidDigit, 2 PosOverflow, 3 NegOverflow. The first bad character
// decides, and there an invalid digit wins over the overflow.
const PARSE_INT_KIND: &str =
    "fn baParseIntKind(s: str, radix: u64, signed: bool, max: u64) -> u64 {
    let bytes: [u8] = s
    if bytes.len() == 0 { return 0 }
    let negative = signed && bytes[0] == 45
    let at: u64 = if negative || bytes[0] == 43 { 1 } else { 0 }
    let limit: u64 = if negative { max + 1 } else { max }
    let value: u64 = 0
    while at < bytes.len() {
        let digit: i64 = baRadixDigit(bytes[at])
        if digit < 0 || digit.to_u64() >= radix { return 1 }
        let d: u64 = digit.to_u64()
        if d > limit || value > (limit - d) / radix { return if negative { 3 } else { 2 } }
        value = value * radix + d
        at += 1
    }
    1
}";

const PARSE_RADIX_SIGNED: &str =
    "fn baParseRadixSigned(s: str, radix: i64, max: i64) -> Option<i64> {
    let bytes: [u8] = s
    let at: u64 = 0
    let negative: bool = false
    if bytes.len() > 0 && (bytes[0] == 43 || bytes[0] == 45) {
        negative = bytes[0] == 45
        at = 1
    }
    if at == bytes.len() {
        return .None
    }
    let low: i64 = if negative { -max - 1 } else { -max }
    let value: i64 = 0
    while at < bytes.len() {
        let digit: i64 = baRadixDigit(bytes[at])
        if digit < 0 || digit >= radix {
            return .None
        }
        if value < (low + digit) / radix {
            return .None
        }
        value = value * radix - digit
        at += 1
    }
    .Some(if negative { value } else { -value })
}";

const PARSE_RADIX_UNSIGNED: &str =
    "fn baParseRadixUnsigned(s: str, radix: u64, max: u64) -> Option<u64> {
    let bytes: [u8] = s
    let at: u64 = 0
    if bytes.len() > 0 && bytes[0] == 43 {
        at = 1
    }
    if at == bytes.len() {
        return .None
    }
    let value: u64 = 0
    while at < bytes.len() {
        let digit: i64 = baRadixDigit(bytes[at])
        if digit < 0 || digit >= radix.to_i64() {
            return .None
        }
        let d: u64 = digit.to_u64()
        if d > max || value > (max - d) / radix {
            return .None
        }
        value = value * radix + d
        at += 1
    }
    .Some(value)
}";

const RADIX_DIGIT: &str = "fn baRadixDigit(b: u8) -> i64 {
    if b >= 48 && b <= 57 {
        return (b - 48).to_i64()
    }
    if b >= 97 && b <= 122 {
        return (b - 87).to_i64()
    }
    if b >= 65 && b <= 90 {
        return (b - 55).to_i64()
    }
    -1
}";

const BIGINT_REM: &str = "fn baBigRem(a: std.bigint.BigInt, b: std.bigint.BigInt) -> std.bigint.BigInt {
    assert b != std.bigint.BigInt.zero()
    match (try std.bigint.BigInt.rem(a, b)) { .Ok(v) => v, .Err(_) => { assert false } }
}";

const BIGINT_DIV: &str = "fn baBigDiv(a: std.bigint.BigInt, b: std.bigint.BigInt) -> std.bigint.BigInt {
    assert b != std.bigint.BigInt.zero()
    match (try std.bigint.BigInt.div(a, b)) { .Ok(v) => v, .Err(_) => { assert false } }
}";

// Exponentiation by squaring is exact for nonnegative mathematical integers.
// num-bigint chooses Montgomery or plain multiplication as an implementation
// strategy; both compute the same value and have no distinct observable effect.
const BIGINT_MODPOW: &str = "fn baBigModpow(move base: std.bigint.BigInt, move exponent: std.bigint.BigInt, move modulus: std.bigint.BigInt) -> std.bigint.BigInt {
    assert modulus != std.bigint.BigInt.zero()
    let two: std.bigint.BigInt = std.bigint.BigInt.from_u64(2u64)
    let result: std.bigint.BigInt = baBigRem(std.bigint.BigInt.one(), modulus.clone())
    let factor: std.bigint.BigInt = baBigRem(base, modulus)
    let exp: std.bigint.BigInt = exponent
    while exp > std.bigint.BigInt.zero() {
        if baBigRem(exp.clone(), two.clone()) == std.bigint.BigInt.one() {
            result = baBigRem(std.bigint.BigInt.mul(result, factor.clone()), modulus.clone())
        }
        exp = baBigDiv(exp, two.clone())
        factor = baBigRem(std.bigint.BigInt.mul(factor, factor.clone()), modulus.clone())
    }
    result
}";

const BIGINT_TRAILING_ZEROS: &str = "fn baBigTrailingZeros(move value: std.bigint.BigInt) -> Option<u64> {
    if value == std.bigint.BigInt.zero() {
        Option<u64>.None
    } else {
        let current: std.bigint.BigInt = value
        let zeros: u64 = 0u64
        let two: std.bigint.BigInt = std.bigint.BigInt.from_u64(2u64)
        while baBigRem(current.clone(), two.clone()) == std.bigint.BigInt.zero() {
            current = baBigDiv(current, two.clone())
            zeros += 1u64
        }
        Option<u64>.Some(zeros)
    }
}";

// num-bigint's little-endian byte conversion is the mathematical base-256
// expansion. Zero is explicitly one zero byte in to_bytes_le, while an empty
// input is zero in from_bytes_le.
const BIGINT_FROM_BYTES_LE: &str = "fn baBigFromBytesLe(bytes: [u8]) -> std.bigint.BigInt {
    let out: std.bigint.BigInt = std.bigint.BigInt.zero()
    let at: u64 = bytes.len()
    while at > 0 {
        at -= 1u64
        out = std.bigint.BigInt.add(std.bigint.BigInt.shl(out, 8u64), std.bigint.BigInt.from_u64(bytes[at].to_u64()))
    }
    out
}";

const BIGINT_TO_BYTES_LE: &str = "fn baBigToBytesLe(move value: std.bigint.BigInt) -> Vec<u8> {
    let out: Vec<u8> = []
    if value == std.bigint.BigInt.zero() {
        out.push(0u8)
    } else {
        let current: std.bigint.BigInt = value
        let unit: std.bigint.BigInt = std.bigint.BigInt.from_u64(256u64)
        while current > std.bigint.BigInt.zero() {
            let digit: std.bigint.BigInt = baBigRem(current.clone(), unit.clone())
            let small: u64 = match (try std.bigint.BigInt.to_u64_checked(digit)) { .Ok(v) => v, .Err(_) => { assert false } }
            out.push(small.to_u8())
            current = std.bigint.BigInt.shr(current, 8u64)
        }
    }
    out
}";

const BIGINT_SET_BIT: &str = "fn baBigSetBit(move value: std.bigint.BigInt, bit: u64, set: bool) -> std.bigint.BigInt {
    let mask: std.bigint.BigInt = std.bigint.BigInt.shl(std.bigint.BigInt.one(), bit)
    if set {
        std.bigint.BigInt.bit_or(value, mask)
    } else {
        std.bigint.BigInt.bit_and(value, std.bigint.BigInt.bit_not(mask))
    }
}";

// Unlike primitive integer parsing, num-bigint ignores underscores after the
// first digit, including repeated and trailing underscores. A leading plus is
// accepted, but a negative sign is an invalid digit for BigUint.
const BIGINT_PARSE_RADIX: &str = "fn baBigParseRadix(bytes: [u8], radix: u64) -> Option<std.bigint.BigInt> {
    assert radix >= 2 && radix <= 36
    let at: u64 = 0
    if bytes.len() > 0 && bytes[0] == 43 {
        if bytes.len() == 1 || bytes[1] != 43 { at = 1 }
    }
    if at == bytes.len() { return Option<std.bigint.BigInt>.None }
    if bytes[at] == 95 { return Option<std.bigint.BigInt>.None }
    let out: std.bigint.BigInt = std.bigint.BigInt.zero()
    let radix_big: std.bigint.BigInt = std.bigint.BigInt.from_u64(radix)
    while at < bytes.len() {
        let b: u8 = bytes[at]
        if b != 95 {
            let digit: i64 = if b >= 48 && b <= 57 { (b - 48).to_i64() } else if b >= 97 && b <= 122 { (b - 87).to_i64() } else if b >= 65 && b <= 90 { (b - 55).to_i64() } else { -1 }
            if digit < 0 || digit >= radix.to_i64() { return Option<std.bigint.BigInt>.None }
            out = std.bigint.BigInt.add(std.bigint.BigInt.mul(out, radix_big.clone()), std.bigint.BigInt.from_u64(digit.to_u64()))
        }
        at += 1u64
    }
    Option<std.bigint.BigInt>.Some(out)
}";

const BIGINT_PARSE_BYTES_RADIX: &str = "fn baBigParseBytesRadix(bytes: [u8], radix: u64) -> Option<std.bigint.BigInt> {
    match (try std.text.from_utf8_slice(bytes)) { .Ok(text) => { let checked: [u8] = text
        baBigParseRadix(checked, radix) }, .Err(_) => Option<std.bigint.BigInt>.None }
}";

const CHAR_WIDTH: &str = "fn baCharWidth(c: u32) -> u64 {
    if c < 128 { 1 } else if c < 2048 { 2 } else if c < 65536 { 3 } else { 4 }
}";

const SPLIT_WHITESPACE: &str = "fn baSplitWhitespace(s: str) -> Vec<str> {
    let parts: Vec<str> = []
    let from: u64 = 0
    let at: u64 = 0
    for c in s.chars() {
        let next: u64 = at + baCharWidth(c)
        if baWhitespace(c) {
            if from < at {
                parts.push((s[from..at]).clone())
            }
            from = next
        }
        at = next
    }
    if from < at {
        parts.push((s[from..at]).clone())
    }
    parts
}";

const SPLIT_AFTER_WHITESPACE: &str = "fn baSplitAfterWhitespace(s: str) -> Vec<str> {
    let parts: Vec<str> = []
    let from: u64 = 0
    let at: u64 = 0
    for c in s.chars() {
        at += baCharWidth(c)
        if baWhitespace(c) {
            parts.push((s[from..at]).clone())
            from = at
        }
    }
    if from < at {
        parts.push((s[from..at]).clone())
    }
    parts
}";

const CHAR_FROM_U32: &str = "fn baCharFromU32(c: u32) -> Option<u32> {
    if c > 0x10ffff || (c >= 0xd800 && c <= 0xdfff) { return .None }
    .Some(c)
}";

// A char has no word context. Use the scalar mappings directly, including
// lowercase sigma, without applying str's contextual final-sigma rule.
const CASE_MAPPING: &str = "fn baCaseMapping(c: u32, upper: bool) -> [u32; 3] {
    if upper {
        let i = baFindKey(BA_UP_KEYS, c)
        if i >= 0 {
            let at = i.to_u64()
            return [BA_UP_V0[at], BA_UP_V1[at], BA_UP_V2[at]]
        }
    } else {
        let i = baFindKey(BA_LO_KEYS, c)
        if i >= 0 {
            let at = i.to_u64()
            return [BA_LO_V0[at], BA_LO_V1[at], BA_LO_V2[at]]
        }
    }
    [c, 0, 0]
}";

// Only the second and third table slots use zero as a sentinel. U+0000
// maps to itself and must be returned on the first read.
const CASE_CURSOR: &str = "fn baReadCase(scalars: [u32; 3], mut at: u64) -> Option<u32> {
    if at == 3 { return .None }
    let c = scalars[at]
    if at != 0 && c == 0 { return .None }
    at += 1
    .Some(c)
}";

// The offset starts at zero and only advances by a complete scalar width.
// Peeking (including at EOF) leaves the same scalar available to next().
const CHAR_CURSOR: &str =
    "fn baReadChar(s: str, mut at: u64, advance: bool) -> Option<(u64, u32)> {
    let start: u64 = at
    for c in s[start..].chars() {
        let scalar: u32 = c
        if advance { at += baCharWidth(scalar) }
        return .Some((start, scalar))
    }
    .None
}";

const MATCH_CHARS: &str = "fn baMatchChars(s: str, set: [u32]) -> Vec<(u64, str)> {
    let found: Vec<(u64, str)> = []
    let at: u64 = 0
    for c in s.chars() {
        let next: u64 = at + baCharWidth(c)
        for wanted in set {
            if c == wanted {
                found.push((at, (s[at..next]).clone()))
                break
            }
        }
        at = next
    }
    found
}";

const REPLACE_CHARS: &str = "fn baReplaceChars(s: str, set: [u32], to: str, limit: u64) -> str {
    let out: str = \"\"
    let remaining = limit
    for c in s.chars() {
        if remaining > 0 && baCharIn(set, c) {
            std.text.push(mut out, to)
            remaining -= 1
        } else {
            std.text.push_scalar(mut out, c)
        }
    }
    out
}";

const REPLACE: &str = "fn baReplace(s: str, from: str, to: str, limit: u64) -> str {
    let out: str = \"\"
    let at: u64 = 0
    let remaining = limit
    if from.len() == 0 {
        for c in s.chars() {
            if remaining > 0 {
                std.text.push(mut out, to)
                remaining -= 1
            }
            std.text.push_scalar(mut out, c)
        }
        if remaining > 0 { std.text.push(mut out, to) }
        return out
    }
    while remaining > 0 && at <= s.len() {
        let next: u64 = match (try s.find_from(from, at)) { .Ok(i) => i, .Err(_) => break }
        std.text.push(mut out, s[at..next])
        std.text.push(mut out, to)
        at = next + from.len()
        remaining -= 1
    }
    std.text.push(mut out, s[at..])
    out
}";

const STRIP_PREFIX: &str = "fn baStripPrefix(s: str, by: str) -> Option<str> {
    if s.starts_with(by) { .Some((s[by.len()..]).clone()) } else { .None }
}";

const EDGE_BY: &str = "fn baEdgeBy(s: str, last: bool, by: u32 -> bool) -> bool {
    if s.len() == 0 { return false }
    let at: u64 = if last { std.text.floor_char_boundary(s, s.len() - 1) } else { 0 }
    by(std.text.scalar_at(s, at))
}";

const STRIP_PREFIX_CHARS: &str = "fn baStripPrefixChars(s: str, set: [u32]) -> Option<str> {
    if s.len() == 0 { return .None }
    let c = std.text.scalar_at(s, 0)
    if baCharIn(set, c) { .Some((s[baCharWidth(c)..]).clone()) } else { .None }
}";

const STRIP_SUFFIX: &str = "fn baStripSuffix(s: str, by: str) -> Option<str> {
    if s.ends_with(by) { .Some((s[0..s.len() - by.len()]).clone()) } else { .None }
}";

const STRIP_SUFFIX_CHARS: &str = "fn baStripSuffixChars(s: str, set: [u32]) -> Option<str> {
    if s.len() == 0 { return .None }
    let at = std.text.floor_char_boundary(s, s.len() - 1)
    if baCharIn(set, std.text.scalar_at(s, at)) { .Some((s[0..at]).clone()) } else { .None }
}";

// Rust matches the empty string at every UTF-8 boundary, including the end.
// Blood's text.count returns zero for that pattern.
const COUNT_MATCHES: &str = "fn baCountMatches(s: str, by: str) -> u64 {
    if by.len() == 0 { std.text.char_count(s) + 1 } else { std.text.count(s, by) }
}";

const COUNT_MATCHES_CHARS: &str = "fn baCountMatchesChars(s: str, set: [u32]) -> u64 {
    let n: u64 = 0
    for c in s.chars() {
        if baCharIn(set, c) { n += 1 }
    }
    n
}";

const FIND_BY: &str = "fn baFindBy(s: str, by: u32 -> bool) -> Option<u64> {
    let at: u64 = 0
    for c in s.chars() {
        if by(c) { return .Some(at) }
        at += baCharWidth(c)
    }
    .None
}";

const RFIND_CHARS: &str = "fn baRfindChars(s: str, set: [u32]) -> Option<u64> {
    let at = s.len()
    while at > 0 {
        at = std.text.floor_char_boundary(s, at - 1)
        if baCharIn(set, std.text.scalar_at(s, at)) { return .Some(at) }
    }
    .None
}";

const SPLIT_OWNED: &str = "fn baSplitOwned(s: str, by: str) -> Vec<str> {
    let fields: Vec<str> = []
    let parts = baSplit(s, by)
    for part in parts {
        fields.push(move part[0..].clone())
    }
    fields
}";

const SPLIT: &str = "fn baSplit(s: str, by: str) -> Vec<view str> {
    let parts: Vec<view str> = []
    if by.len() == 0 {
        parts.push(move s[0..0])
        let at: u64 = 0
        let bytes: [u8] = s
        while at < s.len() {
            let width: u64 = if bytes[at] < 128 { 1 } else if bytes[at] < 224 { 2 } else if bytes[at] < 240 { 3 } else { 4 }
            parts.push(move s[at..at + width])
            at += width
        }
        parts.push(move s[s.len()..])
        return parts
    }
    let at: u64 = 0
    while at <= s.len() {
        let next: u64 = match (try s.find_from(by, at)) { .Ok(i) => i, .Err(_) => break }
        parts.push(move s[at..next])
        at = next + by.len()
    }
    parts.push(move s[at..])
    parts
}";

// Blood accepts UTF-8 text as a read-only byte slice. Its high bit is set
// exactly on the bytes belonging to non-ASCII scalars.
const LOSSY_TEXT: &str = "fn baLossyText(bytes: [u8]) -> BaCowStr {
    match (try std.text.from_utf8_slice(bytes)) {
        .Ok(text) => BaCowStr.Borrowed { field0: text.clone() },
        .Err(_) => BaCowStr.Owned { field0: std.text.from_utf8_lossy(bytes) },
    }
}";

const IS_ASCII: &str = "fn baIsAscii(bytes: [u8]) -> bool {
    for b in bytes {
        if b > 127 { return false }
    }
    true
}";

// UTF-8 error positions follow the byte-oriented validation in core::str:
// an invalid leading byte or invalid first continuation has length 1, a bad
// second continuation length 2 and a bad third length 3. Ending inside an
// otherwise possible sequence is reported with the 255 sentinel for None.
const UTF8_ERROR_INFO: &str = r#"fn baUtf8ErrorInfo(bytes: [u8]) -> [u64; 3] {
    let at: u64 = 0
    while at < bytes.len() {
        let start: u64 = at
        let first: u8 = bytes[at]
        if first < 128 {
            at += 1
            continue
        }
        if first < 194 || first > 244 {
            return [1, start, 1]
        }
        let width: u64 = if first < 224 { 2 } else if first < 240 { 3 } else { 4 }
        if at + 1 >= bytes.len() {
            return [1, start, 255]
        }
        let second: u8 = bytes[at + 1]
        let continuation: bool = second >= 128 && second < 192
        let second_valid: bool = if width == 2 {
            continuation
        } else if width == 3 {
            if first == 224 {
                second >= 160 && second < 192
            } else if first == 237 {
                second >= 128 && second < 160
            } else {
                continuation
            }
        } else {
            if first == 240 {
                second >= 144 && second < 192
            } else if first == 244 {
                second >= 128 && second < 144
            } else {
                continuation
            }
        }
        if !second_valid {
            return [1, start, 1]
        }
        if width == 2 {
            at += 2
            continue
        }
        if at + 2 >= bytes.len() {
            return [1, start, 255]
        }
        let third: u8 = bytes[at + 2]
        if third < 128 || third >= 192 {
            return [1, start, 2]
        }
        if width == 3 {
            at += 3
            continue
        }
        if at + 3 >= bytes.len() {
            return [1, start, 255]
        }
        let fourth: u8 = bytes[at + 3]
        if fourth < 128 || fourth >= 192 {
            return [1, start, 3]
        }
        at += 4
    }
    [0, 0, 255]
}"#;

// Byte slices may contain invalid UTF-8. Fold only uppercase ASCII letters.
const EQ_ASCII_BYTES: &str = "fn baEqAsciiBytes(a: [u8], b: [u8]) -> bool {
    if a.len() != b.len() { return false }
    let i: u64 = 0
    while i < a.len() {
        let x: u8 = a[i]
        let y: u8 = b[i]
        let left: u8 = if x >= 65 && x <= 90 { x + 32 } else { x }
        let right: u8 = if y >= 65 && y <= 90 { y + 32 } else { y }
        if left != right { return false }
        i += 1
    }
    true
}";

const ASCII_CASE: &str = "fn baAsciiCase(s: str, upper: bool) -> str {
    let out: str = \"\"
    for c in s.chars() {
        let next: u32 = if upper && c >= 97 && c <= 122 { c - 32 } else if !upper && c >= 65 && c <= 90 { c + 32 } else { c }
        std.text.push_scalar(mut out, next)
    }
    out
}";

const UTF16: &str = "fn baUtf16(s: str) -> Vec<u16> {
    let units: Vec<u16> = []
    for c in s.chars() {
        if c < 65536 {
            units.push(c.to_u16())
        } else {
            units.push((55296 + ((c - 65536) >> 10)).to_u16())
            units.push((56320 + ((c - 65536) & 1023)).to_u16())
        }
    }
    units
}";

// A high surrogate consumes the next code unit only if it forms a pair.
// An unpaired unit yields exactly one replacement character.
const LOSSY_UTF16: &str = r#"fn baLossyUtf16(units: [u16]) -> str {
    let out: str = ""
    let at: u64 = 0
    while at < units.len() {
        let first = units[at].to_u32()
        at += 1
        let scalar = first
        if first >= 0xd800 && first <= 0xdfff {
            scalar = 0xfffd
            if first < 0xdc00 && at < units.len() {
                let second = units[at].to_u32()
                if second >= 0xdc00 && second <= 0xdfff {
                    scalar = 0x10000 + (first - 0xd800) * 1024 + (second - 0xdc00)
                    at += 1
                }
            }
        }
        std.text.push_char(mut out, std.text.Char(scalar))
    }
    out
}"#;

const POP_CHAR: &str = "fn baPopChar(mut text: str) -> Option<u32> {
    if text.len() == 0 { return .None }
    let at = std.text.floor_char_boundary(text, text.len() - 1)
    let scalar = std.text.scalar_at(text, at)
    text = (text[0..at]).clone()
    .Some(scalar)
}";

const LINES: &str = "fn baLines(s: str) -> Vec<str> {
    let lines: Vec<str> = []
    let bytes: [u8] = s
    let start: u64 = 0
    while start < s.len() {
        let at: u64 = start
        while at < s.len() && bytes[at] != 10u8 {
            at += 1
        }
        if at == s.len() {
            lines.push((s[start..]).clone())
            start = s.len()
        } else {
            let end: u64 = if at > start && bytes[at - 1] == 13u8 { at - 1 } else { at }
            lines.push((s[start..end]).clone())
            start = at + 1
        }
    }
    lines
}";

const BYTE_CURSOR: &str = "fn baReadByte(text: str, mut at: u64) -> Option<u8> {
    let bytes: [u8] = text
    if at == bytes.len() { return .None }
    let byte: u8 = bytes[at]
    at += 1
    .Some(byte)
}";

const UTF16_CURSOR: &str = "fn baReadUtf16(units: [u16], mut at: u64) -> Option<u16> {
    if at == units.len() { return .None }
    let unit: u16 = units[at]
    at += 1
    .Some(unit)
}";

// A bridge passes the bytes it read, or None after an I/O error.
const READ_TEXT: &str =
    "fn baReadText(source: Option<Vec<u8>>, limit: u64, mut text: str) -> Option<u64> {
    match source {
        .Some(bytes) => {
            let end: u64 = if bytes.len() < limit { bytes.len() } else { limit }
            match (try std.text.from_utf8_slice(bytes[0..end])) {
                .Ok(read) => {
                    std.text.push(mut text, read)
                    .Some(end)
                }
                .Err(_) => .None
            }
        }
        .None => .None
    }
}";

// Reverse each half, then reverse the whole sequence. Swaps never clone T.
const ROTATE: &str = "fn baRotate<T>(mut values: [T], shift: u64, right: bool) {
    let len = values.len()
    assert shift <= len
    if shift == 0 || shift == len { return }
    let cut = if right { len - shift } else { shift }
    for i in 0..(cut / 2) { values.swap(i, cut - 1 - i) }
    for i in 0..((len - cut) / 2) { values.swap(cut + i, len - 1 - i) }
    for i in 0..(len / 2) { values.swap(i, len - 1 - i) }
}";

// order[dst] is the original source index. Follow each cycle, marking
// visited slots as fixed points. The last slot already holds the start value.
const APPLY_ORDER: &str = "fn baApplyOrder<T>(mut values: [T], mut order: [u64]) {
    for start in 0..order.len() {
        let at = start
        while order[at] != start {
            let next = order[at]
            order[at] = at
            values.swap(at, next)
            at = next
        }
        order[at] = at
    }
}";

// Stable merge order. Equal keys keep their original positions.
const STABLE_ORDER: &str =
    "fn baStableOrder<T: Copy + Ord + Eq>(some: [bool], keys: [T]) -> Vec<u64> {
    let order: Vec<u64> = []
    for i in 0..keys.len() {
        order.push(i)
    }
    let width: u64 = 1
    while width < order.len() {
        let next: Vec<u64> = []
        let from: u64 = 0
        while from < order.len() {
            let left: u64 = from
            let mid: u64 = if from + width < order.len() { from + width } else { order.len() }
            let right: u64 = mid
            let end: u64 = if mid + width < order.len() { mid + width } else { order.len() }
            while left < mid || right < end {
                let take: bool = if left == mid {
                    true
                } else if right == end {
                    false
                } else {
                    let a: u64 = order[left]
                    let b: u64 = order[right]
                    if some[a] != some[b] { some[a] } else { some[a] && keys[b] < keys[a] }
                }
                if take {
                    next.push(order[right])
                    right += 1
                } else {
                    next.push(order[left])
                    left += 1
                }
            }
            from = end
        }
        order = next
        width = width * 2
    }
    order
}";


// Stable merge order for text keys. Blood str is heap-owned rather than Copy,
// but comparisons only read the immutable bytes; the permutation is the same
// stable order as the scalar helper.
const STABLE_ORDER_STR: &str =
    "fn baStableOrderStr(some: [bool], keys: [str]) -> Vec<u64> {
    let order: Vec<u64> = []
    for i in 0..keys.len() {
        order.push(i)
    }
    let width: u64 = 1
    while width < order.len() {
        let next: Vec<u64> = []
        let from: u64 = 0
        while from < order.len() {
            let left: u64 = from
            let mid: u64 = if from + width < order.len() { from + width } else { order.len() }
            let right: u64 = mid
            let end: u64 = if mid + width < order.len() { mid + width } else { order.len() }
            while left < mid || right < end {
                let take: bool = if left == mid {
                    true
                } else if right == end {
                    false
                } else {
                    let a: u64 = order[left]
                    let b: u64 = order[right]
                    if some[a] != some[b] { some[a] } else { some[a] && keys[b] < keys[a] }
                }
                if take {
                    next.push(order[right])
                    right += 1
                } else {
                    next.push(order[left])
                    left += 1
                }
            }
            from = end
        }
        order = next
        width = width * 2
    }
    order
}";

// Rust Debug text uses the Unicode printable table of the pinned toolchain.
// Quotes and the reverse solidus are printable scalar values even though the
// debug escaper always writes them in escaped form.
fn debug_printable(c: char) -> bool {
    matches!(c, '\'' | '"' | '\\') || c.escape_debug().eq(std::iter::once(c))
}

const DEBUG_HEX: &str = "fn baFmtDebugHex(mut buf: str, v: u64) {
    if v >= 16 {
        baFmtDebugHex(mut buf, v / 16)
    }
    let d = v % 16
    if d < 10 {
        std.text.push_char(mut buf, std.text.Char((48 + d).to_u32()))
    } else {
        std.text.push_char(mut buf, std.text.Char((87 + d).to_u32()))
    }
}";

// Debug quotes strings and paths with double quotes and chars with single
// quotes. char::escape_debug escapes both without adding a delimiter.
const DEBUG_PUSH: &str = r#"fn baPushDebugScalar(mut out: str, c: u32, double_quote: bool, single_quote: bool) {
    if c == 0 {
        out.push("\\0")
    } else if c == 9 {
        out.push("\\t")
    } else if c == 10 {
        out.push("\\n")
    } else if c == 13 {
        out.push("\\r")
    } else if c == 92 {
        out.push("\\\\")
    } else if double_quote && c == 34 {
        out.push("\\\"")
    } else if single_quote && c == 39 {
        out.push("\\'")
    } else if baCharDebugPrintable(c) {
        std.text.push_char(mut out, std.text.Char(c))
    } else {
        out.push("\\u{")
        baFmtDebugHex(mut out, c.to_u64())
        out.push("}")
    }
}"#;

const DEBUG_SCALAR: &str = r#"fn baCharEscapeDebug(c: u32) -> str {
    let out: str = ""
    baPushDebugScalar(mut out, c, true, true)
    out
}"#;

// Rust escape_default uses short escapes only for tabs, newlines,
// carriage returns, both quotes and backslashes. NUL uses Unicode syntax.
const ESCAPE_DEFAULT: &str = r#"fn baCharEscapeDefault(c: u32) -> str {
    let out: str = ""
    if c == 9 { out.push("\\t") }
    else if c == 10 { out.push("\\n") }
    else if c == 13 { out.push("\\r") }
    else if c >= 32 && c <= 126 {
        if c == 92 || c == 34 || c == 39 { out.push("\\") }
        std.text.push_char(mut out, std.text.Char(c))
    } else {
        out.push("\\u{")
        baFmtDebugHex(mut out, c.to_u64())
        out.push("}")
    }
    out
}"#;

const DEBUG_TEXT: &str = r#"fn baFmtDebugText(s: str, string: bool) -> str {
    let quote: str = if string { "\"" } else { "'" }
    let out: str = quote.clone()
    for c in s.chars() {
        baPushDebugScalar(mut out, c, string, !string)
    }
    out.push(quote)
    out
}"#;

// On Unix, OsStr Debug escapes each invalid byte separately as \xNN.
const DEBUG_UNIX_PATH: &str = r#"fn baFmtDebugUnixPath(bytes: [u8]) -> str {
    let out: str = "\""
    let digits: [u32; 16] = [48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 65, 66, 67, 68, 69, 70]
    let i: u64 = 0
    while i < bytes.len() {
        match (try std.bytes.decode_utf8_at(bytes, i)) {
            .Ok(decoded) => {
                baPushDebugScalar(mut out, decoded.c, true, false)
                i += decoded.len
            },
            .Err(_) => {
                let byte = bytes[i].to_u64()
                out.push("\\x")
                std.text.push_char(mut out, std.text.Char(digits[byte / 16]))
                std.text.push_char(mut out, std.text.Char(digits[byte % 16]))
                i += 1
            },
        }
    }
    out.push("\"")
    out
}"#;

// Unicode properties come from the pinned toolchain's own tables.
pub fn char_predicate(name: &str) -> Option<(&'static str, fn(char) -> bool)> {
    Some(match name {
        "is_alphabetic" => ("baCharAlphabetic", char::is_alphabetic),
        "is_alphanumeric" => ("baCharAlphanumeric", char::is_alphanumeric),
        "is_numeric" => ("baCharNumeric", char::is_numeric),
        "is_lowercase" => ("baCharLowercase", char::is_lowercase),
        "is_uppercase" => ("baCharUppercase", char::is_uppercase),
        "is_whitespace" => ("baCharWhitespace", char::is_whitespace),
        "is_control" => ("baCharControl", char::is_control),
        _ => return None,
    })
}

fn char_table(name: &str, predicate: fn(char) -> bool) -> String {
    let mut bounds = Vec::new();
    let mut inside = false;
    for code in 0..=0x110000 {
        let now = char::from_u32(code).is_some_and(predicate);
        if now != inside {
            bounds.push(code.to_string());
            inside = now;
        }
    }
    // An odd number of bounds at or below c means c is inside an interval.
    format!(
        "fn {name}(c: u32) -> bool {{
    let bounds: [u32; {}] = [{}]
    let low: u64 = 0
    let high: u64 = {}
    while low < high {{
        let mid: u64 = (low + high) / 2
        if bounds[mid] <= c {{ low = mid + 1 }} else {{ high = mid }}
    }}
    low % 2 == 1
}}",
        bounds.len(),
        bounds.join(", "),
        bounds.len()
    )
}

// Read exactly the two normal tables from the verified rand_distr release.
// Cache once so proof and emission cannot observe different table contents.
pub fn std_gaussian() -> Option<&'static String> {
    static SOURCE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    SOURCE.get_or_init(|| {
        let path = std::path::PathBuf::from(std::env::var_os("BA_VERIFIED_RAND_DISTR")?);
        let tables = std::fs::read_to_string(path.with_file_name("ziggurat_tables.rs")).ok()?;
        let mut source = include_str!("helpers/std_normal.blood").to_string();
        for table in ["ZIG_NORM_X", "ZIG_NORM_F"] {
            let (_, rest) = tables.split_once(&format!("pub static {table}: [f64; 257] ="))?;
            let (values, _) = rest.split_once(';')?;
            let values = values.trim().strip_prefix('[')?.strip_suffix(']')?;
            let numbers = values.split(',').map(|x| x.trim().parse::<f64>().ok())
                .collect::<Option<Vec<_>>>()?;
            if numbers.len() != 257 || numbers.iter().any(|x| !x.is_finite()) {
                return None;
            }
            source = source.replace(&format!("BA_{table}"), &format!("[{values}]"));
        }
        Some(source)
    }).as_ref()
}

pub fn sources(name: &str) -> Vec<String> {
    if matches!(name, "baStdGaussian" | "baThreadGaussian") {
        let Some(template) = std_gaussian() else { return Vec::new() };
        // StandardNormal samples f64, even for f32. Round the z-score
        // before applying the caller's f32 shift and scale.
        let (prefix, pair, params, args, effect, needs, wrapper) = if name == "baThreadGaussian" {
            ("baThread", "baRandU64()", "", "", "needs { BaRandom }", "BaRandom, BaFfi", r#"
priv fn baThreadGaussian(dist: (f32, f32)) -> f32 needs { BaRandom, BaFfi } {
    dist.0 + dist.1 * baThreadZScore().to_f32()
}
"#)
        } else {
            ("baStd", "baStdPair(mut rng)", "mut rng: BaStdRng", "mut rng", "", "BaFfi", r#"
priv fn baStdGaussian(dist: (f64, f64), mut rng: BaStdRng) -> f64 needs { BaFfi } {
    dist.0 + dist.1 * baStdZScore(mut rng)
}
"#)
        };
        return vec![template.replace("BA_OPEN", &format!("{prefix}Open"))
            .replace("BA_ZSCORE", &format!("{prefix}ZScore"))
            .replace("BA_PAIR", pair)
            .replace("BA_PARAMS", params)
            .replace("BA_ARGS", args)
            .replace("BA_EFFECT", effect)
            .replace("BA_NEEDS", needs) + wrapper];
    }
    match name {
        "baUnixPathParts" => return vec![UNIX_PATH_PARTS.to_string()],
        "baWinPathParts" | "baWinPathCmp" | "baWinPathFileName" | "baWinPathExtension" => {
            return vec![WIN_PATH_HELPERS.to_string()];
        }
        "baAnyErrorDebug" => return vec![crate::lower::ANY_ERROR_DEBUG.to_string()],
        "baUnixPathCmp" => {
            return vec![UNIX_PATH_NEXT.to_string(), UNIX_PATH_RANK.to_string(), UNIX_PATH_CMP.to_string()];
        }
        "baUnixPathJoin" => return vec![UNIX_PATH_JOIN.to_string()],
        "baUnixPathFileName" => return vec![UNIX_PATH_FILE_NAME.to_string()],
        "baUnixPathExtension" => return vec![UNIX_PATH_EXTENSION.to_string()],
        "baJoinText" => return vec![join_text(name, "str", "parts[i]")],
        "baJoinCowText" => return vec![join_text(name, "BaCowStr", "baCowStrRead(parts[i])")],
        _ => {}
    }
    let debug = match name {
        "baFmtDebugText" => Some(DEBUG_TEXT),
        "baFmtDebugUnixPath" => Some(DEBUG_UNIX_PATH),
        "baCharEscapeDebug" => Some(DEBUG_SCALAR),
        _ => None,
    };
    if let Some(source) = debug {
        return vec![
            char_table("baCharDebugPrintable", debug_printable),
            DEBUG_HEX.to_string(),
            DEBUG_PUSH.to_string(),
            source.to_string(),
        ];
    }
    for predicate in [
        "is_alphabetic",
        "is_alphanumeric",
        "is_numeric",
        "is_lowercase",
        "is_uppercase",
        "is_whitespace",
        "is_control",
    ] {
        if let Some((helper, test)) = char_predicate(predicate)
            && helper == name
        {
            return vec![char_table(helper, test)];
        }
    }
    fixed(name)
        .iter()
        .map(|source| source.to_string())
        .collect()
}

fn fixed(name: &str) -> &'static [&'static str] {
    match name {
        "baWideMulU128" => &[WIDE_MUL_U128],
        "baWideMulI128" => &[WIDE_MUL_U128, WIDE_NEG128, WIDE_ABS_I128, WIDE_MUL_I128],
        "baWidePow128" => &[WIDE_MUL_U128, WIDE_NEG128, WIDE_ABS_I128, WIDE_MUL_I128, WIDE_POW128],
        "baSuccessor" => &[SUCCESSOR],
        "baOptionSlice" => &[OPTION_SLICE],
        "baSeqCursor" => &[SEQ_CURSOR],
        "baReplace" => &[REPLACE],
        "baReplaceChars" => &[CHAR_IN, REPLACE_CHARS],
        "baStripPrefix" => &[STRIP_PREFIX],
        "baStripPrefixChars" => &[CHAR_IN, CHAR_WIDTH, STRIP_PREFIX_CHARS],
        "baEdgeBy" => &[EDGE_BY],
        "baStripSuffix" => &[STRIP_SUFFIX],
        "baStripSuffixChars" => &[CHAR_IN, STRIP_SUFFIX_CHARS],
        "baFindBy" => &[CHAR_WIDTH, FIND_BY],
        "baCountMatches" => &[COUNT_MATCHES],
        "baCountMatchesChars" => &[CHAR_IN, COUNT_MATCHES_CHARS],
        "baRfindChars" => &[CHAR_IN, RFIND_CHARS],
        "baBigModpow" => &[BIGINT_REM, BIGINT_DIV, BIGINT_MODPOW],
        "baBigTrailingZeros" => &[BIGINT_REM, BIGINT_DIV, BIGINT_TRAILING_ZEROS],
        "baBigFromBytesLe" => &[BIGINT_FROM_BYTES_LE],
        "baBigToBytesLe" => &[BIGINT_REM, BIGINT_TO_BYTES_LE],
        "baBigSetBit" => &[BIGINT_SET_BIT],
        "baBigParseRadix" => &[BIGINT_PARSE_RADIX],
        "baBigParseBytesRadix" => &[BIGINT_PARSE_RADIX, BIGINT_PARSE_BYTES_RADIX],
        "baCharWidth" => &[CHAR_WIDTH],
        "baCharFromU32" => &[CHAR_FROM_U32],
        "baCaseMapping" => &[CASE_MAPPING],
        "baReadCase" => &[CASE_CURSOR],
        "baReadChar" => &[CHAR_WIDTH, CHAR_CURSOR],
        "baChunkMut" => &["priv fn baChunkMut<T>(mut source: [T]) -> [T] from { source } { source }"],
        "baTryArrayMut" => &["priv fn baTryArrayMut<T>(count: u64, mut source: [T]) -> [T] from { source } {
    assert source.len() == count
    source
}"],
        "baSplit" => &[SPLIT],
        "baSplitOwned" => &[SPLIT, SPLIT_OWNED],
        "baAsciiCase" => &[ASCII_CASE],
        "baIsAscii" => &[IS_ASCII],
        "baLossyText" => &[LOSSY_TEXT],
        "baUtf8ErrorInfo" => &[UTF8_ERROR_INFO],
        "baEqAsciiBytes" => &[EQ_ASCII_BYTES],
        "baUtf16" => &[UTF16],
        "baLossyUtf16" => &[LOSSY_UTF16],
        "baPopChar" => &[POP_CHAR],
        "baLines" => &[LINES],
        "baReadByte" => &[BYTE_CURSOR],
        "baReadUtf16" => &[UTF16_CURSOR],
        "baReadText" => &[READ_TEXT],
        "baStableOrder" => &[STABLE_ORDER],
        "baStableOrderStr" => &[STABLE_ORDER_STR],
        "baRotate" => &[ROTATE],
        "baVecLoan" => &["priv fn baVecLoan<T>(mut v: Vec<T>) -> [T] from { v } { v.view_of_mut() }"],
        "baApplyOrder" => &[APPLY_ORDER],
        "baTrim" => &[WHITESPACE, CHAR_WIDTH, TRIM_START, TRIM_END, TRIM],
        "baTrimBy" => &[CHAR_WIDTH, TRIM_BY],
        "baTrimText" => &[TRIM_TEXT],
        "baCharIn" => &[CHAR_IN],
        "baSplitWhitespace" => &[WHITESPACE, CHAR_WIDTH, SPLIT_WHITESPACE],
        "baSplitAfterWhitespace" => &[WHITESPACE, CHAR_WIDTH, SPLIT_AFTER_WHITESPACE],
        "baMatchChars" => &[CHAR_WIDTH, MATCH_CHARS],
        "baSplitOnce" => &[SPLIT_ONCE],
        "baSplitOnceBy" => &[CHAR_WIDTH, SPLIT_ONCE_BY],
        "baSplitBy" => &[CHAR_WIDTH, SPLIT_BY],
        "baParseSigned" => &[PARSE_SIGNED],
        "baParseF64" => &[PARSE_F64],
        "baCharEscapeDefault" => &[DEBUG_HEX, ESCAPE_DEFAULT],
        "baFmtFixed64" => &[include_str!("helpers/float_fixed.blood")],
        "baFmtFloat" => &[FMT_FLOAT_DIGITS, FMT_FLOAT],
        "baFmtFloat32" => &[FMT_FLOAT_DIGITS, FMT_FLOAT32],
        "baDecimal128" => &[WIDE_NEG128, DECIMAL_DIGITS, DECIMAL_128],
        "baFloatDecimal" | "baFloatFormat" => {
            &[WIDE_MUL_U128, include_str!("helpers/float_decimal.blood")]
        }
        "baStdSeed" => &[include_str!("helpers/std_rng.blood")],
        "baSipNew" => &[include_str!("helpers/sip_hash.blood")],
        "baParseF32" => &[PARSE_F32],
        "baParseUnsigned" => &[PARSE_UNSIGNED_RESULT, PARSE_UNSIGNED],
        "baParseUnsignedResult" => &[PARSE_UNSIGNED_RESULT],
        "baParseWide" => &[PARSE_WIDE],
        "baParseRadixSigned" => &[RADIX_DIGIT, PARSE_RADIX_SIGNED],
        "baParseIntKind" => &[RADIX_DIGIT, PARSE_INT_KIND],
        "baParseRadixUnsigned" => &[RADIX_DIGIT, PARSE_RADIX_UNSIGNED],
        _ => unreachable!("unknown helper {name}"),
    }
}
