// Verbatim extractions (see benchmarks/std_cmp.sh map): hdr/decoder.rs
// split_at_first verbatim, bmp/decoder.rs get_palette verbatim, seam_carving.rs
// VerticalSeam/VerticalSeams struct + get_seam/to_vec verbatim. Scaffold:
// BmpDecoder replaced by a palette-holder struct with the same field shape;
// the generic R parameter of the real decoder is absent — it plays no part
// in get_palette.

// Splits string into (before separator, after separator) tuple
// or None if separator isn't found
fn split_at_first<'a>(s: &'a str, separator: &str) -> Option<(&'a str, &'a str)> {
    match s.find(separator) {
        None | Some(0) => None,
        Some(p) if p >= s.len() - separator.len() => None,
        Some(p) => Some((&s[..p], &s[(p + separator.len())..])),
    }
}

struct PaletteHolder {
    palette: Option<Vec<[u8; 3]>>,
}

impl PaletteHolder {
    pub fn get_palette(&self) -> Option<&[[u8; 3]]> {
        self.palette.as_ref().map(|vec| &vec[..])
    }
}

/// A Vertical seam is a vec of x coordinate of the seam, one per row of the original
/// image in the reverse order of rows.
pub struct VerticalSeam(pub Vec<u32>);

pub struct VerticalSeams {
    seam_energies: Vec<u64>,
    deltas: Vec<i8>,
    /// Width of the image the vertical seams are from.
    width: u32,
    /// Height of the image the vertical seams are from.
    height: u32,
}

impl VerticalSeams {
    /// Get the VerticalSeam that starts at X
    pub fn get_seam(&self, start_x: usize) -> VerticalSeam {
        let (width, height) = (self.width as usize, self.height as usize);
        let mut x = start_x;
        let mut seam = Vec::with_capacity(height);
        seam.push(x as u32);

        for y in 0..height.saturating_sub(1) {
            let delta = self.deltas[(y * width) + x];

            x = ((x as isize) + (delta as isize)) as usize;
            seam.push(x as u32);
        }

        seam.reverse();

        VerticalSeam(seam)
    }

    /// A vector containing all [`VerticalSeam`].
    /// All VerticalSeam are relative to the original coordinate space of the image.
    pub fn to_vec(&self) -> Vec<VerticalSeam> {
        (0..self.width as usize).map(|x| self.get_seam(x)).collect()
    }
}

pub fn split_first_probe(seed: u64) -> u64 {
    let lines = ["key=value", "novalue", "=x", "ab", "a=b=c", "héllo=wörld"];
    let seps = ["=", "b", "z"];
    let line = lines[(seed % 6) as usize];
    let sep = seps[((seed / 6) % 3) as usize];
    match split_at_first(line, sep) {
        Some((l, r)) => (l.len() * 100 + r.len()) as u64 + 1,
        None => 0,
    }
}

pub fn palette_probe(seed: u64) -> u64 {
    let holder = if seed % 3 == 0 {
        PaletteHolder { palette: None }
    } else {
        let n = (seed % 4) as usize;
        let mut v = Vec::new();
        for i in 0..n { v.push([i as u8, (seed % 250) as u8, 7u8]); }
        PaletteHolder { palette: Some(v) }
    };
    match holder.get_palette() {
        Some(p) => p.len() as u64 * 10 + if p.is_empty() { 0 } else { p[0][1] as u64 },
        None => 999,
    }
}

pub fn seam_probe(seed: u64) -> u64 {
    // Zero deltas keep x inside the image for every input; the step order
    // reversal itself is compared bitwise in the reverse_* wrappers, where
    // distinct elements make ordering observable.
    let width = (seed % 3 + 3) as u32;
    let height = (seed % 4 + 2) as u32;
    let n = (width * height) as usize;
    let mut deltas = Vec::new();
    for _ in 0..n { deltas.push(0i8); }
    let seams = VerticalSeams {
        seam_energies: vec![0u64; width as usize],
        deltas,
        width,
        height,
    };
    let seam = seams.get_seam((seed % width as u64) as usize);
    let all = seams.to_vec();
    seam.0.len() as u64 * 100 + all.len() as u64 * 10 + all[0].0[0] as u64
}
