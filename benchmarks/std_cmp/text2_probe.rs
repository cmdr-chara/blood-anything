// Verbatim extractions (see benchmarks/std_cmp.sh map): avl_tree.rs height/
// balance_factor/update_height + child verbatim, binary_search_tree.rs
// minimum/maximum verbatim, treap.rs priority verbatim, longest_common_
// subsequence.rs verbatim trio. Scaffold: generic type parameters instantiated
// at u64 with the same field layout; struct/enum shapes mirror the sources.

#[derive(Clone, Copy)]
enum Side {
    Left,
    Right,
}

impl std::ops::Not for Side {
    type Output = Side;
    fn not(self) -> Side {
        match self {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        }
    }
}

struct AvlNode {
    value: u64,
    height: usize,
    left: Option<Box<AvlNode>>,
    right: Option<Box<AvlNode>>,
}

impl AvlNode {
    /// Returns a reference to the left or right child.
    fn child(&self, side: Side) -> &Option<Box<AvlNode>> {
        match side {
            Side::Left => &self.left,
            Side::Right => &self.right,
        }
    }

    /// Returns the height of the left or right subtree.
    fn height(&self, side: Side) -> usize {
        self.child(side).as_ref().map_or(0, |n| n.height)
    }

    /// Returns the height difference between the left and right subtrees.
    fn balance_factor(&self) -> i8 {
        let (left, right) = (self.height(Side::Left), self.height(Side::Right));
        if left < right {
            (right - left) as i8
        } else {
            -((left - right) as i8)
        }
    }

    /// Recomputes the `height` field.
    fn update_height(&mut self) {
        self.height = 1 + std::cmp::max(self.height(Side::Left), self.height(Side::Right));
    }
}

struct BstNode {
    value: Option<u64>,
    left: Option<Box<BstNode>>,
    right: Option<Box<BstNode>>,
}

impl BstNode {
    /// Returns the smallest value in this tree
    pub fn minimum(&self) -> Option<&u64> {
        match &self.left {
            Some(node) => node.minimum(),
            None => self.value.as_ref(),
        }
    }

    /// Returns the largest value in this tree
    pub fn maximum(&self) -> Option<&u64> {
        match &self.right {
            Some(node) => node.maximum(),
            None => self.value.as_ref(),
        }
    }
}

struct TreapNode {
    key: u64,
    priority: usize,
    left: Option<Box<TreapNode>>,
    right: Option<Box<TreapNode>>,
}

impl TreapNode {
    fn child(&self, side: Side) -> &Option<Box<TreapNode>> {
        match side {
            Side::Left => &self.left,
            Side::Right => &self.right,
        }
    }

    fn priority(&self, side: Side) -> usize {
        self.child(side).as_ref().map_or(0, |n| n.priority)
    }
}

fn longest_common_subsequence_verbatim(first_seq: &str, second_seq: &str) -> String {
    let first_seq_chars = first_seq.chars().collect::<Vec<char>>();
    let second_seq_chars = second_seq.chars().collect::<Vec<char>>();

    let lcs_lengths = initialize_lcs_lengths(&first_seq_chars, &second_seq_chars);
    let lcs_chars = reconstruct_lcs(&first_seq_chars, &second_seq_chars, &lcs_lengths);

    lcs_chars.into_iter().collect()
}

fn initialize_lcs_lengths(first_seq_chars: &[char], second_seq_chars: &[char]) -> Vec<Vec<usize>> {
    let first_seq_len = first_seq_chars.len();
    let second_seq_len = second_seq_chars.len();

    let mut lcs_lengths = vec![vec![0; second_seq_len + 1]; first_seq_len + 1];

    // Populate the LCS lengths table
    (1..=first_seq_len).for_each(|i| {
        (1..=second_seq_len).for_each(|j| {
            lcs_lengths[i][j] = if first_seq_chars[i - 1] == second_seq_chars[j - 1] {
                lcs_lengths[i - 1][j - 1] + 1
            } else {
                lcs_lengths[i - 1][j].max(lcs_lengths[i][j - 1])
            };
        });
    });

    lcs_lengths
}

fn reconstruct_lcs(
    first_seq_chars: &[char],
    second_seq_chars: &[char],
    lcs_lengths: &[Vec<usize>],
) -> Vec<char> {
    let mut lcs_chars = Vec::new();
    let mut i = first_seq_chars.len();
    let mut j = second_seq_chars.len();
    while i > 0 && j > 0 {
        if first_seq_chars[i - 1] == second_seq_chars[j - 1] {
            lcs_chars.push(first_seq_chars[i - 1]);
            i -= 1;
            j -= 1;
        } else if lcs_lengths[i - 1][j] >= lcs_lengths[i][j - 1] {
            i -= 1;
        } else {
            j -= 1;
        }
    }

    lcs_chars.reverse();
    lcs_chars
}


pub fn avl_probe(seed: u64) -> u64 {
    let mut root = AvlNode { value: seed % 5, height: 1, left: None, right: None };
    if seed % 2 == 0 {
        root.left = Some(Box::new(AvlNode { value: 1, height: 1, left: None, right: None }));
    }
    if seed % 3 == 0 {
        root.right = Some(Box::new(AvlNode {
            value: 9, height: 2,
            left: Some(Box::new(AvlNode { value: 8, height: 1, left: None, right: None })),
            right: None,
        }));
    }
    root.update_height();
    let bf = root.balance_factor();
    (root.height as u64) * 100 + (bf as i64 + 10) as u64 * 7 % 50
}

pub fn bst_probe(seed: u64) -> u64 {
    let leaf = BstNode { value: Some(seed % 40), left: None, right: None };
    let root = if seed % 2 == 0 {
        BstNode { value: Some(seed % 40 + 100), left: Some(Box::new(leaf)), right: None }
    } else {
        BstNode { value: Some(seed % 40 + 100), left: None, right: Some(Box::new(leaf)) }
    };
    let lo = root.minimum().copied().unwrap_or(0);
    let hi = root.maximum().copied().unwrap_or(0);
    lo + hi
}

pub fn treap_probe(seed: u64) -> u64 {
    let node = TreapNode {
        key: seed % 7, priority: (seed % 11) as usize,
        left: if seed % 2 == 0 { Some(Box::new(TreapNode { key: 1, priority: 3, left: None, right: None })) } else { None },
        right: None,
    };
    (node.priority(Side::Left) + node.priority(Side::Right)) as u64
}

pub fn lcs_probe(seed: u64) -> u64 {
    let words = ["abcdef", "abc", "xabcdey", "héllo", ""];
    let a = words[(seed % 5) as usize];
    let b = words[((seed / 5) % 5) as usize];
    longest_common_subsequence_verbatim(a, b).len() as u64
}
