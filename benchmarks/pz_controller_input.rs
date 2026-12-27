//! Rust-oracle proofs for the pinned controller input snapshot methods.
//!
//! `pz_controller_input.sh` extracts the private `Input` state and impl from
//! the pinned checkout during generation. The expected values below are all
//! computed by executing that extracted Rust; only the input fixtures are fixed.
use std::fmt::Write;

use pz_input::controller::{Controller, MAX_AXES, MAX_BUTTONS};

mod extracted_input {
    use super::{Controller, MAX_AXES, MAX_BUTTONS};
    use pz_input::controller::{ControllerEvent, Controllers, MAX_CONTROLLERS};

    include!("controller_input_struct_extracted.rs");
    include!("controller_input_impl_extracted.rs");

    #[derive(Clone)]
    pub struct DeviceSpec {
        pub slot: usize,
        pub gamepad: bool,
        pub polled: bool,
        pub generation: u64,
        pub axes: [f32; MAX_AXES],
        pub buttons: [bool; MAX_BUTTONS],
    }

    #[derive(Clone, Default)]
    pub struct InputSpec {
        pub devices: Vec<DeviceSpec>,
        pub pressed: Vec<(usize, usize, bool)>,
        pub was_pressed: Vec<(usize, usize, bool)>,
    }

    pub fn make_input(spec: &InputSpec) -> Input {
        let mut input = Input::default();
        for device in &spec.devices {
            let mut controller = Controller::new(
                device.slot,
                "guid-test",
                Some("joystick-test"),
                Some("gamepad-test"),
                device.gamepad,
            );
            controller.state.polled = device.polled;
            controller.state.axes = device.axes;
            controller.state.buttons = device.buttons;
            controller.generation = device.generation;
            input.controllers[device.slot] = Some(controller);
        }
        for &(slot, button, value) in &spec.pressed {
            input.pressed[slot][button] = value;
        }
        for &(slot, button, value) in &spec.was_pressed {
            input.was_pressed[slot][button] = value;
        }
        input
    }

    pub fn check_button(input: &Input, index: i32, button: i32) -> bool {
        input.check_button(index, button)
    }
}

use extracted_input::{DeviceSpec, InputSpec};

fn axes(bits: [u32; MAX_AXES]) -> [f32; MAX_AXES] {
    bits.map(f32::from_bits)
}

fn device(
    slot: usize,
    gamepad: bool,
    polled: bool,
    generation: u64,
    axis_bits: [u32; MAX_AXES],
    pressed_buttons: &[usize],
) -> DeviceSpec {
    let mut buttons = [false; MAX_BUTTONS];
    for &button in pressed_buttons {
        buttons[button] = true;
    }
    DeviceSpec {
        slot,
        gamepad,
        polled,
        generation,
        axes: axes(axis_bits),
        buttons,
    }
}

fn spec(devices: Vec<DeviceSpec>, pressed: &[(usize, usize)], was: &[(usize, usize)]) -> InputSpec {
    InputSpec {
        devices,
        pressed: pressed.iter().map(|&(s, b)| (s, b, true)).collect(),
        was_pressed: was.iter().map(|&(s, b)| (s, b, true)).collect(),
    }
}

struct Case {
    name: &'static str,
    spec: InputSpec,
    index: i32,
    axis: i32,
    button: i32,
}

struct Expected {
    controller: Option<(u64, u64, bool, bool, u32, bool)>,
    axis_count: usize,
    axis_bits: u32,
    check: bool,
    pressed: bool,
    was: bool,
    start: bool,
    release: bool,
}

fn evaluate(case: &Case) -> Expected {
    let input = extracted_input::make_input(&case.spec);
    Expected {
        controller: input.controller(case.index).map(|c| {
            (
                c.id as u64,
                c.generation,
                c.is_gamepad,
                c.state.polled,
                c.state.axes[0].to_bits(),
                c.state.buttons[0],
            )
        }),
        axis_count: input.axis_count(case.index),
        axis_bits: input.axis_value(case.index, case.axis).to_bits(),
        check: extracted_input::check_button(&input, case.index, case.button),
        pressed: input.is_button_pressed_d(case.button, case.index),
        was: input.was_button_pressed(case.index, case.button),
        start: input.is_button_start_press(case.index, case.button),
        release: input.is_button_release_press(case.index, case.button),
    }
}

fn cases() -> Vec<Case> {
    let zero = [0; MAX_AXES];
    let axis_bits = [
        0x8000_0000,
        0x7fc0_0001,
        0x7f80_0000,
        0xbf80_0000,
        0x0000_0001,
        0x3f80_0000,
    ];
    let gamepad0 = device(0, true, true, 19, axis_bits, &[0, 14]);
    let gamepad15 = device(15, true, true, 23, axis_bits, &[1]);
    let non_gamepad = device(2, false, true, 29, axis_bits, &[0]);
    let unpolled = device(4, true, false, 31, axis_bits, &[0]);
    let mut cases = vec![
        Case {
            name: "absent zero",
            spec: spec(vec![], &[], &[]),
            index: 0,
            axis: 0,
            button: 0,
        },
        Case {
            name: "absent state ignored",
            spec: spec(vec![], &[(0, 0)], &[(0, 0)]),
            index: 0,
            axis: 0,
            button: 0,
        },
        Case {
            name: "gamepad current only",
            spec: spec(vec![gamepad0.clone()], &[(0, 0)], &[]),
            index: 0,
            axis: 0,
            button: 0,
        },
        Case {
            name: "gamepad current and previous",
            spec: spec(vec![gamepad0.clone()], &[(0, 0)], &[(0, 0)]),
            index: 0,
            axis: 0,
            button: 0,
        },
        Case {
            name: "gamepad previous only",
            spec: spec(vec![gamepad0.clone()], &[], &[(0, 0)]),
            index: 0,
            axis: 0,
            button: 0,
        },
        Case {
            name: "gamepad neither state",
            spec: spec(vec![gamepad0.clone()], &[], &[]),
            index: 0,
            axis: 0,
            button: 0,
        },
        Case {
            name: "last controller",
            spec: spec(vec![gamepad15.clone()], &[(15, 1)], &[]),
            index: 15,
            axis: 5,
            button: 1,
        },
        Case {
            name: "controller index sixteen",
            spec: spec(vec![gamepad15.clone()], &[(15, 1)], &[(15, 1)]),
            index: 16,
            axis: 0,
            button: 1,
        },
        Case {
            name: "controller index max",
            spec: spec(vec![gamepad0.clone()], &[(0, 0)], &[]),
            index: i32::MAX,
            axis: 0,
            button: 0,
        },
        Case {
            name: "controller index min",
            spec: spec(vec![gamepad0.clone()], &[(0, 0)], &[]),
            index: i32::MIN,
            axis: 0,
            button: 0,
        },
        Case {
            name: "non gamepad",
            spec: spec(vec![non_gamepad.clone()], &[(2, 0)], &[(2, 0)]),
            index: 2,
            axis: 0,
            button: 0,
        },
        Case {
            name: "unpolled state",
            spec: spec(vec![unpolled.clone()], &[(4, 0)], &[]),
            index: 4,
            axis: 0,
            button: 0,
        },
    ];
    for (axis, name) in [
        (-1, "axis negative"),
        (0, "axis zero"),
        (1, "axis nan payload"),
        (2, "axis infinity"),
        (3, "axis negative one"),
        (4, "axis subnormal"),
        (5, "axis last"),
        (6, "axis past end"),
        (i32::MAX, "axis max"),
        (i32::MIN, "axis min"),
    ] {
        cases.push(Case {
            name,
            spec: spec(vec![gamepad0.clone()], &[], &[]),
            index: 0,
            axis,
            button: 0,
        });
    }
    for (button, name) in [
        (-1, "button negative"),
        (14, "button last"),
        (15, "button past end"),
        (i32::MAX, "button max"),
        (i32::MIN, "button min"),
    ] {
        cases.push(Case {
            name,
            spec: spec(vec![gamepad0.clone()], &[(0, 14)], &[(0, 14)]),
            index: 0,
            axis: 0,
            button,
        });
    }
    cases
}

fn any_cases() -> Vec<Case> {
    let zero = [0; MAX_AXES];
    let first = device(1, true, true, 41, zero, &[]);
    let second = device(5, true, true, 43, zero, &[]);
    vec![
        Case {
            name: "any pressed on second",
            spec: spec(vec![first.clone(), second.clone()], &[(5, 3)], &[(5, 3)]),
            index: -1,
            axis: 0,
            button: 3,
        },
        Case {
            name: "any absent",
            spec: spec(vec![first, second], &[], &[]),
            index: -1,
            axis: 0,
            button: 3,
        },
    ]
}

fn blood_bool(value: bool) -> &'static str {
    if value {
        "true"
    } else {
        "false"
    }
}

fn blood_f32(value: f32) -> String {
    format!("f32.from_bits({}u32)", value.to_bits())
}

fn blood_axes(values: [f32; MAX_AXES]) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(|v| blood_f32(*v))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn blood_buttons(values: [bool; MAX_BUTTONS]) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(|v| blood_bool(*v))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn empty_controllers() -> String {
    format!("[{}]", vec![".None"; 16].join(", "))
}

fn emit_input(out: &mut String, spec: &InputSpec) {
    writeln!(
        out,
        "    let controllers: [Option<Controller>; 16] = {}",
        empty_controllers()
    )
    .unwrap();
    for device in &spec.devices {
        writeln!(
            out,
            "    controllers[{}] = Option<Controller>.Some(baInputController({}u64, {}, {}, {}u64, {}, {}))",
            device.slot,
            device.slot,
            blood_bool(device.gamepad),
            blood_bool(device.polled),
            device.generation,
            blood_axes(device.axes),
            blood_buttons(device.buttons),
        )
        .unwrap();
    }
    writeln!(out, "    let pressed: [[bool; 15]; 16] = [[false; 15]; 16]").unwrap();
    for &(slot, button, value) in &spec.pressed {
        writeln!(out, "    pressed[{slot}][{button}] = {}", blood_bool(value)).unwrap();
    }
    writeln!(
        out,
        "    let was_pressed: [[bool; 15]; 16] = [[false; 15]; 16]"
    )
    .unwrap();
    for &(slot, button, value) in &spec.was_pressed {
        writeln!(
            out,
            "    was_pressed[{slot}][{button}] = {}",
            blood_bool(value)
        )
        .unwrap();
    }
    writeln!(out, "    let pov: [[f32; 2]; 16] = [[0.0f32; 2]; 16]").unwrap();
    writeln!(out, "    let input = Input {{ controllers: controllers, pressed: pressed, was_pressed: was_pressed, pov: pov }}").unwrap();
}

fn emit_case(out: &mut String, case: &Case) {
    let expected = evaluate(case);
    writeln!(out, "test \"controller input {}\" {{", case.name).unwrap();
    emit_input(out, &case.spec);
    let index = case.index;
    let axis = case.axis;
    let button = case.button;
    match expected.controller {
        Some((id, generation, gamepad, polled, axis0, button0)) => {
            writeln!(
                out,
                "    assert match controller__Input_controller(input, {index}) {{ .Some(c) => c.id == {id}u64 && c.generation == {generation}u64 && c.is_gamepad == {} && c.state.polled == {} && c.state.axes[0].to_bits() == {axis0}u32 && c.state.buttons[0] == {}, .None => false }}",
                blood_bool(gamepad),
                blood_bool(polled),
                blood_bool(button0),
            )
            .unwrap();
        }
        None => {
            writeln!(
                out,
                "    assert controller__Input_controller(input, {index}).is_none()"
            )
            .unwrap();
        }
    }
    writeln!(
        out,
        "    assert controller__Input_axis_count(input, {index}) == {}u64",
        expected.axis_count
    )
    .unwrap();
    writeln!(
        out,
        "    assert controller__Input_axis_value(input, {index}, {axis}).to_bits() == {}u32",
        expected.axis_bits
    )
    .unwrap();
    writeln!(
        out,
        "    assert controller__Input_check_button(input, {index}, {button}) == {}",
        blood_bool(expected.check)
    )
    .unwrap();
    writeln!(
        out,
        "    assert controller__Input_is_button_pressed_d(input, {button}, {index}) == {}",
        blood_bool(expected.pressed)
    )
    .unwrap();
    writeln!(
        out,
        "    assert controller__Input_was_button_pressed(input, {index}, {button}) == {}",
        blood_bool(expected.was)
    )
    .unwrap();
    writeln!(
        out,
        "    assert controller__Input_is_button_start_press(input, {index}, {button}) == {}",
        blood_bool(expected.start)
    )
    .unwrap();
    writeln!(
        out,
        "    assert controller__Input_is_button_release_press(input, {index}, {button}) == {}",
        blood_bool(expected.release)
    )
    .unwrap();
    writeln!(out, "}}").unwrap();
}

pub fn generate(output: &std::path::Path) -> std::io::Result<()> {
    let mut blood = String::from(
        r#"namespace ba_pz_input
fn baInputController(slot: u64, gamepad: bool, polled: bool, generation: u64, axes: [f32; 6], buttons: [bool; 15]) -> Controller {
    let c = controller__Controller_new(slot, "guid-test", Option<str>.Some("joystick-test"), Option<str>.Some("gamepad-test"), gamepad)
    c.state.polled = polled
    c.state.axes = axes
    c.state.buttons = buttons
    c.generation = generation
    c
}
"#,
    );
    for case in cases().into_iter().chain(any_cases()) {
        emit_case(&mut blood, &case);
    }
    std::fs::write(output.join("controller_input_test.blood"), blood)
}
