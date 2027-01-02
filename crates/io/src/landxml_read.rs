//! LandXML → Drawing: the TIN surfaces that civil and mining tools exchange.
//!
//! Each `<Surface>` whose definition is a TIN becomes one polyface mesh on a layer named after
//! the surface, in the file's coordinates: a point `<P>` is written northing, easting,
//! elevation, so it becomes X = easting, Y = northing, Z = elevation. Faces `<F>` name points
//! by their `id`; a face marked invisible (`i="1"`, a hole or the outside of a boundary) is
//! left out, as the surface shows it. The linear unit of `<Units>` sets the drawing units.
//!
//! Not read (each is named in a read note, so nothing is left out silently): grid surfaces,
//! and what lies outside `<Surfaces>` (alignments, COGO points, parcels, pipe networks and the
//! like). A surface's source data (breaklines, boundaries, contours) is not read either, and is
//! named too: its faces already follow it.

use std::collections::{BTreeSet, HashMap};

use cadcraft_doc::{Common, Drawing, EntityKind, Layer, PolyfaceMesh, Space, is_xml, read_control::ReadControl};
use cadcraft_geom::Vec3;
use craft_xml::{Event, Limits, Options};

use crate::{IoError, Result};

/// Largest LandXML file read: as large as OPEN and IMPORT read any file. Surfaces of whole mines or
/// road corridors run to hundreds of megabytes, larger than craft-xml's default.
const MAX_INPUT: usize = 512 << 20;
/// How many XML events are read between two checks for a cancel.
const CANCEL_EVERY: usize = 4096;
/// Points over all surfaces (24 bytes each kept), and point ids in one surface ([`Ids`]).
const MAX_POINTS: usize = 12_000_000;
/// Faces over all surfaces (16 bytes each kept, see [`Surface::faces`]).
const MAX_FACES: usize = 24_000_000;
/// Bytes of text inside one `<P>` or `<F>`: three or four numbers and their spacing.
const MAX_ITEM_TEXT: usize = 256;

/// Whether `bytes` are a LandXML document: the root element is `LandXML`, whatever comes before
/// it (an XML declaration, comments, a document type declaration) and however long that is.
pub fn is_landxml(bytes: &[u8]) -> bool {
    if bytes.len() > MAX_INPUT || !is_xml(bytes) {
        return false;
    }
    let text = craft_xml::to_utf8(bytes);
    let mut events = Options::local().events(&text);
    while let Ok(Some(e)) = events.next() {
        if let Event::Start { name, .. } = e {
            return name == "LandXML";
        }
    }
    false
}

/// Read a LandXML document's TIN surfaces. Once `control` is cancelled it stops at its next check
/// with [`IoError::Cancelled`].
pub fn read(bytes: &[u8], control: &ReadControl) -> Result<Drawing> {
    if bytes.len() > MAX_INPUT {
        return Err(IoError::Format(format!("LandXML: the file is larger than {} MB", MAX_INPUT >> 20)));
    }
    // A file cut short leaves elements open: an error, not a drawing with a part missing.
    let opts = Options { limits: Limits { max_input: MAX_INPUT, ..Limits::DEFAULT }, strict_end_tags: true, ..Options::local() };
    let text = craft_xml::to_utf8(bytes);
    let mut events = opts.events(&text);
    let mut r = Reader::default();
    let mut read = 0usize;
    while let Some(e) = events.next().map_err(|e| IoError::Format(format!("LandXML: {e}")))? {
        if read.is_multiple_of(CANCEL_EVERY) && control.cancelled() {
            return Err(IoError::Cancelled);
        }
        read += 1;
        r.event(e)?;
    }
    r.finish()
}

/// The point ids of one surface, each numbered in the order it is first seen, in a point or in a
/// face. Ids are nearly always whole numbers, which are kept as such rather than as text.
#[derive(Default)]
struct Ids {
    numbers: HashMap<u32, i32>,
    /// Ids that are not a plain whole number: `007` is not the point `7`.
    texts: HashMap<String, i32>,
    /// For each id, the 1-based place of its point in [`Surface::points`]; 0 until there is one.
    places: Vec<i32>,
}

impl Ids {
    /// The number of `id`, as an index into `places`.
    fn number(&mut self, id: &str) -> Result<i32> {
        let plain = id.bytes().all(|b| b.is_ascii_digit()) && (id == "0" || !id.starts_with('0'));
        let whole = id.parse::<u32>().ok().filter(|_| plain);
        let known = match whole {
            Some(n) => self.numbers.get(&n),
            None => self.texts.get(id),
        };
        if let Some(&number) = known {
            return Ok(number);
        }
        let number = i32::try_from(self.places.len()).ok().filter(|_| self.places.len() < MAX_POINTS);
        let Some(number) = number else {
            return Err(IoError::Format(format!("LandXML: more than {MAX_POINTS} point ids in one surface")));
        };
        match whole {
            Some(n) => self.numbers.insert(n, number),
            None => self.texts.insert(id.to_string(), number),
        };
        self.places.push(0);
        Ok(number)
    }

    fn place(&self, number: i32) -> Option<i32> {
        usize::try_from(number).ok().and_then(|n| self.places.get(n)).copied().filter(|at| *at > 0)
    }
}

/// A surface being read.
#[derive(Default)]
struct Surface {
    name: String,
    /// The definition is not a TIN (a grid): its points and faces are not read.
    skipped: bool,
    points: Vec<Vec3>,
    ids: Ids,
    /// Faces as the numbers ([`Ids`]) of the points they name, -1 for no fourth point; resolved to
    /// places when the surface ends, as a file may list them before the points.
    faces: Vec<[i32; 4]>,
}

#[derive(Default)]
struct Reader {
    /// Local names of the open elements, root first.
    path: Vec<String>,
    root_seen: bool,
    drawing: Option<Drawing>,
    surface: Option<Surface>,
    /// The `id` of the open `<P>`, or the `i` flag of the open `<F>`, and the text read inside.
    /// The point or face being read and its text; `None` once the text outgrew [`MAX_ITEM_TEXT`].
    item: Option<(Item, Option<String>)>,
    points: usize,
    faces: usize,
    surfaces_read: usize,
    /// Units from `<Units>`: (INSUNITS, MEASUREMENT).
    units: Option<(i64, i64)>,
    /// The `linearUnit` given, when it isn't one CADCraft knows (`Some("")` when missing).
    unknown_unit: Option<String>,
    /// Whether the file has a `<Units>` element.
    units_seen: bool,
    grid_surfaces: usize,
    empty_surfaces: usize,
    bad_points: usize,
    bad_faces: usize,
    /// What surfaces were made from (`<Breaklines>`, `<Boundaries>`…), which isn't read.
    source_data: BTreeSet<String>,
    /// Top-level elements other than surfaces and the file's own description.
    left_out: BTreeSet<String>,
}

enum Item {
    Point(Option<String>),
    Face { hidden: bool },
}

impl Reader {
    fn event(&mut self, e: Event) -> Result<()> {
        match e {
            Event::Start { name, attrs } => self.start(name, &attrs),
            Event::End { .. } => self.end(),
            Event::Text(t) | Event::CData(t) => {
                // Text can come in several pieces: one that doesn't fit makes the whole item
                // invalid, rather than a value with a piece missing.
                if let Some((_, text)) = &mut self.item {
                    match text {
                        Some(buf) if buf.len() + t.len() <= MAX_ITEM_TEXT => buf.push_str(&t),
                        _ => *text = None,
                    }
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn start(&mut self, name: String, attrs: &[(String, String)]) -> Result<()> {
        let attr = |k: &str| attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        if self.path.is_empty() {
            if self.root_seen || name != "LandXML" {
                return Err(IoError::Format("this XML file is not LandXML".into()));
            }
            self.root_seen = true;
        }
        match (self.path.len(), name.as_str()) {
            (1, "Units") => self.units_seen = true,
            (1, "Surfaces" | "Project" | "Application" | "CoordinateSystem" | "FeatureDictionary") => {}
            (1, other) => {
                self.left_out.insert(other.to_string());
            }
            (2, "Metric" | "Imperial") if self.parent() == Some("Units") => {
                let unit = attr("linearUnit").unwrap_or_default().trim();
                self.units = units(unit);
                self.unknown_unit = self.units.is_none().then(|| unit.chars().take(40).collect());
            }
            (2, "Surface") if self.parent() == Some("Surfaces") => {
                let name = attr("name")
                    .map(str::trim)
                    .filter(|n| !n.is_empty())
                    .map_or_else(|| format!("Surface {}", self.surfaces_read + 1), str::to_string);
                self.surface = Some(Surface { name, ..Surface::default() });
            }
            (3, "Definition") if self.parent() == Some("Surface") => {
                if let Some(s) = &mut self.surface
                    && !attr("surfType").is_none_or(|t| t.eq_ignore_ascii_case("TIN"))
                {
                    s.skipped = true;
                }
            }
            (4, other) if self.parent() == Some("SourceData") && self.surface.is_some() => {
                self.source_data.insert(other.to_string());
            }
            (5, "P") if self.parent() == Some("Pnts") && self.reading_tin() => {
                self.item = Some((Item::Point(attr("id").map(|s| s.trim().to_string())), Some(String::new())));
            }
            (5, "F") if self.parent() == Some("Faces") && self.reading_tin() => {
                self.item = Some((Item::Face { hidden: attr("i").is_some_and(|i| i.trim() == "1") }, Some(String::new())));
            }
            _ => {}
        }
        self.path.push(name);
        Ok(())
    }

    fn end(&mut self) -> Result<()> {
        let Some(name) = self.path.pop() else { return Ok(()) };
        match name.as_str() {
            "P" | "F" => {
                if let Some((item, text)) = self.item.take() {
                    self.item_done(item, text.as_deref())?;
                }
            }
            "Surface" if self.path.len() == 2 => {
                if let Some(s) = self.surface.take() {
                    self.surface_done(s)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn parent(&self) -> Option<&str> {
        self.path.last().map(String::as_str)
    }

    fn reading_tin(&self) -> bool {
        self.surface.as_ref().is_some_and(|s| !s.skipped)
    }

    fn item_done(&mut self, item: Item, text: Option<&str>) -> Result<()> {
        let Some(s) = &mut self.surface else { return Ok(()) };
        let Some(text) = text else {
            match item {
                Item::Point(_) => self.bad_points += 1,
                Item::Face { hidden: true } => {}
                Item::Face { hidden: false } => self.bad_faces += 1,
            }
            return Ok(());
        };
        match item {
            Item::Point(id) => {
                // A surface point is northing, easting and elevation: anything else is invalid,
                // rather than a point at elevation 0.
                let nums: Option<Vec<f64>> = text.split_whitespace().map(|n| n.parse().ok()).collect();
                let (north, east, z) = match nums.as_deref() {
                    Some([n, e, z]) => (*n, *e, *z),
                    _ => (f64::NAN, 0.0, 0.0),
                };
                // Faces name points by id, so a point without one can't be used.
                let Some(id) = id.filter(|id| !id.is_empty()) else {
                    self.bad_points += 1;
                    return Ok(());
                };
                if !(north.is_finite() && east.is_finite() && z.is_finite()) {
                    self.bad_points += 1;
                    return Ok(());
                }
                let number = s.ids.number(&id)?;
                if s.ids.place(number).is_some() {
                    self.bad_points += 1;
                    return Ok(());
                }
                self.points += 1;
                if self.points > MAX_POINTS {
                    return Err(IoError::Format(format!("LandXML: more than {MAX_POINTS} surface points")));
                }
                s.points.push(Vec3::new(east, north, z));
                let at = i32::try_from(s.points.len()).map_err(|_| IoError::Format("LandXML: too many points in one surface".into()))?;
                if let Some(place) = usize::try_from(number).ok().and_then(|n| s.ids.places.get_mut(n)) {
                    *place = at;
                }
            }
            Item::Face { hidden: true } => {}
            Item::Face { hidden: false } => {
                // Three or four different points: a face that repeats one has no area.
                let ids: Vec<&str> = text.split_whitespace().collect();
                let repeated = ids.iter().enumerate().any(|(i, id)| ids.iter().take(i).any(|other| other == id));
                if !(3..=4).contains(&ids.len()) || repeated {
                    self.bad_faces += 1;
                    return Ok(());
                }
                self.faces += 1;
                if self.faces > MAX_FACES {
                    return Err(IoError::Format(format!("LandXML: more than {MAX_FACES} surface faces")));
                }
                let mut face = [-1; 4];
                for (slot, id) in face.iter_mut().zip(ids) {
                    *slot = s.ids.number(id)?;
                }
                s.faces.push(face);
            }
        }
        Ok(())
    }

    fn surface_done(&mut self, mut s: Surface) -> Result<()> {
        self.surfaces_read += 1;
        if s.skipped {
            self.grid_surfaces += 1;
            return Ok(());
        }
        // In place: a second list of the faces would double what they take.
        let mut faces = std::mem::take(&mut s.faces);
        let named = faces.len();
        faces.retain_mut(|face| {
            face.iter_mut().all(|slot| {
                let place = if *slot < 0 { Some(0) } else { s.ids.place(*slot) };
                *slot = place.unwrap_or(0);
                place.is_some()
            })
        });
        self.bad_faces += named - faces.len();
        if faces.is_empty() {
            self.empty_surfaces += 1;
            return Ok(());
        }
        let d = self.drawing.get_or_insert_with(Drawing::new_metric);
        let layer = layer_name(d, &s.name);
        d.layers.push(Layer { name: layer.clone(), ..Layer::default() });
        let mesh = PolyfaceMesh { vertices: s.points, faces };
        d.add(&Space::Model, Common { layer, ..Common::default() }, EntityKind::PolyfaceMesh(mesh))
            .map_err(|e| IoError::Format(format!("LandXML: {e}")))?;
        Ok(())
    }

    fn finish(self) -> Result<Drawing> {
        if !self.root_seen {
            return Err(IoError::Format("this XML file is not LandXML".into()));
        }
        let Some(mut d) = self.drawing else {
            let why = match (self.grid_surfaces, self.surfaces_read) {
                (g, _) if g > 0 => "its surfaces are grids, which CADCraft doesn't read yet",
                (_, 0) => "it holds no surface",
                _ => "its surfaces have no faces",
            };
            return Err(IoError::Format(format!("LandXML: nothing to draw: {why}")));
        };
        if let Some((insunits, measurement)) = self.units {
            d.header.set_i64("INSUNITS", insunits);
            d.header.set_i64("MEASUREMENT", measurement);
        }
        let mut notes = Vec::new();
        match self.unknown_unit.as_deref() {
            Some("") => notes.push("LandXML: `<Units>` gives no linear unit, so the drawing keeps its default units".to_string()),
            Some(u) => notes.push(format!("LandXML: linear unit `{u}` isn't known, so the drawing keeps its default units")),
            None if self.units.is_none() && self.units_seen => {
                notes.push("LandXML: `<Units>` gives no linear unit, so the drawing keeps its default units".to_string())
            }
            None if self.units.is_none() => notes.push("LandXML: the file has no `<Units>`, so the drawing keeps its default units".to_string()),
            None => {}
        }
        let mut not_read: Vec<String> = Vec::new();
        if self.grid_surfaces > 0 {
            not_read.push(count(self.grid_surfaces, "grid surface", "grid surfaces"));
        }
        not_read.extend(self.left_out.iter().map(|n| format!("`<{n}>`")));
        if !not_read.is_empty() {
            notes.push(format!("LandXML: CADCraft reads TIN surfaces only, so these were left out: {}", not_read.join(", ")));
        }
        if !self.source_data.is_empty() {
            let names: Vec<String> = self.source_data.iter().map(|n| format!("`<{n}>`")).collect();
            notes.push(format!("LandXML: the data surfaces were made from was left out (their faces already follow it): {}", names.join(", ")));
        }
        if self.empty_surfaces > 0 {
            notes.push(format!("LandXML: {} had no faces to draw", count(self.empty_surfaces, "surface", "surfaces")));
        }
        if self.bad_points + self.bad_faces > 0 {
            notes.push(format!(
                "LandXML: left out as invalid: {} and {} (unreadable numbers, points without an id or with a repeated one, or faces repeating a point or naming one that isn't there)",
                count(self.bad_points, "point", "points"),
                count(self.bad_faces, "face", "faces")
            ));
        }
        d.read_notes.extend(notes);
        Ok(d)
    }
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// INSUNITS and MEASUREMENT for a LandXML `linearUnit`.
fn units(unit: &str) -> Option<(i64, i64)> {
    Some(match unit {
        "millimeter" => (4, 1),
        "centimeter" => (5, 1),
        "meter" => (6, 1),
        "kilometer" => (7, 1),
        "foot" | "USSurveyFoot" => (if unit == "foot" { 2 } else { 21 }, 0),
        "inch" => (1, 0),
        "mile" => (3, 0),
        _ => return None,
    })
}

/// A layer name for a surface: its name without the characters layer names can't hold, made
/// unique among the drawing's layers.
fn layer_name(d: &Drawing, surface: &str) -> String {
    const BAD: &[char] = &['<', '>', '/', '\\', '"', ':', ';', '?', '*', '|', ',', '=', '`'];
    let base: String = surface.chars().map(|c| if BAD.contains(&c) || c.is_control() { '_' } else { c }).take(240).collect();
    let base = if base.trim().is_empty() { "Surface".to_string() } else { base };
    let mut name = base.clone();
    let mut n = 2;
    while d.layers.by_name(&name).is_some() {
        name = format!("{base} ({n})");
        n += 1;
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cancelled_read_stops_with_cancelled() {
        let text = b"<LandXML><Surfaces><Surface><Definition><Pnts/></Definition></Surface></Surfaces></LandXML>";
        let control = ReadControl::new();
        assert!(!matches!(read(text, &control), Err(IoError::Cancelled)));
        control.cancel();
        assert!(matches!(read(text, &control), Err(IoError::Cancelled)));
    }
}
