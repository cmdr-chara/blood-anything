//! Import the AV1 probability model at translation time from the pinned
//! rav1e crate. Only the first quantizer context and 8x8 DCT rows are
//! needed. The generated package has no link-time dependency on rav1e.
use std::path::PathBuf;

// The five arrays in the audited source are nested integer literals.
fn numbers(source: &str, name: &str) -> Option<Vec<u16>> {
    let (_, decl) = source.split_once(&format!("static av1_default_{name}_cdfs:"))?;
    let (_, data) = decl.split_once("d([")?;
    let (data, _) = data.split_once("]);")?;
    data.split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().ok())
        .collect()
}

fn model(source: &str, plane: usize) -> Option<String> {
    let mut values = Vec::new();
    let mut row = |cdf: &[u16]| -> Option<()> {
        for &v in cdf {
            values.push(32768u16.checked_sub(v)?);
        }
        values.push(0);
        Some(())
    };
    // Empty transform and DC sign with no neighbours.
    row(&[if plane == 0 { 31548 } else { 5403 }])?;
    row(&[if plane == 0 { 16000 } else { 15232 }])?;
    let end = numbers(source, "eob_multi64")?;
    row(end.get(12 * plane..12 * plane + 6)?)?;
    // [quantizer][tx size][plane type][context][symbols - 1].
    // Only the two-dimensional neighbour contexts can be selected here.
    for (name, contexts, used, width) in [
        ("eob_extra", 9, 5, 1),
        ("coeff_base_eob_multi", 4, 4, 2),
        ("coeff_base_multi", 42, 26, 3),
        ("coeff_lps_multi", 21, 21, 3),
    ] {
        let data = numbers(source, name)?;
        let offset = (2 + plane) * contexts * width;
        for ctx in 0..used {
            let at = offset + ctx * width;
            row(data.get(at..at + width)?)?;
        }
    }
    (values.len() == 221).then(|| format!("{values:?}"))
}

pub(super) fn source() -> Option<String> {
    let path = PathBuf::from(std::env::var_os("BA_VERIFIED_RAV1E")?);
    let source = std::fs::read_to_string(&path).ok()?;
    let license = std::fs::read_to_string(path.parent()?.parent()?.join("LICENSE")).ok()?;
    let notice = license
        .lines()
        .map(|line| format!("// {line}\n"))
        .collect::<String>();
    let encoder = include_str!("av1.blood")
        .replace("BA_AV1_LUMA", &model(&source, 0)?)
        .replace("BA_AV1_CHROMA", &model(&source, 1)?);
    Some(format!(
        "// AV1 probability table data from rav1e 0.8.1\n{notice}\n{encoder}"
    ))
}
