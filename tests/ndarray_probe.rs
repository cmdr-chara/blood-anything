// Expose the individual operations so that layout and rounding are visible
// even when two training runs predict the same class.
use ndarray::{Array1, Array2, Array3, ArrayView1};

pub fn inner(a: &Array1<f64>, b: &Array1<f64>) -> f64 {
    a.dot(b)
}

pub fn difference(a: &Array1<f64>, b: &Array1<f64>) -> Array1<f64> {
    a - b
}

pub fn step(a: &Array1<f64>, b: &Array1<f64>, factor: f64) -> Array1<f64> {
    a - factor * b
}

pub fn table(rows: usize, cols: usize, i: usize, j: usize) -> Array2<f64> {
    let mut t = Array2::from_elem((rows, cols), 0.125);
    t[[i, j]] = 5.5;
    t
}

pub fn read(t: &Array2<f64>, i: usize, j: usize) -> f64 {
    t[[i, j]]
}

pub fn other_type(a: &Array1<i32>) -> i32 {
    a[0]
}

pub fn other_rank(a: &Array3<f64>) -> f64 {
    a[[0, 0, 0]]
}

pub fn other_storage(a: ArrayView1<f64>) -> f64 {
    a[0]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::catch_unwind;

    #[test]
    fn incompatible_shapes_and_bounds() {
        let a = Array1::zeros(2);
        let b = Array1::zeros(3);
        assert!(catch_unwind(|| inner(&a, &b)).is_err());
        assert!(catch_unwind(|| difference(&a, &b)).is_err());
        assert!(catch_unwind(|| table(2, 3, 2, 0)).is_err());
        assert!(catch_unwind(|| table(2, 3, 0, 3)).is_err());
        let t = table(2, 3, 1, 1);
        assert!(catch_unwind(|| read(&t, 0, 3)).is_err());
    }
}
