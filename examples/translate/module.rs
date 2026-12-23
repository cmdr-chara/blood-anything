pub mod metrics {
    struct Pair { left: i32, right: i32 }
    enum Choice { First, Second }

    fn keep<T: Copy>(x: T) -> T { x }

    pub fn smaller(x: i32, y: i32) -> i32 {
        let pair = Pair { left: x, right: y };
        let pick = if x < y { Choice::First } else { Choice::Second };
        match pick {
            Choice::First => keep::<i32>(pair.left),
            Choice::Second => pair.right,
        }
    }

    pub fn sum(x: i32) -> i32 {
        let mut total = 0;
        for i in 0..x { total += i; }
        total
    }

    pub fn halve(x: i32) -> i32 {
        let mut v = x;
        while v > 1 { v /= 2; }
        v
    }
}
