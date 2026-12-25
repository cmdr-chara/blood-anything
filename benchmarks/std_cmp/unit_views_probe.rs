use std::ops::{Add, AddAssign, Index, IndexMut, Mul, Sub};

pub trait MatrixElement:
    Add<Output = Self> + Sub<Output = Self> + Mul<Output = Self> + AddAssign + Copy + From<u8>
{
}
impl MatrixElement for u32 {}

pub struct Matrix<T: MatrixElement> {
    data: Vec<T>,
    rows: usize,
    cols: usize,
}

impl<T: MatrixElement> Matrix<T> {
    pub fn new(data: Vec<T>, rows: usize, cols: usize) -> Self {
        if data.len() != rows * cols {
            panic!("Inconsistent data and dimensions combination for matrix")
        }
        Matrix { data, rows, cols }
    }
}

impl<T: MatrixElement> Index<[usize; 2]> for Matrix<T> {
    type Output = T;

    fn index(&self, index: [usize; 2]) -> &Self::Output {
        let [i, j] = index;
        if i >= self.rows || j >= self.cols {
            panic!("Matrix index out of bounds");
        }

        &self.data[(self.cols * i) + j]
    }
}

impl<T: MatrixElement> IndexMut<[usize; 2]> for Matrix<T> {
    fn index_mut(&mut self, index: [usize; 2]) -> &mut Self::Output {
        let [i, j] = index;
        if i >= self.rows || j >= self.cols {
            panic!("Matrix index out of bounds");
        }

        &mut self.data[(self.cols * i) + j]
    }
}

fn get_row_mut(buf: &mut [u8], row_index: usize, row_stride: usize) -> &mut [u8] {
    let start = row_index * row_stride;
    &mut buf[start..][..row_stride]
}

pub fn unit_views_probe(n: u32) -> u64 {
    let mut matrix = Matrix::new(vec![1u32, 2, 3, 4, 5, 6], 2, 3);
    *matrix.index_mut([(n % 2) as usize, (n % 3) as usize]) += (n % 7) + 1;
    let mut buf = vec![1u8, 2, 3, 4, 5, 6];
    let row = get_row_mut(&mut buf, (n % 2) as usize, 3);
    row[(n % 3) as usize] += (n % 2) as u8;
    matrix.data.iter().map(|&x| x as u64).sum::<u64>()
        + 100 * buf.iter().map(|&x| x as u64).sum::<u64>()
}
