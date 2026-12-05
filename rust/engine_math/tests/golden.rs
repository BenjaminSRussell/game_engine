//! Replays outputs of the original C math against the Rust port.
//!
//! `tests/golden/math_c_reference.txt` holds the first 100 cases of every
//! function from `tests/parity/math_parity_test.c`, run on the original C
//! (built with `-ffp-contract=off` on ubuntu-latest, x86-64 glibc). CI
//! regenerates it and fails if the committed copy differs. Each line is
//! `name in,in,... -> out,out,...` with every f32 as its hex bit pattern;
//! booleans are 1.0 / 0.0.
//!
//! On x86-64 Linux the Rust port calls the same glibc libm, so every result
//! must be bit-identical. Elsewhere (Windows, macOS) the platform libm
//! rounds `sin`, `cos`, `tan`, `acos`, `asin` and `atan2` slightly
//! differently, so results must agree within 1e-2 relative to
//! max(1, |c|, |rust|), the same tolerance as the as-built C parity mode,
//! and the test prints how many were not bit-identical.

use engine_math::{Mat4, Quat, Vec3, Vec4};

const GOLDEN: &str = include_str!("golden/math_c_reference.txt");

struct Args<'a> {
    values: &'a [f32],
    pos: usize,
}

impl Args<'_> {
    fn f(&mut self) -> f32 {
        let v = self.values[self.pos];
        self.pos += 1;
        v
    }
    fn v3(&mut self) -> Vec3 {
        Vec3::new(self.f(), self.f(), self.f())
    }
    fn v4(&mut self) -> Vec4 {
        Vec4::new(self.f(), self.f(), self.f(), self.f())
    }
    fn q(&mut self) -> Quat {
        Quat::new(self.f(), self.f(), self.f(), self.f())
    }
    fn m(&mut self) -> Mat4 {
        let mut m = Mat4::ZERO;
        for i in 0..16 {
            m.m[i / 4][i % 4] = self.f();
        }
        m
    }
}

fn of_v3(v: Vec3) -> Vec<f32> {
    vec![v.x, v.y, v.z]
}
fn of_v4(v: Vec4) -> Vec<f32> {
    vec![v.x, v.y, v.z, v.w]
}
fn of_q(q: Quat) -> Vec<f32> {
    vec![q.w, q.x, q.y, q.z]
}
fn of_m(m: Mat4) -> Vec<f32> {
    m.m.iter().flatten().copied().collect()
}
fn of_b(b: bool) -> Vec<f32> {
    vec![if b { 1.0 } else { 0.0 }]
}

/// Runs the Rust port of `name` on the recorded inputs.
fn run(name: &str, values: &[f32]) -> Vec<f32> {
    let mut a = Args { values, pos: 0 };
    let out = match name {
        "mat4_mul" => of_m(Mat4::product(a.m(), a.m())),
        "mat4_transpose" => of_m(a.m().transpose()),
        "mat4_inverse" => of_m(a.m().inverse_c_compat()),
        "mat4_mul_vec4" => {
            let m = a.m();
            of_v4(m.mul_vec4(a.v4()))
        }
        "mat4_mul_vec3" => {
            let m = a.m();
            let v = a.v3();
            of_v3(m.mul_vec3(v, a.f()))
        }
        "mat4_determinant" => vec![a.m().determinant()],
        "mat4_is_equal" => {
            let (x, y) = (a.m(), a.m());
            of_b(x.is_equal(y, a.f()))
        }
        "mat4_lerp" => {
            let (x, y) = (a.m(), a.m());
            of_m(Mat4::lerp(x, y, a.f()))
        }
        "mat4_has_nan" => of_b(a.m().has_nan()),
        "mat4_has_inf" => of_b(a.m().has_inf()),
        "mat4_translate" => of_m(Mat4::translate(a.v3())),
        "mat4_scale" => of_m(Mat4::scale(a.v3())),
        "mat4_rotate" => {
            let axis = a.v3();
            of_m(Mat4::rotate(axis, a.f()))
        }
        "mat4_rotate_x" => of_m(Mat4::rotate_x(a.f())),
        "mat4_rotate_y" => of_m(Mat4::rotate_y(a.f())),
        "mat4_rotate_z" => of_m(Mat4::rotate_z(a.f())),
        "mat4_ortho" => of_m(Mat4::ortho(a.f(), a.f(), a.f(), a.f(), a.f(), a.f())),
        "mat4_look_at" => of_m(Mat4::look_at(a.v3(), a.v3(), a.v3())),
        "mat4_perspective" => of_m(Mat4::perspective(a.f(), a.f(), a.f(), a.f())),
        "vec3_angle_between" => vec![a.v3().angle_between(a.v3())],
        "vec3_slerp" => {
            let (x, y) = (a.v3(), a.v3());
            of_v3(x.slerp(y, a.f()))
        }
        "vec3_reflect" => of_v3(a.v3().reflect(a.v3())),
        "vec3_project" => of_v3(a.v3().project(a.v3())),
        "vec3_project_plane" => of_v3(a.v3().project_plane(a.v3())),
        "vec3_is_equal" => {
            let (x, y) = (a.v3(), a.v3());
            of_b(x.is_equal(y, a.f()))
        }
        "vec3_face_forward" => of_v3(Vec3::face_forward(a.v3(), a.v3(), a.v3())),
        "vec3_orthogonal" => of_v3(a.v3().orthogonal(a.v3())),
        "quat_from_axis_angle" => {
            let axis = a.v3();
            of_q(Quat::from_axis_angle(axis, a.f()))
        }
        "quat_from_euler" => of_q(Quat::from_euler(a.f(), a.f(), a.f())),
        "quat_to_euler" => of_v3(a.q().to_euler()),
        "quat_mul" => of_q(Quat::product(a.q(), a.q())),
        "quat_rotate_vec3" => {
            let q = a.q();
            of_v3(q.rotate_vec3(a.v3()))
        }
        "quat_to_mat4" => of_m(a.q().to_mat4()),
        "quat_slerp" => {
            let (x, y) = (a.q(), a.q());
            of_q(Quat::slerp(x, y, a.f()))
        }
        "quat_normalize" => of_q(a.q().normalize()),
        "quat_conjugate" => of_q(a.q().conjugate()),
        "quat_inverse" => of_q(a.q().inverse()),
        "quat_nlerp" => {
            let (x, y) = (a.q(), a.q());
            of_q(Quat::nlerp(x, y, a.f()))
        }
        "quat_look_rotation" => of_q(Quat::look_rotation(a.v3(), a.v3())),
        other => panic!("unknown function in golden file: {other}"),
    };
    assert_eq!(a.pos, values.len(), "{name}: input count");
    out
}

fn parse(list: &str) -> Vec<f32> {
    list.split(',')
        .map(|h| f32::from_bits(u32::from_str_radix(h, 16).expect("hex f32")))
        .collect()
}

fn identical(a: f32, b: f32) -> bool {
    (a.is_nan() && b.is_nan()) || a.to_bits() == b.to_bits()
}

fn close(a: f32, b: f32) -> bool {
    if identical(a, b) {
        return true;
    }
    if a.is_nan() || b.is_nan() || a.is_infinite() || b.is_infinite() {
        return false;
    }
    let scale = 1.0f32.max(a.abs()).max(b.abs());
    (a - b).abs() <= 1e-2 * scale
}

#[test]
fn rust_port_matches_c_reference_outputs() {
    let exact = cfg!(all(
        target_os = "linux",
        target_arch = "x86_64",
        target_env = "gnu"
    ));
    let mut cases = 0;
    let mut not_identical = 0;
    let mut failures = Vec::new();
    let mut functions = std::collections::BTreeSet::new();

    for line in GOLDEN.lines().filter(|l| !l.trim().is_empty()) {
        let (name, rest) = line.split_once(' ').expect("name");
        let (inputs, outputs) = rest.split_once(" -> ").expect("->");
        let want = parse(outputs);
        let got = run(name, &parse(inputs));
        assert_eq!(got.len(), want.len(), "{name}: output count");
        functions.insert(name);
        cases += 1;

        let same = got.iter().zip(&want).all(|(g, w)| identical(*g, *w));
        let ok = if exact {
            same
        } else {
            got.iter().zip(&want).all(|(g, w)| close(*g, *w))
        };
        if !same {
            not_identical += 1;
        }
        if !ok && failures.len() < 10 {
            failures.push(format!("{line}\n    rust: {got:?}"));
        }
    }

    println!(
        "{cases} cases over {} functions; {not_identical} not bit-identical; mode: {}",
        functions.len(),
        if exact { "exact" } else { "1e-2 relative" }
    );
    assert_eq!(functions.len(), 39, "every moved function is covered");
    assert!(failures.is_empty(), "mismatches:\n{}", failures.join("\n"));
}
