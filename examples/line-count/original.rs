use std::io::{self, Read};

fn main() -> io::Result<()> {
    let mut input = Vec::new();
    io::stdin().read_to_end(&mut input)?;
    let lines = input.iter().filter(|&&b| b == b'\n').count();
    println!("{lines}");
    Ok(())
}
