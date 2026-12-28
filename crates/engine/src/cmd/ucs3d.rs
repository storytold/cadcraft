//! UCS3D: the current UCS by a full 3D origin and axes, tilted ones included, for the points typed
//! and picked at 3D prompts ([`crate::Prompt::point3d`]).
//!
//! It works on the same current UCS, named UCSs and Previous history as UCS ([`super::ucs`]). UCS
//! itself keeps to the XY plane, which 2D drafting needs: while the UCS is tilted, 2D prompts read
//! their points in the World UCS and say so.

use cadcraft_geom::Vec3;
use serde_json::{Value, json};

use super::ucs::save;
use super::{CommandSpec, always, bad, str_param};
use crate::ucs::{UcsFrame, named};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};

const NAME: &str = "ucs3d";

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec::new(NAME, "User Coordinate System", run)
        .menu(&["View", "Coordinates", "User Coordinate System"])
        .params("{action: world|previous|set|save|named (default set), name? (named, save), replace?: bool (save over an existing name), origin?, xAxis?, yAxis?: [x,y,z] world numbers (set)} → {name, origin, xAxis, yAxis, zAxis}: the current UCS as `ucs` keeps it, but with any 3D axes; points typed at 3D prompts are read in it. 2D prompts read points in the World UCS while it is tilted out of the XY plane")
        .enabled(always)
        .interactive(|_| Ok(Box::new(Ucs3dM::default())))]
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Ask {
    #[default]
    Action,
    /// The new origin; the axes stay.
    Origin,
    /// The next of the origin, X-axis point and XY-plane point.
    ThreePoint,
    Name {
        save: bool,
    },
}

#[derive(Default)]
struct Ucs3dM {
    ask: Ask,
    points: Vec<Vec3>,
}

impl Interactive for Ucs3dM {
    fn name(&self) -> &'static str {
        "UCS3D"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match self.ask {
            Ask::Action => Prompt::new("Specify UCS option", Accept::TEXT).kw(&["World", "Previous", "Origin", "3point", "Named", "Save"]),
            Ask::Origin => Prompt::new("Specify new origin", Accept::POINT).point3d(),
            Ask::ThreePoint => {
                let message = match self.points.len() {
                    0 => "Specify new origin",
                    1 => "Specify point on positive X axis",
                    _ => "Specify point on positive Y side of the XY plane",
                };
                Prompt::new(message, Accept::POINT).point3d()
            }
            Ask::Name { save } => Prompt::new(if save { "Name for saved UCS" } else { "Name of UCS to restore" }, Accept::TEXT),
        }
    }
    fn input(&mut self, s: &mut Session, input: Input) -> Result<Step> {
        // A layout tab picks in 2D: its points lie on z = 0.
        let input = if let Input::Point(p) = input { Input::Point3(p.to3(0.0)) } else { input };
        match (self.ask, input) {
            (_, Input::Cancel) => return Ok(Step::Cancel),
            (Ask::Action, Input::Keyword(k) | Input::Text(k)) => {
                self.ask = match k.trim().to_ascii_lowercase().as_str() {
                    option @ ("world" | "w" | "previous" | "p") => {
                        let action = if option.starts_with('w') { "world" } else { "previous" };
                        run(s, &json!({ "action": action }))?;
                        return Ok(Step::Done);
                    }
                    "origin" | "o" => Ask::Origin,
                    "3point" | "3" => Ask::ThreePoint,
                    "named" | "n" => Ask::Name { save: false },
                    "save" | "s" => Ask::Name { save: true },
                    _ => return Err(bad(NAME, "choose World, Previous, Origin, 3point, Named or Save")),
                };
            }
            (Ask::Origin, Input::Point3(p)) => {
                let frame = s.ucs().with_origin(p);
                s.set_ucs(frame, "")?;
                return Ok(Step::Done);
            }
            (Ask::ThreePoint, Input::Point3(p)) => {
                self.points.push(p);
                if let [origin, x, xy] = self.points.as_slice() {
                    let frame = UcsFrame::new(*origin, *x - *origin, *xy - *origin);
                    if frame.is_none() {
                        // The last point can be given again.
                        self.points.pop();
                    }
                    s.set_ucs(frame.ok_or_else(|| bad(NAME, "the three points must not lie on one line"))?, "")?;
                    return Ok(Step::Done);
                }
            }
            (Ask::Name { save }, Input::Text(name)) => {
                run(s, &json!({ "action": if save { "save" } else { "named" }, "name": name.trim() }))?;
                return Ok(Step::Done);
            }
            _ => return Err(bad(NAME, "a point or valid UCS option is required")),
        }
        Ok(Step::Continue)
    }
}

/// `[x, y, z]`, three finite numbers.
fn vec3(p: &Value, key: &str) -> Result<Vec3> {
    let numbers = p.get(key).and_then(Value::as_array).map(|a| a.iter().map(Value::as_f64).collect::<Vec<_>>());
    match numbers.as_deref() {
        Some([Some(x), Some(y), Some(z)]) if Vec3::new(*x, *y, *z).is_finite() => Ok(Vec3::new(*x, *y, *z)),
        _ => Err(bad(NAME, format!("`{key}` must be three finite WCS numbers"))),
    }
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let name = || str_param(p, "name").map(str::trim).filter(|n| !n.is_empty());
    match str_param(p, "action").unwrap_or("set").trim().to_ascii_lowercase().as_str() {
        "world" | "wcs" => s.set_ucs(UcsFrame::WORLD, "")?,
        "previous" | "p" => {
            if !s.ucs_previous()? {
                return Err(bad(NAME, "there is no previous UCS"));
            }
        }
        "named" => {
            let name = name().ok_or_else(|| bad(NAME, "`name` is required for action `named`"))?;
            let (frame, kept) = named(s.doc()?, name).ok_or_else(|| bad(NAME, format!("no usable named UCS `{name}`")))?;
            s.set_ucs(frame, &kept)?;
        }
        "save" => {
            let name = name().ok_or_else(|| bad(NAME, "`name` is required for action `save`"))?;
            let replace = p.get("replace").and_then(Value::as_bool).unwrap_or(false);
            save(s, name, replace).map_err(|e| bad(NAME, e))?;
        }
        "set" => {
            let frame = UcsFrame::new(vec3(p, "origin")?, vec3(p, "xAxis")?, vec3(p, "yAxis")?)
                .ok_or_else(|| bad(NAME, "the UCS axes must be nonzero and must not lie along each other"))?;
            s.set_ucs(frame, "")?;
        }
        _ => return Err(bad(NAME, "`action` must be world, previous, set, save or named")),
    }
    let (frame, name) = s.ucs_named();
    let xyz = |v: Vec3| json!([v.x, v.y, v.z]);
    Ok(json!({ "name": name, "origin": xyz(frame.origin), "xAxis": xyz(frame.x), "yAxis": xyz(frame.y), "zAxis": xyz(frame.z()) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Vec3, b: Vec3) -> bool {
        (a - b).len() < 1e-9
    }

    /// The centre of the box around the drawing's 3D faces.
    fn faces_center(s: &Session) -> Vec3 {
        let mut lo = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
        let mut hi = lo * -1.0;
        for entity in s.doc().unwrap().model.iter() {
            if let cadcraft_doc::EntityKind::Face3d(face) = &entity.kind {
                for p in face.corners {
                    lo = Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
                    hi = Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
                }
            }
        }
        (lo + hi) * 0.5
    }

    const TILTED: &str = r#"{"action":"set","origin":[4,5,6],"xAxis":[0,1,0],"yAxis":[0,0,1]}"#;

    fn tilted() -> Session {
        let mut s = Session::new();
        run(&mut s, &serde_json::from_str(TILTED).unwrap()).unwrap();
        s
    }

    #[test]
    fn a_tilted_ucs_is_set_saved_restored_and_shared_with_ucs() {
        let mut s = tilted();
        assert!(near(s.ucs().to_wcs3(Vec3::new(2.0, 3.0, 4.0)), Vec3::new(8.0, 7.0, 9.0)));
        run(&mut s, &json!({"action": "save", "name": "Fixture"})).unwrap();
        run(&mut s, &json!({"action": "world"})).unwrap();
        assert!(s.ucs().is_world());
        run(&mut s, &json!({"action": "previous"})).unwrap();
        assert!(near(s.ucs().origin, Vec3::new(4.0, 5.0, 6.0)));
        // UCS sets the same current UCS, and its World is this command's previous one.
        s.execute("ucs", &json!({"option": "world"})).unwrap();
        assert!(s.ucs().is_world());
        let r = run(&mut s, &json!({"action": "named", "name": "fixture"})).unwrap();
        assert_eq!((r["name"].as_str(), s.ucs_named().1.as_str()), (Some("Fixture"), "Fixture"));
        assert!(near(s.ucs().origin, Vec3::new(4.0, 5.0, 6.0)));
    }

    #[test]
    fn an_unusable_frame_is_refused_and_changes_nothing() {
        let mut s = tilted();
        let before = s.ucs();
        assert!(run(&mut s, &json!({"action":"set", "origin":[0,0,0], "xAxis":[1,0,0], "yAxis":[2,0,0]})).is_err());
        assert!(run(&mut s, &json!({"action":"set", "origin":[0,0], "xAxis":[1,0,0], "yAxis":[0,1,0]})).is_err());
        assert_eq!(s.ucs(), before);
    }

    #[test]
    fn setting_the_ucs_is_undone() {
        let mut s = Session::new();
        s.execute(NAME, &serde_json::from_str(TILTED).unwrap()).unwrap();
        assert!(!s.ucs().is_world());
        s.execute("undo", &json!({})).unwrap();
        assert!(s.ucs().is_world());
    }

    /// Points typed at a 3D prompt are read in the UCS itself, tilted or not; `*` reads them in the
    /// World UCS and `@` measures from the last point along the UCS axes.
    #[test]
    fn typed_points_at_3d_prompts_use_the_tilted_ucs() {
        for (points, center) in
            [(["1,2,3", "1"], Vec3::new(7.0, 6.0, 8.0)), (["1,2", "1"], Vec3::new(4.0, 6.0, 8.0)), (["*1,2,3", "1"], Vec3::new(1.0, 2.0, 3.0))]
        {
            let mut s = tilted();
            s.start("sphere").unwrap();
            for p in points {
                s.cmdline(p).unwrap();
            }
            assert!((faces_center(&s) - center).len() < 1e-8, "{points:?}: {:?}", faces_center(&s));
        }
        let mut s = tilted();
        assert_eq!(s.last_point3(), Vec3::ZERO);
        s.start("sphere").unwrap();
        s.cmdline("1,2,3").unwrap();
        s.cmdline("1").unwrap();
        s.start("sphere").unwrap();
        s.cmdline("@0,0,10").unwrap();
        assert!(near(s.last_point3(), Vec3::new(17.0, 6.0, 8.0)), "{:?}", s.last_point3());
    }

    #[test]
    fn three_points_set_a_right_handed_frame() {
        let mut s = Session::new();
        s.start(NAME).unwrap();
        s.input(Input::Keyword("3point".into())).unwrap();
        s.input(Input::Point3(Vec3::new(2.0, 3.0, 4.0))).unwrap();
        s.input(Input::Point3(Vec3::new(2.0, 5.0, 4.0))).unwrap();
        s.input(Input::Point3(Vec3::new(2.0, 3.0, 6.0))).unwrap();
        assert!(s.running.is_none());
        let frame = s.ucs();
        assert_eq!(frame.origin, Vec3::new(2.0, 3.0, 4.0));
        assert!(near(frame.x, Vec3::new(0.0, 1.0, 0.0)) && near(frame.y, Vec3::new(0.0, 0.0, 1.0)) && near(frame.z(), Vec3::new(1.0, 0.0, 0.0)));
    }
}
