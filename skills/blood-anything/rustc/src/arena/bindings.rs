//! Concrete implementations of pinned library interfaces. A binding is only
//! selected for the audited crate, source file, entry and arity. The regular
//! MIR lowering is kept independently under mir.hosted_alternative.
use super::*;

pub(super) fn select(
    tcx: TyCtxt<'_>,
    id: DefId,
    f: &Function,
) -> Option<(&'static str, &'static str, Option<String>)> {
    if tcx.data_layout.pointer_size().bits() != 64 {
        return None;
    }
    let file = tcx
        .sess
        .source_map()
        .lookup_source_file(tcx.def_span(id).lo());
    let digest = file.src_hash.to_string();
    let entry = (f.name.as_str(), f.params.len());
    let (dependency, layout, kernel) = match (tcx.crate_name(id.krate).as_str(), digest.as_str()) {
        // src/codecs/avif/encoder.rs
        (
            "image",
            "md5=28fea91cc2a2d23b0cbe69a2d3654835"
            | "sha256=a834bbc06c217a844b598f96f01cae7df2082cef608997c0d6fd9e80507333f9",
        ) if entry == ("codecs__avif__encoder__AvifEncoder_W__write_image", 5) => (
            Some("BA_VERIFIED_RAVIF"),
            "AVIF: RGB8 sRGB identity matrix, 1..8 pixels per side, speed 10 quality 100, empty memory writer",
            "baMirAvifWrite",
        ),
        // src/codecs/gif.rs
        (
            "image",
            "md5=fa5e9f937a915b3611e75e92fb29bdd1"
            | "sha256=30f158dfeb7be3fafe937ff246ad9a677668b7e7f413ab0c241d399a2b800c9f",
        ) => (
            Some("BA_VERIFIED_GIF"),
            "GIF: default RGBA options, memory reader, logical screen and composited frames",
            match entry {
                ("codecs__gif__GifDecoder_R__read_image", 2) => "baMirGifRead",
                _ => return None,
            },
        ),
        // src/codecs/ico/decoder.rs
        (
            "image",
            "md5=a0fafd756caa7f0ae0109ee01916bad5"
            | "sha256=d637c643022c2590b98e55f63d22404da74cd8c1cea5a035241b5cecb11043e0",
        ) => (
            Some("BA_VERIFIED_PNG"),
            "ICO: borrowed bytes, noninterlaced RGBA8 PNG or uncompressed 24/32-bit DIB with optional AND mask",
            match entry {
                ("codecs__ico__decoder__IcoDecoder_R__new", 1) => "baMirIcoNew",
                ("codecs__ico__decoder__IcoDecoder_R__with_spec_compliance", 2) => "baMirIcoWith",
                ("codecs__ico__decoder__DirEntry_decoder", 3) => "baMirIcoInner",
                ("codecs__ico__decoder__IcoDecoder_R__read_image", 2) => "baMirIcoRead",
                _ => return None,
            },
        ),
        // src/codecs/openexr.rs
        (
            "image",
            "md5=dcf9820a974dea24acc9dce0d3625d68"
            | "sha256=89d1c4fb2bf70a726688868f5dbc2663cd7d76c5b267e4743360e8ad6ef8a4e7",
        ) => (
            Some("BA_VERIFIED_EXR"),
            "EXR: single-part uncompressed f32 RGB/RGBA scanlines, common display and data window, memory I/O",
            match entry {
                ("codecs__openexr__OpenExrDecoder_R__new", 1) => "baMirExrNew",
                ("codecs__openexr__OpenExrDecoder_R__with_alpha_preference", 2) => "baMirExrWith",
                ("codecs__openexr__OpenExrDecoder_R__read_image", 2) => "baMirExrRead",
                ("write_buffer", 5) => "baMirExrWrite",
                ("codecs__openexr__OpenExrEncoder_W__write_image", 5) => "baMirExrEncode",
                _ => return None,
            },
        ),
        // src/codecs/png.rs
        (
            "image",
            "md5=015c7c0ad1917cb29fc37f50eb6b8601"
            | "sha256=a11c4ac6ae04f8cd3904d5f4c0811263310b0c9d71c939c73438d0e6dac1e071",
        ) => (
            Some("BA_VERIFIED_PNG"),
            "APNG: borrowed bytes, noninterlaced RGBA8 frames, full canvas output",
            match entry {
                ("codecs__png__ApngDecoder_R__mix_next_frame", 2) => "baMirPngMix",
                ("codecs__png__ApngDecoder_R__read_image", 2) => "baMirPngRead",
                _ => return None,
            },
        ),
        // src/codecs/tiff.rs
        (
            "image",
            "md5=bcd074199597d152d5422c9081ee10cc"
            | "sha256=7c3dcb25093c1045d43821701d64261600e2da35b500e1ba313e305447b2bae1",
        ) => (
            Some("BA_VERIFIED_TIFF"),
            "TIFF: memory reader, little-endian contiguous strips, uncompressed gray/RGB/RGBA u8/u16/f32",
            match entry {
                ("codecs__tiff__TiffDecoder_R__read_image", 2) => "baMirTiffRead",
                _ => return None,
            },
        ),
        // src/metadata/moxcms.rs
        (
            "image",
            "md5=0ae09a167dc58d8f8be2a50aaf75edf8"
            | "sha256=c806ab0549e22cd09947e8ef30df3c3b91c66ea386547e5b8cf91cf67d77a2c7",
        ) => (
            Some("BA_VERIFIED_MOXCMS"),
            "Full-range sRGB or linear RGB profiles. Builder accepts standard luminance and four RGB/RGBA executor descriptors, cx = u8/u16/f32 group 0..2",
            match entry {
                ("metadata__moxcms__Moxcms_transform", 3) => "baMirCmsTransform",
                ("metadata__moxcms__Moxcms_build_transforms", 3) => "baMirCmsBuild",
                _ => return None,
            },
        ),
        // src/ciphers/diffie_hellman.rs
        (
            "the_algorithms_rust",
            "md5=2c069489cec1dabc50891a479dc295b1"
            | "sha256=0ab530c3e4efb68051b5ce66e9ff2f4c7b60ee632bbd65cc97d9c37b02c78f50",
        ) => (
            Some("BA_VERIFIED_NUM_BIGINT"),
            "Educational replay only. cx must supply a captured UNIX timestamp in nanoseconds. Pinned groups and u32 limbs. Unsuitable for key generation",
            match entry {
                ("ciphers__diffie_hellman__DiffieHellman_new", 1) => "baMirDhNew",
                _ => return None,
            },
        ),
        // src/general/genetic.rs
        (
            "the_algorithms_rust",
            "md5=d26f1c0849ee485a44de1cbdc704bfc1"
            | "sha256=b9bf32eb36a7e90f3d326b3cc5e0318077cd0d88b9995b70169eef0b62cbb45a",
        ) => (
            None,
            "u32 bit strings, Hamming weight fitness, ascending order, binary tournament, single-bit mutation and one-point crossover with seeded StdRng",
            match entry {
                ("general__genetic__GeneticAlgorithm_Rng__Eval__C__Selection__solve", 1) => {
                    "baMirEvolve"
                }
                _ => return None,
            },
        ),
        // src/math/elliptic_curve.rs
        (
            "the_algorithms_rust",
            "md5=a6a01b45b3a76a7a241999e70dc9267d"
            | "sha256=5ef6aff0d249122e501349476370a1588061b06ed3eb4911c1889be306f9c2ae",
        ) => (
            None,
            "PrimeField over a small prime (5..65521). cx points to [P, A, B]. Iterator uses baMirPointNext. Hash writes to a byte vector",
            match entry {
                (
                    "math__elliptic_curve__EllipticCurve_math__field__PrimeField_P___A__B__points",
                    0,
                ) => "baMirCurvePoints",
                (
                    "math__elliptic_curve__EllipticCurve_math__field__PrimeField_P___A__B__cardinality_counted_table",
                    0,
                ) => "baMirCurveCount",
                ("math__elliptic_curve__EllipticCurve_F__A__B__hash", 2) => "baMirCurveHash",
                _ => return None,
            },
        ),
        // src/math/quadratic_residue.rs
        (
            "the_algorithms_rust",
            "md5=439569eb7a94183785f6cc8bb983ceff"
            | "sha256=10d6057d22cbf0c58af702a5546329e6c22dbb1d11ee229705e4c9a52a2ac4ee",
        ) => (
            None,
            "Odd prime 3..65521 and nonzero reduced signed input. cx seeds the random choice of non-residue",
            match entry {
                ("tonelli_shanks", 2) => "baMirTonelli",
                _ => return None,
            },
        ),
        // src/sorting/sleep_sort.rs
        (
            "the_algorithms_rust",
            "md5=8061fd6b89a0ab442aa931c64466d1ee"
            | "sha256=d6bd5f7abb187205b6fd618f6ce25301f1cc8754dcb8ba6f3165ed091c2f9698",
        ) => (
            None,
            "Cooperative timers, usize slice, 20 ms per unit, ordered deadlines, no OS thread scheduling",
            match entry {
                ("sleep_sort", 1) => "baMirSleepSort",
                _ => return None,
            },
        ),
        _ => return None,
    };
    if dependency.is_some_and(|key| std::env::var_os(key).is_none()) {
        return None;
    }
    if matches!(kernel, "baMirEvolve" | "baMirTonelli")
        && std::env::var_os("BA_RAND_0_10_5_BIASED").is_none()
    {
        return None;
    }
    let source = if kernel == "baMirDhNew" {
        Some(groups(file.src.as_deref()?)?)
    } else if kernel == "baMirAvifWrite" {
        Some(av1::source()?)
    } else {
        None
    };
    Some((kernel, layout, source))
}

// Read the public group constants directly from the verified Rust unit.
// The source contains six multiline hex byte literals. If the constants
// are unavailable, fall back to the original MIR implementation.
fn groups(source: &str) -> Option<String> {
    let mut entries = source.split("m.insert(").skip(1);
    let mut arms = String::new();
    for (group, bits) in [
        (5, 1536),
        (14, 2048),
        (15, 3072),
        (16, 4096),
        (17, 6144),
        (18, 8192),
    ] {
        let entry = entries.next()?;
        let (prefix, data) = entry.split_once("b\"")?;
        let id = prefix
            .lines()
            .find_map(|s| s.trim().trim_end_matches(',').parse::<u32>().ok())?;
        let hex: String = data
            .split_once('"')?
            .0
            .chars()
            .filter(|c| !c.is_ascii_whitespace() && *c != '\\')
            .collect();
        if id != group || hex.len() * 4 != bits || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        arms.push_str(&format!("{id} => baMirRecord(mut mem, 0, [\n"));
        for chunk in hex.as_bytes().rchunks_exact(8) {
            let word = u32::from_str_radix(std::str::from_utf8(chunk).ok()?, 16).ok()?;
            arms.push_str(&format!("            baMirScalar({word}),\n"));
        }
        arms.push_str("        ]),\n        ");
    }
    Some(include_str!("groups.blood").replace("BA_GROUP_LIMBS", arms.trim_end()))
}
