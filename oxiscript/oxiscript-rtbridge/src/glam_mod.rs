//! `glam` (MIT OR Apache-2.0): deterministic 2D/3D/4D vector, quaternion, and 4x4 matrix math (`nostd-libm`).

#[oxi_bindgen::module(name = "glam")]
pub mod bindings {
    use glam as g;

    #[oxi::export(eq)]
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Vec2 {
        pub x: f32,
        pub y: f32,
    }

    #[oxi::export(eq)]
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Vec3 {
        pub x: f32,
        pub y: f32,
        pub z: f32,
    }

    #[oxi::export(eq)]
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Vec4 {
        pub x: f32,
        pub y: f32,
        pub z: f32,
        pub w: f32,
    }

    #[oxi::export(eq)]
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Quat {
        pub x: f32,
        pub y: f32,
        pub z: f32,
        pub w: f32,
    }

    #[oxi::export(eq)]
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Mat4 {
        pub col0: Vec4,
        pub col1: Vec4,
        pub col2: Vec4,
        pub col3: Vec4,
    }

    fn to_v2(v: Vec2) -> g::Vec2 { g::Vec2::new(v.x, v.y) }
    fn from_v2(v: g::Vec2) -> Vec2 { Vec2 { x: v.x, y: v.y } }
    fn to_v3(v: Vec3) -> g::Vec3 { g::Vec3::new(v.x, v.y, v.z) }
    fn from_v3(v: g::Vec3) -> Vec3 { Vec3 { x: v.x, y: v.y, z: v.z } }
    fn to_v4(v: Vec4) -> g::Vec4 { g::Vec4::new(v.x, v.y, v.z, v.w) }
    fn from_v4(v: g::Vec4) -> Vec4 { Vec4 { x: v.x, y: v.y, z: v.z, w: v.w } }
    fn to_q(q: Quat) -> g::Quat { g::Quat::from_xyzw(q.x, q.y, q.z, q.w) }
    fn from_q(q: g::Quat) -> Quat { Quat { x: q.x, y: q.y, z: q.z, w: q.w } }
    fn to_m4(m: Mat4) -> g::Mat4 {
        g::Mat4::from_cols(to_v4(m.col0), to_v4(m.col1), to_v4(m.col2), to_v4(m.col3))
    }
    fn from_m4(m: g::Mat4) -> Mat4 {
        Mat4 {
            col0: from_v4(m.x_axis),
            col1: from_v4(m.y_axis),
            col2: from_v4(m.z_axis),
            col3: from_v4(m.w_axis),
        }
    }

    #[oxi::export]
    pub fn vec2_add(a: Vec2, b: Vec2) -> Vec2 {
        from_v2(to_v2(a) + to_v2(b))
    }

    #[oxi::export]
    pub fn vec2_dot(a: Vec2, b: Vec2) -> f32 {
        to_v2(a).dot(to_v2(b))
    }

    #[oxi::export]
    pub fn vec2_length(v: Vec2) -> f32 {
        to_v2(v).length()
    }

    #[oxi::export]
    pub fn vec3_add(a: Vec3, b: Vec3) -> Vec3 {
        from_v3(to_v3(a) + to_v3(b))
    }

    #[oxi::export]
    pub fn vec3_dot(a: Vec3, b: Vec3) -> f32 {
        to_v3(a).dot(to_v3(b))
    }

    #[oxi::export]
    pub fn vec3_cross(a: Vec3, b: Vec3) -> Vec3 {
        from_v3(to_v3(a).cross(to_v3(b)))
    }

    #[oxi::export]
    pub fn vec3_normalize(v: Vec3) -> Vec3 {
        from_v3(to_v3(v).normalize_or_zero())
    }

    #[oxi::export]
    pub fn vec3_length(v: Vec3) -> f32 {
        to_v3(v).length()
    }

    #[oxi::export]
    pub fn vec3_lerp(a: Vec3, b: Vec3, t: f32) -> Vec3 {
        from_v3(to_v3(a).lerp(to_v3(b), t))
    }

    #[oxi::export]
    pub fn vec4_dot(a: Vec4, b: Vec4) -> f32 {
        to_v4(a).dot(to_v4(b))
    }

    #[oxi::export]
    pub fn quat_from_rotation_y(angle_rad: f32) -> Quat {
        from_q(g::Quat::from_rotation_y(angle_rad))
    }

    #[oxi::export]
    pub fn quat_mul_vec3(q: Quat, v: Vec3) -> Vec3 {
        from_v3(to_q(q) * to_v3(v))
    }

    #[oxi::export]
    pub fn mat4_from_translation(t: Vec3) -> Mat4 {
        from_m4(g::Mat4::from_translation(to_v3(t)))
    }

    #[oxi::export]
    pub fn mat4_from_rotation_z(angle_rad: f32) -> Mat4 {
        from_m4(g::Mat4::from_rotation_z(angle_rad))
    }

    #[oxi::export]
    pub fn mat4_mul(a: Mat4, b: Mat4) -> Mat4 {
        from_m4(to_m4(a) * to_m4(b))
    }

    #[oxi::export]
    pub fn mat4_transform_point3(m: Mat4, p: Vec3) -> Vec3 {
        from_v3(to_m4(m).transform_point3(to_v3(p)))
    }

    #[oxi::export]
    pub fn mat4_inverse(m: Mat4) -> Mat4 {
        from_m4(to_m4(m).inverse())
    }
}

pub use bindings::*;
