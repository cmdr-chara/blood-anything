#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum MinMaxResult<T> {
    /// Empty iterator
    NoElements,

    /// Iterator with one element, so the minimum and maximum are the same
    OneElement(T),

    /// More than one element in the iterator, the first element is not larger
    /// than the second
    MinMax(T, T),
}

impl<T: Clone> MinMaxResult<T> {
    /// `into_option` creates an `Option` of type `(T, T)`. The returned `Option`
    /// has variant `None` if and only if the `MinMaxResult` has variant
    /// `NoElements`. Otherwise `Some((x, y))` is returned where `x <= y`.
    /// If the `MinMaxResult` has variant `OneElement(x)`, performing this
    /// operation will make one clone of `x`.
    ///
    /// # Examples
    ///
    /// ```
    /// use itertools::MinMaxResult::{self, MinMax, NoElements, OneElement};
    ///
    /// let r: MinMaxResult<i32> = NoElements;
    /// assert_eq!(r.into_option(), None);
    ///
    /// let r = OneElement(1);
    /// assert_eq!(r.into_option(), Some((1, 1)));
    ///
    /// let r = MinMax(1, 2);
    /// assert_eq!(r.into_option(), Some((1, 2)));
    /// ```
    pub fn into_option(self) -> Option<(T, T)> {
        match self {
            Self::NoElements => None,
            Self::OneElement(x) => Some((x.clone(), x)),
            Self::MinMax(x, y) => Some((x, y)),
        }
    }
}

pub fn into_option_check(seed: u64) -> u64 {
    let mut acc = 0u64;
    let r0: MinMaxResult<i32> = MinMaxResult::NoElements;
    if r0.into_option().is_none() {
        acc = acc.wrapping_add(1);
    }
    let one = MinMaxResult::OneElement((seed % 1000) as i32);
    match one.into_option() {
        Some((x, y)) => acc = acc.wrapping_mul(31).wrapping_add(x as u64).wrapping_add(y as u64 * 4096),
        None => acc = acc.wrapping_add(7),
    }
    let mm = MinMaxResult::MinMax((seed % 500) as i32, (seed % 700) as i32);
    match mm.into_option() {
        Some((x, y)) => acc = acc.wrapping_mul(31).wrapping_add(x as u64).wrapping_add(y as u64 * 4096),
        None => acc = acc.wrapping_add(9),
    }
    acc
}
