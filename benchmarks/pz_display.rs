//! Compare Display text, including the messages stored in I/O errors.
use super::qualified_record;
use pz_fs::{GameFs, jfile::SEP};
use pz_kahlua::LuaError;
use pz_model::loader::LoadError;
use pz_network::client::ConnectError;
use pz_sqlite::Error;
use pz_video::bink::BinkError;
use std::{fmt::Write, fs, io, path::Path};

include!("display_helpers.rs");

fn messages(output: &Path) -> io::Result<()> {
    let mut model = String::from("namespace ba_pz_model\n");
    let mut network = String::from("namespace ba_pz_network\n");
    let mut sqlite = String::from("namespace ba_pz_sqlite\n");
    let mut video = String::from("namespace ba_pz_video\n");
    let mut lua = String::from("namespace ba_pz_lua_api\n");
    let mut world = String::from("namespace ba_pz_world\n");
    for (case, (kind, message)) in [
        (io::ErrorKind::NotFound, "missing 猫"),
        (io::ErrorKind::UnexpectedEof, "truncated\nstream"),
        (io::ErrorKind::PermissionDenied, "access denied"),
        (io::ErrorKind::Other, "IllegalStateException"),
        (io::ErrorKind::Other, ""),
        (io::ErrorKind::InvalidData, "bad\0data"),
    ]
    .into_iter()
    .enumerate()
    {
        let error = || io::Error::new(kind, message);
        let input = format!("BaIoError {{ kind: .{kind:?}, message: {message:?} }}");
        for (tests, function, expected) in [
            (
                &mut model,
                "loader__LoadError_fmt",
                LoadError::Io(error()).to_string(),
            ),
            (
                &mut network,
                "client__ConnectError_fmt",
                ConnectError::Io(error()).to_string(),
            ),
            (&mut sqlite, "Error_fmt", Error::Io(error()).to_string()),
            (
                &mut video,
                "bink__BinkError_fmt",
                BinkError::Io(error()).to_string(),
            ),
        ] {
            writeln!(
                tests,
                r#"test "{function} IO {case}" {{
    assert {function}(.Io {{ field0: {input} }}) == {expected:?}
}}"#
            )
            .unwrap();
        }
        let log = pz_world::java::io_throwable(&error());
        writeln!(
            world,
            r#"test "log exception {case}" {{
    let ex = io_throwable({input})
    assert ex.description == {:?}
    assert ex.stack.len() == {}
}}"#,
            log.description,
            log.stack.len()
        )
        .unwrap();
        let path = "save/λ";
        let LuaError::Runtime { message, class } = io_error(path, error()) else {
            unreachable!()
        };
        writeln!(
            lua,
            r#"test "Lua exception {case}" {{
    let err = io_error_2({path:?}, {input})
    let .Runtime {{ message: msg, class: name }} = err
    assert msg == {message:?}
    assert name == {class:?}
}}"#
        )
        .unwrap();
    }
    for (name, tests) in [
        ("model", model),
        ("network", network),
        ("sqlite", sqlite),
        ("video", video),
        ("lua", lua),
        ("world", world),
    ] {
        fs::write(output.join(format!("display_{name}_test.blood")), tests)?;
    }
    Ok(())
}

fn paths(output: &Path) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let types = fs::read_to_string(output.join("pz_fs/mod.blood"))?;
    let mut tests = String::from("namespace ba_pz_characters\n");
    // base_file only observes base. Supply an empty cache for the unused
    // mutex in the Linux snapshot, just as in a freshly created GameFs.
    let cache = r#"ba_pz_fs.Ext_std__sync__Mutex {
        inner: ba_pz_fs.Ext_std__sys__sync__mutex__futex__Mutex {
            futex: ba_pz_fs.Ext_std__sync__atomic__Atomic {
                v: ba_pz_fs.Ext_std__cell__UnsafeCell {
                    value: ba_pz_fs.Ext_std__sync__atomic__private__Align4 { field0: 0u32 }
                }
            }
        },
        poison: ba_pz_fs.Ext_std__sync__poison__Flag {
            failed: ba_pz_fs.Ext_std__sync__atomic__Atomic {
                v: ba_pz_fs.Ext_std__cell__UnsafeCell {
                    value: ba_pz_fs.Ext_std__sync__atomic__private__Align1 { field0: 0u8 }
                }
            }
        },
        data: ba_pz_fs.Ext_std__cell__UnsafeCell { value: Map.new() }
    }"#;
    let mut game = GameFs::new(output);
    for (i, (base, rel)) in [
        (b"".as_slice(), ""),
        (b"/root/", r"mod\a/b"),
        ("λ/猫".as_bytes(), "a\0b"),
        (b"bad\xffpath", "./a"),
        (b"bad\xe2\x82", "file"),
    ]
    .into_iter()
    .enumerate()
    {
        game.base = std::ffi::OsStr::from_bytes(base).into();
        let expected = base_file(&game, rel);
        let value = qualified_record(
            &types,
            "ba_pz_fs.",
            "GameFs",
            &[
                (
                    "base",
                    format!("ba_pz_fs.Ext_std__path__PathBuf {{ encoded: {base:?} }}"),
                ),
                ("relative_map", cache.into()),
            ],
        );
        writeln!(
            tests,
            r#"test "base path {i}" {{
    let game = {value}
    assert base_file(game, {rel:?}) == {expected:?}
}}"#
        )
        .unwrap();
    }
    fs::write(output.join("display_paths_test.blood"), tests)
}

pub fn generate(output: &Path) -> io::Result<()> {
    messages(output)?;
    paths(output)
}
