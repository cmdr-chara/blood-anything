#[derive(Clone)]
pub struct Pair {
    pub x: u32,
    pub y: u32,
}

pub struct Counted {
    pub value: u32,
    pub clones: u32,
}

impl Clone for Counted {
    fn clone(&self) -> Self {
        Counted {
            value: self.value,
            clones: self.clones + 1,
        }
    }
}

fn read_pair(p: &Pair) -> u32 {
    p.x + p.y
}

fn read_counted(c: &Counted) -> u32 {
    c.value
}

// (a) aggregate argument stays readable after the call; handwritten Clone not invoked by passing
pub fn pass_check(seed: u64) -> u64 {
    let q = Pair {
        x: (seed % 100) as u32,
        y: (seed % 50) as u32,
    };
    let first = read_pair(&q);
    let second = read_pair(&q);
    let c = Counted {
        value: (seed % 70) as u32,
        clones: 0,
    };
    let read = read_counted(&c);
    let after = c.clones;
    (first + second + read) as u64 * 256 + after as u64
}

// (b) extend zero-length and self-source-via-clone
pub fn extend_edge_check(seed: u64) -> u64 {
    let mut v: Vec<u32> = vec![1, 2, 3];
    let empty: Vec<u32> = Vec::new();
    v.extend_from_slice(&empty);
    let len_after_empty = v.len() as u64;
    let snapshot = v.clone();
    v.extend_from_slice(&snapshot[..2]);
    let mut acc = len_after_empty * 64 + v.len() as u64;
    for i in 0..v.len() {
        acc = acc.wrapping_mul(31).wrapping_add(v[i] as u64);
    }
    acc
}

// (c) iter_mut().enumerate() with break/continue/return
pub fn iter_mut_edge_check(seed: u64) -> u64 {
    let mut data: Vec<u32> = vec![10, 20, 30, 40, 50];
    for (i, item) in data.iter_mut().enumerate() {
        if i == 1 {
            continue;
        }
        if i == 4 {
            break;
        }
        *item = item.wrapping_add((seed % 7) as u32);
    }
    let mut acc = 0u64;
    for i in 0..data.len() {
        acc = acc.wrapping_mul(31).wrapping_add(data[i] as u64);
    }
    acc
}

pub fn iter_mut_return_check(seed: u64) -> u64 {
    let mut data: Vec<u32> = vec![1, 2, 3];
    for (i, item) in data.iter_mut().enumerate() {
        if i == 2 {
            return 777;
        }
        *item = item.wrapping_add(1);
    }
    data[0] as u64
}

// (e) unwrap_or_else closure mutating an outer variable, on a fallible call
fn fallible(seed: u64) -> Result<u32, u32> {
    if seed % 2 == 0 {
        Ok(5)
    } else {
        Err(9)
    }
}

pub fn unwrap_mutate_check(seed: u64) -> u64 {
    let mut calls = 0u32;
    let inner = fallible(seed).unwrap_or_else(|e| {
        calls = calls.wrapping_add(1);
        e.wrapping_add(100)
    });
    inner as u64 * 16 + calls as u64
}
