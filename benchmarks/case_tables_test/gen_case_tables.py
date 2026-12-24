#!/usr/bin/env python3
"""Generate the Blood casing helper from the Unicode tables produced by the
pinned Rust toolchain (/tmp/up-table.txt, lo-table.txt, cased.txt, ignorable.txt)."""

def load_map(path):
    keys, v0, v1, v2 = [], [], [], []
    for line in open(path):
        line = line.strip()
        if not line: continue
        cp, seq = line.split('|')
        chars = [int(x, 16) for x in seq.split(',')]
        keys.append(int(cp, 16))
        v0.append(chars[0])
        v1.append(chars[1] if len(chars) > 1 else 0)
        v2.append(chars[2] if len(chars) > 2 else 0)
    return keys, v0, v1, v2

def load_ranges(path):
    starts, ends = [], []
    for line in open(path):
        line = line.strip()
        if not line: continue
        a, b = line.split(',')
        starts.append(int(a, 16)); ends.append(int(b, 16))
    return starts, ends

def arr(name, vals, per_line=20):
    n = len(vals)
    out = [f"const {name}: [u32; {n}] = ["]
    for i in range(0, n, per_line):
        out.append('    ' + ', '.join(str(v) for v in vals[i:i+per_line]) + ',')
    out.append(']')
    return '\n'.join(out)

up_keys, up_v0, up_v1, up_v2 = load_map('/tmp/up-table.txt')
lo_keys, lo_v0, lo_v1, lo_v2 = load_map('/tmp/lo-table.txt')
cased_s, cased_e = load_ranges('/tmp/cased.txt')
ign_s, ign_e = load_ranges('/tmp/ignorable.txt')

parts = []
for nm, vals in [('BA_UP_KEYS', up_keys), ('BA_UP_V0', up_v0), ('BA_UP_V1', up_v1), ('BA_UP_V2', up_v2),
                 ('BA_LO_KEYS', lo_keys), ('BA_LO_V0', lo_v0), ('BA_LO_V1', lo_v1), ('BA_LO_V2', lo_v2),
                 ('BA_CASED_S', cased_s), ('BA_CASED_E', cased_e),
                 ('BA_IGN_S', ign_s), ('BA_IGN_E', ign_e)]:
    parts.append(arr(nm, vals))

helpers = '''
fn baFindKey(keys: [u32], target: u32) -> i64 {
    let lo = 0i64
    let hi = keys.len().to_i64() - 1
    let result = -1i64
    while lo <= hi {
        let mid = (lo + hi) / 2
        let k = keys[mid.to_u64()]
        if k == target {
            result = mid
            break
        }
        if k < target { lo = mid + 1 } else { hi = mid - 1 }
    }
    result
}

fn baInRanges(starts: [u32], ends: [u32], target: u32) -> bool {
    let lo = 0i64
    let hi = starts.len().to_i64() - 1
    let found = false
    while lo <= hi {
        let mid = (lo + hi) / 2
        let s = starts[mid.to_u64()]
        if target < s {
            hi = mid - 1
        } else if target <= ends[mid.to_u64()] {
            found = true
            break
        } else {
            lo = mid + 1
        }
    }
    found
}

fn baCased(c: u32) -> bool {
    baInRanges(BA_CASED_S, BA_CASED_E, c)
}

fn baCaseIgnorable(c: u32) -> bool {
    baInRanges(BA_IGN_S, BA_IGN_E, c)
}

fn baPushChar(mut out: std.bytes.Bytes, c: u32) {
    if c < 128 {
        out.push_byte(c.to_u8())
    } else if c < 2048 {
        out.push_byte((192 + c / 64).to_u8())
        out.push_byte((128 + c % 64).to_u8())
    } else if c < 65536 {
        out.push_byte((224 + c / 4096).to_u8())
        out.push_byte((128 + (c / 64) % 64).to_u8())
        out.push_byte((128 + c % 64).to_u8())
    } else {
        out.push_byte((240 + c / 262144).to_u8())
        out.push_byte((128 + (c / 4096) % 64).to_u8())
        out.push_byte((128 + (c / 64) % 64).to_u8())
        out.push_byte((128 + c % 64).to_u8())
    }
}

fn baPushMapping(mut out: std.bytes.Bytes, keys: [u32], v0: [u32], v1: [u32], v2: [u32], c: u32) {
    let idx = baFindKey(keys, c)
    if idx >= 0 {
        let at = idx.to_u64()
        baPushChar(mut out, v0[at])
        if v1[at] != 0 { baPushChar(mut out, v1[at]) }
        if v2[at] != 0 { baPushChar(mut out, v2[at]) }
    } else {
        baPushChar(mut out, c)
    }
}

fn baSigmaScanBack(chars: Vec<u32>, before: u64) -> bool {
    // First non-case-ignorable character going backwards: is it cased?
    let i = before.to_i64() - 1
    let result = false
    while i >= 0 {
        let c = chars[i.to_u64()]
        if !baCaseIgnorable(c) {
            result = baCased(c)
            break
        }
        i = i - 1
    }
    result
}

fn baSigmaScanForward(chars: Vec<u32>, after: u64) -> bool {
    let i = after + 1
    let n = chars.len()
    let result = false
    while i < n {
        let c = chars[i]
        if !baCaseIgnorable(c) {
            result = baCased(c)
            break
        }
        i = i + 1
    }
    result
}

fn baCharsOf(s: str) -> Vec<u32> {
    let chars = Vec.new<u32>()
    for c in s.chars() {
        let n: u32 = c
        chars.push(n)
    }
    chars
}

fn baToUppercase(s: str) -> str {
    let chars = baCharsOf(s)
    let out = std.bytes.Bytes.new()
    for c in chars {
        baPushMapping(mut out, BA_UP_KEYS, BA_UP_V0, BA_UP_V1, BA_UP_V2, c)
    }
    out.to_str() ?? ""
}

fn baToLowercase(s: str) -> str {
    let chars = baCharsOf(s)
    let out = std.bytes.Bytes.new()
    let i = 0u64
    while i < chars.len() {
        let c = chars[i]
        if c == 931 {
            // Greek capital sigma: final sigma at end of word, per the
            // Unicode Final_Sigma context rule exactly as Rust std applies it.
            let before = baSigmaScanBack(chars, i)
            let after = baSigmaScanForward(chars, i)
            if before && !after {
                baPushChar(mut out, 962)
            } else {
                baPushChar(mut out, 963)
            }
        } else {
            baPushMapping(mut out, BA_LO_KEYS, BA_LO_V0, BA_LO_V1, BA_LO_V2, c)
        }
        i = i + 1
    }
    out.to_str() ?? ""
}
'''
text = '\n\n'.join(parts) + '\n' + helpers
open('/tmp/case_helpers.blood', 'w').write(text)
print('generated', len(text), 'bytes')
print('entries: up', len(up_keys), 'lo', len(lo_keys), 'cased ranges', len(cased_s), 'ignorable ranges', len(ign_s))
