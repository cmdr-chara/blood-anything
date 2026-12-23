pub fn square(x: i32) -> i32 {
    x * x
}

pub fn distance(x: i32, y: i32) -> i32 {
    let delta: i32 = x - y;
    return square(delta);
}

pub fn clamp(x: i32) -> i32 {
    if x < 0 { 0 } else if x > 5 { 5 } else { x }
}

pub fn scale(x: f64) -> f64 {
    x * 1.5 + 2.0
}
