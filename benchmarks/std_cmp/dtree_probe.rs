// Verbatim extraction of Rust/src/machine_learning/decision_tree.rs before #[cfg(test)].
/// Decision Tree classifier using the ID3 algorithm with entropy-based splitting.
/// The tree recursively splits data based on the feature that provides the highest information gain.
/// Supports both categorical and continuous features through threshold-based splitting.

#[derive(Debug, Clone, PartialEq)]
enum TreeNode {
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

/// Calculate entropy of a set of labels
fn calculate_entropy(labels: &[f64]) -> f64 {
    if labels.is_empty() {
        return 0.0;
    }

    let total = labels.len() as f64;
    let mut unique_labels: Vec<f64> = Vec::new();
    let mut counts = Vec::new();

    for &label in labels {
        let mut found = false;
        for (i, &existing_label) in unique_labels.iter().enumerate() {
            if (existing_label - label).abs() < 1e-10 {
                counts[i] += 1;
                found = true;
                break;
            }
        }
        if !found {
            unique_labels.push(label);
            counts.push(1);
        }
    }

    let mut entropy = 0.0;
    for &count in &counts {
        let probability = count as f64 / total;
        if probability > 0.0 {
            entropy -= probability * probability.log2();
        }
    }

    entropy
}

/// Find the best split for a feature
fn find_best_split(data: &[(Vec<f64>, f64)], feature_index: usize) -> Option<(f64, f64)> {
    if data.is_empty() {
        return None;
    }

    let num_samples = data.len();

    let mut feature_values: Vec<(f64, f64)> = data
        .iter()
        .map(|(features, label)| (features[feature_index], *label))
        .collect();

    feature_values.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

    let parent_entropy =
        calculate_entropy(&data.iter().map(|(_, label)| *label).collect::<Vec<_>>());

    let mut best_threshold = feature_values[0].0;
    let mut best_gain = 0.0;

    for i in 1..num_samples {
        if feature_values[i].0 != feature_values[i - 1].0 {
            let threshold = f64::midpoint(feature_values[i].0, feature_values[i - 1].0);

            let left_labels: Vec<f64> = feature_values[..i]
                .iter()
                .map(|(_, label)| *label)
                .collect();
            let right_labels: Vec<f64> = feature_values[i..]
                .iter()
                .map(|(_, label)| *label)
                .collect();

            let left_entropy = calculate_entropy(&left_labels);
            let right_entropy = calculate_entropy(&right_labels);

            let left_weight = i as f64 / num_samples as f64;
            let right_weight = (num_samples - i) as f64 / num_samples as f64;

            let weighted_entropy = left_weight * left_entropy + right_weight * right_entropy;
            let information_gain = parent_entropy - weighted_entropy;

            if information_gain > best_gain {
                best_gain = information_gain;
                best_threshold = threshold;
            }
        }
    }

    if best_gain > 0.0 {
        Some((best_threshold, best_gain))
    } else {
        None
    }
}

/// Find the best feature and threshold to split on
fn find_best_split_feature(
    data: &[(Vec<f64>, f64)],
    feature_indices: &[usize],
) -> Option<(usize, f64)> {
    if data.is_empty() || feature_indices.is_empty() {
        return None;
    }

    let mut best_feature_index = 0;
    let mut best_threshold = 0.0;
    let mut best_gain = 0.0;

    for &feature_index in feature_indices {
        if let Some((threshold, gain)) = find_best_split(data, feature_index) {
            if gain > best_gain {
                best_gain = gain;
                best_threshold = threshold;
                best_feature_index = feature_index;
            }
        }
    }

    if best_gain > 0.0 {
        Some((best_feature_index, best_threshold))
    } else {
        None
    }
}

/// Get the majority class label
fn get_majority_class(labels: &[f64]) -> f64 {
    if labels.is_empty() {
        return 0.0;
    }

    let mut unique_labels: Vec<f64> = Vec::new();
    let mut counts = Vec::new();

    for &label in labels {
        let mut found = false;
        for (i, &existing_label) in unique_labels.iter().enumerate() {
            if (existing_label - label).abs() < 1e-10 {
                counts[i] += 1;
                found = true;
                break;
            }
        }
        if !found {
            unique_labels.push(label);
            counts.push(1);
        }
    }

    let mut max_index = 0;
    let mut max_count = 0;
    for (i, &count) in counts.iter().enumerate() {
        if count > max_count {
            max_count = count;
            max_index = i;
        }
    }

    unique_labels[max_index]
}

/// Build the decision tree recursively
fn build_tree(
    data: &[(Vec<f64>, f64)],
    feature_indices: &[usize],
    max_depth: usize,
    min_samples_split: usize,
    current_depth: usize,
) -> TreeNode {
    let labels: Vec<f64> = data.iter().map(|(_, label)| *label).collect();

    // Count unique labels
    let mut unique_count = 0;
    for i in 0..labels.len() {
        let mut is_unique = true;
        for j in 0..i {
            if (labels[i] - labels[j]).abs() < 1e-10 {
                is_unique = false;
                break;
            }
        }
        if is_unique {
            unique_count += 1;
        }
    }

    if unique_count == 1
        || data.len() < min_samples_split
        || current_depth >= max_depth
        || feature_indices.is_empty()
    {
        let class_label = get_majority_class(&labels);
        return TreeNode::Leaf {
            class_label,
            samples: data.len(),
        };
    }

    if let Some((feature_index, threshold)) = find_best_split_feature(data, feature_indices) {
        let mut left_data = Vec::new();
        let mut right_data = Vec::new();

        for (features, label) in data {
            if features[feature_index] < threshold {
                left_data.push((features.clone(), *label));
            } else {
                right_data.push((features.clone(), *label));
            }
        }

        if left_data.is_empty() || right_data.is_empty() {
            let class_label = get_majority_class(&labels);
            return TreeNode::Leaf {
                class_label,
                samples: data.len(),
            };
        }

        let left_child = build_tree(
            &left_data,
            feature_indices,
            max_depth,
            min_samples_split,
            current_depth + 1,
        );
        let right_child = build_tree(
            &right_data,
            feature_indices,
            max_depth,
            min_samples_split,
            current_depth + 1,
        );

        TreeNode::InternalNode {
            feature_index,
            threshold,
            left: Box::new(left_child),
            right: Box::new(right_child),
            samples: data.len(),
        }
    } else {
        let class_label = get_majority_class(&labels);
        TreeNode::Leaf {
            class_label,
            samples: data.len(),
        }
    }
}

/// Predict the class label for a single test point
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
    tree: TreeNode,
}

impl DecisionTree {
    pub fn fit(
        training_data: Vec<(Vec<f64>, f64)>,
        max_depth: usize,
        min_samples_split: usize,
    ) -> Option<Self> {
        if training_data.is_empty() {
            return None;
        }

        let num_features = training_data[0].0.len();
        if num_features == 0 {
            return None;
        }

        let feature_indices: Vec<usize> = (0..num_features).collect();
        let tree = build_tree(
            &training_data,
            &feature_indices,
            max_depth,
            min_samples_split,
            0,
        );

        Some(DecisionTree { tree })
    }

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

/// Convenience function to train a decision tree and make predictions
pub fn decision_tree(
    training_data: Vec<(Vec<f64>, f64)>,
    test_point: Vec<f64>,
    max_depth: usize,
    min_samples_split: usize,
) -> Option<f64> {
    let model = DecisionTree::fit(training_data, max_depth, min_samples_split)?;
    model.predict(&test_point)
}


// Numeric-seed wrappers hashing fit/predict outcomes for bitwise comparison.
fn mix(acc: u64, x: u64) -> u64 { acc.wrapping_mul(6364136223846793005).wrapping_add(x) }

pub fn dt_probe(seed: u64) -> u64 {
    let n = (seed % 5 + 2) as usize;
    let mut training_data: Vec<(Vec<f64>, f64)> = Vec::new();
    for i in 0..(3 * n) {
        let x = ((i as u64).wrapping_mul(7).wrapping_add(seed) % 10) as f64;
        let y = ((i as u64).wrapping_mul(3).wrapping_add(seed.wrapping_mul(2)) % 10) as f64;
        let label = if x + y < 10.0 { 0.0 } else if x < 5.0 { 1.0 } else { 2.0 };
        training_data.push((vec![x, y], label));
    }
    let model = DecisionTree::fit(training_data, (seed % 4 + 1) as usize, (seed % 3 + 1) as usize);
    let Some(model) = model else { return 0u64; };
    let mut acc = 1u64;
    for i in 0..n {
        let x = ((i as u64).wrapping_mul(5).wrapping_add(seed) % 10) as f64 + 0.5;
        let y = ((i as u64).wrapping_mul(11).wrapping_add(seed) % 10) as f64 + 0.5;
        let p = model.predict(&[x, y]);
        match p {
            Some(v) => { acc = mix(acc, 1); acc = mix(acc, v.to_bits()); }
            None => { acc = mix(acc, 2); }
        }
    }
    acc
}

pub fn dt_probe_empty(seed: u64) -> u64 {
    let training_data: Vec<(Vec<f64>, f64)> = vec![];
    let model = DecisionTree::fit(training_data, seed as usize % 10, 2);
    match model { Some(_) => 1, None => 0 }
}

pub fn dt_probe_single_class(seed: u64) -> u64 {
    let mut training_data: Vec<(Vec<f64>, f64)> = Vec::new();
    for i in 0..(seed % 4 + 2) {
        training_data.push((vec![i as f64, 0.0], 1.0));
    }
    let model = DecisionTree::fit(training_data, 10, 2);
    let Some(model) = model else { return 7u64; };
    match model.predict(&[seed as f64, 0.0]) {
        Some(v) => mix(3, v.to_bits()),
        None => 9,
    }
}

pub fn dt_probe_direct(seed: u64) -> u64 {
    let mut training_data: Vec<(Vec<f64>, f64)> = Vec::new();
    for i in 0..(seed % 6 + 3) {
        let x = ((i as u64).wrapping_mul(5).wrapping_add(seed) % 8) as f64;
        training_data.push((vec![x, x * 0.5], if x < 4.0 { 0.0 } else { 1.0 }));
    }
    let r = decision_tree(training_data, vec![(seed % 8) as f64, 1.0], 4, 2);
    match r {
        Some(v) => mix(5, v.to_bits()),
        None => 11,
    }
}
