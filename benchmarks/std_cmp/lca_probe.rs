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

pub struct LowestCommonAncestorOnline {
    // Make members public to allow the user to fill them themself.
    pub parents_sparse_table: Vec<Vec<usize>>,
    pub height: Vec<usize>,
}

impl LowestCommonAncestorOnline {
    // Should be called once as:
    // fill_sparse_table(tree_root, 0, 0, adjacency_list)
    #[inline]
    fn get_parent(&self, v: usize, i: usize) -> usize {
        self.parents_sparse_table[v][i]
    }
    #[inline]
    fn num_parents(&self, v: usize) -> usize {
        self.parents_sparse_table[v].len()
    }
    pub fn new(num_vertices: usize) -> Self {
        let mut pars = vec![vec![0]; num_vertices + 1];
        pars[0].clear();
        LowestCommonAncestorOnline {
            parents_sparse_table: pars,
            height: vec![0; num_vertices + 1],
        }
    }
    pub fn fill_sparse_table(
        &mut self,
        vertex: usize,
        parent: usize,
        height: usize,
        adj: &[Vec<usize>],
    ) {
        self.parents_sparse_table[vertex][0] = parent;
        self.height[vertex] = height;
        let mut level = 1;
        let mut current_parent = parent;
        while self.num_parents(current_parent) >= level {
            current_parent = self.get_parent(current_parent, level - 1);
            level += 1;
            self.parents_sparse_table[vertex].push(current_parent);
        }
        for &child in adj[vertex].iter() {
            if child == parent {
                // It isn't a child!
                continue;
            }
            self.fill_sparse_table(child, vertex, height + 1, adj);
        }
    }

    pub fn get_ancestor(&self, mut v: usize, mut u: usize) -> usize {
        if self.height[v] < self.height[u] {
            std::mem::swap(&mut v, &mut u);
        }
        // Bring v up to so that it has the same height as u
        let height_diff = self.height[v] - self.height[u];
        for i in 0..63 {
            let bit = 1 << i;
            if bit > height_diff {
                break;
            }
            if height_diff & bit != 0 {
                v = self.get_parent(v, i);
            }
        }
        if u == v {
            return u;
        }
        // `self.num_parents` of u and v should be equal
        for i in (0..self.num_parents(v)).rev() {
            let nv = self.get_parent(v, i);
            let nu = self.get_parent(u, i);
            if nv != nu {
                u = nu;
                v = nv;
            }
        }
        self.get_parent(v, 0)
    }
}

#[derive(Clone, Copy)]
pub struct LCAQuery {
    other: usize,
    query_id: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueryAnswer {
    query_id: usize,
    answer: usize,
}

pub struct LowestCommonAncestorOffline {
    pub queries: Vec<Vec<LCAQuery>>,
    dsu: DisjointSetUnion,
    /*
    The LSB of dsu_parent[v] determines whether it was visited or not.
    The rest of the number determines the vertex that represents a
    particular set in DSU.
    */
    dsu_parent: Vec<u64>,
}

impl LowestCommonAncestorOffline {
    pub fn new(num_vertices: usize) -> Self {
        LowestCommonAncestorOffline {
            queries: vec![vec![]; num_vertices + 1],
            dsu: DisjointSetUnion::new(num_vertices),
            dsu_parent: vec![0; num_vertices + 1],
        }
    }
    pub fn add_query(&mut self, u: usize, v: usize, query_id: usize) {
        // We should add this query to both vertices, and it will be answered
        // the second time it is seen in DFS.
        self.queries[u].push(LCAQuery { other: v, query_id });
        if u == v {
            return;
        }
        self.queries[v].push(LCAQuery { other: u, query_id });
    }

    fn calculate_answers(
        &mut self,
        vertex: usize,
        parent: usize,
        adj: &[Vec<usize>],
        answers: &mut Vec<QueryAnswer>,
    ) {
        self.dsu_parent[vertex] = (vertex as u64) << 1;
        for &child in adj[vertex].iter() {
            if child == parent {
                continue;
            }
            self.calculate_answers(child, vertex, adj, answers);
            self.dsu.merge(child, vertex);
            let set = self.dsu.find_set(vertex);
            self.dsu_parent[set] = ((vertex as u64) << 1) | (self.dsu_parent[set] & 1);
        }
        self.dsu_parent[vertex] |= 0b1;
        for &query in self.queries[vertex].iter() {
            if self.dsu_parent[query.other] & 1 != 0 {
                // It has been visited
                answers.push(QueryAnswer {
                    query_id: query.query_id,
                    answer: (self.dsu_parent[self.dsu.find_set(query.other)] >> 1) as usize,
                });
            }
        }
    }
    pub fn answer_queries(&mut self, root: usize, adj: &[Vec<usize>]) -> Vec<QueryAnswer> {
        let mut answers = Vec::new();
        self.calculate_answers(root, 0, adj, &mut answers);
        answers
    }
}


fn build_tree(n: usize) -> Vec<Vec<usize>> {
    let mut tree: Vec<Vec<usize>> = vec![vec![]; n + 1];
    for i in 1..=(n >> 1) {
        let left_child = i << 1;
        if left_child > n {
            break;
        }
        tree[i].push(left_child);
        tree[left_child].push(i);
        let right_child = left_child + 1;
        if right_child <= n {
            tree[i].push(right_child);
            tree[right_child].push(i);
        }
    }
    tree
}

pub fn lca_online_check(seed: u64) -> u64 {
    let n = 63;
    let tree = build_tree(n);
    let mut online = LowestCommonAncestorOnline::new(n);
    online.fill_sparse_table(1, 0, 0, &tree);
    let mut x = seed | 1;
    let mut total = 0u64;
    for round in 0..12 {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let a = ((x >> 33) as usize) % n + 1;
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let b = ((x >> 33) as usize) % n + 1;
        let anc = online.get_ancestor(a, b);
        total = total.wrapping_mul(31).wrapping_add(anc as u64).wrapping_add(round as u64);
    }
    total
}

fn make_offline(num_vertices: usize) -> LowestCommonAncestorOffline {
    let mut queries = Vec::new();
    for _ in 0..=num_vertices {
        queries.push(Vec::new());
    }
    let mut dsu_parent = Vec::new();
    for _ in 0..=num_vertices {
        dsu_parent.push(0u64);
    }
    LowestCommonAncestorOffline {
        queries,
        dsu: DisjointSetUnion::new(num_vertices),
        dsu_parent,
    }
}

pub fn lca_offline_check(seed: u64) -> u64 {
    let n = 63;
    let tree = build_tree(n);
    let mut offline = make_offline(n);
    let mut x = seed | 1;
    let mut query_id = 0usize;
    let mut pairs = Vec::new();
    for _ in 0..12 {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let a = ((x >> 33) as usize) % n + 1;
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let b = ((x >> 33) as usize) % n + 1;
        offline.add_query(a, b, query_id);
        pairs.push((a, b));
        query_id += 1;
    }
    let mut answers = offline.answer_queries(1, &tree);
    let mut sorted: Vec<QueryAnswer> = Vec::new();
    for ans in answers {
        let mut pos = sorted.len();
        for (i, existing) in sorted.iter().enumerate() {
            if existing.query_id > ans.query_id && pos == sorted.len() {
                pos = i;
            }
        }
        let mut shifted = Vec::new();
        for (i, existing) in sorted.iter().enumerate() {
            if i < pos {
                shifted.push(*existing);
            }
        }
        shifted.push(ans);
        for (i, existing) in sorted.iter().enumerate() {
            if i >= pos {
                shifted.push(*existing);
            }
        }
        sorted = shifted;
    }
    let answers = sorted;
    let mut total = answers.len() as u64;
    for (i, ans) in answers.iter().enumerate() {
        total = total.wrapping_mul(31)
            .wrapping_add(ans.query_id as u64)
            .wrapping_add((ans.answer as u64) << 8)
            .wrapping_add(i as u64);
    }
    total
}
