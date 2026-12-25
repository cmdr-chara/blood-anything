// Verbatim extractions from cmdr-chara/Rust (pinned clone) for the 15 bodies
// unlocked by HashMap/HashSet support, with numeric wrappers for the harness.
use std::collections::{HashMap, HashSet};

// ---- src/string/boyer_moore_search.rs (verbatim) ----
fn build_bad_char_table(pat: &[char]) -> HashMap<char, isize> {
    let mut bad_char_table = HashMap::new();
    for (i, &ch) in pat.iter().enumerate() {
        bad_char_table.insert(ch, i as isize);
    }
    bad_char_table
}

fn calc_match_shift(
    shift: isize,
    pat_len: isize,
    text_len: isize,
    bad_char_table: &HashMap<char, isize>,
    text: &[char],
) -> isize {
    if shift + pat_len >= text_len {
        return 1;
    }
    let next_ch = text[(shift + pat_len) as usize];
    pat_len - bad_char_table.get(&next_ch).unwrap_or(&-1)
}

fn calc_mismatch_shift(
    mis_idx: isize,
    shift: isize,
    text: &[char],
    bad_char_table: &HashMap<char, isize>,
) -> isize {
    let mis_ch = text[(shift + mis_idx) as usize];
    let bad_char_shift = bad_char_table.get(&mis_ch).unwrap_or(&-1);
    std::cmp::max(1, mis_idx - bad_char_shift)
}

pub fn boyer_moore_search(text: &str, pat: &str) -> Vec<usize> {
    let mut positions = Vec::new();

    let text_len = text.len() as isize;
    let pat_len = pat.len() as isize;

    if text_len == 0 || pat_len == 0 || pat_len > text_len {
        return positions;
    }

    let pat: Vec<char> = pat.chars().collect();
    let text: Vec<char> = text.chars().collect();

    let bad_char_table = build_bad_char_table(&pat);

    let mut shift = 0;

    while shift <= text_len - pat_len {
        let mut j = pat_len - 1;

        while j >= 0 && pat[j as usize] == text[(shift + j) as usize] {
            j -= 1;
        }

        if j < 0 {
            positions.push(shift as usize);
            shift += calc_match_shift(shift, pat_len, text_len, &bad_char_table, &text);
        } else {
            shift += calc_mismatch_shift(j, shift, &text, &bad_char_table);
        }
    }

    positions
}

// ---- src/string/isomorphism.rs (verbatim) ----
pub fn is_isomorphic(s: &str, t: &str) -> bool {
    let s_chars: Vec<char> = s.chars().collect();
    let t_chars: Vec<char> = t.chars().collect();
    if s_chars.len() != t_chars.len() {
        return false;
    }
    let mut s_to_t_map = HashMap::new();
    let mut t_to_s_map = HashMap::new();
    for (s_char, t_char) in s_chars.into_iter().zip(t_chars) {
        if !check_mapping(&mut s_to_t_map, s_char, t_char)
            || !check_mapping(&mut t_to_s_map, t_char, s_char)
        {
            return false;
        }
    }
    true
}

fn check_mapping(map: &mut HashMap<char, char>, key: char, value: char) -> bool {
    match map.get(&key) {
        Some(&mapped_char) => mapped_char == value,
        None => {
            map.insert(key, value);
            true
        }
    }
}

// ---- src/general/two_sum.rs (verbatim) ----
pub fn two_sum(nums: Vec<i32>, target: i32) -> Option<(usize, usize)> {
    let mut distance_table: HashMap<i32, usize> = HashMap::new();

    for (i, current_value) in nums.iter().enumerate() {
        match distance_table.get(&(target - current_value)) {
            Some(j) => return Some((i, *j)),
            _ => distance_table.insert(*current_value, i),
        };
    }

    None
}

// ---- src/math/baby_step_giant_step.rs (verbatim; gcd verbatim from greatest_common_divisor.rs) ----
pub fn greatest_common_divisor_stein(mut a: u64, mut b: u64) -> u64 {
    if a == 0 {
        return b;
    }
    if b == 0 {
        return a;
    }

    let mut shift = 0;

    while ((a | b) & 1) == 0 {
        a >>= 1;
        b >>= 1;
        shift += 1;
    }

    while (a & 1) == 0 {
        a >>= 1;
    }

    while b != 0 {
        while (b & 1) == 0 {
            b >>= 1;
        }

        if a > b {
            std::mem::swap(&mut a, &mut b);
        }

        b -= a;
    }

    a << shift
}

pub fn baby_step_giant_step(a: usize, b: usize, n: usize) -> Option<usize> {
    if greatest_common_divisor_stein(a as u64, n as u64) != 1 {
        return None;
    }

    let mut h_map = HashMap::new();
    let m = (n as f64).sqrt().ceil() as usize;
    let mut step = 1;
    for i in 0..m {
        h_map.insert((step * b) % n, i);
        step = (step * a) % n;
    }
    let giant_step = step;
    for i in (m..=n).step_by(m) {
        if let Some(v) = h_map.get(&step) {
            return Some(i - v);
        }
        step = (step * giant_step) % n;
    }
    None
}

// ---- src/ciphers/trifid.rs encrypt_part (verbatim) ----
fn encrypt_part(message_part: &str, char_to_num: &HashMap<char, String>) -> String {
    let mut one = String::new();
    let mut two = String::new();
    let mut three = String::new();

    for ch in message_part.chars() {
        if let Some(trigram) = char_to_num.get(&ch) {
            let chars: Vec<char> = trigram.chars().collect();
            one.push(chars[0]);
            two.push(chars[1]);
            three.push(chars[2]);
        }
    }

    format!("{one}{two}{three}")
}

// ---- src/dynamic_programming/task_assignment.rs count_ways_until (verbatim) ----
fn count_ways_until(
    dp: &mut Vec<Vec<i64>>,
    task_map: &HashMap<usize, Vec<usize>>,
    final_mask: usize,
    total_tasks: usize,
    mask: usize,
    task_no: usize,
) -> i64 {
    if mask == final_mask {
        return 1;
    }

    if task_no > total_tasks {
        return 0;
    }

    if dp[mask][task_no] != -1 {
        return dp[mask][task_no];
    }

    let mut total_ways = count_ways_until(dp, task_map, final_mask, total_tasks, mask, task_no + 1);

    if let Some(people) = task_map.get(&task_no) {
        for &person in people {
            if mask & (1 << person) != 0 {
                continue;
            }

            total_ways += count_ways_until(
                dp,
                task_map,
                final_mask,
                total_tasks,
                mask | (1 << person),
                task_no + 1,
            );
        }
    }

    dp[mask][task_no] = total_ways;
    total_ways
}

// ---- src/graph/decremental_connectivity.rs connected (verbatim method body, scaffold struct) ----
struct DecrementalConnectivity {
    component: Vec<usize>,
}

impl DecrementalConnectivity {
    pub fn connected(&self, u: usize, v: usize) -> Option<bool> {
        match (self.component.get(u), self.component.get(v)) {
            (Some(a), Some(b)) => Some(a == b),
            _ => None,
        }
    }
}

// ---- src/data_structures/graph.rs constructors/accessors (verbatim, trait shape kept) ----
pub struct DirectedGraph {
    adjacency_table: HashMap<String, Vec<(String, i32)>>,
}

pub struct UndirectedGraph {
    adjacency_table: HashMap<String, Vec<(String, i32)>>,
}

pub trait Graph {
    fn new() -> Self;
    fn adjacency_table_mutable(&mut self) -> &mut HashMap<String, Vec<(String, i32)>>;
    fn adjacency_table(&self) -> &HashMap<String, Vec<(String, i32)>>;
}

impl Graph for DirectedGraph {
    fn new() -> DirectedGraph {
        DirectedGraph {
            adjacency_table: HashMap::new(),
        }
    }
    fn adjacency_table_mutable(&mut self) -> &mut HashMap<String, Vec<(String, i32)>> {
        &mut self.adjacency_table
    }
    fn adjacency_table(&self) -> &HashMap<String, Vec<(String, i32)>> {
        &self.adjacency_table
    }
}

impl Graph for UndirectedGraph {
    fn new() -> UndirectedGraph {
        UndirectedGraph {
            adjacency_table: HashMap::new(),
        }
    }
    fn adjacency_table_mutable(&mut self) -> &mut HashMap<String, Vec<(String, i32)>> {
        &mut self.adjacency_table
    }
    fn adjacency_table(&self) -> &HashMap<String, Vec<(String, i32)>> {
        &self.adjacency_table
    }
}

// ---- numeric wrappers (scaffolding outside compared bodies) ----
fn alpha(seed: u64) -> String {
    let rem = seed % 8;
    let mut out = String::new();
    if rem == 0 {
        out.push_str("ABCAB")
    }
    if rem == 1 {
        out.push_str("aaaa")
    }
    if rem == 2 {
        out.push_str("XYZXYZ")
    }
    if rem == 3 {
        out.push_str("PATTERN")
    }
    if rem == 4 {
        out.push_str("abab")
    }
    if rem == 6 {
        out.push_str("123456")
    }
    if rem == 7 {
        out.push_str("@#x")
    }
    out
}

pub fn boyer_probe(seed: u64) -> u64 {
    let mut text = alpha(seed);
    text.push_str(&alpha(seed / 3));
    text.push_str(&alpha(seed / 7));
    let pat = alpha(seed / 11);
    boyer_moore_search(&text, &pat).len() as u64
}

pub fn iso_probe(seed: u64) -> u64 {
    let words = ["egg", "add", "天苍苍", "野茫茫", "abc", "abb", "", "xy"];
    let s = words[(seed % 8) as usize];
    let t = words[((seed / 3) % 8) as usize];
    (is_isomorphic(s, t) as u64) * 2 + is_isomorphic(t, s) as u64
}

pub fn twosum_probe(seed: u64) -> u64 {
    let nums: Vec<i32> = (0..(seed % 9 + 2) as i32)
        .map(|i| (i * 7 + seed as i32) % 23 - 11)
        .collect();
    let target = (seed % 20) as i32 - 10;
    match two_sum(nums, target) {
        Some((i, j)) => (i * 100 + j + 1) as u64,
        None => 0,
    }
}

pub fn bsgs_probe(seed: u64) -> u64 {
    let a = (seed % 13 + 2) as usize;
    let b = (seed % 17 + 1) as usize;
    let n = (seed % 29 + 3) as usize;
    match baby_step_giant_step(a, b, n) {
        Some(v) => v as u64 + 1,
        None => 0,
    }
}

pub fn encrypt_part_probe(seed: u64) -> u64 {
    let mut m: HashMap<char, String> = HashMap::new();
    m.insert('a', "111".to_string());
    m.insert('b', "112".to_string());
    m.insert('c', "113".to_string());
    let msg = alpha(seed);
    encrypt_part(&msg, &m).len() as u64
}

pub fn count_ways_probe(seed: u64) -> u64 {
    let mut task_map: HashMap<usize, Vec<usize>> = HashMap::new();
    task_map.insert(1, vec![0, 1]);
    task_map.insert(2, vec![1, 2]);
    let total_tasks = 2;
    let people = 2 + (seed % 2) as usize;
    let mut dp = vec![vec![-1; total_tasks + 2]; 1 << people];
    count_ways_until(&mut dp, &task_map, (1 << people) - 1, total_tasks, 0, 1) as u64
}

pub fn connected_probe(seed: u64) -> u64 {
    let dc = DecrementalConnectivity {
        component: vec![0, 1, 1, 2],
    };
    let u = (seed % 6) as usize;
    let v = ((seed / 3) % 6) as usize;
    match dc.connected(u, v) {
        Some(true) => 10,
        Some(false) => 20,
        None => 30,
    }
}

pub fn graph_probe(seed: u64) -> u64 {
    let dg = DirectedGraph::new();
    let ug = UndirectedGraph::new();
    let mut total = dg.adjacency_table().len() as u64 + ug.adjacency_table().len() as u64;
    let mut dg2 = DirectedGraph::new();
    dg2.adjacency_table
        .insert("n".to_string(), vec![("m".to_string(), seed as i32 % 50)]);
    total += dg2.adjacency_table().len() as u64;
    total
}

pub fn hashset_probe(seed: u64) -> u64 {
    let mut s: HashSet<u64> = HashSet::new();
    for i in 0..seed % 7 + 1 {
        s.insert(i);
    }
    let had = s.remove(&(seed % 5));
    s.len() as u64 + if had { 100 } else { 0 }
}

// The index of a map receiver runs once, and a local function called new is
// not a container constructor.
mod local {
    use std::collections::HashMap;
    pub fn new() -> HashMap<u8, u32> {
        let mut m = HashMap::new();
        m.insert(1, 2);
        m
    }
}

pub fn hash_receiver_probe(n: u8) -> u32 {
    let mut maps: Vec<HashMap<u8, u32>> = vec![HashMap::new(), HashMap::new()];
    let mut i = 0usize;
    maps[{
        i += 1;
        i
    }]
    .insert(n, 1);
    i as u32 * 100 + maps[1].len() as u32 * 10 + local::new().len() as u32
}

// ---- src/compression/huffman_encoding.rs (verbatim) ----
enum HuffmanNode {
    Leaf {
        character: char,
        frequency: usize,
    },
    Internal {
        frequency: usize,
        left: Box<HuffmanNode>,
        right: Box<HuffmanNode>,
    },
}

fn generate_codes(node: &HuffmanNode, code: String, codes: &mut HashMap<char, String>) {
    match node {
        HuffmanNode::Leaf { character, .. } => {
            // Use "0" for single character case
            codes.insert(
                *character,
                if code.is_empty() {
                    "0".to_string()
                } else {
                    code
                },
            );
        }
        HuffmanNode::Internal { left, right, .. } => {
            generate_codes(left, format!("{code}0"), codes);
            generate_codes(right, format!("{code}1"), codes);
        }
    }
}

fn code_value(codes: &HashMap<char, String>, key: char) -> u32 {
    match codes.get(&key) {
        Some(code) => {
            let mut value = 1;
            for b in code.bytes() {
                value = value * 2 + (b - b'0') as u32;
            }
            value
        }
        None => 0,
    }
}

fn leaf(character: char) -> Box<HuffmanNode> {
    Box::new(HuffmanNode::Leaf {
        character,
        frequency: 1,
    })
}

pub fn huffman_codes_probe(n: u8) -> u32 {
    let mut codes = HashMap::new();
    let shared = if n % 2 == 0 { 'c' } else { 'a' };
    let inner = Box::new(HuffmanNode::Internal {
        frequency: 2,
        left: leaf('b'),
        right: leaf(shared),
    });
    let root = HuffmanNode::Internal {
        frequency: 3,
        left: leaf('a'),
        right: inner,
    };
    generate_codes(&root, String::new(), &mut codes);
    let mut single = HashMap::new();
    generate_codes(
        &HuffmanNode::Leaf {
            character: 'z',
            frequency: 1,
        },
        String::new(),
        &mut single,
    );
    code_value(&codes, 'a')
        + code_value(&codes, 'b') * 16
        + code_value(&codes, 'c') * 256
        + code_value(&single, 'z') * 4096
        + codes.len() as u32 * 65536
}

// ---- src/string/autocomplete_using_trie.rs (verbatim) ----
struct Trie(HashMap<char, Box<Trie>>);

impl Trie {
    fn new() -> Self {
        Trie(HashMap::new())
    }
}

pub struct Autocomplete {
    trie: Trie,
}

impl Autocomplete {
    fn new() -> Self {
        Self { trie: Trie::new() }
    }
}

impl Default for Autocomplete {
    fn default() -> Self {
        Self::new()
    }
}

pub fn trie_probe(n: u8) -> u32 {
    let a = Autocomplete::default();
    n as u32 + a.trie.0.len() as u32 + a.trie.0.contains_key(&'#') as u32
}
