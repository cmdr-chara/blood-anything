//! Runtime oracle for the matrix scalar multiplication bodies in the pinned
//! TheAlgorithms/Rust crate.

use the_algorithms_rust::math::Matrix;
use the_algorithms_rust::greedy::Job;

struct NameProbe(&'static str);
impl From<NameProbe> for String {
    fn from(value: NameProbe) -> Self {
        if value.0 == "probe" { "job".to_string() } else { "other".to_string() }
    }
}
impl From<NameProbe> for u64 {
    fn from(value: NameProbe) -> Self { value.0.len() as u64 }
}


fn check_integer() {
    let m16 = Matrix::from(vec![vec![1i16, -2], vec![3, -4]]);
    let r16 = 3i16 * &m16;
    assert_eq!(r16, Matrix::from(vec![vec![3i16, -6], vec![9, -12]]));
    let b16 = &m16 * 3i16;
    assert_eq!(b16, Matrix::from(vec![vec![3i16, -6], vec![9, -12]]));

    let m32 = Matrix::from(vec![vec![1i32, -2], vec![3, -4]]);
    let r32 = 3i32 * &m32;
    assert_eq!(r32, Matrix::from(vec![vec![3i32, -6], vec![9, -12]]));
    let b32 = &m32 * 3i32;
    assert_eq!(b32, Matrix::from(vec![vec![3i32, -6], vec![9, -12]]));

    let m64 = Matrix::from(vec![vec![1i64, -2], vec![3, -4]]);
    let r64 = 3i64 * &m64;
    assert_eq!(r64, Matrix::from(vec![vec![3i64, -6], vec![9, -12]]));
    let b64 = &m64 * 3i64;
    assert_eq!(b64, Matrix::from(vec![vec![3i64, -6], vec![9, -12]]));

    let mu8 = Matrix::from(vec![vec![1u8, 2], vec![3, 4]]);
    let ru8 = 3u8 * &mu8;
    assert_eq!(ru8, Matrix::from(vec![vec![3u8, 6], vec![9, 12]]));
    let bu8 = &mu8 * 3u8;
    assert_eq!(bu8, Matrix::from(vec![vec![3u8, 6], vec![9, 12]]));

    let mu16 = Matrix::from(vec![vec![1u16, 2], vec![3, 4]]);
    let ru16 = 3u16 * &mu16;
    assert_eq!(ru16, Matrix::from(vec![vec![3u16, 6], vec![9, 12]]));
    let bu16 = &mu16 * 3u16;
    assert_eq!(bu16, Matrix::from(vec![vec![3u16, 6], vec![9, 12]]));

    let mu32 = Matrix::from(vec![vec![1u32, 2], vec![3, 4]]);
    let ru32 = 3u32 * &mu32;
    assert_eq!(ru32, Matrix::from(vec![vec![3u32, 6], vec![9, 12]]));
    let bu32 = &mu32 * 3u32;
    assert_eq!(bu32, Matrix::from(vec![vec![3u32, 6], vec![9, 12]]));
}

fn check_float() {
    let mf32 = Matrix::from(vec![vec![1.5f32, -2.0], vec![3.25, -4.5]]);
    let rf32 = 2.0f32 * &mf32;
    assert_eq!(rf32, Matrix::from(vec![vec![3.0f32, -4.0], vec![6.5, -9.0]]));
    let bf32 = &mf32 * 2.0f32;
    assert_eq!(bf32, Matrix::from(vec![vec![3.0f32, -4.0], vec![6.5, -9.0]]));

    let mf64 = Matrix::from(vec![vec![1.5f64, -2.0], vec![3.25, -4.5]]);
    let rf64 = 2.0f64 * &mf64;
    assert_eq!(rf64, Matrix::from(vec![vec![3.0f64, -4.0], vec![6.5, -9.0]]));
    let bf64 = &mf64 * 2.0f64;
    assert_eq!(bf64, Matrix::from(vec![vec![3.0f64, -4.0], vec![6.5, -9.0]]));
}

fn main() {
    check_integer();
    check_float();
    let rectangular = Matrix::new(vec![1i32, 2, 3, 4, 5, 6], 2, 3);
    assert!(std::panic::catch_unwind(|| rectangular.transpose()).is_err());
    let overflowing = Matrix::from(vec![vec![100u8]]);
    assert!(std::panic::catch_unwind(|| {
        let _ = 3u8 * &overflowing;
    })
    .is_err());

    let job = Job::new(NameProbe("x"), 2, 100);
    assert_eq!(job.name, "other");
    assert_eq!(job.deadline, 2);
    assert_eq!(job.profit, 100);
    let converted = Job::new(NameProbe("probe"), 3, 40);
    assert_eq!(converted.name, "job");
    assert_eq!(converted.deadline, 3);
    assert_eq!(converted.profit, 40);
    assert!(std::panic::catch_unwind(|| {
        let _ = Job::new("zero", 0, 1);
    })
    .is_err());
}
