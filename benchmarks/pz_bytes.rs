use pz_model::import::scene::{AiMaterial, PTI_STRING};
use pz_world::isoregion::JobChunkUpdate;
use std::{fmt::Write, path::Path};

include!("byte_readers.rs");
include!("vorbis.rs");
#[allow(dead_code)]
mod riff {
    include!("riff.rs");
}

pub(super) fn check_items<T: std::fmt::Debug>(tests: &mut String, name: &str, values: &[T]) {
    writeln!(tests, "    assert {name}.len() == {}", values.len()).unwrap();
    for (i, value) in values.iter().enumerate() {
        writeln!(tests, "    assert {name}[{i}] == {value:?}").unwrap();
    }
}

fn zones() -> String {
    let mut tests = String::from("namespace ba_pz_core\n");
    let mut header = [0u8; 44];
    header[..4].copy_from_slice(b"TZif");
    let mut v1 = header.to_vec();
    v1[35] = 2;
    v1[39] = 2;
    v1.extend((-500i32).to_be_bytes());
    v1.extend(700i32.to_be_bytes());
    v1.extend([1, 0]);
    for (offset, dst) in [(-3600i32, 0), (7200, 1)] {
        v1.extend(offset.to_be_bytes());
        v1.extend([dst, 0]);
    }
    header[4] = b'2';
    let mut v2 = header.to_vec();
    header[35] = 1;
    header[39] = 1;
    v2.extend(header);
    v2.extend((-5_000_000_000i64).to_be_bytes());
    v2.push(0);
    v2.extend(1800i32.to_be_bytes());
    v2.extend([0, 0]);

    for (case, bytes) in [
        &[][..],
        b"bad!",
        &v1[..43],
        &v1[..51],
        &v1[..64],
        &v1,
        &v2[..88],
        &v2[..96],
        &v2,
    ]
    .into_iter()
    .enumerate()
    {
        writeln!(tests, "test \"zone data {case}\" {{").unwrap();
        writeln!(tests, "    let bytes: Vec<u8> = {bytes:?}").unwrap();
        for (name, value) in [("be32", be32(bytes, 44)), ("be64", be64(bytes, 44))] {
            writeln!(
                tests,
                "    assert {name}(bytes, 44) == Option<i64>.{value:?}"
            )
            .unwrap();
        }
        if let Some(c) = counts(bytes, 0) {
            writeln!(tests, "    let c = match counts(bytes, 0) {{ .Some(v) => v, .None => {{ assert false }} }}").unwrap();
            check_items(&mut tests, "c", &c);
        } else {
            tests.push_str("    assert counts(bytes, 0).is_none()\n");
        }
        if let Some(tz) = TzInfo::parse(bytes) {
            tests.push_str("    let zone = match debug__TzInfo_parse(bytes) { .Some(v) => v, .None => { assert false } }\n");
            check_items(&mut tests, "zone.transitions", &tz.transitions);
            check_items(&mut tests, "zone.type_idx", &tz.type_idx);
            check_items(&mut tests, "zone.offsets", &tz.offsets);
            check_items(&mut tests, "zone.isdst", &tz.isdst);
        } else {
            tests.push_str("    assert debug__TzInfo_parse(bytes).is_none()\n");
        }
        tests.push_str("}\n");
    }
    tests
}

fn check_chunk(tests: &mut String, path: &str, chunk: &riff::Chunk) {
    check_items(tests, &format!("{path}.id"), &chunk.id);
    writeln!(
        tests,
        "    assert {path}.body.0 == {} && {path}.body.1 == {}",
        chunk.body.start, chunk.body.end
    )
    .unwrap();
    match chunk.list_type {
        Some(list) => writeln!(
            tests,
            "    assert match {path}.list_type {{ .Some(t) => t == {list:?}, .None => false }}"
        )
        .unwrap(),
        None => writeln!(tests, "    assert {path}.list_type.is_none()").unwrap(),
    }
    writeln!(
        tests,
        "    assert {path}.children.len() == {}",
        chunk.children.len()
    )
    .unwrap();
    for (i, child) in chunk.children.iter().enumerate() {
        check_chunk(tests, &format!("{path}.children[{i}]"), child);
    }
}

fn audio() -> String {
    let mut tests = String::from("namespace ba_pz_audio\n");
    let bank = b"RIFF\x24\0\0\0FEV LIST\x0e\0\0\0BANKDATA\x01\0\0\0A\0SND \x02\0\0\0xy";
    for (case, bytes) in [
        b"RIF".as_slice(),
        b"BAD!\x04\0\0\0FEV ",
        b"RIFF\x04\0\0\0BAD!",
        &bank[..12],
        &bank[..33],
        &bank[..43],
        bank,
    ]
    .into_iter()
    .enumerate()
    {
        writeln!(tests, "test \"bank chunks {case}\" {{").unwrap();
        writeln!(tests, "    let bank: Vec<u8> = {bytes:?}").unwrap();
        if let Some(chunk) = riff::parse(bytes) {
            tests.push_str(
                "    let root = match parse(bank) { .Some(v) => v, .None => { assert false } }\n",
            );
            check_chunk(&mut tests, "root", &chunk);
        } else {
            tests.push_str("    assert parse(bank).is_none()\n");
        }
        tests.push_str("}\n");
    }
    let bytes = [0, 0x11, 0x22, 0x33, 0xff, 0];
    for (kind, end) in [(1, 5), (11, 4), (11, 5), (11, 6)] {
        let sample = Sample {
            name: None,
            frequency: 0,
            channels: 0,
            frames: 0,
            data: 0..0,
            loop_points: None,
            chunks: vec![(kind, 1..end)],
        };
        let crc = setup_crc(&bytes, &sample);
        writeln!(tests, "test \"Vorbis chunk {kind} end {end}\" {{").unwrap();
        writeln!(tests, "    let bytes: Vec<u8> = {bytes:?}").unwrap();
        writeln!(tests, "    let sample = Sample {{ name: .None, frequency: 0, channels: 0, frames: 0, data: (0, 0), loop_points: .None, chunks: [({kind}, (1, {end}))] }}").unwrap();
        writeln!(
            tests,
            "    assert setup_crc(bytes, sample) == Option<u32>.{crc:?}\n}}"
        )
        .unwrap();
    }
    tests
}

fn materials() -> String {
    let mut tests = String::from("namespace ba_pz_model\n");
    for (case, bytes) in [
        &[][..],
        &[1, 2, 3],
        &[0, 0, 0, 0],
        &[2, 0, 0, 0, 0xc3, 0xa9, 88],
        &[9, 0, 0, 0, b'A', b'B'],
        &[3, 0, 0, 0, 0xff, b'a', 0xc3],
    ]
    .into_iter()
    .enumerate()
    {
        let mut material = AiMaterial::default();
        material.add("key", 3, 4, PTI_STRING, bytes.to_vec());
        writeln!(tests, "test \"material string {case}\" {{").unwrap();
        writeln!(tests, "    let m = AiMaterial {{ properties: [AiMaterialProperty {{ key: \"key\", semantic: 3, index: 4, ty: {PTI_STRING}, data: {bytes:?} }}] }}").unwrap();
        for index in [3, 4] {
            let text = material.get_string("key", 3, index);
            writeln!(tests, "    assert import__scene__AiMaterial_get_string(m, \"key\", 3, {index}) == Option<str>.{text:?}").unwrap();
        }
        tests.push_str("}\n");
    }
    tests
}

fn regions() -> String {
    let mut tests = String::from(
        "namespace ba_pz_world\ntest \"append region chunks and preserve state on failure\" {\n    let job = isoregion__JobChunkUpdate_new()\n",
    );
    let mut job = JobChunkUpdate::new();
    for (i, length) in [7, -1, 8, 4].into_iter().enumerate() {
        let mut bytes: Vec<u8> = [23i32, 5, -1, 2, length]
            .into_iter()
            .flat_map(i32::to_be_bytes)
            .collect();
        bytes.extend([5, 0, 255]);
        if i == 3 {
            bytes.truncate(18);
        }
        let word = get_i32(&bytes, 16);
        let result = job.add_chunk_from_file(&bytes);
        writeln!(tests, "    let input{i}: Vec<u8> = {bytes:?}").unwrap();
        writeln!(
            tests,
            "    assert get_i32(input{i}, 16) == Option<i32>.{word:?}"
        )
        .unwrap();
        writeln!(tests, "    assert isoregion__JobChunkUpdate_add_chunk_from_file(mut job, input{i}) == Option<bool>.{result:?}").unwrap();
        writeln!(tests, "    assert job.chunk_count == {}", job.chunk_count()).unwrap();
        writeln!(
            tests,
            "    assert job.buffer_max_bytes == {}",
            job.bytes().len()
        )
        .unwrap();
        check_items(&mut tests, "job.buffer", job.bytes());
    }
    tests.push_str("}\n");
    tests
}

fn check_path(tests: &mut String, call: &str, expected: Option<&Path>) {
    if let Some(path) = expected {
        writeln!(
            tests,
            "    let path = match {call}(state) {{ .Some(p) => p, .None => {{ assert false }} }}"
        )
        .unwrap();
        check_items(tests, "path.encoded", path.as_os_str().as_encoded_bytes());
    } else {
        writeln!(tests, "    assert {call}(state).is_none()").unwrap();
    }
}

fn directories(output: &Path) -> std::io::Result<()> {
    use super::view_record;
    use pz_core::core::Core;
    use pz_core::debug::{DebugLog, MemorySink};

    let core_types = std::fs::read_to_string(output.join("pz_core/mod.blood"))?;
    let world_types = std::fs::read_to_string(output.join("pz_world/mod.blood"))?;
    let mut cache = String::from("namespace ba_pz_core\n");
    let mut regions = String::from("namespace ba_pz_world\n");
    let mut inputs = vec![
        None,
        Some("".into()),
        Some("a//../猫/".into()),
        Some("a\0b".into()),
    ];
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        inputs.push(Some(
            std::ffi::OsString::from_vec(vec![255, 47, 128]).into(),
        ));
    }
    let root = view_record(&world_types, "DataRoot", &[]);
    for (case, dir) in inputs.into_iter().enumerate() {
        let region = RegionDirectory { dir };
        let mut core = Core::new();
        let mut log = DebugLog::new();
        log.set_sink(MemorySink::new());
        log.set_cache_dir(region.dir.clone());
        let value = match &region.dir {
            None => ".None".into(),
            Some(path) => {
                core.set_cache_dir(path.clone());
                let bytes = path.as_os_str().as_encoded_bytes();
                format!(".Some(Ext_std__path__PathBuf {{ encoded: {bytes:?} }})")
            }
        };
        let state = view_record(&core_types, "CoreView", &[("cache_dir", value.clone())]);
        writeln!(
            cache,
            "test \"core cache {case}\" {{\n    let state = {state}"
        )
        .unwrap();
        check_path(&mut cache, "core__Core_cache_dir", core.cache_dir());
        cache.push_str("}\n");

        let logger = view_record(
            &core_types,
            "DebugLogView",
            &[
                ("cache_dir", value.clone()),
                ("severities", format!("[{}]", [".Off"; 76].join(", "))),
                ("general_err_severity", ".Trace".into()),
            ],
        );
        writeln!(
            cache,
            "test \"debug cache {case}\" {{\n    let state = {logger}"
        )
        .unwrap();
        check_path(&mut cache, "debug__DebugLog_cache_dir", log.cache_dir());
        cache.push_str("}\n");

        let state = view_record(
            &world_types,
            "IsoRegions",
            &[("dir", value), ("roots", format!("[{root}, {root}]"))],
        );
        writeln!(
            regions,
            "test \"region directory {case}\" {{\n    let state = {state}"
        )
        .unwrap();
        check_path(
            &mut regions,
            "isoregion__IsoRegions_directory",
            region.directory(),
        );
        regions.push_str("}\n");
    }
    std::fs::write(output.join("bytes_cache_test.blood"), cache)?;
    std::fs::write(output.join("bytes_directory_test.blood"), regions)
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    directories(output)?;
    for (name, tests) in [
        ("zones", zones()),
        ("audio", audio()),
        ("materials", materials()),
        ("regions", regions()),
    ] {
        std::fs::write(output.join(format!("bytes_{name}_test.blood")), tests)?;
    }
    Ok(())
}
