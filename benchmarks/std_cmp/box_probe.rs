// Verbatim owned-Box bodies from TheAlgorithms/Rust. Numeric wrappers build
// inputs and checksum every opened body; wrapper code is scaffolding.
// Generic recursive scaffolding is monomorphized to u32 because Blood 0.0.19
// cannot build concrete instances of generic recursive types. The compared
// function bodies themselves are verbatim.
mod compression {
    use std::cmp::Ordering;

    #[derive(Debug, Eq, PartialEq)]
    enum HuffmanNode {
        Leaf { character: char, frequency: usize },
        Internal {
            frequency: usize,
            left: Box<HuffmanNode>,
            right: Box<HuffmanNode>,
        },
    }

    impl HuffmanNode {
        fn frequency(&self) -> usize {
            match self {
                HuffmanNode::Leaf { frequency, .. } | HuffmanNode::Internal { frequency, .. } => {
                    *frequency
                }
            }
        }

        fn new_leaf(character: char, frequency: usize) -> Self {
            HuffmanNode::Leaf {
                character,
                frequency,
            }
        }

        fn new_internal(left: HuffmanNode, right: HuffmanNode) -> Self {
            let frequency = left.frequency() + right.frequency();
            HuffmanNode::Internal {
                frequency,
                left: Box::new(left),
                right: Box::new(right),
            }
        }
    }

    #[derive(Eq, PartialEq)]
    struct HeapNode(HuffmanNode);

    impl Ord for HeapNode {
        fn cmp(&self, other: &Self) -> Ordering {
            // Reverse ordering for min-heap
            other.0.frequency().cmp(&self.0.frequency())
        }
    }

    impl PartialOrd for HeapNode {
        fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
            Some(self.cmp(other))
        }
    }

    fn ordering_bit(ordering: Ordering) -> u64 {
        match ordering {
            Ordering::Less => 1,
            Ordering::Equal => 2,
            Ordering::Greater => 3,
        }
    }

    pub fn check(seed: u32) -> u64 {
        let leaf = HuffmanNode::new_leaf('a', seed as usize % 17 + 2);
        let other = HuffmanNode::new_leaf('b', seed as usize % 11 + 3);
        let leaf_frequency = leaf.frequency() as u64;
        let other_frequency = other.frequency() as u64;
        let internal = HuffmanNode::new_internal(leaf, other);
        let internal_frequency = internal.frequency() as u64;
        let low = HeapNode(HuffmanNode::new_leaf('x', 2));
        let high = HeapNode(HuffmanNode::new_leaf('y', 9));
        let low_again = HeapNode(HuffmanNode::new_leaf('z', 2));
        let cmp_bits = ordering_bit(low.cmp(&high))
            + 10 * ordering_bit(high.cmp(&low))
            + 100 * ordering_bit(low.cmp(&low_again));
        let partial_bits = match low.partial_cmp(&high) {
            Some(ordering) => ordering_bit(ordering),
            None => 0,
        };
        let shape = match &internal {
            HuffmanNode::Internal { left, right, .. } => {
                (left.frequency() + right.frequency()) as u64
            }
            HuffmanNode::Leaf { .. } => 0,
        };
        leaf_frequency
            + 10 * other_frequency
            + 100 * internal_frequency
            + 1_000 * cmp_bits
            + 10_000 * partial_bits
            + 100_000 * shape
    }
}

mod avl {
    use std::cmp::max;

    struct AVLNode {
        value: u32,
        height: usize,
        left: Option<Box<AVLNode>>,
        right: Option<Box<AVLNode>>,
    }

    pub struct AVLTree {
        root: Option<Box<AVLNode>>,
        length: usize,
    }

    #[derive(Clone, Copy)]
    enum Side {
        Left,
        Right,
    }

    impl AVLTree {
        pub fn new() -> AVLTree {
            AVLTree {
                root: None,
                length: 0,
            }
        }

        pub fn len(&self) -> usize {
            self.length
        }

        pub fn is_empty(&self) -> bool {
            self.length == 0
        }
    }

    impl AVLNode {
        fn child(&self, side: Side) -> &Option<Box<AVLNode>> {
            match side {
                Side::Left => &self.left,
                Side::Right => &self.right,
            }
        }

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
            self.height = 1 + max(self.height(Side::Left), self.height(Side::Right));
        }
    }

    impl Default for AVLTree {
        fn default() -> Self {
            Self::new()
        }
    }

    fn node(value: u32, height: usize) -> AVLNode {
        AVLNode {
            value,
            height,
            left: None,
            right: None,
        }
    }

    pub fn check(seed: u32) -> u64 {
        let new_tree: AVLTree = AVLTree::new();
        let default_tree: AVLTree = Default::default();
        let manual_tree: AVLTree = AVLTree {
            root: None,
            length: seed as usize % 19 + 1,
        };
        let mut root = node(seed % 23 + 5, 4);
        root.left = Some(Box::new(node(2, 2)));
        root.right = Some(Box::new(node(9, 3)));
        let left_value = match root.child(Side::Left) {
            Some(child) => child.value as u64,
            None => 0,
        };
        let right_height = match root.child(Side::Right) {
            Some(child) => child.height as u64,
            None => 0,
        };
        let measured_height = root.height(Side::Left) as u64 + 10 * root.height(Side::Right) as u64;
        let balance = (root.balance_factor() as i64 + 128) as u64;
        let mut unupdated = node(seed % 17 + 2, 1);
        unupdated.left = Some(Box::new(node(1, 2)));
        unupdated.right = Some(Box::new(node(3, 4)));
        unupdated.update_height();
        let updated = unupdated.height as u64;
        (new_tree.is_empty() as u64)
            + 10 * (new_tree.len() as u64)
            + 100 * (default_tree.is_empty() as u64)
            + 1_000 * (default_tree.len() as u64)
            + 10_000 * (manual_tree.len() as u64)
            + 100_000 * (manual_tree.is_empty() as u64)
            + 1_000_000 * left_value
            + 10_000_000 * right_height
            + 100_000_000 * measured_height
            + 1_000_000_000 * balance
            + 10_000_000_000 * updated
    }
}

mod binary_search {
    pub struct BinarySearchTree {
        value: Option<u32>,
        left: Option<Box<BinarySearchTree>>,
        right: Option<Box<BinarySearchTree>>,
    }

    impl Default for BinarySearchTree {
        fn default() -> Self {
            Self::new()
        }
    }

    impl BinarySearchTree {
        pub fn new() -> BinarySearchTree {
            BinarySearchTree {
                value: None,
                left: None,
                right: None,
            }
        }

        /// Returns the smallest value in this tree
        pub fn minimum(&self) -> Option<&u32> {
            match &self.left {
                Some(node) => node.minimum(),
                None => self.value.as_ref(),
            }
        }

        /// Returns the largest value in this tree
        pub fn maximum(&self) -> Option<&u32> {
            match &self.right {
                Some(node) => node.maximum(),
                None => self.value.as_ref(),
            }
        }
    }

    pub fn check(seed: u32) -> u64 {
        let new_tree: BinarySearchTree = BinarySearchTree::new();
        let default_tree: BinarySearchTree = Default::default();
        let mut tree: BinarySearchTree = BinarySearchTree::new();
        tree.value = Some(20 + seed % 5);
        tree.left = Some(Box::new(BinarySearchTree {
            value: Some(10),
            left: Some(Box::new(BinarySearchTree {
                value: Some(5),
                left: None,
                right: None,
            })),
            right: None,
        }));
        tree.right = Some(Box::new(BinarySearchTree {
            value: Some(30),
            left: None,
            right: Some(Box::new(BinarySearchTree {
                value: Some(35),
                left: None,
                right: None,
            })),
        }));
        let minimum = match tree.minimum() { Some(value) => *value, None => 999 } as u64;
        let maximum = match tree.maximum() { Some(value) => *value, None => 999 } as u64;
        let empty_extremes = (new_tree.minimum().is_none() as u64)
            + 10 * (new_tree.maximum().is_none() as u64);
        (new_tree.value.is_none() as u64)
            + 10 * (new_tree.left.is_none() as u64)
            + 100 * (new_tree.right.is_none() as u64)
            + 1_000 * (default_tree.value.is_none() as u64)
            + 10_000 * (default_tree.left.is_none() as u64)
            + 100_000 * (default_tree.right.is_none() as u64)
            + 1_000_000 * minimum
            + 10_000_000 * maximum
            + 100_000_000 * empty_extremes
    }
}

mod treap {
    struct TreapNode {
        value: u32,
        priority: usize,
        left: Option<Box<TreapNode>>,
        right: Option<Box<TreapNode>>,
    }

    pub struct Treap {
        root: Option<Box<TreapNode>>,
        length: usize,
    }

    #[derive(Clone, Copy)]
    enum Side {
        Left,
        Right,
    }

    impl Treap {
        pub fn new() -> Treap {
            Treap {
                root: None,
                length: 0,
            }
        }

        pub fn len(&self) -> usize {
            self.length
        }

        pub fn is_empty(&self) -> bool {
            self.length == 0
        }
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

    impl Default for Treap {
        fn default() -> Self {
            Self::new()
        }
    }

    fn node(value: u32, priority: usize) -> TreapNode {
        TreapNode {
            value,
            priority,
            left: None,
            right: None,
        }
    }

    pub fn check(seed: u32) -> u64 {
        let new_tree: Treap = Treap::new();
        let default_tree: Treap = Default::default();
        let manual_tree: Treap = Treap {
            root: None,
            length: seed as usize % 13 + 2,
        };
        let mut root = node(seed % 29 + 3, 7);
        root.left = Some(Box::new(node(4, 5)));
        root.right = Some(Box::new(node(8, 6)));
        let left_priority = match root.child(Side::Left) {
            Some(child) => child.priority as u64,
            None => 0,
        };
        let right_value = match root.child(Side::Right) {
            Some(child) => child.value as u64,
            None => 0,
        };
        let priorities = root.priority(Side::Left) as u64 + 10 * root.priority(Side::Right) as u64;
        (new_tree.is_empty() as u64)
            + 10 * (new_tree.len() as u64)
            + 100 * (default_tree.is_empty() as u64)
            + 1_000 * (default_tree.len() as u64)
            + 10_000 * (manual_tree.len() as u64)
            + 100_000 * (manual_tree.is_empty() as u64)
            + 1_000_000 * left_priority
            + 10_000_000 * right_value
            + 100_000_000 * priorities
    }
}

mod veb {
    pub struct VebTree {
        size: u32,
        child_size: u32,
        min: u32,
        max: u32,
        summary: Option<Box<VebTree>>,
        cluster: Vec<VebTree>,
    }

    impl VebTree {
        fn high(&self, value: u32) -> u32 {
            value / self.child_size
        }

        fn low(&self, value: u32) -> u32 {
            value % self.child_size
        }

        fn index(&self, cluster: u32, offset: u32) -> u32 {
            cluster * self.child_size + offset
        }

        pub fn min(&self) -> u32 {
            self.min
        }

        pub fn max(&self) -> u32 {
            self.max
        }

        pub fn iter(&self) -> VebTreeIter<'_> {
            VebTreeIter::new(self)
        }

        pub fn empty(&self) -> bool {
            self.min > self.max
        }

        pub fn search(&self, value: u32) -> bool {
            if self.empty() {
                return false;
            } else if value == self.min || value == self.max {
                return true;
            } else if value < self.min || value > self.max {
                return false;
            }
            self.cluster[self.high(value) as usize].search(self.low(value))
        }

        fn insert_empty(&mut self, value: u32) {
            assert!(self.empty(), "tree should be empty");
            self.min = value;
            self.max = value;
        }

        // Inserts value into the tree.
        pub fn insert(&mut self, mut value: u32) {
            assert!(value < self.size);

            if self.empty() {
                self.insert_empty(value);
                return;
            }

            if value < self.min {
                // If the new value is less than the current tree's min, set the min to the new value
                // and insert the old min.
                (value, self.min) = (self.min, value);
            }

            if self.size > 2 {
                // Non base case. The checks for min/max will handle trees of size 2.
                let high = self.high(value);
                let low = self.low(value);
                if self.cluster[high as usize].empty() {
                    // If the cluster tree for the value is empty, we set the min/max of the tree to
                    // value and record that the cluster tree has an elements in the summary.
                    self.cluster[high as usize].insert_empty(low);
                    if let Some(summary) = self.summary.as_mut() {
                        summary.insert(high);
                    }
                } else {
                    // If the cluster tree already has a value, the summary does not need to be
                    // updated. Recursively insert the value into the cluster tree.
                    self.cluster[high as usize].insert(low);
                }
            }

            if value > self.max {
                self.max = value;
            }
        }

        // Returns the next greatest value(successor) in the tree after pred. Returns
        // `None` if there is no successor.
        pub fn succ(&self, pred: u32) -> Option<u32> {
            if self.empty() {
                return None;
            }

            if self.size == 2 {
                // Base case. If pred is 0, and 1 exists in the tree (max is set to 1), the successor
                // is 1.
                return if pred == 0 && self.max == 1 {
                    Some(1)
                } else {
                    None
                };
            }

            if pred < self.min {
                // If the predecessor is less than the minimum of this tree, the successor is the min.
                return Some(self.min);
            }

            let low = self.low(pred);
            let high = self.high(pred);

            if !self.cluster[high as usize].empty() && low < self.cluster[high as usize].max {
                // The successor is within the same cluster as the predecessor
                return Some(self.index(high, self.cluster[high as usize].succ(low).unwrap()));
            };

            // If we reach this point, the successor exists in a different cluster. We use the summary
            // to efficiently query which cluster the successor lives in. If there is no successor
            // cluster, return None.
            let succ_cluster = self.summary.as_ref().unwrap().succ(high);
            succ_cluster
                .map(|succ_cluster| self.index(succ_cluster, self.cluster[succ_cluster as usize].min))
        }

        // Returns the next smallest value(predecessor) in the tree after succ. Returns
        // `None` if there is no predecessor. pred() is almost a mirror of succ().
        // Differences are noted in comments.
        pub fn pred(&self, succ: u32) -> Option<u32> {
            if self.empty() {
                return None;
            }

            // base case.
            if self.size == 2 {
                return if succ == 1 && self.min == 0 {
                    Some(0)
                } else {
                    None
                };
            }

            if succ > self.max {
                return Some(self.max);
            }

            let low = self.low(succ);
            let high = self.high(succ);

            if !self.cluster[high as usize].empty() && low > self.cluster[high as usize].min {
                return Some(self.index(high, self.cluster[high as usize].pred(low).unwrap()));
            };

            // Find the cluster that has the predecessor. The successor will be that cluster's max.
            let succ_cluster = self.summary.as_ref().unwrap().pred(high);
            match succ_cluster {
                Some(succ_cluster) => {
                    Some(self.index(succ_cluster, self.cluster[succ_cluster as usize].max))
                }
                // Special case for pred() that does not exist in succ(). The current tree's min
                // does not exist in a cluster. So if we cannot find a cluster that could have the
                // predecessor, the predecessor could be the min of the current tree.
                None => {
                    if succ > self.min {
                        Some(self.min)
                    } else {
                        None
                    }
                }
            }
        }
    }

    pub struct VebTreeIter<'a> {
        tree: &'a VebTree,
        curr: Option<u32>,
    }

    impl<'a> VebTreeIter<'a> {
        pub fn new(tree: &'a VebTree) -> VebTreeIter<'a> {
            let curr = if tree.empty() { None } else { Some(tree.min) };
            VebTreeIter { tree, curr }
        }
    }

    impl Iterator for VebTreeIter<'_> {
        type Item = u32;

        fn next(&mut self) -> Option<u32> {
            let curr = self.curr;
            curr?;
            self.curr = self.tree.succ(curr.unwrap());
            curr
        }
    }

    fn leaf_tree(min: u32, max: u32) -> VebTree {
        VebTree {
            size: 2,
            child_size: 2,
            min,
            max,
            summary: None,
            cluster: Vec::new(),
        }
    }

    fn empty_leaf() -> VebTree {
        leaf_tree(u32::MAX, u32::MIN)
    }

    fn empty_four() -> VebTree {
        VebTree {
            size: 4,
            child_size: 2,
            min: u32::MAX,
            max: u32::MIN,
            summary: Some(Box::new(empty_leaf())),
            cluster: vec![empty_leaf(), empty_leaf()],
        }
    }

    fn score_option(value: Option<u32>) -> u64 {
        value.map_or(999, |value| value as u64)
    }

    pub fn insert_out_of_range() {
        let mut tree = empty_four();
        tree.insert(4);
    }

    pub fn check(seed: u32) -> u64 {
        let value = seed % 2;
        let mut empty = leaf_tree(1, 0);
        let was_empty = empty.empty() as u64;
        empty.insert_empty(value + 3);
        let direct = leaf_tree(0, 3);
        let mut populated = VebTree {
            size: 4,
            child_size: 2,
            min: 0,
            max: 3,
            summary: Some(Box::new(leaf_tree(1, 0))),
            cluster: vec![leaf_tree(1, 1), leaf_tree(2, 2)],
        };
        if seed % 3 == 0 {
            populated.cluster[0] = leaf_tree(1, 0);
        }
        let iter = populated.iter();
        let iter_curr = iter.curr.unwrap_or(99) as u64;
        let iter_tree_min = iter.tree.min() as u64;
        let arithmetic = populated.high(value + 1) as u64
            + 10 * populated.low(value + 1) as u64
            + 100 * populated.index(value + 1, value) as u64;
        let mut inserted = empty_four();
        inserted.insert(value);
        inserted.insert(3);
        inserted.insert(((seed % 4) + 1) % 4);
        let duplicate_before = inserted.search(((seed % 4) + 1) % 4) as u64;
        inserted.insert(((seed % 4) + 1) % 4);
        let duplicate_after = inserted.search(((seed % 4) + 1) % 4) as u64;
        let successors = score_option(inserted.succ(0))
            + 10 * score_option(inserted.succ(1))
            + 100 * score_option(inserted.succ(2))
            + 1_000 * score_option(inserted.succ(3));
        let predecessors = score_option(inserted.pred(0))
            + 10 * score_option(inserted.pred(1))
            + 100 * score_option(inserted.pred(2))
            + 1_000 * score_option(inserted.pred(3));
        let mut iterator = inserted.iter();
        let iterated = score_option(Iterator::next(&mut iterator))
            + 10 * score_option(Iterator::next(&mut iterator))
            + 100 * score_option(Iterator::next(&mut iterator))
            + 1_000 * score_option(Iterator::next(&mut iterator))
            + 10_000 * score_option(Iterator::next(&mut iterator));
        was_empty
            + 10 * (empty.empty() as u64)
            + 100 * (empty.min() as u64)
            + 1_000 * (empty.max() as u64)
            + 10_000 * (direct.min() as u64)
            + 100_000 * (direct.max() as u64)
            + 1_000_000 * (populated.search(value + 1) as u64)
            + 10_000_000 * iter_curr
            + 100_000_000 * iter_tree_min
            + 1_000_000_000 * arithmetic
            + 10_000_000_000 * duplicate_before
            + 20_000_000_000 * duplicate_after
            + successors.rotate_left(7)
            + predecessors.rotate_left(17)
            + iterated.rotate_left(27)
    }
}

mod general_huffman {
    pub struct HuffmanNode {
        pub left: Option<Box<HuffmanNode>>,
        pub right: Option<Box<HuffmanNode>>,
        pub symbol: Option<u32>,
        pub frequency: u64,
    }

    impl PartialEq for HuffmanNode {
        fn eq(&self, other: &Self) -> bool {
            self.frequency == other.frequency
        }
    }

    fn node(frequency: u64) -> HuffmanNode {
        HuffmanNode {
            left: None,
            right: None,
            symbol: None,
            frequency,
        }
    }

    pub fn check(seed: u32) -> u64 {
        let frequency = seed as u64 % 31 + 1;
        let left = node(frequency);
        let same = node(frequency);
        let different = node(frequency + 1);
        (left.eq(&same) as u64) + 10 * (left.eq(&different) as u64)
    }
}

mod decision {
    #[derive(Debug, Clone, PartialEq)]
    pub enum TreeNode {
        Leaf {
            class_label: f64,
            samples: usize,
        },
        InternalNode {
            feature_index: usize,
            threshold: f64,
            left: Box<TreeNode>,
            right: Box<TreeNode>,
            samples: usize,
        },
    }

    fn predict_tree(tree: &TreeNode, features: &[f64]) -> f64 {
        match tree {
            TreeNode::Leaf { class_label, .. } => *class_label,
            TreeNode::InternalNode {
                feature_index,
                threshold,
                left,
                right,
                ..
            } => {
                if features[*feature_index] < *threshold {
                    predict_tree(left, features)
                } else {
                    predict_tree(right, features)
                }
            }
        }
    }

    #[derive(Debug, PartialEq)]
    pub struct DecisionTree {
        pub tree: TreeNode,
    }

    impl DecisionTree {
        pub fn predict(&self, test_point: &[f64]) -> Option<f64> {
            if test_point.is_empty() {
                return None;
            }

            Some(predict_tree(&self.tree, test_point))
        }

        #[allow(dead_code)]
        pub fn predict_batch(&self, test_points: &[Vec<f64>]) -> Vec<Option<f64>> {
            test_points
                .iter()
                .map(|point| self.predict(point))
                .collect()
        }
    }

    pub fn sample_tree(seed: u32) -> DecisionTree {
        let offset = seed as f64 / 100.0;
        DecisionTree {
            tree: TreeNode::InternalNode {
                feature_index: 0,
                threshold: 0.5 + offset,
                left: Box::new(TreeNode::Leaf {
                    class_label: 2.0,
                    samples: 3,
                }),
                right: Box::new(TreeNode::Leaf {
                    class_label: 7.0,
                    samples: 4,
                }),
                samples: 7,
            },
        }
    }

    fn score_option(value: Option<f64>) -> u64 {
        match value {
            Some(value) => value.to_bits(),
            None => 0,
        }
    }

    pub fn check(seed: u32) -> u64 {
        let tree = sample_tree(seed);
        let low = score_option(tree.predict(&[0.0]));
        let high = score_option(tree.predict(&[1.0]));
        let empty = (tree.predict(&[]).is_none() as u64) << 62;
        let batch = tree.predict_batch(&[vec![0.0], vec![1.0]]);
        let batch_score = batch.iter().enumerate().fold(0u64, |acc, (index, value)| {
            acc.wrapping_add(((index as u64) + 1).wrapping_mul(score_option(*value)))
        });
        low.rotate_left(1) ^ high.rotate_left(17) ^ empty ^ batch_score.rotate_left(23)
    }
}

mod forest {
    use super::decision::DecisionTree;

    #[derive(Debug, PartialEq)]
    pub struct RandomForest {
        trees: Vec<DecisionTree>,
        feature_indices: Vec<Vec<usize>>,
        num_classes: usize,
    }

    impl RandomForest {
        pub fn predict(&self, test_point: &[f64]) -> Option<f64> {
            if test_point.is_empty() || self.trees.is_empty() {
                return None;
            }

            let mut predictions: Vec<f64> = Vec::new();

            for (tree, feature_indices) in self.trees.iter().zip(self.feature_indices.iter()) {
                let limited_point: Vec<f64> =
                    feature_indices.iter().map(|&idx| test_point[idx]).collect();

                if let Some(prediction) = tree.predict(&limited_point) {
                    predictions.push(prediction);
                }
            }

            if predictions.is_empty() {
                return None;
            }

            // Majority voting
            let mut unique_labels: Vec<f64> = Vec::new();
            let mut counts: Vec<usize> = Vec::new();

            for &pred in &predictions {
                let mut found = false;
                for (i, &label) in unique_labels.iter().enumerate() {
                    if (label - pred).abs() < 1e-10 {
                        counts[i] += 1;
                        found = true;
                        break;
                    }
                }
                if !found {
                    unique_labels.push(pred);
                    counts.push(1);
                }
            }

            let mut max_count = 0;
            let mut best_label = unique_labels[0];
            for (i, &count) in counts.iter().enumerate() {
                if count > max_count {
                    max_count = count;
                    best_label = unique_labels[i];
                }
            }

            Some(best_label)
        }

        #[allow(dead_code)]
        pub fn predict_batch(&self, test_points: &[Vec<f64>]) -> Vec<Option<f64>> {
            test_points
                .iter()
                .map(|point| self.predict(point))
                .collect()
        }
    }

    fn score_option(value: Option<f64>) -> u64 {
        match value {
            Some(value) => value.to_bits(),
            None => 0,
        }
    }

    pub fn check(seed: u32) -> u64 {
        let forest = RandomForest {
            trees: vec![super::decision::sample_tree(seed), super::decision::sample_tree(seed.wrapping_add(1))],
            feature_indices: vec![vec![0], vec![0]],
            num_classes: 2,
        };
        let low = score_option(forest.predict(&[0.0]));
        let high = score_option(forest.predict(&[1.0]));
        let empty = (forest.predict(&[]).is_none() as u64) << 62;
        let batch = forest.predict_batch(&[vec![0.0], vec![1.0]]);
        let batch_score = batch.iter().enumerate().fold(0u64, |acc, (index, value)| {
            acc.wrapping_add(((index as u64) + 1).wrapping_mul(score_option(*value)))
        });
        low.rotate_left(3) ^ high.rotate_left(19) ^ empty ^ batch_score.rotate_left(29)
    }
}

mod tree_sorting {
    struct TreeNode {
        value: u32,
        left: Option<Box<TreeNode>>,
        right: Option<Box<TreeNode>>,
    }

    impl TreeNode {
        fn new(value: u32) -> Self {
            TreeNode {
                value,
                left: None,
                right: None,
            }
        }
    }

    struct BinarySearchTree {
        root: Option<Box<TreeNode>>,
    }

    impl BinarySearchTree {
        fn new() -> Self {
            BinarySearchTree { root: None }
        }

        fn in_order_traversal(&self, result: &mut Vec<u32>) {
            Self::in_order_recursive(&self.root, result);
        }

        fn in_order_recursive(root: &Option<Box<TreeNode>>, result: &mut Vec<u32>) {
            if let Some(node) = root {
                Self::in_order_recursive(&node.left, result);
                result.push(node.value.clone());
                Self::in_order_recursive(&node.right, result);
            }
        }
    }

    fn manual_tree(seed: u32) -> BinarySearchTree {
        let mut root = TreeNode::new(20 + seed % 3);
        root.left = Some(Box::new(TreeNode::new(10)));
        let mut right = TreeNode::new(30);
        right.left = Some(Box::new(TreeNode::new(25)));
        root.right = Some(Box::new(right));
        BinarySearchTree {
            root: Some(Box::new(root)),
        }
    }

    pub fn check(seed: u32) -> u64 {
        let empty: BinarySearchTree = BinarySearchTree::new();
        let empty_len = {
            let mut out = Vec::new();
            empty.in_order_traversal(&mut out);
            out.len() as u64
        };
        let leaf = TreeNode::new(seed % 41 + 1);
        let leaf_shape = (leaf.left.is_none() as u64) + 10 * (leaf.right.is_none() as u64);
        let tree = manual_tree(seed);
        let mut out = Vec::new();
        tree.in_order_traversal(&mut out);
        let checksum = out.iter().enumerate().fold(0u64, |acc, (index, value)| {
            acc.wrapping_add(((index as u64) + 1).wrapping_mul((*value) as u64))
        });
        empty_len + 10 * leaf_shape + 1_000 * checksum
    }
}

fn fold(acc: u64, value: u64, shift: u32) -> u64 {
    acc ^ value.rotate_left(shift)
}

pub fn box_check(seed: u32) -> u64 {
    let mut acc = 0u64;
    acc = fold(acc, compression::check(seed), 1);
    acc = fold(acc, avl::check(seed), 5);
    acc = fold(acc, binary_search::check(seed), 9);
    acc = fold(acc, treap::check(seed), 13);
    acc = fold(acc, veb::check(seed), 17);
    acc = fold(acc, general_huffman::check(seed), 21);
    acc = fold(acc, decision::check(seed), 25);
    acc = fold(acc, forest::check(seed), 29);
    fold(acc, tree_sorting::check(seed), 33)
}
