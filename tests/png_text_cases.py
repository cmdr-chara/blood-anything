"""Finite dependency witnesses built from the wire bytes of real PNGs."""
import json


NEGATIVES = r"""
impl<R: BufRead + Seek> ApngDecoder<R> {
    fn through_alias(&mut self) -> ImageResult<DecoderPreparedImage> {
        let adapter = &mut self.inner;
        adapter.prepare_image()
    }
}

impl<R: BufRead + Seek> PngDecoder<R> {
    fn source_alias(&mut self, limits: Limits) -> ImageResult<()> {
        if let Some(decoder) = &mut self.decoder {
            let alias = decoder;
            alias.set_limits(png::Limits { bytes: 42 });
            self.limits = limits;
            Ok(())
        } else {
            Err(decoding_started_already())
        }
    }

    fn source_redirect(&mut self, other: &mut png::Decoder<R>) -> ImageResult<()> {
        if let Some(decoder) = &mut self.decoder {
            std::mem::swap(decoder, other);
            Ok(())
        } else {
            Err(decoding_started_already())
        }
    }

    fn borrowed_text(&mut self) -> ImageResult<Option<&png::text_metadata::ITXtChunk>> {
        let reader = self.ensure_reader_and_header()?;
        Ok(reader.info().utf8_text.iter().find(|c| c.keyword == XMP_KEY))
    }
}
"""


def expected(data):
    if data == "absent":
        return ".Ok(.None) => true"
    if data == "decoding":
        return ".Err(e) => match e.value { .Decoding { .. } => true, _ => false }"
    array = json.loads(data)
    return f".Ok(.Some(b)) => b.len() == {len(array)} && " + " && ".join(
        f"b[{index}] == {value}" for index, value in enumerate(array)
    )


def cases(prefix, rows):
    rows = [row.split("|") for row in rows]
    itxt = rows[2][4]
    ztxt = rows[2][5]
    large = rows[3][5]
    yield f"""
priv layer TextLimits: BaReader_Ext_png__Decoder___R___set_limits {{
    fn invoke(n: u64, config: Ext_png__Limits) -> () {{
        assert n < 4
        let expected: u64 = match n {{
            0 => 4000000, 1 => 18446744073709551615, 2 => 131072, _ => 65536
        }}
        assert config.bytes == expected
    }}
}}
priv layer TextInfo: BaReader_Ext_png__Reader___R___info {{
    fn invoke(token: u64) -> Ext_png__Info {{
        assert token >= 10 && token < 14
        let n = token - 10
        let info = metadata(0)
        if n == 2 {{
            info.utf8_text.push(Ext_png__text_metadata__ITXtChunk {{
                keyword: "XML:com.adobe.xmp", compressed: true,
                language_tag: "", translated_keyword: "", text: .Compressed {{ field0: {itxt} }}
            }})
        }}
        info.utf8_text.push(Ext_png__text_metadata__ITXtChunk {{
            keyword: "XML:com.adobe.xmp other", compressed: false,
            language_tag: "", translated_keyword: "", text: .Uncompressed {{ field0: "wrong" }}
        }})
        if n == 1 || n == 2 {{
            info.utf8_text.push(Ext_png__text_metadata__ITXtChunk {{
                keyword: "XML:com.adobe.xmp", compressed: false,
                language_tag: "", translated_keyword: "", text: .Uncompressed {{ field0: "é" }}
            }})
        }}
        info.uncompressed_latin1_text.push(Ext_png__text_metadata__TEXtChunk {{
            keyword: "unused", text: "skip"
        }})
        if n != 0 {{
            info.uncompressed_latin1_text.push(Ext_png__text_metadata__TEXtChunk {{
                keyword: "v1 Raw profile type 8bim", text: "ø"
            }})
        }}
        if n >= 2 {{
            let z: Vec<u8> = if n == 2 {{ {ztxt} }} else {{ {large} }}
            info.compressed_latin1_text.push(Ext_png__text_metadata__ZTXtChunk {{
                keyword: "Raw profile type iptc extra", text: .Compressed {{ field0: z }}
            }})
        }}
        info
    }}
}}
priv layer TextInflateI: BaReader_Ext_png__text_metadata__ITXtChunk__decompress_text_with_limit {{
    fn invoke(mut item: Ext_png__text_metadata__ITXtChunk, limit: u64) -> std.Result<(), Ext_png__DecodingError> {{
        assert item.keyword == "XML:com.adobe.xmp"
        if item.compressed {{
            assert limit == 131072
            let expected: Vec<u8> = {itxt}
            assert match item.text {{ .Compressed {{ field0: z }} => z == expected, _ => false }}
            item.text = .Uncompressed {{ field0: "λ!" }}
        }} else {{
            assert limit == 2097152
        }}
        .Ok(())
    }}
}}
priv layer TextInflateZ: BaReader_Ext_png__text_metadata__ZTXtChunk__decompress_text_with_limit {{
    fn invoke(mut item: Ext_png__text_metadata__ZTXtChunk, limit: u64) -> std.Result<(), Ext_png__DecodingError> {{
        assert item.keyword == "Raw profile type iptc extra"
        let expected: Vec<u8> = if limit == 65536 {{ {large} }} else {{ {ztxt} }}
        assert match item.text {{ .Compressed {{ field0: z }} => z == expected, _ => false }}
        if limit == 65536 {{
            return .Err(.Format {{ field0: Ext_png__decoder__stream__FormatError {{
                inner: .BadTextEncoding {{ field0: .OutOfDecompressionSpace }}
            }} }})
        }}
        assert limit == 131072
        item.text = .Uncompressed {{ field0: "é!" }}
        .Ok(())
    }}
}}"""
    for mode in ("I", "Z"):
        yield f"""
priv layer TextRead{mode}: BaReader_Ext_png__text_metadata__{mode}TXtChunk__get_text {{
    fn invoke(item: Ext_png__text_metadata__{mode}TXtChunk) -> std.Result<str, Ext_png__DecodingError> {{
        match item.text {{
            .Uncompressed {{ field0: s }} => .Ok(s.clone()),
            _ => {{ assert false }}
        }}
    }}
}}"""
    for (_, n, xmp, iptc, _, _), limit in zip(rows, (".Some(4000000)", ".None", ".Some(131072)", ".Some(65536)")):
        yield f"""
test "png staged text {n}" {{
    let d = fresh({n})
    provide {{ PngProbeHeader, PngProbeExpand, PngProbeStart, PngProbeLayout, PngProbeRelease,
              TextInfo, TextLimits, TextInflateI, TextReadI, TextInflateZ, TextReadZ }} {{
        let settings = Limits {{ max_image_width: .None, max_image_height: .None, max_alloc: {limit} }}
        let ok = try {prefix}set_limits<u8>(mut d, move settings)
        assert match ok {{ .Ok(_) => true, _ => false }}
        assert match d.source {{ .Some(token) => token == {n}, _ => false }}
        let xmp = try {prefix}xmp_metadata<u8>(mut d)
        assert match xmp {{ {expected(xmp)}, _ => false }}
        for i in 0u64..2u64 {{
            let iptc = try {prefix}iptc_metadata<u8>(mut d)
            assert match iptc {{ {expected(iptc)}, _ => false }}
        }}
        let later = Limits {{ max_image_width: .None, max_image_height: .None, max_alloc: .Some(1) }}
        let reject = try {prefix}set_limits<u8>(mut d, move later)
        assert match reject {{
            .Err(e) => match e.value {{
                .Parameter {{ field0: p }} => match p.kind {{ .NoMoreData => true, _ => false }},
                _ => false
            }}, _ => false
        }}
    }}
    let expected: Option<u64> = {limit}
    assert d.state.limits.max_alloc == expected
    assert match d.source {{ .None => true, _ => false }}
    assert match d.reader {{ .Some(token) => token == {10+int(n)}, _ => false }}
}}"""
