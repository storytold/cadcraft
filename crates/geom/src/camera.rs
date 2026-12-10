//! Parallel-projection view of the world XY plane from any direction: the camera frame a view
//! direction and view twist describe, orbiting and rolling it, the standard views, and mapping
//! between the screen and the XY plane.
//!
//! A view is stored the way DXF stores it: a view direction (VIEWDIR, from the target toward the
//! viewer; `+Z` is the plan view) and a view twist (VIEWTWIST, radians counterclockwise). The
//! camera frame is derived from those two, so the twist of a plan view and the roll of a 3D view
//! are one and the same value.

mod cube;

pub use cube::{CubeQuad, build_beveled_cube, face_text_axes};

use crate::{Mat3, Vec2, Vec3, norm_angle, rad};

/// The plan view direction (looking down onto the XY plane).
pub const PLAN_DIR: Vec3 = Vec3::Z;

/// Within this angle (degrees) of a world axis, orbiting snaps the view onto it.
pub const ORBIT_SNAP_DEG: f64 = 2.0;

/// A view direction whose Z component is at most this far from zero looks at the XY plane edge-on:
/// a screen point then has no usable point on the plane.
pub const EDGE_ON_Z: f64 = 1e-2;

/// Rotate vector `v` around `axis` by `angle_rad` radians (Rodrigues' formula).
pub fn rotate_vec_around_axis(v: Vec3, axis: Vec3, angle_rad: f64) -> Vec3 {
    let k = axis.normalized();
    if k == Vec3::ZERO || !angle_rad.is_finite() {
        return v;
    }
    let (s, c) = angle_rad.sin_cos();
    v * c + k.cross(v) * s + k * (k.dot(v) * (1.0 - c))
}

/// Intersect ray `ray_o + t * ray_d` with plane `(X - plane_pt) · plane_n = 0`.
pub fn intersect_ray_plane(ray_o: Vec3, ray_d: Vec3, plane_pt: Vec3, plane_n: Vec3) -> Option<Vec3> {
    let den = ray_d.dot(plane_n);
    if !den.is_finite() || den.abs() < 1e-12 {
        return None;
    }
    let t = (plane_pt - ray_o).dot(plane_n) / den;
    t.is_finite().then(|| ray_o + ray_d * t)
}

/// True when `dir` is the plan view direction (`+Z`), whatever its length.
pub fn is_plan_dir(dir: Vec3) -> bool {
    let d = dir.normalized();
    d == Vec3::ZERO || (d.x.abs() < 1e-9 && d.y.abs() < 1e-9 && d.z > 0.0)
}

/// A direction on screen around the navigation cube: the neighbouring view that way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavDir {
    Up,
    Down,
    Left,
    Right,
}

impl std::str::FromStr for NavDir {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> {
        match s.trim().to_ascii_lowercase().as_str() {
            "up" | "top" | "n" => Ok(NavDir::Up),
            "down" | "bottom" | "s" => Ok(NavDir::Down),
            "left" | "w" => Ok(NavDir::Left),
            "right" | "e" => Ok(NavDir::Right),
            _ => Err(()),
        }
    }
}

/// Orthonormal camera frame: `x` screen right, `y` screen up, `z` into the screen (from the
/// viewer toward the target). `y = x × z`.
///
/// The plan view is `x = (1, 0, 0)`, `y = (0, 1, 0)`, `z = (0, 0, -1)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera3D {
    pub x: Vec3,
    pub y: Vec3,
    pub z: Vec3,
}

impl Default for Camera3D {
    fn default() -> Self {
        Self::TOP
    }
}

/// The view a direction shows before any twist: screen right is horizontal (`Z × dir`), so
/// vertical lines stay vertical. Straight up or down, screen right is +X (plan) or −X (bottom,
/// as if the sheet were turned over left to right).
fn base_frame(dir: Vec3) -> Camera3D {
    let d = dir.normalized();
    let d = if d == Vec3::ZERO { PLAN_DIR } else { d };
    let z = -d;
    let mut x = z.cross(Vec3::Z).normalized();
    if x == Vec3::ZERO {
        x = if d.z > 0.0 { Vec3::new(1.0, 0.0, 0.0) } else { Vec3::new(-1.0, 0.0, 0.0) };
    }
    let y = x.cross(z).normalized();
    Camera3D { x, y, z }
}

impl Camera3D {
    pub const TOP: Camera3D = Camera3D { x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 1.0, 0.0), z: Vec3::new(0.0, 0.0, -1.0) };

    /// The camera a view direction (toward the viewer) and view twist (radians
    /// counterclockwise: the drawing appears turned by it) describe.
    pub fn from_view(dir: Vec3, twist: f64) -> Self {
        let b = base_frame(dir);
        let t = if twist.is_finite() { twist } else { 0.0 };
        let (s, c) = t.sin_cos();
        // Screen coordinates turn by `t`: u' = c·u − s·v, v' = s·u + c·v.
        Camera3D { x: b.x * c - b.y * s, y: b.x * s + b.y * c, z: b.z }
    }

    /// The view direction (toward the viewer) and view twist this camera shows.
    pub fn to_view(&self) -> (Vec3, f64) {
        let dir = -self.z;
        let b = base_frame(dir);
        let twist = (-self.x.dot(b.y)).atan2(self.x.dot(b.x));
        (dir, norm_angle(twist))
    }

    /// Build a camera looking along `z` (toward the target) with `up` as screen up as far as it
    /// can be; a degenerate `up` falls back to world Z, or world Y when looking straight down.
    pub fn from_dir_up(z: Vec3, up: Vec3) -> Self {
        let cam_z = z.normalized();
        if cam_z == Vec3::ZERO {
            return Self::TOP;
        }
        let mut cam_up = up.normalized();
        if cam_up == Vec3::ZERO {
            cam_up = if cam_z.z.abs() > 0.99 { Vec3::new(0.0, 1.0, 0.0) } else { Vec3::Z };
        }
        let mut cam_x = cam_z.cross(cam_up).normalized();
        if cam_x == Vec3::ZERO {
            let fallback = if cam_z.z.abs() > 0.9 { Vec3::new(0.0, 1.0, 0.0) } else { Vec3::Z };
            cam_x = cam_z.cross(fallback).normalized();
            if cam_x == Vec3::ZERO {
                return Self::TOP;
            }
        }
        let cam_y = cam_x.cross(cam_z).normalized();
        if cam_y == Vec3::ZERO {
            return Self::TOP;
        }
        Camera3D { x: cam_x, y: cam_y, z: cam_z }
    }

    /// True when looking straight down onto the XY plane (any twist).
    pub fn is_plan(&self) -> bool {
        self.z.x.abs() < 1e-9 && self.z.y.abs() < 1e-9 && self.z.z < 0.0
    }

    /// True when the view looks at the XY plane (nearly) edge-on, as Front, Back, Left and Right do.
    pub fn is_edge_on_xy(&self) -> bool {
        self.z.z.abs() <= EDGE_ON_Z
    }

    /// True when looking along one of the six world axes.
    pub fn is_orthogonal(&self) -> bool {
        self.z.x.abs().max(self.z.y.abs()).max(self.z.z.abs()) > 0.999
    }

    /// The English name of the standard view this camera shows (`Top`, `Front`, `SW Isometric`…),
    /// or `3D` for any other direction. The UI translates it.
    pub fn view_name(&self) -> &'static str {
        let (ax, ay, az) = (self.z.x.abs(), self.z.y.abs(), self.z.z.abs());
        if az > 0.999 {
            return if self.z.z < 0.0 { "Top" } else { "Bottom" };
        }
        if ay > 0.999 {
            return if self.z.y > 0.0 { "Front" } else { "Back" };
        }
        if ax > 0.999 {
            return if self.z.x < 0.0 { "Right" } else { "Left" };
        }
        let iso = 1.0 / 3.0_f64.sqrt();
        if (ax - iso).abs() < 0.02 && (ay - iso).abs() < 0.02 && (az - iso).abs() < 0.02 && self.z.z < 0.0 {
            return match (self.z.x > 0.0, self.z.y > 0.0) {
                (true, true) => "SW Isometric",
                (false, true) => "SE Isometric",
                (false, false) => "NE Isometric",
                (true, false) => "NW Isometric",
            };
        }
        "3D"
    }

    /// The camera of a standard view or of one of the 26 navigation cube parts (faces, edges,
    /// corners), by name: `top`, `front`, `se_isometric`, `top_front_right`, `home`…
    pub fn preset(name: &str) -> Option<Self> {
        let n = name.trim().to_ascii_lowercase().replace(['-', ' '], "_");
        // Azimuth and elevation (degrees) the plan camera is turned by. A corner looks along the
        // cube's diagonal, which is the isometric view: elevation atan(1/√2).
        let iso = (1.0_f64 / 2.0_f64.sqrt()).atan().to_degrees();
        let (az_deg, el_deg): (f64, f64) = match n.as_str() {
            "top" | "plan" | "home" => (0.0, 90.0),
            "bottom" => (180.0, -90.0),
            "front" | "south" | "s" => (0.0, 0.0),
            "back" | "north" | "n" => (180.0, 0.0),
            "left" | "west" | "w" => (90.0, 0.0),
            "right" | "east" | "e" => (-90.0, 0.0),
            "front_top" | "top_front" => (0.0, 45.0),
            "front_bottom" | "bottom_front" => (0.0, -45.0),
            "front_right" | "right_front" => (-45.0, 0.0),
            "front_left" | "left_front" => (45.0, 0.0),
            "back_top" | "top_back" => (180.0, 45.0),
            "back_bottom" | "bottom_back" => (180.0, -45.0),
            "back_right" | "right_back" => (-135.0, 0.0),
            "back_left" | "left_back" => (135.0, 0.0),
            "right_top" | "top_right" => (-90.0, 45.0),
            "right_bottom" | "bottom_right" => (-90.0, -45.0),
            "left_top" | "top_left" => (90.0, 45.0),
            "left_bottom" | "bottom_left" => (90.0, -45.0),
            "top_front_right" | "se_isometric" | "iso_se" | "seiso" | "iso" => (-45.0, iso),
            "top_front_left" | "sw_isometric" | "iso_sw" | "swiso" => (45.0, iso),
            "top_back_right" | "ne_isometric" | "iso_ne" | "neiso" => (-135.0, iso),
            "top_back_left" | "nw_isometric" | "iso_nw" | "nwiso" => (135.0, iso),
            "bottom_front_right" => (-45.0, -iso),
            "bottom_front_left" => (45.0, -iso),
            "bottom_back_right" => (-135.0, -iso),
            "bottom_back_left" => (135.0, -iso),
            _ => return None,
        };
        Some(Self::TOP.orbit(az_deg, 90.0 - el_deg, true))
    }

    /// The view a quarter turn away toward `dir` on screen: the side of the model that lies that
    /// way comes to the front. A resulting side view stands upright; a resulting plan or bottom
    /// view keeps the orientation the turn gives it.
    pub fn orthogonal_neighbor(&self, dir: NavDir) -> Self {
        let (x, y, z) = (self.x, self.y, self.z);
        let (nx, ny, nz) = match dir {
            NavDir::Up => (x, z, -y),
            NavDir::Down => (x, -z, y),
            NavDir::Left => (-z, y, x),
            NavDir::Right => (z, y, -x),
        };
        let snapped = Camera3D { x: nx, y: ny, z: nz }.snapped();
        if snapped.z.z.abs() < 0.999 { Self::from_dir_up(snapped.z, Vec3::Z).snapped() } else { snapped }
    }

    /// This camera with each axis vector snapped onto a world axis when it is within
    /// [`ORBIT_SNAP_DEG`] of one (rounding noise of a sequence of quarter turns).
    fn snapped(self) -> Self {
        let cos_tol = rad(ORBIT_SNAP_DEG).cos();
        let snap = |v: Vec3| {
            for axis in [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::Z] {
                let d = v.dot(axis);
                if d.abs() > cos_tol {
                    return axis * d.signum();
                }
            }
            v
        };
        let z = snap(self.z);
        let y = snap((self.y - z * self.y.dot(z)).normalized());
        let x = z.cross(y).normalized();
        if x == Vec3::ZERO { self } else { Camera3D { x, y, z } }
    }

    /// Orbit by `daz_deg` about world Z and `del_deg` about the camera's right axis. Screen right
    /// stays horizontal, so orbiting never rolls the horizon. With `clamp`, a view within
    /// [`ORBIT_SNAP_DEG`] of a world axis snaps onto it.
    ///
    /// Callers orbit from the camera captured when a drag starts, so the turn direction is fixed
    /// for the whole stroke; it is mirrored for a stroke that starts below the XY plane, so the
    /// model follows the pointer the same way seen from above or below.
    pub fn orbit(&self, daz_deg: f64, del_deg: f64, clamp: bool) -> Self {
        let world_up = Vec3::Z;
        let yaw_sign = if self.z.z > 1e-6 { 1.0 } else { -1.0 };
        let daz = rad(yaw_sign * daz_deg);
        let del = rad(del_deg);

        let x_rot = rotate_vec_around_axis(self.x, world_up, daz);
        let y_yaw = rotate_vec_around_axis(self.y, world_up, daz).normalized();
        let z_yaw = rotate_vec_around_axis(self.z, world_up, daz).normalized();
        // The level right axis: horizontal and square to the (turned) viewing direction, on the
        // side the camera's right was, so levelling a rolled camera keeps where it looks. Looking
        // straight up or down, the turned right axis flattened (the plan view keeps its twist).
        let mut x_yaw = z_yaw.cross(world_up);
        if x_yaw.len() > 1e-6 {
            x_yaw = x_yaw.normalized();
            if x_yaw.dot(x_rot) < 0.0 {
                x_yaw = -x_yaw;
            }
        } else {
            x_yaw = Vec3::new(x_rot.x, x_rot.y, 0.0).normalized();
            if x_yaw == Vec3::ZERO {
                x_yaw = Vec3::new(1.0, 0.0, 0.0);
            }
        }

        let mut y_pitch = rotate_vec_around_axis(y_yaw, x_yaw, del).normalized();
        let mut z_pitch = rotate_vec_around_axis(z_yaw, x_yaw, del).normalized();

        if clamp {
            let cos_tol = rad(ORBIT_SNAP_DEG).cos();
            for axis in [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::Z] {
                let d = z_pitch.dot(axis);
                if d.abs() > cos_tol {
                    z_pitch = axis * d.signum();
                    y_pitch = (y_pitch - z_pitch * y_pitch.dot(z_pitch)).normalized();
                    if z_pitch.z.abs() > 0.999 {
                        // Plan or bottom: screen up also snaps onto world X or Y.
                        y_pitch = Vec3::new(y_pitch.x, y_pitch.y, 0.0).normalized();
                        for xy_axis in [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)] {
                            let dxy = y_pitch.dot(xy_axis);
                            if dxy.abs() > cos_tol {
                                y_pitch = xy_axis * dxy.signum();
                                break;
                            }
                        }
                        x_yaw = z_pitch.cross(y_pitch).normalized();
                    } else {
                        // A side view stands upright.
                        let sign_z = if y_pitch.z >= 0.0 { 1.0 } else { -1.0 };
                        y_pitch = Vec3::new(0.0, 0.0, sign_z);
                        x_yaw = z_pitch.cross(y_pitch).normalized();
                    }
                    break;
                }
            }
        }

        z_pitch = (z_pitch - x_yaw * z_pitch.dot(x_yaw)).normalized();
        if z_pitch == Vec3::ZERO {
            return *self;
        }
        y_pitch = x_yaw.cross(z_pitch).normalized();
        if y_pitch == Vec3::ZERO {
            return *self;
        }
        Camera3D { x: x_yaw, y: y_pitch, z: z_pitch }
    }

    /// Roll about the viewing axis by `angle_deg` (positive turns the drawing counterclockwise).
    pub fn roll_in_plane(&self, angle_deg: f64) -> Self {
        let (dir, twist) = self.to_view();
        Self::from_view(dir, twist + rad(angle_deg))
    }

    /// Turn about world Z to the next compass direction that is a multiple of `|d_roll_deg|`
    /// (at least 90°), clockwise for a negative angle.
    pub fn roll_world_z(&self, d_roll_deg: f64) -> Self {
        let dir_xy = self.compass_dir_xy();
        let compass_deg = dir_xy.x.atan2(dir_xy.y).to_degrees();
        let step = d_roll_deg.abs().max(90.0);
        let target = if d_roll_deg < 0.0 { (compass_deg / step - 1e-4).floor() * step } else { (compass_deg / step + 1e-4).ceil() * step };
        let mut d_angle = target - compass_deg;
        if d_angle.abs() < 1e-3 {
            d_angle = if d_roll_deg < 0.0 { -step } else { step };
        }
        // The whole frame turns about world Z (clockwise by `d_angle`, so the compass bearing grows
        // by it): the view keeps its tilt and twist, from above the XY plane and from below. (An
        // orbit would also level the horizon, which moves the bearing it measures.)
        let turn = rad(-d_angle);
        Camera3D {
            x: rotate_vec_around_axis(self.x, Vec3::Z, turn),
            y: rotate_vec_around_axis(self.y, Vec3::Z, turn),
            z: rotate_vec_around_axis(self.z, Vec3::Z, turn),
        }
    }

    /// The compass north of the view in world XY, without a singularity at the poles: screen up
    /// projected onto XY, or the viewing direction where screen up is (nearly) vertical.
    pub fn compass_dir_xy(&self) -> Vec2 {
        let d1 = Vec2::new(self.y.x, self.y.y);
        let d2 = Vec2::new(self.z.x, self.z.y);
        let v = if d1.len2() >= d2.len2() { d1 } else { d2 };
        let n = v.normalized();
        if n == Vec2::ZERO { Vec2::Y } else { n }
    }

    /// A world point `p`, relative to `(center.x, center.y, 0)`, on screen axes (u right, v up).
    pub fn project_point(&self, p: Vec3, center: Vec2) -> Vec2 {
        let d = Vec3::new(p.x - center.x, p.y - center.y, p.z);
        Vec2::new(d.dot(self.x), d.dot(self.y))
    }

    /// A point of the XY plane, relative to `center`, on screen axes (u right, v up).
    pub fn project_xy(&self, p: Vec2, center: Vec2) -> Vec2 {
        let dx = p.x - center.x;
        let dy = p.y - center.y;
        Vec2::new(dx * self.x.x + dy * self.x.y, dx * self.y.x + dy * self.y.y)
    }

    /// The linear map taking an offset on the XY plane to screen axes (u right, v up), as a
    /// matrix: for a plan view with twist `t` it is the rotation by `t`.
    pub fn xy_projection(&self) -> Mat3 {
        Mat3 { a: self.x.x, b: self.y.x, c: self.x.y, d: self.y.y, e: 0.0, f: 0.0 }
    }

    /// The inverse of [`Self::xy_projection`]: a screen offset to the offset on the XY plane it
    /// shows. Edge-on, where the plane has no inverse, the point in the screen plane (its X, Y).
    pub fn xy_unprojection(&self) -> Mat3 {
        let transpose = Mat3 { a: self.x.x, b: self.x.y, c: self.y.x, d: self.y.y, e: 0.0, f: 0.0 };
        if self.is_edge_on_xy() { transpose } else { self.xy_projection().inverse().unwrap_or(transpose) }
    }

    /// The point of the XY plane on screen at `uv` (relative to `center`), or `None` when the view
    /// looks at the plane edge-on.
    pub fn try_unproject_to_xy(&self, uv: Vec2, center: Vec2) -> Option<Vec2> {
        if self.is_edge_on_xy() {
            return None;
        }
        let target = Vec3::new(center.x, center.y, 0.0);
        let ray_o = target + self.x * uv.x + self.y * uv.y;
        intersect_ray_plane(ray_o, self.z, target, Vec3::Z).map(Vec3::xy)
    }

    /// As [`Self::try_unproject_to_xy`]; edge-on, the point in the screen plane through `center`
    /// (its X and Y), so the cursor still reports a position along the visible axis.
    pub fn unproject_to_xy(&self, uv: Vec2, center: Vec2) -> Vec2 {
        if let Some(hit) = self.try_unproject_to_xy(uv, center) {
            return hit;
        }
        let target = Vec3::new(center.x, center.y, 0.0);
        (target + self.x * uv.x + self.y * uv.y).xy()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EPS;

    /// Orbiting a rolled camera levels its horizon but keeps where it looks: a zero orbit (the
    /// first frame of a drag) must not swing the view direction.
    #[test]
    fn orbiting_a_rolled_camera_keeps_its_direction() {
        let rolled = Camera3D::from_view(Vec3::new(1.0, 1.0, 1.0), std::f64::consts::FRAC_PI_2);
        let levelled = rolled.orbit(0.0, 0.0, true);
        assert!(near3(levelled.z, rolled.z, 1e-9), "{:?} vs {:?}", levelled.z, rolled.z);
        assert!(levelled.x.z.abs() < 1e-9, "the horizon is level: {:?}", levelled.x);
    }

    /// Rolling about world Z lands on the next compass direction the way it was asked, from a
    /// camera above the XY plane and from one below it (whose orbit turns the other way), level
    /// or twisted.
    #[test]
    fn rolling_about_world_z_lands_on_the_next_compass_point_above_and_below() {
        let bearing = |c: &Camera3D| {
            let d = c.compass_dir_xy();
            d.x.atan2(d.y).to_degrees().rem_euclid(360.0)
        };
        let gap = |a: f64, b: f64| (b - a).rem_euclid(360.0);
        for elevation in [30.0, -30.0] {
            for start in [0.0, 20.0] {
                let level = Camera3D::from_dir_up(
                    -Vec3::new(rad(start).sin() * rad(elevation).cos(), -rad(start).cos() * rad(elevation).cos(), rad(elevation).sin()),
                    Vec3::Z,
                );
                for c in [level, level.roll_in_plane(60.0)] {
                let b0 = bearing(&c);
                for (step, sign) in [(90.0, 1.0), (-90.0, -1.0)] {
                    let b1 = bearing(&c.roll_world_z(step));
                    assert!((b1 / 90.0 - (b1 / 90.0).round()).abs() < 1e-6, "elev {elevation}, start {start}, {step}: {b0} -> {b1}");
                    let moved = if sign > 0.0 { gap(b0, b1) } else { gap(b1, b0) };
                    assert!(moved > 1e-6 && moved <= 90.0 + 1e-6, "elev {elevation}, start {start}, {step}: {b0} -> {b1}");
                }
                }
            }
        }
    }

    fn near3(a: Vec3, b: Vec3, tol: f64) -> bool {
        (a - b).len() < tol
    }

    #[test]
    fn plan_view_with_twist_turns_points_like_the_2d_view() {
        let t = 0.7;
        let c = Camera3D::from_view(PLAN_DIR, t);
        assert!(c.is_plan());
        let p = Vec2::new(3.0, -2.0);
        assert!(c.project_xy(p, Vec2::ZERO).near(p.rotate(t), 1e-12));
    }

    #[test]
    fn view_direction_and_twist_round_trip() {
        for name in ["top", "bottom", "front", "left", "back_right", "se_isometric", "bottom_back_left"] {
            let Some(c) = Camera3D::preset(name) else { panic!("no preset {name}") };
            for twist in [0.0_f64, 0.4, 2.5] {
                let turned = c.roll_in_plane(twist.to_degrees());
                let (dir, t) = turned.to_view();
                let back = Camera3D::from_view(dir, t);
                assert!(near3(back.x, turned.x, 1e-9) && near3(back.y, turned.y, 1e-9) && near3(back.z, turned.z, 1e-9), "{name} {twist}");
            }
        }
    }

    #[test]
    fn standard_views_carry_their_names() {
        for (preset, name) in [
            ("top", "Top"),
            ("bottom", "Bottom"),
            ("front", "Front"),
            ("back", "Back"),
            ("left", "Left"),
            ("right", "Right"),
            ("sw_isometric", "SW Isometric"),
            ("se_isometric", "SE Isometric"),
            ("ne_isometric", "NE Isometric"),
            ("nw_isometric", "NW Isometric"),
        ] {
            assert_eq!(Camera3D::preset(preset).map(|c| c.view_name()), Some(name));
        }
    }

    #[test]
    fn a_neighbour_and_back_returns_to_the_side_view() {
        for side in ["front", "back", "left", "right"] {
            let Some(c) = Camera3D::preset(side) else { panic!("no preset {side}") };
            for (there, back) in [(NavDir::Left, NavDir::Right), (NavDir::Right, NavDir::Left)] {
                let r = c.orthogonal_neighbor(there).orthogonal_neighbor(back);
                assert!(near3(r.z, c.z, 1e-9) && near3(r.y, c.y, 1e-9), "{side} {there:?}");
            }
            // Up from a side view is the plan view.
            assert_eq!(c.orthogonal_neighbor(NavDir::Up).view_name(), "Top");
        }
    }

    #[test]
    fn four_quarter_rolls_come_back() {
        let Some(c0) = Camera3D::preset("front") else { panic!("no preset") };
        let mut c = c0;
        for _ in 0..4 {
            c = c.roll_world_z(90.0);
        }
        assert!(near3(c.z, c0.z, 1e-9));
    }

    #[test]
    fn orbit_never_introduces_horizon_roll() {
        let mut c = Camera3D::TOP;
        for (daz, del) in [(37.0, 28.0), (-64.0, 41.0), (125.0, -33.0), (-89.0, 19.0), (15.0, -25.0)] {
            c = c.orbit(daz, del, true);
            assert!(c.x.z.abs() < 1e-12, "screen right must stay horizontal: {:?}", c.x);
            assert!((c.x.len() - 1.0).abs() < 1e-12 && (c.y.len() - 1.0).abs() < 1e-12 && (c.z.len() - 1.0).abs() < 1e-12);
        }
    }

    #[test]
    fn screen_points_land_back_on_the_plane() {
        let Some(c) = Camera3D::preset("top_front_right") else { panic!("no preset") };
        let center = Vec2::new(10.0, 20.0);
        let p = Vec2::new(25.0, -5.0);
        assert!(c.unproject_to_xy(c.project_xy(p, center), center).near(p, 1e-6));
        let top = Camera3D::default();
        assert!(top.unproject_to_xy(top.project_xy(p, center), center).near(p, EPS));
        let Some(front) = Camera3D::preset("front") else { panic!("no preset") };
        assert!(front.try_unproject_to_xy(Vec2::new(1.0, 1.0), center).is_none());
    }

    #[test]
    fn a_stroke_from_below_turns_the_model_the_same_way_on_screen() {
        let top0 = Camera3D::TOP;
        let Some(bot0) = Camera3D::preset("bottom") else { panic!("no preset") };
        let top1 = top0.orbit(30.0, 0.0, true);
        let bot1 = bot0.orbit(30.0, 0.0, true);
        assert!((top1.y.dot(top0.x) - bot1.y.dot(bot0.x)).abs() < 1e-12);
        assert!((top1.y.dot(top0.y) - bot1.y.dot(bot0.y)).abs() < 1e-12);
    }
}
