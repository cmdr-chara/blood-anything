const PROFILE_EMBEDDED: u32 = u32::from_be_bytes(*b"MBED");

struct ParsedBitfields {
    r_mask: u32,
    g_mask: u32,
    b_mask: u32,
    a_mask: u32,
}

impl ParsedBitfields {
    /// Parse bitfield masks from buffer.
    /// Caller must ensure buffer has sufficient length; this method does not validate.
    /// Note: Caller must ensure buffer has 12 (V2/Core) or 16 (V3/V4/V5) bytes length; this method does not validate.
    #[track_caller]
    fn parse(buffer: &[u8], has_alpha: bool) -> Self {
        let r_mask = u32::from_le_bytes(buffer[0..4].try_into().unwrap());
        let g_mask = u32::from_le_bytes(buffer[4..8].try_into().unwrap());
        let b_mask = u32::from_le_bytes(buffer[8..12].try_into().unwrap());
        let a_mask = if has_alpha {
            u32::from_le_bytes(buffer[12..16].try_into().unwrap())
        } else {
            0
        };

        ParsedBitfields {
            r_mask,
            g_mask,
            b_mask,
            a_mask,
        }
    }
}

struct ParsedIccProfile {
    /// Absolute file offset where the ICC profile data starts.
    profile_offset: u64,
    profile_size: u32,
}

impl ParsedIccProfile {
    /// Parse ICC profile metadata from V5 header buffer.
    /// Returns None if no embedded ICC profile is present.
    /// Note: Caller must ensure buffer has 116 bytes length; this method does not validate.
    #[track_caller]
    fn parse(buffer: &[u8], bmp_header_offset: u64) -> Option<Self> {
        // bV5CSType is at offset 56 from header start, which is offset 52 from after the size field
        let cs_type = u32::from_le_bytes(buffer[52..56].try_into().unwrap());

        // Only embedded profiles are supported
        if cs_type != PROFILE_EMBEDDED {
            return None;
        }

        // bV5ProfileData is at offset 112 from header start, which is offset 108 from after size field
        let profile_offset_from_header = u32::from_le_bytes(buffer[108..112].try_into().unwrap());

        // bV5ProfileSize is at offset 116 from header start, which is offset 112 from after size field
        let profile_size = u32::from_le_bytes(buffer[112..116].try_into().unwrap());

        if profile_size == 0 || profile_offset_from_header == 0 {
            return None;
        }

        // Compute the absolute file offset by adding the header's position to the relative offset
        let profile_offset = bmp_header_offset + u64::from(profile_offset_from_header);

        Some(ParsedIccProfile {
            profile_offset,
            profile_size,
        })
    }
}


struct PaletteOwner {
    palette: Option<Vec<[u8; 3]>>,
}

impl PaletteOwner {
    pub fn get_palette(&self) -> Option<&[[u8; 3]]> {
        self.palette.as_ref().map(|vec| &vec[..])
    }
}

fn header(seed: u64, len: usize) -> Vec<u8> {
    let mut v = Vec::new();
    let mut x = seed;
    for _ in 0..len {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        v.push((x >> 33) as u8);
    }
    v
}

pub fn bitfields_check(seed: u64) -> u64 {
    let alpha = seed % 2 == 0;
    let masks = ParsedBitfields::parse(&header(seed, if alpha { 16 } else { 12 }), alpha);
    (masks.r_mask as u64)
        .wrapping_mul(31)
        .wrapping_add(masks.g_mask as u64)
        .wrapping_mul(31)
        .wrapping_add(masks.b_mask as u64)
        .wrapping_mul(31)
        .wrapping_add(masks.a_mask as u64)
}

pub fn icc_check(seed: u64) -> u64 {
    let mut buffer = header(seed, 116);
    if seed % 4 != 0 {
        let tag = PROFILE_EMBEDDED.to_le_bytes();
        for i in 0..4 {
            buffer[52 + i] = tag[i];
        }
    }
    if seed % 4 == 1 {
        buffer[108..112].fill(0);
    }
    if seed % 4 == 2 {
        buffer[112..116].fill(0);
    }
    match ParsedIccProfile::parse(&buffer, seed % 100000) {
        Some(profile) => profile
            .profile_offset
            .wrapping_mul(31)
            .wrapping_add(profile.profile_size as u64),
        None => 7,
    }
}


pub fn palette_check(seed: u64) -> u64 {
    let empty = PaletteOwner { palette: None };
    let empty_score = (empty.get_palette().is_none() as u64) << 40;
    let len = (seed % 4) as usize;
    let mut colors = Vec::new();
    for index in 0..len {
        colors.push([(seed as u8).wrapping_add(index as u8), index as u8, 255 - index as u8]);
    }
    let owner = PaletteOwner { palette: Some(colors) };
    match owner.get_palette() {
        Some(palette) => palette.iter().enumerate().fold(empty_score, |acc, (at, color)| {
            acc.wrapping_add(((at as u64) + 1).wrapping_mul(
                (color[0] as u64) + 257 * (color[1] as u64) + 65_537 * (color[2] as u64),
            ))
        }),
        None => 999,
    }
}
