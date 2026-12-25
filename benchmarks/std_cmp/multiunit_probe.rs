// Verbatim unit-arity MultiUnzip impl expansion from itertools/src/unziptuple.rs.
// CountUnit is verification scaffolding.
pub trait MultiUnzip<FromI>: Iterator {
    fn multiunzip(self) -> FromI;
}

impl<IT: Iterator<Item = ()>> MultiUnzip<()> for IT {
    fn multiunzip(self) -> () {
        let mut res = ();
        let () = &mut res;

        self.fold((), |(), ()| {
        });
        res
    }
}

#[derive(Clone, Copy)]
pub struct CountUnit {
    at: usize,
    end: usize,
}

impl Iterator for CountUnit {
    type Item = ();
    fn next(&mut self) -> Option<()> {
        if self.at >= self.end {
            return None;
        }
        self.at += 1;
        Some(())
    }
}

pub fn multiunzip_unit_probe(seed: u64) -> u64 {
    let input = vec![(); (seed % 5) as usize];
    input.into_iter().multiunzip();
    7331
}
