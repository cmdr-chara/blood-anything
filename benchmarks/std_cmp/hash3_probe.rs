// Verbatim extractions for the bodies unlocked by hash indexing, copied/cloned
// and equality. Scaffolding declared in std_cmp.sh.
use std::collections::HashMap;

// ---- src/greedy/stable_matching.rs woman_prefers_new_man (verbatim) ----
fn woman_prefers_new_man(
    woman: &str,
    man1: &str,
    man2: &str,
    woman_ranks: &HashMap<String, HashMap<String, usize>>,
) -> bool {
    let ranks = &woman_ranks[woman];
    ranks[man1] < ranks[man2]
}

// ---- src/compression/huffman_encoding.rs enum + generate_codes (verbatim) ----
enum HuffmanNode {
    /// Leaf node containing a character and its frequency
    Leaf { character: char, frequency: usize },
    /// Internal node with combined frequency and left/right children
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

// ---- src/string/autocomplete_using_trie.rs constructors (verbatim) ----
#[derive(Debug)]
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

// ---- imageproc/src/union_find.rs trees (verbatim body) ----
// scaffold: same struct fields; root() mirrors the crate's observable behavior
// with safe indexing (get_unchecked on in-bounds indices is exact indexing,
// and the assert guards the rest).
pub struct DisjointSetForest {
    count: usize,
    parent: Vec<usize>,
    tree_size: Vec<usize>,
}

impl DisjointSetForest {
    pub fn root(&mut self, i: usize) -> usize {
        assert!(i < self.count);
        let mut j = i;
        loop {
            let p = self.parent[j];
            self.parent[j] = self.parent[p];
            if j == p {
                break;
            }
            j = p;
        }
        j
    }

    pub fn trees(&mut self) -> Vec<Vec<usize>> {
        use std::collections::HashMap;

        // Maps a tree root to the index of the set
        // containing its children
        let mut root_sets: HashMap<usize, usize> = HashMap::new();

        let mut sets: Vec<Vec<usize>> = vec![];
        for i in 0..self.count {
            let root = self.root(i);
            match root_sets.get(&root).cloned() {
                Some(set_idx) => {
                    sets[set_idx].push(i);
                }
                None => {
                    let idx = sets.len();
                    let set = vec![i];
                    sets.push(set);
                    root_sets.insert(root, idx);
                }
            }
        }
        sets
    }
}

// ---- numeric wrappers (scaffolding outside compared bodies) ----
pub fn woman_probe(seed: u64) -> u64 {
    let mut inner: HashMap<String, usize> = HashMap::new();
    inner.insert("a".to_string(), (seed % 3) as usize);
    inner.insert("b".to_string(), ((seed / 3) % 3) as usize);
    let mut ranks: HashMap<String, HashMap<String, usize>> = HashMap::new();
    ranks.insert("w".to_string(), inner);
    woman_prefers_new_man("w", "a", "b", &ranks) as u64
}

pub fn huffman_probe(seed: u64) -> u64 {
    let leaf_a = HuffmanNode::Leaf { character: 'x', frequency: 1 };
    let leaf_b = HuffmanNode::Leaf { character: 'y', frequency: 2 };
    let tree = HuffmanNode::Internal {
        frequency: 3,
        left: Box::new(leaf_a),
        right: Box::new(leaf_b),
    };
    let mut codes: HashMap<char, String> = HashMap::new();
    generate_codes(&tree, String::new(), &mut codes);
    let mut total = 0u64;
    if let Some(c) = codes.get(&'x') {
        total += c.len() as u64 * 10;
    }
    if let Some(c) = codes.get(&'y') {
        total += c.len() as u64;
    }
    if seed % 2 == 0 {
        let single = HuffmanNode::Leaf { character: 'z', frequency: 5 };
        let mut lone: HashMap<char, String> = HashMap::new();
        generate_codes(&single, String::new(), &mut lone);
        total += lone[&'z'].len() as u64 * 100;
    }
    total
}

pub fn trie_probe(seed: u64) -> u64 {
    let a = Autocomplete::new();
    let d = Autocomplete::default();
    let _ = seed;
    (a.trie.0.len() + d.trie.0.len()) as u64
}

pub fn trees_probe(seed: u64) -> u64 {
    let n = (seed % 4 + 2) as usize;
    let mut forest = DisjointSetForest {
        count: n,
        parent: (0..n).collect(),
        tree_size: vec![1usize; n],
    };
    // union 0 into 1 by hand (same write pattern as union())
    if n > 1 {
        forest.parent[0] = 1;
    }
    forest.trees().len() as u64
}
