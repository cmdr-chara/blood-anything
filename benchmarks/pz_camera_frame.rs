//! Rust/Blood probes for the per-frame HUD camera selectors. CameraFrame is
//! extracted from the pinned hud_camera.rs at oracle build time so the private
//! `camera` method is the exact Rust implementation under test.
use pz_iso_render::Camera;
use pz_iso_render::render_info::MAX_PLAYERS;
use pz_world_render::PlayerCameraOffsets;
use std::fmt::Write;
use std::io;
use std::path::Path;

include!("camera_frame_extracted.rs");

fn blood_f32(value: f32) -> String {
    format!("f32.from_bits({}u32)", value.to_bits())
}

fn blood_pair(value: (f32, f32)) -> String {
    format!("({}, {})", blood_f32(value.0), blood_f32(value.1))
}

fn blood_camera(camera: &Camera) -> String {
    format!(
        "ba_pz_iso_render.Camera {{ off_x: {}, off_y: {}, zoom: {}, x: {}, y: {}, z: {}, fix_jiggly_x: {}, fix_jiggly_y: {}, fix_jiggly_square_x: {}, fix_jiggly_square_y: {} }}",
        camera.off_x,
        camera.off_y,
        blood_f32(camera.zoom),
        blood_f32(camera.x),
        blood_f32(camera.y),
        blood_f32(camera.z),
        blood_f32(camera.fix_jiggly_x),
        blood_f32(camera.fix_jiggly_y),
        blood_f32(camera.fix_jiggly_square_x),
        blood_f32(camera.fix_jiggly_square_y)
    )
}

fn blood_offsets(offsets: &PlayerCameraOffsets) -> String {
    let t_off = match offsets.t_off {
        Some(value) => format!(".Some({})", blood_pair(value)),
        None => ".None".into(),
    };
    format!(
        "PlayerCameraOffsets {{ right_click: {}, t_off: {}, defered: {} }}",
        blood_pair(offsets.right_click),
        t_off,
        blood_pair(offsets.defered)
    )
}

fn blood_frame(frame: &CameraFrame) -> String {
    let cameras = frame
        .cameras
        .iter()
        .map(|camera| match camera {
            Some(camera) => format!(".Some({})", blood_camera(camera)),
            None => ".None".into(),
        })
        .collect::<Vec<_>>()
        .join(", ");
    let offsets = frame
        .offsets
        .iter()
        .map(blood_offsets)
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "CameraFrame {{ cameras: [{cameras}], offsets: [{offsets}], player_index: {}u64, frame_player_index: {}u64 }}",
        frame.player_index, frame.frame_player_index
    )
}

fn camera_matches(camera: &Camera) -> String {
    [
        format!("c.off_x == {}", camera.off_x),
        format!("c.off_y == {}", camera.off_y),
        format!("c.zoom.to_bits() == {}u32", camera.zoom.to_bits()),
        format!("c.x.to_bits() == {}u32", camera.x.to_bits()),
        format!("c.y.to_bits() == {}u32", camera.y.to_bits()),
        format!("c.z.to_bits() == {}u32", camera.z.to_bits()),
        format!(
            "c.fix_jiggly_x.to_bits() == {}u32",
            camera.fix_jiggly_x.to_bits()
        ),
        format!(
            "c.fix_jiggly_y.to_bits() == {}u32",
            camera.fix_jiggly_y.to_bits()
        ),
        format!(
            "c.fix_jiggly_square_x.to_bits() == {}u32",
            camera.fix_jiggly_square_x.to_bits()
        ),
        format!(
            "c.fix_jiggly_square_y.to_bits() == {}u32",
            camera.fix_jiggly_square_y.to_bits()
        ),
    ]
    .join(" && ")
}

fn write_pair_assert(test: &mut String, name: &str, call: &str, expected: (f32, f32)) {
    writeln!(test, "    let {name} = {call}").unwrap();
    writeln!(
        test,
        "    assert {name}.0.to_bits() == {}u32",
        expected.0.to_bits()
    )
    .unwrap();
    writeln!(
        test,
        "    assert {name}.1.to_bits() == {}u32",
        expected.1.to_bits()
    )
    .unwrap();
}

fn write_zoom_assert(test: &mut String, name: &str, call: &str, expected: f32) {
    writeln!(
        test,
        "    assert {call}.to_bits() == {}u32",
        expected.to_bits()
    )
    .unwrap();
}

fn write_camera_select_assert(
    test: &mut String,
    frame: &CameraFrame,
    frame_var: &str,
    player: usize,
) {
    let call = format!("hud_camera__CameraFrame_camera({frame_var}, {player}u64)");
    match frame.camera(player) {
        Some(camera) => writeln!(
            test,
            "    assert match {call} {{ .Some(c) => {}, .None => false }}",
            camera_matches(camera)
        )
        .unwrap(),
        None => writeln!(test, "    assert {call}.is_none()").unwrap(),
    }
}

fn camera_frame() -> String {
    let nan_zoom = f32::from_bits(0x7fc0_0001);
    let nan_square = f32::from_bits(0x7fc0_0002);
    let cameras = [
        Some(Camera {
            off_x: -17,
            off_y: 42,
            zoom: 1.5,
            x: 10.25,
            y: -20.5,
            z: 3.0,
            fix_jiggly_x: 0.125,
            fix_jiggly_y: -0.25,
            fix_jiggly_square_x: 7.5,
            fix_jiggly_square_y: -8.25,
        }),
        None,
        Some(Camera {
            off_x: i32::MIN,
            off_y: i32::MAX,
            zoom: nan_zoom,
            x: -0.0,
            y: f32::INFINITY,
            z: f32::NEG_INFINITY,
            fix_jiggly_x: 1.0e30,
            fix_jiggly_y: -1.0e-30,
            fix_jiggly_square_x: nan_square,
            fix_jiggly_square_y: -0.0,
        }),
        Some(Camera {
            off_x: 0,
            off_y: -99,
            zoom: 0.75,
            x: 1000.5,
            y: 2000.25,
            z: 4.5,
            fix_jiggly_x: 2.0,
            fix_jiggly_y: 3.5,
            fix_jiggly_square_x: -4.5,
            fix_jiggly_square_y: 5.75,
        }),
    ];
    let mut offsets = [PlayerCameraOffsets::default(); MAX_PLAYERS];
    offsets[0] = PlayerCameraOffsets {
        right_click: (100.5, -100.5),
        t_off: Some((5.5, -6.5)),
        defered: (50.0, 60.0),
    };
    offsets[2] = PlayerCameraOffsets {
        right_click: (-0.0, f32::INFINITY),
        t_off: None,
        defered: (f32::NEG_INFINITY, 0.0),
    };
    offsets[3] = PlayerCameraOffsets {
        right_click: (9.0, 10.0),
        t_off: Some((f32::from_bits(0x7fc0_0003), -0.0)),
        defered: (11.0, 12.0),
    };

    let frame = CameraFrame {
        cameras,
        offsets,
        player_index: 2,
        frame_player_index: 3,
    };
    let mut empty = CameraFrame::default();
    empty.player_index = 4;
    empty.frame_player_index = 1;

    let mut test = String::from(
        "namespace ba_pz_world_render\ntest \"camera frame selection state and exact bits\" {\n",
    );
    writeln!(test, "    let frame = {}", blood_frame(&frame)).unwrap();
    writeln!(test, "    let empty = {}", blood_frame(&empty)).unwrap();

    for player in [0, 1, 2, 3, 4, 999] {
        write_camera_select_assert(&mut test, &frame, "frame", player);
    }
    for player in [0, 4] {
        write_camera_select_assert(&mut test, &empty, "empty", player);
    }

    for player in [0, 1, 2, 3, 4, 999] {
        write_pair_assert(
            &mut test,
            &format!("off{player}"),
            &format!("hud_camera__CameraFrame_offset(frame, {player}u64)"),
            frame.offset(player),
        );
        write_pair_assert(
            &mut test,
            &format!("toff{player}"),
            &format!("hud_camera__CameraFrame_t_offset(frame, {player}u64)"),
            frame.t_offset(player),
        );
        write_pair_assert(
            &mut test,
            &format!("jiggle{player}"),
            &format!("hud_camera__CameraFrame_fix_jiggly_square(frame, {player}u64)"),
            frame.fix_jiggly_square(player),
        );
        write_zoom_assert(
            &mut test,
            &format!("zoom{player}"),
            &format!("hud_camera__CameraFrame_zoom(frame, {player}u64)"),
            frame.zoom(player),
        );
    }

    write_pair_assert(
        &mut test,
        "current",
        "hud_camera__CameraFrame_current_offset(frame)",
        frame.current_offset(),
    );
    write_pair_assert(
        &mut test,
        "empty_current",
        "hud_camera__CameraFrame_current_offset(empty)",
        empty.current_offset(),
    );

    for (name, value) in [
        ("framecam", frame.frame_camera()),
        ("empty_framecam", empty.frame_camera()),
    ] {
        let call = if name == "framecam" {
            "hud_camera__CameraFrame_frame_camera(frame)"
        } else {
            "hud_camera__CameraFrame_frame_camera(empty)"
        };
        writeln!(test, "    let {name} = {call}").unwrap();
        for index in 0..3 {
            writeln!(
                test,
                "    assert {name}.0[{index}].to_bits() == {}u32",
                value.0[index].to_bits()
            )
            .unwrap();
        }
        writeln!(
            test,
            "    assert {name}.1.to_bits() == {}u32",
            value.1.to_bits()
        )
        .unwrap();
    }
    test.push_str("}\n");
    test
}

pub fn generate(output: &Path) -> io::Result<()> {
    std::fs::write(output.join("camera_frame_test.blood"), camera_frame())
}
