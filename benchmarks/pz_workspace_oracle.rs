//! Generate native Blood tests from the pinned pz-rs workspace (docs/status.md).
use pz_engine::world_hud::WorldHudCamera;
use pz_inventory::device::DevicePresetsRef;
use pz_kahlua::TableRef;
use pz_kahlua::java_io::JavaWrite;
use pz_kahlua::table_save::{Flavor, TableSaveWriter};
use pz_lua_api::hud::host::HudCamera;
use pz_world_render::SharedCameraFrame;
use std::fmt::Write;
use std::path::Path;

fn identity() -> String {
    let a = TableRef::new();
    let b = TableRef::new();
    let mut test = String::from("namespace ba_pz_kahlua\ntest \"table identity\" {\n");
    for mode in ["free", "reading", "writing"] {
        let _reader = (mode == "reading").then(|| a.try_borrow_body().unwrap());
        let _writer = (mode == "writing").then(|| a.try_borrow_body_mut().unwrap());
        // Assign tokens by construction, independently of the Rust comparison.
        let handles = [
            (a.clone(), 1),
            (b.clone(), 2),
            (a.clone(), 1),
            (b.clone(), 2),
        ];
        for (left, i) in &handles {
            for (right, j) in &handles {
                writeln!(
                    test,
                    "    assert table__TableRef_ptr_eq(BaOpaqueRcIdentity {{ token: {i}u64 }}, BaOpaqueRcIdentity {{ token: {j}u64 }}) == {}",
                    left.ptr_eq(right)
                ).unwrap();
            }
        }
    }
    test + "}\n"
}

fn presets() -> String {
    let presets = DevicePresetsRef::default();
    let alias = presets.clone();
    let mut test = String::from("namespace ba_pz_inventory\ntest \"preset read\" {\n");
    for (i, n) in [-155, -1, 0, 1, 10, 42, i32::MAX].into_iter().enumerate() {
        alias.set_max_presets(n);
        let value = alias.owner().try_borrow().unwrap().max_presets;
        writeln!(
            test,
            "    let state{i}: Option<DevicePresetsView> = \
            .Some(DevicePresetsView {{ max_presets: {value} }})"
        )
        .unwrap();
        writeln!(
            test,
            "    assert device__DevicePresetsRef_max_presets(state{i}) == {}",
            presets.max_presets()
        )
        .unwrap();
    }
    test + "}\n"
}

fn camera() -> String {
    let frame = SharedCameraFrame::default();
    let camera = WorldHudCamera(frame.clone());
    let mut test = String::from(
        "namespace ba_pz_engine\ntest \"camera frame\" {\n    let o = \
         ba_pz_world_render.PlayerCameraOffsets { right_click: (0.0, 0.0), \
         t_off: .None, defered: (0.0, 0.0) }\n",
    );
    for n in 0..4 {
        frame.borrow_mut().frame_player_index = n;
        let value = frame.try_borrow().unwrap().frame_player_index;
        writeln!(
            test,
            "    let view{n}: Option<ba_pz_world_render.CameraFrame> = \
            .Some(ba_pz_world_render.CameraFrame {{ cameras: [.None, .None, .None, .None], \
            offsets: [o, o, o, o], player_index: 0, frame_player_index: {value} }})"
        )
        .unwrap();
        writeln!(
            test,
            "    assert world_hud__WorldHudCamera_frame_player_index(view{n}) == {}",
            camera.frame_player_index()
        )
        .unwrap();
    }
    test + "}\n"
}

fn writers() -> String {
    let mut tests = String::from("namespace ba_pz_kahlua\n");
    for (name, flavor) in [
        ("ByteBuffer", Some(Flavor::ByteBuffer)),
        ("DataStream", Some(Flavor::DataStream)),
        ("utf", None),
    ] {
        writeln!(tests, "test \"wire {name}\" {{").unwrap();
        for (i, value) in ["", "text", "à東京", "a𐐀b", "λ𐀀"].into_iter().enumerate() {
            // Start with a nonempty buffer so replacing it would fail the comparison.
            let mut bytes = vec![17u8];
            writeln!(tests, "    let b{i}: Vec<u8> = [17u8]").unwrap();
            if let Some(flavor) = flavor {
                bytes.write_string(value, flavor).unwrap();
                writeln!(
                    tests,
                    "    std__vec__Vec_u8__write_string(mut b{i}, {value:?}, \
                    Flavor.{name}) catch {{ _ => {{ assert false }} }}"
                )
                .unwrap();
            } else {
                bytes.write_string_utf(Some(value));
                writeln!(
                    tests,
                    "    std__vec__Vec_u8__write_string_utf(mut b{i}, Option<str>.Some({value:?}))"
                )
                .unwrap();
            }
            writeln!(tests, "    let expected{i}: Vec<u8> = {bytes:?}").unwrap();
            writeln!(tests, "    assert b{i}.len() == expected{i}.len()").unwrap();
            writeln!(
                tests,
                "    for j in 0u64..b{i}.len() {{ assert b{i}[j] == expected{i}[j] }}"
            )
            .unwrap();
        }
        tests.push_str("}\n");
    }
    tests
}

fn main() -> std::io::Result<()> {
    let output = std::env::args_os()
        .nth(1)
        .expect("pass the translated workspace directory");
    let output = Path::new(&output);
    std::fs::write(output.join("identity_test.blood"), identity())?;
    std::fs::write(output.join("presets_test.blood"), presets())?;
    std::fs::write(output.join("wire_test.blood"), writers())?;
    std::fs::write(output.join("hud_test.blood"), camera())
}
