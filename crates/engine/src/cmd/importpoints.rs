//! Import Points: import point coordinates, labels and codes from text, CSV, XYZ or SDR files.

use cadcraft_color::Color;
use cadcraft_doc::{EntityKind, Point, Text};
use cadcraft_geom::Vec3;
use serde_json::{Value, json};

use super::{CommandSpec, bad, bool_or, f64_or, str_param};
use crate::{Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("importpoints", "Import Points...", run_importpoints)
            .menu(&["Insert", "Import Points..."])
            .alias(&["pointsimport", "импортточек", "импорт_точек"])
            .params("{path? | text?: string, delimiter?: \",\" | \"\\t\" | \";\" | \" \" | \"custom\", custom_delimiter?: string, skip_lines?: 0.., coord_nez?: bool, columns?: [\"x\"|\"y\"|\"z\"|\"name\"|\"code\"|\"ignore\"], point_entity_type?: \"point\"|\"circle\"|\"block\"|\"polyline\"|\"3dpolyline\", point_style?: {enabled, layer, color}, name_style?: {enabled, layer, color, offset_x, offset_y}, elev_style?: {enabled, layer, color, offset_x, offset_y}, code_style?: {enabled, layer, color, offset_x, offset_y}, text_height?: f64, z_precision?: 0..6} → {imported, points_created, labels_created, handles, message}"),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ColumnRole {
    Ignore,
    X,
    Y,
    Z,
    Name,
    Code,
}

impl ColumnRole {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "x" | "easting" | "восток" => ColumnRole::X,
            "y" | "northing" | "север" => ColumnRole::Y,
            "z" | "elevation" | "высота" | "отметка" => ColumnRole::Z,
            "name" | "label" | "id" | "number" | "имя" | "номер" => ColumnRole::Name,
            "code" | "desc" | "description" | "код" | "описание" => ColumnRole::Code,
            _ => ColumnRole::Ignore,
        }
    }
}

pub fn parse_delimiter(delim: &str, custom: Option<&str>) -> String {
    if delim == "\t" {
        return "\t".to_string();
    }
    if delim == " " {
        return " ".to_string();
    }
    match delim.trim().to_ascii_lowercase().as_str() {
        "tab" | "\\t" | "\t" => "\t".to_string(),
        "semicolon" | ";" => ";".to_string(),
        "space" | " " => " ".to_string(),
        "dot" | "." => ".".to_string(),
        "custom" => custom.unwrap_or(",").to_string(),
        "comma" | "," | "" => ",".to_string(),
        other => other.to_string(),
    }
}

pub fn parse_column_roles(val: Option<&Value>) -> Vec<ColumnRole> {
    let mut roles = Vec::new();
    if let Some(arr) = val.and_then(Value::as_array) {
        for v in arr {
            if let Some(s) = v.as_str() {
                roles.push(ColumnRole::parse(s));
            } else {
                roles.push(ColumnRole::Ignore);
            }
        }
    }
    roles
}

pub fn decode_cp1251(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len());
    for &b in bytes {
        if b < 0x80 {
            s.push(b as char);
        } else {
            let ch = match b {
                0x80 => 'Ђ',
                0x81 => 'Ѓ',
                0x82 => '‚',
                0x83 => 'ѓ',
                0x84 => '„',
                0x85 => '…',
                0x86 => '†',
                0x87 => '‡',
                0x88 => '€',
                0x89 => '‰',
                0x8A => 'Љ',
                0x8B => '‹',
                0x8C => 'Њ',
                0x8D => 'Ќ',
                0x8E => 'Ћ',
                0x8F => 'Џ',
                0x90 => 'ђ',
                0x91 => '‘',
                0x92 => '’',
                0x93 => '“',
                0x94 => '”',
                0x95 => '•',
                0x96 => '–',
                0x97 => '—',
                0x98 => '™',
                0x99 => 'љ',
                0x9A => 'њ',
                0x9B => 'ќ',
                0x9C => 'ќ',
                0x9D => 'ћ',
                0x9E => 'џ',
                0x9F => 'џ',
                0xA0 => '\u{00A0}',
                0xA1 => 'Ў',
                0xA2 => 'ў',
                0xA3 => 'Ј',
                0xA4 => '¤',
                0xA5 => 'Ґ',
                0xA6 => '¦',
                0xA7 => '§',
                0xA8 => 'Ё',
                0xA9 => '©',
                0xAA => 'Є',
                0xAB => '«',
                0xAC => '¬',
                0xAD => '\u{00AD}',
                0xAE => '®',
                0xAF => 'Ї',
                0xB0 => '°',
                0xB1 => '±',
                0xB2 => 'І',
                0xB3 => 'і',
                0xB4 => 'ґ',
                0xB5 => 'µ',
                0xB6 => '¶',
                0xB7 => '·',
                0xB8 => 'ё',
                0xB9 => '№',
                0xBA => 'є',
                0xBB => '»',
                0xBC => 'ј',
                0xBD => 'Ѕ',
                0xBE => 'ѕ',
                0xBF => 'ї',
                0xC0..=0xFF => char::from_u32(0x0410 + (b - 0xC0) as u32).unwrap_or('?'),
                _ => '?',
            };
            s.push(ch);
        }
    }
    s
}

pub fn read_file_text(path: &str) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let slice = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) { &bytes[3..] } else { &bytes[..] };
    if let Ok(s) = std::str::from_utf8(slice) {
        return Some(s.to_string());
    }
    Some(decode_cp1251(slice))
}

pub fn parse_f64(token: &str) -> Option<f64> {
    let s = token.trim_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}');
    if s.is_empty() {
        return None;
    }
    if let Ok(v) = s.parse::<f64>() {
        if v.is_finite() {
            return Some(v);
        }
    }
    if s.contains(',') && !s.contains('.') {
        let replaced = s.replace(',', ".");
        if let Ok(v) = replaced.parse::<f64>() {
            if v.is_finite() {
                return Some(v);
            }
        }
    }
    None
}

pub fn split_line<'a>(line: &'a str, delimiter: &str) -> Vec<&'a str> {
    let raw_parts: Vec<&str> = if delimiter == " " { line.split_whitespace().collect() } else { line.split(delimiter).map(str::trim).collect() };

    if raw_parts.len() > 1 {
        return raw_parts;
    }

    if line.contains('\t') {
        line.split('\t').map(str::trim).collect()
    } else if line.contains(';') {
        line.split(';').map(str::trim).collect()
    } else if line.contains(',') {
        line.split(',').map(str::trim).collect()
    } else {
        line.split_whitespace().collect()
    }
}

struct StyleParams {
    enabled: bool,
    layer: String,
    color: Color,
    offset_x: f64,
    offset_y: f64,
}

fn parse_style(p: &Value, key: &str, def_layer: &str, def_color: &str, def_ox: f64, def_oy: f64) -> StyleParams {
    if let Some(obj) = p.get(key) {
        let enabled = bool_or(obj, "enabled", true);
        let layer = str_param(obj, "layer").unwrap_or(def_layer).to_string();
        let color_str = str_param(obj, "color").unwrap_or(def_color);
        let color = Color::parse(color_str).unwrap_or(Color::ByLayer);
        let offset_x = f64_or(obj, "offset_x", def_ox);
        let offset_y = f64_or(obj, "offset_y", def_oy);
        StyleParams { enabled, layer, color, offset_x, offset_y }
    } else {
        StyleParams {
            enabled: true,
            layer: def_layer.to_string(),
            color: Color::parse(def_color).unwrap_or(Color::ByLayer),
            offset_x: def_ox,
            offset_y: def_oy,
        }
    }
}

pub fn is_sdr_file(text: &str, path: &str) -> bool {
    if path.to_ascii_lowercase().ends_with(".sdr") {
        return true;
    }
    for line in text.lines().take(15) {
        let l = line.trim();
        if l.starts_with("00NM")
            || l.starts_with("08TP")
            || l.starts_with("02TP")
            || l.starts_with("08MC")
            || l.starts_with("02MC")
            || l.starts_with("08ST")
            || l.starts_with("02ST")
            || l.starts_with("08KI")
            || l.starts_with("02KI")
            || l.starts_with("08PO")
            || l.starts_with("02PO")
            || l.starts_with("08CP")
            || l.starts_with("02CP")
        {
            return true;
        }
    }
    false
}

pub fn parse_sdr_line(line: &str) -> Option<(String, f64, f64, f64, String)> {
    let l = line.trim_matches(|c: char| c.is_whitespace() || c == '\0' || c == '\u{FEFF}');
    if l.len() < 4 {
        return None;
    }

    let rec_type = l.get(..4)?;
    if matches!(rec_type, "08TP" | "08KI" | "08MC" | "08PO" | "08ST" | "08CP") {
        if l.len() >= 36 {
            let pt_id = l.get(4..20.min(l.len())).unwrap_or("").trim().to_string();
            let north_str = l.get(20..36.min(l.len())).unwrap_or("").trim();
            let east_str = if l.len() >= 37 { l.get(36..52.min(l.len())).unwrap_or("").trim() } else { "" };
            let elev_str = if l.len() >= 53 { l.get(52..68.min(l.len())).unwrap_or("").trim() } else { "" };
            let code_str = if l.len() >= 69 { l.get(68..84.min(l.len())).unwrap_or("").trim() } else { "" };

            if let (Some(n), Some(e)) = (parse_f64(north_str), parse_f64(east_str)) {
                let z = parse_f64(elev_str).unwrap_or(0.0);
                return Some((pt_id, n, e, z, code_str.to_string()));
            }
        }
        // Fallback for space/tab delimited SDR33 lines
        let rest = l[4..].trim();
        let parts: Vec<&str> = rest.split_whitespace().collect();
        if parts.len() >= 3 {
            let pt_id = parts[0].to_string();
            if let (Some(n), Some(e)) = (parse_f64(parts[1]), parse_f64(parts[2])) {
                let z = parts.get(3).and_then(|s| parse_f64(s)).unwrap_or(0.0);
                let code = parts.get(4).unwrap_or(&"").to_string();
                return Some((pt_id, n, e, z, code));
            }
        }
    } else if matches!(rec_type, "02TP" | "02KI" | "02MC" | "02PO" | "02ST" | "02CP") {
        if l.len() >= 28 {
            let pt_id = l.get(4..8.min(l.len())).unwrap_or("").trim().to_string();
            let north_str = l.get(8..18.min(l.len())).unwrap_or("").trim();
            let east_str = if l.len() >= 19 { l.get(18..28.min(l.len())).unwrap_or("").trim() } else { "" };
            let elev_str = if l.len() >= 29 { l.get(28..38.min(l.len())).unwrap_or("").trim() } else { "" };
            let code_str = if l.len() >= 39 { l.get(38..54.min(l.len())).unwrap_or("").trim() } else { "" };

            if let (Some(n), Some(e)) = (parse_f64(north_str), parse_f64(east_str)) {
                let z = parse_f64(elev_str).unwrap_or(0.0);
                return Some((pt_id, n, e, z, code_str.to_string()));
            }
        }
        // Fallback for space/tab delimited SDR20 lines
        let rest = l[4..].trim();
        let parts: Vec<&str> = rest.split_whitespace().collect();
        if parts.len() >= 3 {
            let pt_id = parts[0].to_string();
            if let (Some(n), Some(e)) = (parse_f64(parts[1]), parse_f64(parts[2])) {
                let z = parts.get(3).and_then(|s| parse_f64(s)).unwrap_or(0.0);
                let code = parts.get(4).unwrap_or(&"").to_string();
                return Some((pt_id, n, e, z, code));
            }
        }
    }
    None
}

pub fn run_importpoints(s: &mut Session, p: &Value) -> Result<Value> {
    let raw_text = if let Some(t) = str_param(p, "text").filter(|t| !t.trim().is_empty()) {
        t.to_string()
    } else if let Some(path) = str_param(p, "path") {
        #[cfg(not(target_arch = "wasm32"))]
        {
            read_file_text(path).ok_or_else(|| bad("importpoints", format!("cannot read file `{path}`")))?
        }
        #[cfg(target_arch = "wasm32")]
        {
            return Err(bad("importpoints", "file path reading is not supported on wasm; pass `text` instead"));
        }
    } else {
        return Err(bad("importpoints", "`path` or `text` parameter is required"));
    };

    let delim_param = str_param(p, "delimiter").unwrap_or("comma");
    let custom_delim = str_param(p, "custom_delimiter");
    let delimiter = parse_delimiter(delim_param, custom_delim);

    let skip_lines = p.get("skip_lines").and_then(Value::as_u64).unwrap_or(0) as usize;
    let coord_nez = bool_or(p, "coord_nez", false);
    let roles = parse_column_roles(p.get("columns"));

    let point_entity_type = str_param(p, "point_entity_type").unwrap_or("point").to_lowercase();
    if point_entity_type == "block" {
        return Err(bad("importpoints", "block point type requires a defined `Point` block"));
    }

    let def_layer = str_param(p, "layer").unwrap_or("0");
    let def_color = str_param(p, "color").unwrap_or("ByLayer");
    let def_create_pts = bool_or(p, "create_points", true);
    let def_create_lbls = bool_or(p, "create_labels", true);

    let text_height = f64_or(p, "text_height", 0.25).max(0.01);
    let text_offset_enabled = bool_or(p, "text_offset_enabled", true);

    let def_name_ox = if text_offset_enabled { text_height * 0.5 } else { 0.0 };
    let def_name_oy = if text_offset_enabled { text_height * 0.5 } else { 0.0 };
    let def_elev_ox = if text_offset_enabled { text_height * 0.5 } else { 0.0 };
    let def_elev_oy = if text_offset_enabled { -text_height * 0.8 } else { 0.0 };
    let def_code_ox = if text_offset_enabled { text_height * 0.5 } else { 0.0 };
    let def_code_oy = if text_offset_enabled { -text_height * 2.0 } else { 0.0 };

    let point_style = parse_style(p, "point_style", "Точки", def_color, 0.0, 0.0);
    let name_style = parse_style(p, "name_style", "Имя", def_color, def_name_ox, def_name_oy);
    let elev_style = parse_style(p, "elev_style", "Отметка", "blue", def_elev_ox, def_elev_oy);
    let code_style = parse_style(p, "code_style", "Описание", "red", def_code_ox, def_code_oy);

    let pt_enabled = if p.get("point_style").is_some() { point_style.enabled } else { def_create_pts };
    let pt_layer = if p.get("point_style").is_some() { point_style.layer } else { def_layer.to_string() };

    let z_precision = p.get("z_precision").and_then(Value::as_u64).unwrap_or(3).min(8) as usize;

    let doc = s.doc_mut()?;
    doc.ensure_layer(&pt_layer);
    if name_style.enabled {
        doc.ensure_layer(&name_style.layer);
    }
    if elev_style.enabled {
        doc.ensure_layer(&elev_style.layer);
    }
    if code_style.enabled {
        doc.ensure_layer(&code_style.layer);
    }

    let mut imported = 0;
    let mut points_created = 0;
    let mut labels_created = 0;
    let mut handles = Vec::new();
    let mut all_coords: Vec<Vec3> = Vec::new();

    let lines: Vec<&str> = raw_text.lines().skip(skip_lines).collect();
    let is_sdr = is_sdr_file(&raw_text, str_param(p, "path").unwrap_or(""));

    for line in lines {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }

        let mut x_val: Option<f64> = None;
        let mut y_val: Option<f64> = None;
        let mut z_val: Option<f64> = None;
        let mut name_val: Option<String> = None;
        let mut code_val: Option<String> = None;

        let tokens: Vec<String> = if is_sdr {
            let Some((pt_id, n_sdr, e_sdr, z_val_sdr, code_sdr)) = parse_sdr_line(line) else {
                continue; // Strictly skip non-coordinate SDR lines (observations 09F1, headers 00NM, etc.)
            };
            vec![pt_id, n_sdr.to_string(), e_sdr.to_string(), z_val_sdr.to_string(), code_sdr]
        } else {
            let parts = split_line(line, &delimiter);
            if parts.is_empty() {
                continue;
            }
            parts.into_iter().map(String::from).collect()
        };

        let default_roles = if roles.is_empty() {
            if tokens.len() >= 5 {
                vec![ColumnRole::Name, ColumnRole::X, ColumnRole::Y, ColumnRole::Z, ColumnRole::Code]
            } else if tokens.len() >= 4 {
                vec![ColumnRole::Name, ColumnRole::X, ColumnRole::Y, ColumnRole::Z]
            } else if tokens.len() == 3 {
                vec![ColumnRole::X, ColumnRole::Y, ColumnRole::Z]
            } else {
                vec![ColumnRole::X, ColumnRole::Y]
            }
        } else {
            roles.clone()
        };

        for (idx, token) in tokens.iter().enumerate() {
            let role = default_roles.get(idx).copied().unwrap_or(ColumnRole::Ignore);
            match role {
                ColumnRole::X => {
                    if let Some(v) = parse_f64(token) {
                        x_val = Some(v);
                    }
                }
                ColumnRole::Y => {
                    if let Some(v) = parse_f64(token) {
                        y_val = Some(v);
                    }
                }
                ColumnRole::Z => {
                    if let Some(v) = parse_f64(token) {
                        z_val = Some(v);
                    }
                }
                ColumnRole::Name => {
                    let clean = token.trim_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}');
                    if !clean.is_empty() {
                        name_val = Some(clean.to_string());
                    }
                }
                ColumnRole::Code => {
                    let clean = token.trim_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}');
                    if !clean.is_empty() {
                        code_val = Some(clean.to_string());
                    }
                }
                ColumnRole::Ignore => {}
            }
        }

        let (Some(raw_1), Some(raw_2)) = (x_val, y_val) else {
            continue;
        };
        let (x, y) = if coord_nez { (raw_2, raw_1) } else { (raw_1, raw_2) };
        let z = z_val.unwrap_or(0.0);

        imported += 1;
        let pt_v3 = Vec3::new(x, y, z);
        all_coords.push(pt_v3);

        if pt_enabled {
            match point_entity_type.as_str() {
                "circle" => {
                    let circle_kind = EntityKind::Circle(cadcraft_doc::Circle { center: pt_v3, radius: text_height * 0.5 });
                    let h = s.add_entity(circle_kind)?;
                    s.doc_mut()?.modify_entity(h, |e| {
                        e.common.layer = pt_layer.clone();
                        e.common.color = point_style.color;
                    })?;
                    handles.push(h.hex());
                    points_created += 1;
                }
                "block" => {
                    let ins_kind = EntityKind::Insert(cadcraft_doc::Insert {
                        block: "Point".into(),
                        insert: pt_v3,
                        scale: Vec3::new(1.0, 1.0, 1.0),
                        rotation: 0.0,
                        attribs: Vec::new(),
                        cols: 1,
                        rows: 1,
                        col_spacing: 0.0,
                        row_spacing: 0.0,
                        clip: None,
                    });
                    let h = s.add_entity(ins_kind)?;
                    s.doc_mut()?.modify_entity(h, |e| {
                        e.common.layer = pt_layer.clone();
                        e.common.color = point_style.color;
                    })?;
                    handles.push(h.hex());
                    points_created += 1;
                }
                "polyline" | "3dpolyline" => {
                    // Polylines are constructed after loop from all_coords
                }
                _ => {
                    // "point"
                    let pt_kind = EntityKind::Point(Point { p: pt_v3, angle: 0.0 });
                    let h = s.add_entity(pt_kind)?;
                    s.doc_mut()?.modify_entity(h, |e| {
                        e.common.layer = pt_layer.clone();
                        e.common.color = point_style.color;
                    })?;
                    handles.push(h.hex());
                    points_created += 1;
                }
            }
        }

        if def_create_lbls {
            if name_style.enabled
                && let Some(name) = &name_val
            {
                let txt_kind = EntityKind::Text(Text {
                    insert: Vec3::new(x + name_style.offset_x, y + name_style.offset_y, z),
                    align_pt: None,
                    height: text_height,
                    value: name.clone(),
                    rotation: 0.0,
                    width_factor: 1.0,
                    oblique: 0.0,
                    style: "Standard".into(),
                    halign: cadcraft_doc::HAlign::Left,
                    valign: cadcraft_doc::VAlign::Baseline,
                    backwards: false,
                    upside_down: false,
                });
                let h = s.add_entity(txt_kind)?;
                s.doc_mut()?.modify_entity(h, |e| {
                    e.common.layer = name_style.layer.clone();
                    e.common.color = name_style.color;
                })?;
                handles.push(h.hex());
                labels_created += 1;
            }

            if elev_style.enabled && z_val.is_some() {
                let z_str = format!("{:.precision$}", z, precision = z_precision);
                let txt_kind = EntityKind::Text(Text {
                    insert: Vec3::new(x + elev_style.offset_x, y + elev_style.offset_y, z),
                    align_pt: None,
                    height: text_height,
                    value: z_str,
                    rotation: 0.0,
                    width_factor: 1.0,
                    oblique: 0.0,
                    style: "Standard".into(),
                    halign: cadcraft_doc::HAlign::Left,
                    valign: cadcraft_doc::VAlign::Baseline,
                    backwards: false,
                    upside_down: false,
                });
                let h = s.add_entity(txt_kind)?;
                s.doc_mut()?.modify_entity(h, |e| {
                    e.common.layer = elev_style.layer.clone();
                    e.common.color = elev_style.color;
                })?;
                handles.push(h.hex());
                labels_created += 1;
            }

            if code_style.enabled
                && let Some(code) = &code_val
            {
                let txt_kind = EntityKind::Text(Text {
                    insert: Vec3::new(x + code_style.offset_x, y + code_style.offset_y, z),
                    align_pt: None,
                    height: text_height,
                    value: code.clone(),
                    rotation: 0.0,
                    width_factor: 1.0,
                    oblique: 0.0,
                    style: "Standard".into(),
                    halign: cadcraft_doc::HAlign::Left,
                    valign: cadcraft_doc::VAlign::Baseline,
                    backwards: false,
                    upside_down: false,
                });
                let h = s.add_entity(txt_kind)?;
                s.doc_mut()?.modify_entity(h, |e| {
                    e.common.layer = code_style.layer.clone();
                    e.common.color = code_style.color;
                })?;
                handles.push(h.hex());
                labels_created += 1;
            }
        }
    }

    // Connect points into a polyline if requested
    if pt_enabled && !all_coords.is_empty() {
        if point_entity_type == "polyline" {
            let vertices: Vec<cadcraft_geom::PolyVertex> =
                all_coords.iter().map(|p| cadcraft_geom::PolyVertex { p: p.xy(), bulge: 0.0, start_width: 0.0, end_width: 0.0 }).collect();
            let pl_kind = EntityKind::LwPolyline(cadcraft_doc::LwPolyline {
                vertices,
                closed: false,
                const_width: 0.0,
                elevation: all_coords.first().map(|p| p.z).unwrap_or(0.0),
                plinegen: false,
            });
            let h = s.add_entity(pl_kind)?;
            s.doc_mut()?.modify_entity(h, |e| {
                e.common.layer = pt_layer.clone();
                e.common.color = point_style.color;
            })?;
            handles.push(h.hex());
            points_created += 1;
        } else if point_entity_type == "3dpolyline" {
            let pl3d_kind = EntityKind::Polyline3d(cadcraft_doc::Polyline3d { points: all_coords, closed: false });
            let h = s.add_entity(pl3d_kind)?;
            s.doc_mut()?.modify_entity(h, |e| {
                e.common.layer = pt_layer.clone();
                e.common.color = point_style.color;
            })?;
            handles.push(h.hex());
            points_created += 1;
        }
    }

    let file_info = str_param(p, "path").unwrap_or("text input");
    let msg = format!("{imported} point(s) imported from {file_info} ({points_created} points, {labels_created} labels created)");
    s.echo(msg.clone());

    Ok(json!({
        "imported": imported,
        "points_created": points_created,
        "labels_created": labels_created,
        "handles": handles,
        "message": msg
    }))
}
