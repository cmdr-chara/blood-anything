// vresult_negprobe.rs — forms that must stay TODO in the value-Result theme.

// A trait type parameter as the error (trait Src<E>): the witness machinery
// threads associated types, not type parameters of the trait itself.
pub trait SrcE<E> {
    fn go(&mut self, n: u32) -> Result<u32, E>;
}

pub struct S {
    pub count: u64,
}

impl SrcE<String> for S {
    fn go(&mut self, n: u32) -> Result<u32, String> {
        self.count += 1;
        if n % 2 == 0 { Err("even".to_owned()) } else { Ok(n) }
    }
}

pub fn chain_param<A: SrcE<E>, E>(mut a: A, n: u32) -> Result<u32, E> {
    a.go(n)
}

fn main() {
    println!("x");
}
