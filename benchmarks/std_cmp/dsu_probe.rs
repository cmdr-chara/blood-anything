//! This module implements the Disjoint Set Union (DSU), also known as Union-Find,
//! which is an efficient data structure for keeping track of a set of elements
//! partitioned into disjoint (non-overlapping) subsets.

/// Represents a node in the Disjoint Set Union (DSU) structure  which
/// keep track of the parent-child relationships in the disjoint sets.
pub struct DSUNode {
    /// The index of the node's parent, or itself if it's the root.
    parent: usize,
    /// The size of the set rooted at this node, used for union by size.
    size: usize,
}

/// Disjoint Set Union (Union-Find) data structure, particularly useful for
/// managing dynamic connectivity problems such as determining
/// if two elements are in the same subset or merging two subsets.
pub struct DisjointSetUnion {
    /// List of DSU nodes where each element's parent and size are tracked.
    nodes: Vec<DSUNode>,
}

impl DisjointSetUnion {
    /// Initializes `n + 1` disjoint sets, each element is its own parent.
    ///
    /// # Parameters
    ///
    /// - `n`: The number of elements to manage (`0` to `n` inclusive).
    ///
    /// # Returns
    ///
    /// A new instance of `DisjointSetUnion` with `n + 1` independent sets.
    pub fn new(num_elements: usize) -> DisjointSetUnion {
        let mut nodes = Vec::with_capacity(num_elements + 1);
        for idx in 0..=num_elements {
            nodes.push(DSUNode {
                parent: idx,
                size: 1,
            });
        }

        Self { nodes }
    }

    /// Finds the representative (root) of the set containing `element` with path compression.
    ///
    /// Path compression ensures that future queries are faster by directly linking
    /// all nodes in the path to the root.
    ///
    /// # Parameters
    ///
    /// - `element`: The element whose set representative is being found.
    ///
    /// # Returns
    ///
    /// The root representative of the set containing `element`.
    pub fn find_set(&mut self, element: usize) -> usize {
        if element != self.nodes[element].parent {
            self.nodes[element].parent = self.find_set(self.nodes[element].parent);
        }
        self.nodes[element].parent
    }

    /// Merges the sets containing `first_elem` and `sec_elem` using union by size.
    ///
    /// The smaller set is always attached to the root of the larger set to ensure balanced trees.
    ///
    /// # Parameters
    ///
    /// - `first_elem`: The first element whose set is to be merged.
    /// - `sec_elem`: The second element whose set is to be merged.
    ///
    /// # Returns
    ///
    /// The root of the merged set, or `usize::MAX` if both elements are already in the same set.
    pub fn merge(&mut self, first_elem: usize, sec_elem: usize) -> usize {
        let mut first_root = self.find_set(first_elem);
        let mut sec_root = self.find_set(sec_elem);

        if first_root == sec_root {
            // Already in the same set, no merge required
            return usize::MAX;
        }

        // Union by size: attach the smaller tree under the larger tree
        if self.nodes[first_root].size < self.nodes[sec_root].size {
            std::mem::swap(&mut first_root, &mut sec_root);
        }

        self.nodes[sec_root].parent = first_root;
        self.nodes[first_root].size += self.nodes[sec_root].size;

        first_root
    }
}

pub fn dsu_check(seed: u64) -> u64 {
    let n = (seed % 6 + 4) as usize;
    let mut dsu = DisjointSetUnion::new(n);
    let mut x = seed | 1;
    let mut total = 0u64;
    for round in 0..(n * 2) {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let a = ((x >> 33) as usize) % (n + 1);
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let b = ((x >> 33) as usize) % (n + 1);
        let root = dsu.merge(a, b);
        total = total.wrapping_mul(31).wrapping_add(root as u64).wrapping_add(round as u64);
    }
    for i in 0..=n {
        total = total.wrapping_mul(31).wrapping_add(dsu.find_set(i) as u64);
    }
    total
}
