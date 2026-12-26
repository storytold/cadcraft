//! Capture a rectangular tile from the active drawing space as reusable PAT text.
use cadcraft_doc::{Drawing, EntityKind, Space, library::PatternLine};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

use crate::cmd::{bad, point_param};
use crate::{Result, Session};

const COMMAND: &str = "hatch.capture";

pub(super) fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let corner = |key| point_param(p, key).filter(|q| q.is_finite()).ok_or_else(|| bad(COMMAND, format!("give a finite {key} point [x,y]")));
    let a = corner("first")?;
    let b = corner("second")?;
    let name = match p.get("name") {
        None => "CAPTURED_TILE",
        Some(v) => v.as_str().ok_or_else(|| bad(COMMAND, "name must be a string"))?,
    }
    .trim()
    .to_ascii_uppercase();
    if name.is_empty()
        || name.len() > 31
        || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        || cadcraft_doc::library::is_reserved_pattern_name(&name)
    {
        return Err(bad(COMMAND, "use a custom pattern name of 1 to 31 letters, digits or underscores"));
    }
    let lines = capture_lines(s.doc()?, &s.space(), a, b).map_err(|e| bad(COMMAND, e))?;
    let mut text = format!("*{name}, Custom pattern\n");
    for line in lines {
        text.push_str(&format!("{},{},{},{},{}", line.angle, line.origin.0, line.origin.1, line.delta.0, line.delta.1));
        for dash in line.dashes {
            text.push_str(&format!(",{dash}"));
        }
        text.push('\n');
    }
    Ok(json!({"pattern": name, "patternText": text}))
}

/// A PAT family repeats along an integer combination of the two tile edges.
/// The perpendicular neighbour is a second combination with determinant one.
fn captured_family(start: Vec2, end: Vec2, u: Vec2, v: Vec2, m: i32, n: i32) -> PatternLine {
    let along = u * f64::from(m) + v * f64::from(n);
    let period = along.len();
    let dir = along / period;
    // Extended Euclid: a*m + b*n = 1, so the neighbour is -b*u + a*v.
    let (mut r, mut t) = (m, n);
    let (mut a, mut b, mut c, mut d) = (1, 0, 0, 1);
    while t != 0 {
        let k = r / t;
        (r, t) = (t, r % t);
        (a, c) = (c, a - k * c);
        (b, d) = (d, b - k * d);
    }
    let neighbour = (v * f64::from(a) - u * f64::from(b)) / f64::from(r);
    let len = start.dist(end);
    PatternLine {
        origin: (start.x, start.y),
        angle: dir.y.atan2(dir.x).to_degrees(),
        delta: (neighbour.dot(dir), u.cross(v) / period),
        dashes: if len >= period { Vec::new() } else { vec![len, len - period] },
        file: None,
    }
}

fn capture_lines(d: &Drawing, space: &Space, a: Vec2, b: Vec2) -> std::result::Result<Vec<PatternLine>, &'static str> {
    let low = Vec2::new(a.x.min(b.x), a.y.min(b.y));
    let w = (a.x - b.x).abs();
    let h = (a.y - b.y).abs();
    if !w.is_finite() || !h.is_finite() || w < 1e-9 || h < 1e-9 {
        return Err("Pick two opposite corners for the tile");
    }
    let entities = || d.space(space).into_iter().flat_map(|store| store.iter()).filter(|entity| d.is_visible(entity));
    let (mut origin, mut u, mut v) = (low, Vec2::new(w, 0.), Vec2::new(0., h));
    let mut guides = Vec::new();
    for entity in entities() {
        let EntityKind::LwPolyline(p) = &entity.kind else { continue };
        if !p.closed || p.vertices.len() != 4 || p.vertices.iter().any(|q| q.bulge != 0.) {
            continue;
        }
        let mut corners = [None; 4];
        let mut order = [0usize; 4];
        for (index, vertex) in p.vertices.iter().enumerate() {
            let q = vertex.p;
            let right = q.x > low.x + w / 2.;
            let top = q.y > low.y + h / 2.;
            let target = low + Vec2::new(if right { w } else { 0. }, if top { h } else { 0. });
            if (q.x - target.x).abs() <= w * 0.002 && (q.y - target.y).abs() <= h * 0.002 {
                order[index] = usize::from(right) + 2 * usize::from(top);
                corners[order[index]] = Some(q);
            }
        }
        if let [Some(bl), Some(br), Some(tl), Some(tr)] = corners
            && order.iter().zip(order.iter().cycle().skip(1)).all(|(a, b)| (a ^ b).count_ones() == 1)
            && (bl + (br - bl) + (tl - bl)).dist(tr) < w.min(h) * 1e-8
        {
            (origin, u, v) = (bl, br - bl, tl - bl);
            guides.push(entity.handle);
        }
    }
    let area = u.cross(v);
    let coords = |p: Vec2| Vec2::new(p.cross(v) / area, u.cross(p) / area);
    let world = |p: Vec2| u * p.x + v * p.y;
    let mut families = Vec::new();
    let mut add = |a: Vec2, b: Vec2, grid: bool| -> std::result::Result<(), &'static str> {
        let (mut start, mut end) = (a - origin, b - origin);
        let (s, e) = (coords(start), coords(end));
        let inside = |q: Vec2| (-1e-8..=1.00000001).contains(&q.x) && (-1e-8..=1.00000001).contains(&q.y);
        if !inside(s) || !inside(e) || start == end {
            return Ok(());
        }
        let delta = e - s;
        // Simple LINE geometry retains its original coordinates and short dash period.
        let simple = if delta.x.abs() < 1e-14 {
            Some((0, delta.y.signum() as i32))
        } else {
            (1..=128).find_map(|m| {
                let m = m * delta.x.signum() as i32;
                let n = f64::from(m) * delta.y / delta.x;
                (n.abs() <= 128. && (n - n.round()).abs() < 1e-10).then_some((m, n.round() as i32))
            })
        };
        let (mut m, mut n) = if let Some(dir) = simple.filter(|_| !grid) {
            dir
        } else {
            // Shared vertices round identically, including on neighbouring tiles.
            let snap = |p: Vec2| Vec2::new((p.x * 2048.).round(), (p.y * 2048.).round());
            let (s, e) = (snap(s), snap(e));
            if s == e {
                return Err("A segment is too small for the tile capture precision.");
            }
            start = world(s / 2048.);
            end = world(e / 2048.);
            ((e.x - s.x) as i32, (e.y - s.y) as i32)
        };
        if m < 0 || (m == 0 && n < 0) {
            std::mem::swap(&mut start, &mut end);
            (m, n) = (-m, -n);
        }
        let (mut gcd, mut k) = (m.abs(), n.abs());
        while k != 0 {
            (gcd, k) = (k, gcd % k);
        }
        if gcd != 0 {
            families.push(captured_family(start, end, u, v, m / gcd, n / gcd));
        }
        Ok(())
    };
    for entity in entities() {
        match &entity.kind {
            EntityKind::Line(l) => add(l.a.xy(), l.b.xy(), false)?,
            EntityKind::LwPolyline(p) if !guides.contains(&entity.handle) => {
                for (i, vertex) in p.vertices.iter().enumerate() {
                    let next = p.vertices.get(i + 1).or_else(|| if p.closed { p.vertices.first() } else { None });
                    if let Some(next) = next
                        && vertex.bulge == 0.
                    {
                        add(vertex.p, next.p, true)?;
                    }
                }
            }
            _ => {}
        }
    }
    if families.is_empty() {
        return Err("No complete line segments in the selected tile.");
    }
    Ok(families)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_l_from_drawing_without_a_dialog() {
        let mut s = Session::new();
        s.execute("rectang", &json!({"p1":[30,40], "p2":[40,50]})).unwrap();
        for (a, b) in [([32, 42], [35, 42]), ([32, 42], [32, 46]), ([50, 60], [57, 60])] {
            s.execute("line", &json!({"points":[a,b]})).unwrap();
        }
        // An almost coincident hidden guide would shift the origin if it were used.
        let guide = s.execute("rectang", &json!({"p1":[30.01,40.01],"p2":[40.01,50.01]})).unwrap();
        s.execute("hideobjects", &json!({"handles":[guide["handle"]]})).unwrap();
        s.execute("layer.new", &json!({"name":"Hidden detail","current":true})).unwrap();
        s.execute("line", &json!({"points":[[33,43],[36,43]]})).unwrap();
        let detail = s.doc().unwrap().model.iter().last().unwrap().handle.hex();
        s.execute("layer.current", &json!({"name":"0"})).unwrap();
        s.execute("layoff", &json!({"handles":[detail]})).unwrap();
        let result = s.execute(COMMAND, &json!({"first":[40,50],"second":[30,40],"name":"HEADLESS_L"})).unwrap();
        let dest = s.execute("rectang", &json!({"p1":[0,0],"p2":[30,20]})).unwrap();
        let mut apply = result;
        apply["handles"] = json!([dest["handle"]]);
        s.execute("hatch", &apply).unwrap();
        let drawing = s.doc().unwrap();
        let hatch = drawing.model.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h) } else { None }).unwrap();
        assert_eq!(hatch.pattern, "HEADLESS_L");
        assert_eq!(hatch.pattern_lines.len(), 2, "frame and exterior segment excluded");
        for (angle, ink) in [(0., 3.), (90., 4.)] {
            let line = hatch.pattern_lines.iter().find(|l| (l.angle - angle).abs() < 1e-8).unwrap();
            assert_eq!(line.origin, (2., 2.));
            assert_eq!(line.dashes, vec![ink, ink - 10.]);
            assert!((line.delta.1 - 10.).abs() < 1e-8);
        }
    }
}
