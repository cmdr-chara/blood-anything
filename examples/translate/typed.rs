use std::cell::Cell;

macro_rules! make_square {
    ($name:ident) => {
        pub fn $name(n: i32) -> i32 {
            n * n
        }
    };
}
make_square!(square);

pub struct Counter {
    pub value: Cell<i32>,
}

impl Counter {
    fn add(&self, delta: i32) {
        self.value.set(self.value.get() + delta);
    }
}

fn update(counter: &Counter, n: i32) {
    counter.add(n);
}

pub fn twice(n: i32) -> i32 {
    let counter = Counter {
        value: Cell::new(n),
    };
    update(&counter, n);
    counter.value.get()
}

pub trait Score {
    fn score(&self, n: i32) -> i32;
}

pub struct Offset(pub i32);
pub struct Scale(pub i32);

impl Score for Offset {
    fn score(&self, n: i32) -> i32 {
        n + self.0
    }
}
impl Score for Scale {
    fn score(&self, n: i32) -> i32 {
        n * self.0
    }
}

pub fn apply(op: &dyn Score, n: i32) -> i32 {
    op.score(n)
}

pub fn dispatch(n: i32) -> i32 {
    let op = Offset(3);
    apply(&op, n) + Scale(2).score(n)
}

pub fn sum_positive<'a>(values: &'a [i32]) -> i32 {
    values
        .iter()
        .copied()
        .filter(|x| *x > 0)
        .map(|x| x * 2)
        .sum()
}

pub fn total(n: i32) -> i32 {
    sum_positive(&[n, 2, -3])
}

pub fn bump(values: &mut [i32]) {
    for value in values.iter_mut() {
        *value += 1;
    }
}

pub fn checked(n: i32) -> Result<i32, i32> {
    if n < 0 {
        return Err(n);
    }
    Ok(square(n))
}

pub fn checked_next(n: i32) -> Result<i32, i32> {
    let value = checked(n)?;
    Ok(value + 1)
}

pub fn recover(n: i32) -> i32 {
    match checked_next(n) {
        Ok(value) => value,
        Err(code) => code - 1,
    }
}

pub fn choose(x: Option<i32>) -> i32 {
    match x {
        Some(n) => n,
        None => -1,
    }
}

pub fn recurse(n: i32) -> i32 {
    if n <= 0 { 0 } else { n + recurse(n - 1) }
}
