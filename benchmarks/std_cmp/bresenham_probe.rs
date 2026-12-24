use std::mem::swap;

pub struct BresenhamLineIter {
    dx: f32,
    dy: f32,
    x: i32,
    y: i32,
    error: f32,
    end_x: i32,
    is_steep: bool,
    y_step: i32,
}

impl BresenhamLineIter {
    /// Creates a [`BresenhamLineIter`] which will iterate over the integer coordinates
    /// between `start` and `end`.
    pub fn new(start: (f32, f32), end: (f32, f32)) -> BresenhamLineIter {
        let (mut x0, mut y0) = (start.0, start.1);
        let (mut x1, mut y1) = (end.0, end.1);

        let is_steep = (y1 - y0).abs() > (x1 - x0).abs();
        if is_steep {
            swap(&mut x0, &mut y0);
            swap(&mut x1, &mut y1);
        }

        if x0 > x1 {
            swap(&mut x0, &mut x1);
            swap(&mut y0, &mut y1);
        }

        let dx = x1 - x0;

        BresenhamLineIter {
            dx,
            dy: (y1 - y0).abs(),
            x: x0 as i32,
            y: y0 as i32,
            error: dx / 2f32,
            end_x: x1 as i32,
            is_steep,
            y_step: if y0 < y1 { 1 } else { -1 },
        }
    }
}

pub fn bresenham_new_check(seed: u64) -> u64 {
    let mut x = seed | 1;
    x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    let x0 = (((x >> 33) % 200) as f32) - 100.0;
    x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    let y0 = (((x >> 33) % 200) as f32) - 100.0;
    x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    let x1 = (((x >> 33) % 200) as f32) - 100.0;
    x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    let y1 = (((x >> 33) % 200) as f32) - 100.0;
    let iter = BresenhamLineIter::new((x0, y0), (x1, y1));
    let mut total = 0u64;
    total = total.wrapping_mul(31).wrapping_add(iter.dx.to_bits() as u64);
    total = total.wrapping_mul(31).wrapping_add(iter.dy.to_bits() as u64);
    total = total.wrapping_mul(31).wrapping_add(iter.x as u64);
    total = total.wrapping_mul(31).wrapping_add(iter.y as u64);
    total = total.wrapping_mul(31).wrapping_add(iter.error.to_bits() as u64);
    total = total.wrapping_mul(31).wrapping_add(iter.end_x as u64);
    total = total.wrapping_mul(31).wrapping_add(iter.is_steep as u64);
    total = total.wrapping_mul(31).wrapping_add(iter.y_step as u64);
    total
}
