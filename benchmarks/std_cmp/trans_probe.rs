// Verbatim extractions — see benchmarks/std_cmp.sh map.

// ---- verbatim math/cross_entropy_loss.rs
pub fn cross_entropy_loss(actual: &[f64], predicted: &[f64]) -> f64 {
    let mut loss: Vec<f64> = Vec::new();
    for (a, p) in actual.iter().zip(predicted.iter()) {
        loss.push(-a * p.ln());
    }
    loss.iter().sum()
}

// ---- verbatim navigation/haversine.rs
use std::f64::consts::PI;

const EARTH_RADIUS: f64 = 6371000.00;

pub fn haversine(lat1: f64, lng1: f64, lat2: f64, lng2: f64) -> f64 {
    let delta_dist_lat = (lat2 - lat1) * PI / 180.0;
    let delta_dist_lng = (lng2 - lng1) * PI / 180.0;

    let cos1 = lat1 * PI / 180.0;
    let cos2 = lat2 * PI / 180.0;

    let delta_lat = (delta_dist_lat / 2.0).sin().powf(2.0);
    let delta_lng = (delta_dist_lng / 2.0).sin().powf(2.0);

    let a = delta_lat + delta_lng * cos1.cos() * cos2.cos();
    let result = 2.0 * a.asin().sqrt();

    result * EARTH_RADIUS
}

// ---- verbatim machine_learning/loss_function/kl_divergence_loss.rs
pub fn kld_loss(actual: &[f64], predicted: &[f64]) -> f64 {
    // epsilon to handle if any of the elements are zero
    let eps = 0.00001f64;
    let loss: f64 = actual
        .iter()
        .zip(predicted.iter())
        .map(|(&a, &p)| (a + eps) * ((a + eps) / (p + eps)).ln())
        .sum();
    loss
}

// ---- verbatim machine_learning/loss_function/negative_log_likelihood.rs
// Negative Log Likelihood Loss Function
//
// The `neg_log_likelihood` function calculates the Negative Log Likelyhood loss,
// which is a loss function used for classification problems in machine learning.
//
// ## Formula
//
// For a pair of actual and predicted values, represented as vectors `y_true` and
// `y_pred`, the Negative Log Likelihood loss is calculated as:
//
// - loss = `-y_true * log(y_pred) - (1 - y_true) * log(1 - y_pred)`.
//
// It returns the average loss by dividing the `total_loss` by total no. of
// elements.
//
// https://towardsdatascience.com/cross-entropy-negative-log-likelihood-and-all-that-jazz-47a95bd2e81
// http://neuralnetworksanddeeplearning.com/chap3.html
// Derivation of the formula:
// https://medium.com/@bhardwajprakarsh/negative-log-likelihood-loss-why-do-we-use-it-for-binary-classification-7625f9e3c944

pub fn neg_log_likelihood(
    y_true: &[f64],
    y_pred: &[f64],
) -> Result<f64, NegativeLogLikelihoodLossError> {
    // Checks if the inputs are empty
    if y_true.len() != y_pred.len() {
        return Err(NegativeLogLikelihoodLossError::InputsHaveDifferentLength);
    }
    // Checks if the length of the actual and predicted values are equal
    if y_pred.is_empty() {
        return Err(NegativeLogLikelihoodLossError::EmptyInputs);
    }
    // Checks values are between 0 and 1
    if !are_all_values_in_range(y_true) || !are_all_values_in_range(y_pred) {
        return Err(NegativeLogLikelihoodLossError::InvalidValues);
    }

    let mut total_loss: f64 = 0.0;
    for (p, a) in y_pred.iter().zip(y_true.iter()) {
        let loss: f64 = -a * p.ln() - (1.0 - a) * (1.0 - p).ln();
        total_loss += loss;
    }
    Ok(total_loss / (y_pred.len() as f64))
}

#[derive(Debug, PartialEq, Eq)]
pub enum NegativeLogLikelihoodLossError {
    InputsHaveDifferentLength,
    EmptyInputs,
    InvalidValues,
}

fn are_all_values_in_range(values: &[f64]) -> bool {
    values.iter().all(|&x| (0.0..=1.0).contains(&x))
}

// ---- verbatim compression/peak_signal_to_noise_ratio.rs

const PIXEL_MAX: f64 = 255.0;

/// Computes the PSNR in decibels (dB) between an original and a compressed image.
///
/// # Arguments
/// * `original` - Pixel values of the original image (u8 slice, any channel layout)
/// * `compressed` - Pixel values of the compressed/reconstructed image (same length)
///
/// # Returns
/// * `f64::INFINITY` when the images are identical (MSE = 0)
/// * Otherwise the PSNR value in dB
///
/// # Panics
/// Panics if `original` and `compressed` have different lengths.
pub fn peak_signal_to_noise_ratio(original: &[u8], compressed: &[u8]) -> f64 {
    assert_eq!(
        original.len(),
        compressed.len(),
        "original and compressed images must have the same number of pixels"
    );

    let mse: f64 = original
        .iter()
        .zip(compressed.iter())
        .map(|(&o, &c)| {
            let diff = o as f64 - c as f64;
            diff * diff
        })
        .sum::<f64>()
        / original.len() as f64;

    if mse == 0.0 {
        return f64::INFINITY;
    }

    20.0 * (PIXEL_MAX / mse.sqrt()).log10()
}

// ---- verbatim navigation/rhumbline.rs


pub fn rhumb_dist(lat1: f64, long1: f64, lat2: f64, long2: f64) -> f64 {
    let phi1 = lat1 * PI / 180.00;
    let phi2 = lat2 * PI / 180.00;
    let del_phi = phi2 - phi1;
    let mut del_lambda = (long2 - long1) * PI / 180.00;

    if del_lambda > PI {
        del_lambda -= 2.00 * PI;
    } else if del_lambda < -PI {
        del_lambda += 2.00 * PI;
    }

    let del_psi = ((phi2 / 2.00 + PI / 4.00).tan() / (phi1 / 2.00 + PI / 4.00).tan()).ln();
    let q = if del_psi.abs() > 1e-12 {
        del_phi / del_psi
    } else {
        phi1.cos()
    };

    (del_phi.powf(2.00) + (q * del_lambda).powf(2.00)).sqrt() * EARTH_RADIUS
}

pub fn rhumb_bearing(lat1: f64, long1: f64, lat2: f64, long2: f64) -> f64 {
    let phi1 = lat1 * PI / 180.00;
    let phi2 = lat2 * PI / 180.00;
    let mut del_lambda = (long2 - long1) * PI / 180.00;

    if del_lambda > PI {
        del_lambda -= 2.0 * PI;
    } else if del_lambda < -PI {
        del_lambda += 2.0 * PI;
    }

    let del_psi = ((phi2 / 2.00 + PI / 4.00).tan() / (phi1 / 2.00 + PI / 4.00).tan()).ln();
    let bearing = del_lambda.atan2(del_psi) * 180.0 / PI;
    (bearing + 360.00) % 360.00
}
pub fn rhumb_destination(lat: f64, long: f64, distance: f64, bearing: f64) -> (f64, f64) {
    let del = distance / EARTH_RADIUS;
    let phi1 = lat * PI / 180.00;
    let lambda1 = long * PI / 180.00;
    let theta = bearing * PI / 180.00;

    let del_phi = del * theta.cos();
    let phi2 = (phi1 + del_phi).clamp(-PI / 2.0, PI / 2.0);

    let del_psi = ((phi2 / 2.00 + PI / 4.00).tan() / (phi1 / 2.0 + PI / 4.0).tan()).ln();
    let q = if del_psi.abs() > 1e-12 {
        del_phi / del_psi
    } else {
        phi1.cos()
    };

    let del_lambda = del * theta.sin() / q;
    let lambda2 = lambda1 + del_lambda;

    (phi2 * 180.00 / PI, lambda2 * 180.00 / PI)
}

// TESTS

// ---- verbatim machine_learning/naive_bayes.rs
/// Naive Bayes classifier for classification tasks.
/// This implementation uses Gaussian Naive Bayes, which assumes that
/// features follow a normal (Gaussian) distribution.
/// The algorithm calculates class priors and feature statistics (mean and variance)
/// for each class, then uses Bayes' theorem to predict class probabilities.

pub struct ClassStatistics {
    pub class_label: f64,
    pub prior: f64,
    pub feature_means: Vec<f64>,
    pub feature_variances: Vec<f64>,
}

fn calculate_class_statistics(
    training_data: &[(Vec<f64>, f64)],
    class_label: f64,
    num_features: usize,
) -> Option<ClassStatistics> {
    let class_samples: Vec<&(Vec<f64>, f64)> = training_data
        .iter()
        .filter(|(_, label)| (*label - class_label).abs() < 1e-10)
        .collect();

    if class_samples.is_empty() {
        return None;
    }

    let prior = class_samples.len() as f64 / training_data.len() as f64;

    let mut feature_means = vec![0.0; num_features];
    let mut feature_variances = vec![0.0; num_features];

    // Calculate means
    for (features, _) in &class_samples {
        for (i, &feature) in features.iter().enumerate() {
            if i < num_features {
                feature_means[i] += feature;
            }
        }
    }

    let n = class_samples.len() as f64;
    for mean in &mut feature_means {
        *mean /= n;
    }

    // Calculate variances
    for (features, _) in &class_samples {
        for (i, &feature) in features.iter().enumerate() {
            if i < num_features {
                let diff = feature - feature_means[i];
                feature_variances[i] += diff * diff;
            }
        }
    }

    let epsilon = 1e-9;
    for variance in &mut feature_variances {
        *variance = (*variance / n).max(epsilon);
    }

    Some(ClassStatistics {
        class_label,
        prior,
        feature_means,
        feature_variances,
    })
}

fn gaussian_log_pdf(x: f64, mean: f64, variance: f64) -> f64 {
    let diff = x - mean;
    let exponent_term = -(diff * diff) / (2.0 * variance);
    let log_coefficient = -0.5 * (2.0 * std::f64::consts::PI * variance).ln();
    log_coefficient + exponent_term
}

pub fn train_naive_bayes(training_data: Vec<(Vec<f64>, f64)>) -> Option<Vec<ClassStatistics>> {
    if training_data.is_empty() {
        return None;
    }

    let num_features = training_data[0].0.len();
    if num_features == 0 {
        return None;
    }

    // Verify all samples have the same number of features
    if !training_data
        .iter()
        .all(|(features, _)| features.len() == num_features)
    {
        return None;
    }

    // Get unique class labels
    let mut unique_classes = Vec::new();
    for (_, label) in &training_data {
        if !unique_classes
            .iter()
            .any(|&c: &f64| (c - *label).abs() < 1e-10)
        {
            unique_classes.push(*label);
        }
    }

    let mut class_stats = Vec::new();

    for class_label in unique_classes {
        if let Some(mut stats) =
            calculate_class_statistics(&training_data, class_label, num_features)
        {
            stats.class_label = class_label;
            class_stats.push(stats);
        }
    }

    if class_stats.is_empty() {
        return None;
    }

    Some(class_stats)
}

pub fn predict_naive_bayes(model: &[ClassStatistics], test_point: &[f64]) -> Option<f64> {
    if model.is_empty() || test_point.is_empty() {
        return None;
    }

    // Get number of features from the first class statistics
    let num_features = model[0].feature_means.len();
    if test_point.len() != num_features {
        return None;
    }

    let mut best_class = None;
    let mut best_log_prob = f64::NEG_INFINITY;

    for stats in model {
        // Calculate log probability to avoid underflow
        let mut log_prob = stats.prior.ln();

        for (i, &feature) in test_point.iter().enumerate() {
            if i < stats.feature_means.len() && i < stats.feature_variances.len() {
                // Use log PDF directly to avoid numerical underflow
                log_prob +=
                    gaussian_log_pdf(feature, stats.feature_means[i], stats.feature_variances[i]);
            }
        }

        if log_prob > best_log_prob {
            best_log_prob = log_prob;
            best_class = Some(stats.class_label);
        }
    }

    best_class
}

pub fn naive_bayes(training_data: Vec<(Vec<f64>, f64)>, test_point: Vec<f64>) -> Option<f64> {
    let model = train_naive_bayes(training_data)?;
    predict_naive_bayes(&model, &test_point)
}

// ---- verbatim math/faster_perfect_numbers.rs get_prime_limit
fn get_prime_limit(num: usize) -> usize {
    (((num * 8 + 1) as f64).log2() as usize) / 2_usize
}


// ---- verbatim machine_learning/decision_tree.rs calculate_entropy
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


// ---- verbatim bit_manipulation/rightmost_set_bit.rs index_of_rightmost_set_bit_log
pub fn index_of_rightmost_set_bit_log(num: i32) -> Result<u32, String> {
    if num <= 0 {
        return Err("input must be a positive integer".to_string());
    }

    // Isolate the rightmost set bit
    let rightmost_bit = num.isolate_lowest_one();

    // Use f64 log2 and convert to position
    let position = (rightmost_bit as f64).log2() as u32 + 1;

    Ok(position)
}


// ---- verbatim imageproc/src/point.rs Rotation struct+impl (pub(crate) widened to pub: visibility is not part of the compared body)
struct Rotation {
    pub sin_theta: f64,
    pub cos_theta: f64,
}


impl Rotation {
    /// A rotation of `theta` radians.
    pub fn new(theta: f64) -> Rotation {
        let (sin_theta, cos_theta) = theta.sin_cos();
        Rotation {
            sin_theta,
            cos_theta,
        }
    }
}

pub fn entropy_probe(seed: u64) -> u64 {
    let n = (seed % 6 + 2) as usize;
    let mut labels = Vec::new();
    for i in 0..n { labels.push((seed % 3 + i as u64 % 2) as f64); }
    (calculate_entropy(&labels) * 1000.0) as u64
}

pub fn cross_probe(seed: u64) -> u64 {
    let a = vec![0.1 + (seed % 5) as f64 * 0.1, 0.5, 0.2];
    let p = vec![0.2, 0.3 + (seed % 3) as f64 * 0.1, 0.4];
    (cross_entropy_loss(&a, &p) * 1000.0) as u64
}

pub fn kld_probe(seed: u64) -> u64 {
    let a = vec![0.3, 0.4 + (seed % 3) as f64 * 0.05];
    let p = vec![0.5, 0.5];
    (kld_loss(&a, &p) * 1000.0) as u64
}

pub fn nll_probe(seed: u64) -> u64 {
    let mut t = Vec::new();
    let mut p = Vec::new();
    for i in 0..(seed % 4 + 2) {
        t.push((i % 2) as f64);
        p.push(0.1 + ((seed.wrapping_add(i)) % 8) as f64 * 0.1);
    }
    match neg_log_likelihood(&t, &p) {
        Ok(v) => (v * 1000.0) as u64,
        Err(_) => 99999,
    }
}

pub fn psnr_probe(seed: u64) -> u64 {
    let mut a = Vec::new();
    let mut b = Vec::new();
    for i in 0..(seed % 4 + 2) {
        a.push(((seed.wrapping_add(i.wrapping_mul(7))) % 250) as u8);
        b.push(((seed.wrapping_add(i.wrapping_mul(7)).wrapping_add(seed % 3)) % 250) as u8);
    }
    (peak_signal_to_noise_ratio(&a, &b) * 100.0) as u64
}

pub fn nav_probe(seed: u64) -> u64 {
    let lat1 = (seed % 60) as f64 - 30.0;
    let lat2 = lat1 + (seed % 5) as f64 * 0.5;
    let lng1 = (seed % 80) as f64 - 40.0;
    let lng2 = lng1 + (seed % 7) as f64 * 0.3;
    let h = haversine(lat1, lng1, lat2, lng2);
    let d = rhumb_dist(lat1, lng1, lat2, lng2);
    let b = rhumb_bearing(lat1, lng1, lat2, lng2);
    let (dlat, dlng) = rhumb_destination(lat1, lng1, d, b);
    (h + d + b + dlat + dlng) as u64
}

pub fn bayes_probe(seed: u64) -> u64 {
    let g = gaussian_log_pdf((seed % 10) as f64 * 0.3, 1.5, 2.0 + (seed % 3) as f64);
    // Hand-built model: train_naive_bayes uses iterator patterns outside
    // this block; predict_naive_bayes itself is compared here verbatim.
    let model = vec![
        ClassStatistics {
            class_label: 0.0,
            prior: 0.5,
            feature_means: vec![(seed % 4) as f64 * 0.3, 0.5],
            feature_variances: vec![1.0 + (seed % 3) as f64, 1.5],
        },
        ClassStatistics {
            class_label: 1.0,
            prior: 0.5,
            feature_means: vec![0.2, 1.0 + (seed % 2) as f64 * 0.4],
            feature_variances: vec![1.2, 0.8 + (seed % 3) as f64 * 0.3],
        },
    ];
    let input = vec![(seed % 4) as f64 * 0.5, 1.0];
    let score = predict_naive_bayes(&model, &input).unwrap_or(9.0);
    (g * 100.0 + score * 10.0) as u64
}

pub fn prime_limit_probe(seed: u64) -> u64 {
    get_prime_limit((seed % 20 + 2) as usize) as u64
}

pub fn rightmost_probe(seed: u64) -> u64 {
    match index_of_rightmost_set_bit_log((seed % 500 + 1) as i32) {
        Ok(v) => v as u64 + 1000,
        Err(_) => 0,
    }
}

pub fn rotation_probe(seed: u64) -> u64 {
    let r = Rotation::new((seed % 100) as f64 * 0.063);
    (r.cos_theta * 100.0 + r.sin_theta * 100.0) as u64
}


// ---- verbatim sorting/intro_sort.rs — monomorphic scaffold: the T: Ord
// parameter is instantiated at u64 (the compared body, including the log2
// depth computation, is verbatim; generics are not part of this block)
// Intro Sort (Also known as Introspective Sort)
// Introspective Sort is hybrid sort (Quick Sort + Heap Sort + Insertion Sort)
// https://en.wikipedia.org/wiki/Introsort
fn insertion_sort(arr: &mut [u64]) {
    for i in 1..arr.len() {
        let mut j = i;
        while j > 0 && arr[j] < arr[j - 1] {
            arr.swap(j, j - 1);
            j -= 1;
        }
    }
}

fn heapify(arr: &mut [u64], n: usize, i: usize) {
    let mut largest = i;
    let left = 2 * i + 1;
    let right = 2 * i + 2;

    if left < n && arr[left] > arr[largest] {
        largest = left;
    }

    if right < n && arr[right] > arr[largest] {
        largest = right;
    }

    if largest != i {
        arr.swap(i, largest);
        heapify(arr, n, largest);
    }
}

fn heap_sort(arr: &mut [u64]) {
    let n = arr.len();

    // Build a max-heap
    for i in (0..n / 2).rev() {
        heapify(arr, n, i);
    }

    // Extract elements from the heap one by one
    for i in (0..n).rev() {
        arr.swap(0, i);
        heapify(arr, i, 0);
    }
}

pub fn intro_sort(arr: &mut [u64]) {
    let len = arr.len();
    let max_depth = (2.0 * len as f64).log2() as usize + 1;

    fn intro_sort_recursive(arr: &mut [u64], max_depth: usize) {
        let len = arr.len();

        if len <= 16 {
            insertion_sort(arr);
        } else if max_depth == 0 {
            heap_sort(arr);
        } else {
            let pivot = partition(arr);
            intro_sort_recursive(&mut arr[..pivot], max_depth - 1);
            intro_sort_recursive(&mut arr[pivot + 1..], max_depth - 1);
        }
    }

    fn partition(arr: &mut [u64]) -> usize {
        let len = arr.len();
        let pivot_index = len / 2;
        arr.swap(pivot_index, len - 1);

        let mut i = 0;
        for j in 0..len - 1 {
            if arr[j] <= arr[len - 1] {
                arr.swap(i, j);
                i += 1;
            }
        }

        arr.swap(i, len - 1);
        i
    }

    intro_sort_recursive(arr, max_depth);
}

pub fn intro_probe(seed: u64) -> u64 {
    let n = (seed % 20 + 3) as usize;
    let mut v = Vec::new();
    for i in 0..n { v.push((seed.wrapping_mul(31).wrapping_add(i as u64).wrapping_mul(17)) % 100); }
    intro_sort(&mut v);
    let mut total = 0u64;
    for x in v { total = total * 3 + x }
    total
}
