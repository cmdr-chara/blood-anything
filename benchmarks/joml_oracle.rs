//! Emit Blood tests from the public pz-joml API on the pinned pz-rs revision.
//! Compile with --extern pz_joml=... and redirect stdout to joml_test.blood.
use pz_joml::{
    Matrix4f, Quaternionf, cos_from_sin, intersect_ray_plane, normalize, rotate_y_vec, sin, vec3,
};

trait Expected {
    fn assertions(self);
}

impl Expected for f32 {
    fn assertions(self) {
        println!("        assert actual.to_bits() == {}", self.to_bits());
    }
}

impl Expected for bool {
    fn assertions(self) {
        println!("        assert actual == {self}");
    }
}

impl<const N: usize> Expected for [f32; N] {
    fn assertions(self) {
        for (i, value) in self.into_iter().enumerate() {
            println!(
                "        assert actual[{i}].to_bits() == {}",
                value.to_bits()
            );
        }
    }
}

impl Expected for Option<[f32; 3]> {
    fn assertions(self) {
        if let Some(values) = self {
            println!("        assert actual.is_some()");
            println!("        let hit = actual ?? [0.0, 0.0, 0.0]");
            for (i, value) in values.into_iter().enumerate() {
                println!("        assert hit[{i}].to_bits() == {}", value.to_bits());
            }
        } else {
            println!("        assert actual.is_none()");
        }
    }
}

impl Expected for Matrix4f {
    fn assertions(self) {
        for (col, values) in self.m.into_iter().enumerate() {
            for (row, value) in values.into_iter().enumerate() {
                println!(
                    "        assert actual.m[{col}][{row}].to_bits() == {}",
                    value.to_bits()
                );
            }
        }
    }
}

impl Expected for Quaternionf {
    fn assertions(self) {
        for (field, value) in [("x", self.x), ("y", self.y), ("z", self.z), ("w", self.w)] {
            println!(
                "        assert actual.{field}.to_bits() == {}",
                value.to_bits()
            );
        }
    }
}

fn case(call: &str, expected: impl Expected) {
    println!("test \"{call}\" {{");
    println!("    provide {{ BaFfi }} {{");
    println!("        let actual = {call}");
    expected.assertions();
    println!("    }}\n}}");
}

fn main() {
    println!("namespace baport");
    // Use literal inputs in both languages so one faulty operation cannot
    // compensate for another when composing transforms.
    let cols = [
        [2.0, 0.5, 0.0, 0.0],
        [0.0, 3.0, 0.0, 0.0],
        [0.0, 0.0, 4.0, 0.0],
        [5.0, -2.0, 1.0, 1.0],
    ];
    let m = Matrix4f::from_cols(cols);
    let q = Quaternionf {
        x: 0.0,
        y: 0.6,
        z: 0.0,
        w: 0.8,
    };
    let a = [1.0, -2.0, 3.0];
    let b = [3.0, 4.0, -2.0];
    let v = [0, 0, 640, 480];

    macro_rules! check {
        ($call:literal, $value:expr) => {{
            let call = $call
                .replace("MAT", &format!("Matrix4f {{ m: {cols:?} }}"))
                .replace("QUAT", &format!("{q:?}"))
                .replace("VEC_A", &format!("{a:?}"))
                .replace("VEC_B", &format!("{b:?}"))
                .replace("VIEW", &format!("{v:?}"));
            case(&call, $value);
        }};
    }

    check!("sin(0.75)", sin(0.75));
    check!("cos_from_sin(0.25, 3.0)", cos_from_sin(0.25, 3.0));
    check!("Matrix4f_default()", Matrix4f::default());
    check!("Matrix4f_identity()", Matrix4f::identity());
    case(&format!("Matrix4f_from_cols({cols:?})"), m);
    check!("Matrix4f_to_array(MAT)", m.to_array());
    check!(
        "Matrix4f_set_ortho(-2.0, 3.0, -4.0, 5.0, 0.5, 10.0)",
        Matrix4f::set_ortho(-2.0, 3.0, -4.0, 5.0, 0.5, 10.0)
    );
    check!(
        "Matrix4f_set_ortho_2d(-2.0, 3.0, -4.0, 5.0)",
        Matrix4f::set_ortho_2d(-2.0, 3.0, -4.0, 5.0)
    );
    check!(
        "Matrix4f_ortho(MAT, -2.0, 3.0, -4.0, 5.0, 0.5, 10.0)",
        m.ortho(-2.0, 3.0, -4.0, 5.0, 0.5, 10.0)
    );
    check!("Matrix4f_scale(MAT, 2.0, 3.0, 4.0)", m.scale(2.0, 3.0, 4.0));
    check!("Matrix4f_scale1(MAT, 3.0)", m.scale1(3.0));
    check!(
        "Matrix4f_translate(MAT, 2.0, 3.0, 4.0)",
        m.translate(2.0, 3.0, 4.0)
    );
    check!(
        "Matrix4f_translation(2.0, 3.0, 4.0)",
        Matrix4f::translation(2.0, 3.0, 4.0)
    );
    check!("Matrix4f_rotate_x(MAT, 0.5)", m.rotate_x(0.5));
    check!("Matrix4f_rotate_y(MAT, 0.5)", m.rotate_y(0.5));
    check!("Matrix4f_rotate_z(MAT, 0.5)", m.rotate_z(0.5));
    check!(
        "Matrix4f_rotate(MAT, 0.5, 1.0, 0.0, 0.0)",
        m.rotate(0.5, 1.0, 0.0, 0.0)
    );
    check!(
        "Matrix4f_rotate_xyz(MAT, 0.25, 0.5, 0.75)",
        m.rotate_xyz(0.25, 0.5, 0.75)
    );
    check!("Matrix4f_mul(MAT, MAT)", m.mul(&m));
    check!("Matrix4f_transpose(MAT)", m.transpose());
    check!("Matrix4f_invert_affine(MAT)", m.invert_affine());
    check!(
        "Matrix4f_project(MAT, 1.0, 2.0, 3.0, VIEW)",
        m.project(1.0, 2.0, 3.0, v)
    );
    check!(
        "Matrix4f_unproject_inv(MAT, 32.0, 45.0, 0.5, VIEW)",
        m.unproject_inv(32.0, 45.0, 0.5, v)
    );
    check!(
        "Matrix4f_transform(MAT, [1.0, 2.0, 3.0, 4.0])",
        m.transform([1.0, 2.0, 3.0, 4.0])
    );
    check!(
        "Matrix4f_transform_position(MAT, VEC_A)",
        m.transform_position(a)
    );
    check!(
        "Matrix4f_transform_direction(MAT, VEC_A)",
        m.transform_direction(a)
    );
    check!(
        "Matrix4f_transform_project(MAT, VEC_A)",
        m.transform_project(a)
    );
    check!("Matrix4f_get_translation(MAT)", m.get_translation());
    check!("Matrix4f_get_scale(MAT)", m.get_scale());
    check!("Matrix4f_rotation_x(0.5)", Matrix4f::rotation_x(0.5));
    check!("Matrix4f_rotation_y(0.5)", Matrix4f::rotation_y(0.5));
    check!("Matrix4f_rotation_z(0.5)", Matrix4f::rotation_z(0.5));
    check!(
        "Matrix4f_rotation(0.5, 1.0, 0.0, 0.0)",
        Matrix4f::rotation(0.5, 1.0, 0.0, 0.0)
    );
    check!(
        "Matrix4f_rotation_xyz(0.25, 0.5, 0.75)",
        Matrix4f::rotation_xyz(0.25, 0.5, 0.75)
    );
    check!(
        "Matrix4f_set_rotation_xyz(MAT, 0.25, 0.5, 0.75)",
        m.set_rotation_xyz(0.25, 0.5, 0.75)
    );
    check!("Matrix4f_invert(MAT)", m.invert());
    check!(
        "Matrix4f_invert(Matrix4f_identity())",
        Matrix4f::identity().invert()
    );
    check!("add(VEC_A, VEC_B)", vec3::add(a, b));
    check!("sub(VEC_A, VEC_B)", vec3::sub(a, b));
    check!("mul(VEC_A, 0.5)", vec3::mul(a, 0.5));
    check!("dot(VEC_A, VEC_B)", vec3::dot(a, b));
    check!("length(VEC_A)", vec3::length(a));
    check!("normalize(VEC_A)", vec3::normalize(a));
    check!("cross(VEC_A, VEC_B)", vec3::cross(a, b));
    check!("bit_eq(VEC_A, VEC_B)", vec3::bit_eq(a, b));
    check!(
        "Quaternionf_from_axis_angle_rad(0.6, 0.0, 0.8, 0.5)",
        Quaternionf::from_axis_angle_rad(0.6, 0.0, 0.8, 0.5)
    );
    check!(
        "Quaternionf_from_axis_angle_deg(VEC_A, 60.0)",
        Quaternionf::from_axis_angle_deg(a, 60.0)
    );
    check!(
        "Quaternionf_rotation_xyz(0.25, 0.5, 0.75)",
        Quaternionf::rotation_xyz(0.25, 0.5, 0.75)
    );
    check!("Quaternionf_mul(QUAT, QUAT)", q.mul(&q));
    check!("Quaternionf_euler_angles_xyz(QUAT)", q.euler_angles_xyz());
    check!(
        "Quaternionf_set_from_unnormalized(MAT)",
        Quaternionf::set_from_unnormalized(&m)
    );
    check!("Quaternionf_slerp(QUAT, QUAT, 0.5)", q.slerp(&q, 0.5));
    for w in [-1.0, 1.0] {
        let t = Quaternionf {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            w,
        };
        case(
            &format!("Quaternionf_slerp({q:?}, {t:?}, 0.25)"),
            q.slerp(&t, 0.25),
        );
    }
    check!("Matrix4f_rotation_quat(QUAT)", Matrix4f::rotation_quat(&q));
    check!("rotate_y_vec(VEC_A, 0.5)", rotate_y_vec(a, 0.5));
    check!("normalize_2(VEC_A)", normalize(a));
    check!(
        "intersect_ray_plane(VEC_A, VEC_A, VEC_B, VEC_A)",
        intersect_ray_plane(a, a, b, a)
    );
    check!(
        "intersect_ray_plane(VEC_A, VEC_A, VEC_B, [0.0, 0.0, 0.0])",
        intersect_ray_plane(a, a, b, [0.0, 0.0, 0.0])
    );
}
