//! The navigation cube's geometry: a cube with bevelled edges and corners, 26 clickable parts
//! (6 faces, 12 edges, 8 corners) made of 54 quads.

use crate::Vec3;

/// Screen-right and screen-up directions of the text on a main face of the cube.
pub fn face_text_axes(face: &str) -> (Vec3, Vec3) {
    match face {
        "top" => (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)),
        "bottom" => (Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)),
        "front" => (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0)),
        "back" => (Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0)),
        "right" => (Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)),
        "left" => (Vec3::new(0.0, -1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)),
        _ => (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)),
    }
}

/// One quad of the cube: its corners, outward normal and the part it belongs to.
#[derive(Clone, Debug)]
pub struct CubeQuad {
    pub verts: [Vec3; 4],
    pub normal: Vec3,
    pub part: &'static str,
    pub is_main_face: bool,
}

/// The 54 quads of a cube of half-size `scale` whose bevels take `ew` (0.05–0.45) of each side.
pub fn build_beveled_cube(scale: f64, ew: f64) -> Vec<CubeQuad> {
    let ew = ew.clamp(0.05, 0.45);
    let c = [-scale, (-1.0 + ew) * scale, (1.0 - ew) * scale, scale];
    let pt = |xi: usize, yi: usize, zi: usize| -> Vec3 {
        Vec3::new(c.get(xi).copied().unwrap_or(0.0), c.get(yi).copied().unwrap_or(0.0), c.get(zi).copied().unwrap_or(0.0))
    };
    let mut out = Vec::with_capacity(54);
    // 6 cube sides, each a 3x3 grid of quads
    for side in 0..6 {
        for j in 0..3 {
            for i in 0..3 {
                let (verts, normal, face_name) = match side {
                    0 => ([pt(i, j, 3), pt(i + 1, j, 3), pt(i + 1, j + 1, 3), pt(i, j + 1, 3)], Vec3::new(0.0, 0.0, 1.0), "top"),
                    1 => ([pt(i, j + 1, 0), pt(i + 1, j + 1, 0), pt(i + 1, j, 0), pt(i, j, 0)], Vec3::new(0.0, 0.0, -1.0), "bottom"),
                    2 => ([pt(i + 1, 0, j), pt(i, 0, j), pt(i, 0, j + 1), pt(i + 1, 0, j + 1)], Vec3::new(0.0, -1.0, 0.0), "front"),
                    3 => {
                        let z = 3 - j;
                        ([pt(i, 3, z), pt(i + 1, 3, z), pt(i + 1, 3, z - 1), pt(i, 3, z - 1)], Vec3::new(0.0, 1.0, 0.0), "back")
                    }
                    4 => {
                        let z = 3 - j;
                        ([pt(3, i, z), pt(3, i + 1, z), pt(3, i + 1, z - 1), pt(3, i, z - 1)], Vec3::new(1.0, 0.0, 0.0), "right")
                    }
                    _ => ([pt(0, i + 1, j), pt(0, i, j), pt(0, i, j + 1), pt(0, i + 1, j + 1)], Vec3::new(-1.0, 0.0, 0.0), "left"),
                };
                let grid_j = if side == 3 || side == 4 { 2 - j } else { j };
                let part = name_from_grid(i, grid_j, face_name);
                let is_main_face = i == 1 && j == 1;
                out.push(CubeQuad { verts, normal, part, is_main_face });
            }
        }
    }
    out
}

fn name_from_grid(i: usize, j: usize, face: &'static str) -> &'static str {
    if i == 1 && j == 1 {
        return face;
    }
    let corner = (i == 0 || i == 2) && (j == 0 || j == 2);
    if corner {
        return match (face, i, j) {
            ("top", 0, 2) | ("back", 0, 2) | ("left", 2, 2) => "top_back_left",
            ("top", 2, 2) | ("back", 2, 2) | ("right", 2, 2) => "top_back_right",
            ("top", 0, 0) | ("front", 0, 2) | ("left", 0, 2) => "top_front_left",
            ("top", 2, 0) | ("front", 2, 2) | ("right", 0, 2) => "top_front_right",
            ("bottom", 0, 2) | ("back", 0, 0) | ("left", 2, 0) => "bottom_back_left",
            ("bottom", 2, 2) | ("back", 2, 0) | ("right", 2, 0) => "bottom_back_right",
            ("bottom", 0, 0) | ("front", 0, 0) | ("left", 0, 0) => "bottom_front_left",
            ("bottom", 2, 0) | ("front", 2, 0) | ("right", 0, 0) => "bottom_front_right",
            _ => face,
        };
    }
    if j == 2 {
        return match face {
            "top" | "back" => "back_top",
            "bottom" => "back_bottom",
            "front" => "front_top",
            "right" => "right_top",
            "left" => "left_top",
            _ => face,
        };
    }
    if j == 0 {
        return match face {
            "top" => "front_top",
            "bottom" | "front" => "front_bottom",
            "back" => "back_bottom",
            "right" => "right_bottom",
            "left" => "left_bottom",
            _ => face,
        };
    }
    if i == 2 {
        return match face {
            "top" => "right_top",
            "bottom" => "right_bottom",
            "front" => "front_right",
            "back" | "right" => "back_right",
            "left" => "back_left",
            _ => face,
        };
    }
    match face {
        "top" => "left_top",
        "bottom" => "left_bottom",
        "front" | "left" => "front_left",
        "back" => "back_left",
        "right" => "front_right",
        _ => face,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Camera3D;

    #[test]
    fn every_cube_part_has_a_view() {
        let quads = build_beveled_cube(1.0, 0.22);
        assert_eq!(quads.iter().filter(|q| q.is_main_face).count(), 6);
        for q in &quads {
            assert!(Camera3D::preset(q.part).is_some(), "missing view for {}", q.part);
        }
    }

    /// Every part is named for where it sits on the cube: the view its name turns to looks at it
    /// from outside (a click on a bevel turns to the view of that bevel, not of another).
    #[test]
    fn every_cube_part_turns_to_the_view_it_sits_in() {
        for q in build_beveled_cube(1.0, 0.22) {
            let centre = q.verts.iter().fold(Vec3::ZERO, |a, v| a + *v) * 0.25;
            let toward_viewer = -Camera3D::preset(q.part).unwrap().z;
            assert!(centre.normalized().dot(toward_viewer) > 0.7, "{} at {:?}", q.part, centre);
        }
    }
}
