//! Geographic location: GEOGRAPHICLOCATION ties a drawing point to a latitude and longitude
//! (WGS 84) with the direction of north and the length of a drawing unit, GEOREMOVE takes it
//! away, GEOMARKLATLONG marks a latitude and longitude in the drawing and GEOMARKPOSITION
//! reports (and marks) the latitude and longitude of a drawing point. The projection is in
//! [`cadcraft_doc::GeoLocation`].

use cadcraft_doc::{Drawing, EntityKind, GeoLocation, HAlign, Point, Text, VAlign};
use cadcraft_geom::{Vec2, Vec3};
use serde_json::{Value, json};

use super::{CommandSpec, bad, bool_or, f64_req, point_param, point_req};

use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("geographiclocation", "Geographic Location", run_location)
            .alias(&["geo", "geolocation"])
            .params(
                "{latitude, longitude (degrees, WGS 84; south and west negative), point?: [x,y] (the drawing point at that place, default 0,0), \
                 north?: degrees counterclockwise from the drawing's +Y axis to north (default 0), unit?: metres per drawing unit (default from INSUNITS; \
                 unitless drawings are taken as metres), elevation?: metres, zone?: UTM zone 1-60 (default: the longitude's)} | {} (report the current location)",
            )
            .interactive(|_| Ok(Box::new(LocationM::default()))),
        CommandSpec::new("georemove", "Remove Geographic Location", run_remove).params("{}"),
        CommandSpec::new("geomarklatlong", "Mark Latitude and Longitude", run_mark_latlong)
            .params("{latitude, longitude (degrees), label?: bool (default true: a text with the coordinates beside the point)}")
            .enabled(has_location)
            .interactive(|_| Ok(Box::new(MarkLatLongM::default()))),
        CommandSpec::new("geomarkposition", "Mark Position", run_mark_position)
            .params("{at: [x,y], mark?: bool (default true: add a point there), label?: bool (default true)} (returns the point's latitude, longitude and UTM grid coordinates)")
            .enabled(has_location)
            .interactive(|_| Ok(Box::new(MarkPositionM))),
    ]
}

fn has_location(s: &Session) -> std::result::Result<(), String> {
    match s.doc() {
        Err(_) => Err("no drawing open".into()),
        Ok(d) if d.geo.is_none() => Err("the drawing has no geographic location (set one with GEOGRAPHICLOCATION)".into()),
        Ok(_) => Ok(()),
    }
}

/// Metres per drawing unit from `$INSUNITS`; unitless drawings are taken as metres, the usual
/// unit of drawings placed on a map.
fn metres_per_unit(d: &Drawing) -> f64 {
    match d.header.i64("INSUNITS", 0) {
        0 => 1.0,
        _ => 0.001 / super::exchange::units_per_mm(d),
    }
}

fn location_json(g: &GeoLocation) -> Value {
    json!({
        "latitude": g.latitude,
        "longitude": g.longitude,
        "elevation": g.elevation,
        "point": [g.point.x, g.point.y],
        "north": g.north,
        "unit": g.unit,
        "zone": g.zone,
        "hemisphere": if g.south { "S" } else { "N" },
        "grid": g.grid_name(),
        "epsg": g.epsg(),
    })
}

fn describe(g: &GeoLocation) -> String {
    format!(
        "Location: {} at drawing point {:.4},{:.4}; north {:.4}° from +Y; 1 unit = {} m; grid {} (EPSG:{})",
        latlon_text(g.latitude, g.longitude),
        g.point.x,
        g.point.y,
        g.north,
        g.unit,
        g.grid_name(),
        g.epsg()
    )
}

/// `13.756331° N, 100.501765° E`.
fn latlon_text(lat: f64, lon: f64) -> String {
    format!("{:.6}° {}, {:.6}° {}", lat.abs(), if lat < 0.0 { 'S' } else { 'N' }, lon.abs(), if lon < 0.0 { 'W' } else { 'E' })
}

fn run_location(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "geographiclocation";
    let given = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    if !given("latitude") && !given("longitude") {
        let d = s.doc()?;
        return Ok(match &d.geo {
            Some(g) => json!({ "location": location_json(g), "message": describe(g) }),
            None => json!({ "location": null, "message": "The drawing has no geographic location." }),
        });
    }
    let lat = f64_req(ID, p, "latitude")?;
    let lon = f64_req(ID, p, "longitude")?;
    let point = match p.get("point") {
        None | Some(Value::Null) => Vec2::ZERO,
        Some(_) => point_req(ID, p, "point")?,
    };
    let num = |k: &str| -> Result<Option<f64>> {
        match p.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v.as_f64().filter(|x| x.is_finite()).map(Some).ok_or_else(|| bad(ID, format!("`{k}` must be a number"))),
        }
    };
    let north = num("north")?.unwrap_or(0.0);
    let unit = match num("unit")? {
        Some(u) => u,
        None => metres_per_unit(s.doc()?),
    };
    let zone = match num("zone")? {
        None => None,
        Some(z) if z.fract() == 0.0 && (1.0..=60.0).contains(&z) => Some(z as u8),
        Some(_) => return Err(bad(ID, "`zone` must be a whole number from 1 to 60")),
    };
    let mut g = GeoLocation::new(lat, lon, point, north, unit, zone).map_err(|e| bad(ID, e.to_string()))?;
    g.elevation = num("elevation")?.unwrap_or(0.0);
    let message = describe(&g);
    let out = location_json(&g);
    s.doc_mut()?.geo = Some(g);
    s.echo(message.clone());
    Ok(json!({ "location": out, "message": message }))
}

fn run_remove(s: &mut Session, _p: &Value) -> Result<Value> {
    if s.doc()?.geo.is_none() {
        return Ok(json!({ "removed": false, "message": "The drawing has no geographic location." }));
    }
    s.doc_mut()?.geo = None;
    s.echo("Geographic location removed.");
    Ok(json!({ "removed": true }))
}

fn location(s: &Session, id: &str) -> Result<GeoLocation> {
    s.doc()?.geo.clone().ok_or_else(|| bad(id, "the drawing has no geographic location (set one with GEOGRAPHICLOCATION)"))
}

/// A point at `at`, and the coordinates as text beside it when `label`. Returns the handles.
fn mark(s: &mut Session, at: Vec2, lat: f64, lon: f64, label: bool) -> Result<Vec<String>> {
    let z = s.point_z();
    let mut hs = vec![s.add_entity(EntityKind::Point(Point { p: at.to3(z), angle: 0.0 }))?.hex()];
    if label {
        let (height, style) = {
            let d = s.doc()?;
            (d.header.f64("TEXTSIZE", 2.5).max(1e-6), d.header.str("TEXTSTYLE", "Standard"))
        };
        let insert = Vec3::new(at.x + height * 0.5, at.y + height * 0.5, z);
        let text = Text {
            insert,
            align_pt: None,
            height,
            value: latlon_text(lat, lon),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style,
            halign: HAlign::default(),
            valign: VAlign::default(),
            backwards: false,
            upside_down: false,
        };
        hs.push(s.add_entity(EntityKind::Text(text))?.hex());
    }
    Ok(hs)
}

fn run_mark_latlong(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "geomarklatlong";
    let g = location(s, ID)?;
    let lat = f64_req(ID, p, "latitude")?;
    let lon = f64_req(ID, p, "longitude")?;
    let at = g.point_of_latlon(lat, lon).ok_or_else(|| bad(ID, "latitude must be -90 to 90 and longitude -180 to 180 degrees"))?;
    let handles = mark(s, at, lat, lon, bool_or(p, "label", true))?;
    Ok(json!({ "at": [at.x, at.y], "handles": handles }))
}

fn run_mark_position(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "geomarkposition";
    let g = location(s, ID)?;
    let at = point_param(p, "at").ok_or_else(|| bad(ID, "`at` ([x, y]) is required"))?;
    let (lat, lon) = g.latlon_of(at).ok_or_else(|| bad(ID, "that point has no latitude and longitude"))?;
    let (e, n) = g.grid_of(at);
    let handles = if bool_or(p, "mark", true) { mark(s, at, lat, lon, bool_or(p, "label", true))? } else { Vec::new() };
    let message = format!("{}  ({}: E {e:.3} m, N {n:.3} m)", latlon_text(lat, lon), g.grid_name());
    s.echo(message.clone());
    Ok(json!({
        "latitude": lat,
        "longitude": lon,
        "easting": e,
        "northing": n,
        "grid": g.grid_name(),
        "epsg": g.epsg(),
        "handles": handles,
        "message": message,
    }))
}

/// A latitude or longitude typed at a prompt: decimal degrees, optionally ending in N, S, E or W
/// (S and W negative).
fn degrees(t: &str, positive: char, negative: char) -> Option<f64> {
    let t = t.trim().trim_end_matches('°');
    let (body, sign) = match t.chars().last().map(|c| c.to_ascii_uppercase()) {
        Some(c) if c == positive => (&t[..t.len() - 1], 1.0),
        Some(c) if c == negative => (&t[..t.len() - 1], -1.0),
        _ => (t, 1.0),
    };
    let v: f64 = body.trim().trim_end_matches('°').trim().parse().ok()?;
    v.is_finite().then_some(v * sign)
}

fn requires(what: &str) -> EngineError {
    EngineError::Other(format!("Requires {what}."))
}

/// GEOGRAPHICLOCATION at the command line: latitude, longitude, the drawing point, north.
#[derive(Default)]
struct LocationM {
    lat: Option<f64>,
    lon: Option<f64>,
    point: Option<Vec2>,
}

impl Interactive for LocationM {
    fn name(&self) -> &'static str {
        "GEOGRAPHICLOCATION"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        let current = s.doc()?.geo.as_ref().map(describe);
        s.echo(current.unwrap_or_else(|| "The drawing has no geographic location.".into()));
        Ok(Step::Continue)
    }
    fn prompt(&self, s: &Session) -> Prompt {
        let geo = s.doc().ok().and_then(|d| d.geo.clone());
        match (self.lat, self.lon, self.point) {
            (None, _, _) => {
                let p = Prompt::new("Enter latitude (degrees, N positive)", Accept::NUMBER);
                match geo {
                    Some(g) => p.default(format!("{:.6}", g.latitude)),
                    None => p,
                }
            }
            (Some(_), None, _) => {
                let p = Prompt::new("Enter longitude (degrees, E positive)", Accept::NUMBER);
                match geo {
                    Some(g) => p.default(format!("{:.6}", g.longitude)),
                    None => p,
                }
            }
            (Some(_), Some(_), None) => Prompt::new("Specify the drawing point at that location", Accept::POINT).default("0,0"),
            _ => Prompt::new("Specify the north direction (degrees counterclockwise from +Y)", Accept::NUMBER).default("0"),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let geo = s.doc()?.geo.clone();
        match (self.lat, self.lon, self.point, i) {
            (_, _, _, Input::Cancel) => return Ok(Step::Cancel),
            (None, _, _, Input::Text(t)) => self.lat = Some(degrees(&t, 'N', 'S').ok_or_else(|| requires("a latitude in degrees"))?),
            (None, _, _, Input::Enter) => match geo {
                Some(g) => self.lat = Some(g.latitude),
                None => return Err(requires("a latitude in degrees")),
            },
            (Some(_), None, _, Input::Text(t)) => self.lon = Some(degrees(&t, 'E', 'W').ok_or_else(|| requires("a longitude in degrees"))?),
            (Some(_), None, _, Input::Enter) => match geo {
                Some(g) => self.lon = Some(g.longitude),
                None => return Err(requires("a longitude in degrees")),
            },
            (Some(_), Some(_), None, Input::Point(p)) => self.point = Some(p),
            (Some(_), Some(_), None, Input::Enter) => self.point = Some(Vec2::ZERO),
            (Some(lat), Some(lon), Some(p), north @ (Input::Text(_) | Input::Enter)) => {
                let north = match north {
                    Input::Text(t) => {
                        t.trim().trim_end_matches('°').parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| requires("an angle in degrees"))?
                    }
                    _ => 0.0,
                };
                run_location(s, &json!({ "latitude": lat, "longitude": lon, "point": [p.x, p.y], "north": north }))?;
                return Ok(Step::Done);
            }
            _ => {}
        }
        Ok(Step::Continue)
    }
}

/// GEOMARKLATLONG at the command line: latitude, then longitude.
#[derive(Default)]
struct MarkLatLongM {
    lat: Option<f64>,
}

impl Interactive for MarkLatLongM {
    fn name(&self) -> &'static str {
        "GEOMARKLATLONG"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match self.lat {
            None => Prompt::new("Enter latitude (degrees, N positive)", Accept::NUMBER),
            Some(_) => Prompt::new("Enter longitude (degrees, E positive)", Accept::NUMBER),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match (self.lat, i) {
            (_, Input::Cancel) | (None, Input::Enter) => Ok(Step::Cancel),
            (None, Input::Text(t)) => {
                self.lat = Some(degrees(&t, 'N', 'S').ok_or_else(|| requires("a latitude in degrees"))?);
                Ok(Step::Continue)
            }
            (Some(lat), Input::Text(t)) => {
                let lon = degrees(&t, 'E', 'W').ok_or_else(|| requires("a longitude in degrees"))?;
                let r = run_mark_latlong(s, &json!({ "latitude": lat, "longitude": lon }))?;
                if let Some([x, y]) = r["at"].as_array().map(|a| [a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0)]) {
                    s.echo(format!("Marked {} at {x:.4},{y:.4}", latlon_text(lat, lon)));
                }
                Ok(Step::Done)
            }
            _ => Ok(Step::Continue),
        }
    }
}

/// GEOMARKPOSITION at the command line: pick points until Enter, each reported and marked.
struct MarkPositionM;

impl Interactive for MarkPositionM {
    fn name(&self) -> &'static str {
        "GEOMARKPOSITION"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        Prompt::new("Specify a point to mark", Accept::POINT)
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match i {
            Input::Point(p) => {
                run_mark_position(s, &json!({ "at": [p.x, p.y] }))?;
                Ok(Step::Continue)
            }
            Input::Enter => Ok(Step::Done),
            Input::Cancel => Ok(Step::Cancel),
            _ => Ok(Step::Continue),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn a_located_drawing_maps_points_both_ways_and_undo_takes_the_location_away() {
        let mut s = Session::new();
        assert!(s.execute("geomarkposition", &json!({ "at": [0, 0] })).is_err(), "needs a location first");
        s.execute("geographiclocation", &json!({ "latitude": 13.75, "longitude": 100.5, "point": [1000, 2000], "unit": 1.0 })).unwrap();
        // 100 units east of the reference is east of its longitude and on (about) its latitude.
        let r = s.execute("geomarkposition", &json!({ "at": [1100, 2000], "mark": false })).unwrap();
        assert!(r["longitude"].as_f64().unwrap() > 100.5);
        assert!((r["latitude"].as_f64().unwrap() - 13.75).abs() < 1e-3);
        // Marking that latitude/longitude lands back on the picked point.
        let m = s.execute("geomarklatlong", &json!({ "latitude": r["latitude"], "longitude": r["longitude"], "label": false })).unwrap();
        let at = &m["at"];
        assert!((at[0].as_f64().unwrap() - 1100.0).abs() < 1e-3 && (at[1].as_f64().unwrap() - 2000.0).abs() < 1e-3, "{at}");
        // Undo takes the mark away, then the location.
        s.execute("u", &json!({})).unwrap();
        s.execute("u", &json!({})).unwrap();
        assert!(s.doc().unwrap().geo.is_none());
    }

    #[test]
    fn a_bad_location_is_refused_and_leaves_the_drawing_alone() {
        let mut s = Session::new();
        assert!(s.execute("geographiclocation", &json!({ "latitude": 95, "longitude": 100 })).is_err());
        assert!(s.execute("geographiclocation", &json!({ "latitude": 13, "longitude": 100, "zone": 61 })).is_err());
        assert!(s.doc().unwrap().geo.is_none());
    }
}
