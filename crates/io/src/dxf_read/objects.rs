use super::common::T;
use super::dimassoc::dimassoc;
use super::document::sortents_table;
use super::{Drawing, Entity, EntityKind, Group, Handle, HashMap, MLeaderStyle, PageSetup, Rx, Tag, Ucs, Vec2, Vec3};
use crate::dxf_ext::ByName;

/// Non-graphical objects applied once every entity is placed.
///
/// The records it keeps until then are slices of the file's tag list, which the reader holds
/// for as long as this lives, not copies of it: a file of large records would otherwise hold
/// their groups twice while it opens (#1922).
#[derive(Default)]
pub(super) struct Objects<'a> {
    /// Dictionary entry handle (upper case) → entry name.
    names: HashMap<String, String>,
    /// (dictionary handle, entry handle), both upper case, in the order the dictionaries list them.
    entry_order: Vec<(String, String)>,
    /// SCALE objects (the annotation scale list), in file order.
    scales: Vec<cadcraft_doc::AnnoScale>,
    /// XRECORD handle (upper case) → its groups.
    xrecords: HashMap<String, &'a [Tag]>,
    /// XRECORD handles in file order.
    xrecord_order: Vec<String>,
    /// TABLESTYLE objects: (handle, groups).
    table_styles: Vec<(String, &'a [Tag])>,
    /// DIMASSOC objects.
    dimassocs: Vec<&'a [Tag]>,
    /// MLEADERSTYLE objects: (handle, groups).
    mleader_styles: Vec<(String, &'a [Tag])>,
    /// GROUP objects: (handle, groups).
    groups: Vec<(String, &'a [Tag])>,
    /// Saved paper-space views of layouts: (layout name, view).
    layout_views: Vec<(String, (Vec2, f64))>,
    /// Layouts' current UCSs: (layout name, origin, X axis, Y axis, named UCS record handle).
    layout_ucss: Vec<(String, Vec3, Vec3, Vec3, Option<String>)>,
    /// SORTENTSTABLE objects: (owning block record handle, entity handle → sort handle).
    pub(super) sortents: Vec<(String, HashMap<Handle, u64>)>,
    /// WIPEOUTVARIABLES: the drawing's WIPEOUTFRAME (0 = frames hidden, 1 = shown).
    wipeout_frame: Option<i64>,
    /// DICTIONARY handle (upper case) → the handle of its owner (an MTEXT's extension dictionary).
    dict_owner: HashMap<String, String>,
}

/// The owner (group 330 outside the `{ACAD_REACTORS` list) of an object, upper case.
fn owner_of(tags: &[Tag]) -> Option<String> {
    let mut in_list = false;
    for t in tags {
        match (t.code, t.str().trim()) {
            (102, v) => in_list = v.starts_with('{') && !v.starts_with("{ACAD_XDICTIONARY"),
            (330, v) if !in_list => return Some(v.to_ascii_uppercase()),
            _ => {}
        }
    }
    None
}

pub(super) const MAX_OBJECTS: usize = 1_000_000;
/// The extension dictionary entry holding an MTEXT's real contents.
const MTEXT_RT_KEY: &str = "ACAD_MTEXT_2008_RT";

impl<'a> Objects<'a> {
    pub(super) fn add(&mut self, kind: &str, tags: &'a [Tag]) {
        let h = T(tags).s(5).map(|h| h.trim().to_ascii_uppercase()).unwrap_or_default();
        match kind {
            "SCALE" if self.scales.len() < cadcraft_doc::MAX_SCALES => {
                if let Some(s) = crate::dxf_ext::read_scale(tags)
                    && !self.scales.iter().any(|x| x.name.eq_ignore_ascii_case(&s.name))
                {
                    self.scales.push(s);
                }
            }
            "DICTIONARY" => {
                if let Some(o) = owner_of(tags).filter(|_| self.dict_owner.len() < MAX_OBJECTS) {
                    self.dict_owner.insert(h.clone(), o);
                }
                let mut name: Option<String> = None;
                for t in tags {
                    match t.code {
                        3 => name = Some(t.str()),
                        350 | 360 => {
                            if let Some(n) = name.take()
                                && self.names.len() < MAX_OBJECTS
                            {
                                let entry = t.str().trim().to_ascii_uppercase();
                                if self.entry_order.len() < MAX_OBJECTS {
                                    self.entry_order.push((h.clone(), entry.clone()));
                                }
                                self.names.insert(entry, n);
                            }
                        }
                        _ => {}
                    }
                }
            }
            "XRECORD" if self.xrecords.len() < MAX_OBJECTS => {
                if self.xrecords.insert(h.clone(), tags).is_none() {
                    self.xrecord_order.push(h);
                }
            }
            "TABLESTYLE" if self.table_styles.len() < MAX_OBJECTS => self.table_styles.push((h, tags)),
            "DIMASSOC" if self.dimassocs.len() < MAX_OBJECTS => self.dimassocs.push(tags),
            "MLEADERSTYLE" if self.mleader_styles.len() < MAX_OBJECTS => self.mleader_styles.push((h, tags)),
            "GROUP" if self.groups.len() < MAX_OBJECTS => self.groups.push((h, tags)),
            "WIPEOUTVARIABLES" => self.wipeout_frame = T(tags).i(70).filter(|v| (0..=2).contains(v)),
            "SORTENTSTABLE" if self.sortents.len() < MAX_OBJECTS => {
                if let Some(t) = sortents_table(tags) {
                    self.sortents.push(t);
                }
            }
            "LAYOUT" if self.layout_views.len() < MAX_OBJECTS && self.layout_ucss.len() < MAX_OBJECTS => {
                let start = tags.iter().position(|x| x.code == 100 && x.str() == "AcDbLayout").unwrap_or(0);
                let own = T(tags.get(start..).unwrap_or(&[]));
                if let (Some(name), Some(view)) = (own.s(1), layout_view(tags)) {
                    self.layout_views.push((name, view));
                }
                // Its current UCS (groups 13, 16, 17; 345 when it is a named UCS).
                if let Some(name) = own.s(1)
                    && [13, 16, 17].iter().all(|c| own.f(*c).is_some())
                {
                    self.layout_ucss.push((name, own.p(13), own.p(16), own.p(17), own.s(345)));
                }
            }
            _ => {}
        }
    }

    /// The layer states of the LAYER table's `ACAD_LAYERSTATES` dictionary (its XRECORDs, in file
    /// order), read with the drawing's layers and linetypes. Entries whose names differ only in case
    /// are one state, as AutoCAD 2024 opens them (measured with `S` and `s` in both orders): named as
    /// the first of them in the dictionary, holding the last one's record, where the first of their
    /// records comes in the file.
    fn acad_layer_states(&self, d: &Drawing, rx: &Rx) -> Vec<cadcraft_doc::LayerState> {
        let dicts: std::collections::HashSet<&str> =
            self.names.iter().filter(|(_, n)| n.eq_ignore_ascii_case(crate::dxf_layer_states::KEY)).map(|(h, _)| h.as_str()).collect();
        if dicts.is_empty() {
            return Vec::new();
        }
        let mut by_name: HashMap<String, &cadcraft_doc::Layer> = HashMap::with_capacity(d.layers.len());
        for l in &d.layers {
            by_name.entry(l.name.to_ascii_lowercase()).or_insert(l);
        }
        let layer_of =
            |h: &str| rx.layers.get(&h.trim().to_ascii_uppercase()).and_then(|n| by_name.get(&n.to_ascii_lowercase())).map(|l| (*l).clone());
        let ltype_of = |h: &str| rx.ltypes.get(&h.trim().to_ascii_uppercase()).cloned();
        let pstyle_of = |h: &str| rx.pstyles.get(&h.trim().to_ascii_uppercase()).cloned();
        let lookup = crate::dxf_layer_states::Lookup {
            layer: &layer_of,
            ltype: &ltype_of,
            pstyle: &pstyle_of,
            colour_dependent: d.header.i64("PSTYLEMODE", 1) != 0,
        };
        let ours = |tags: &[Tag]| owner(tags).is_some_and(|o| dicts.contains(o.as_str()));
        // By lower-case name: the first entry's name and the last entry's record, in dictionary order.
        let mut first: HashMap<String, &String> = HashMap::new();
        let mut last: HashMap<String, &[Tag]> = HashMap::new();
        for (dict, h) in &self.entry_order {
            if dicts.contains(dict.as_str())
                && let (Some(name), Some(tags)) = (self.names.get(h), self.xrecords.get(h).copied())
                && ours(tags)
            {
                first.entry(name.to_ascii_lowercase()).or_insert(name);
                last.insert(name.to_ascii_lowercase(), tags);
            }
        }
        let mut out = Vec::new();
        let mut taken = std::collections::HashSet::new();
        let mut budget = crate::dxf_layer_states::MAX_COPIED_BYTES;
        for h in &self.xrecord_order {
            let (Some(tags), Some(name)) = (self.xrecords.get(h).copied(), self.names.get(h)) else { continue };
            if out.len() >= crate::dxf_ext::MAX_LAYER_STATES {
                break;
            }
            if !ours(tags) {
                continue;
            }
            let key = name.to_ascii_lowercase();
            if taken.insert(key.clone()) {
                let name = first.get(&key).copied().unwrap_or(name);
                let tags = last.get(&key).copied().unwrap_or(tags);
                out.push(crate::dxf_layer_states::read(name, tags, &lookup, &mut budget));
            }
        }
        out
    }

    /// The text of the CADCraft XRECORD stored under `key` in a dictionary (its 1/3 strings).
    pub(super) fn xrecord_text(&self, key: &str) -> Option<String> {
        let h = self.names.iter().find(|(_, n)| n.as_str() == key).map(|(h, _)| h)?;
        let tags = self.xrecords.get(h)?;
        let mut text = String::new();
        for t in tags.iter().filter(|t| t.code == 1 || t.code == 3) {
            if text.len() > crate::dxf_ext::MAX_PAYLOAD {
                break;
            }
            text.push_str(&t.str());
        }
        Some(text)
    }

    /// Model space's UCS name ($UCSNAME, or CADCraft's copy when the file lost it, as through
    /// DWG): kept only while the current UCS is still exactly that named UCS, else unnamed.
    fn apply_ucs_name(&self, d: &mut Drawing) {
        let header_name = d.header.str("UCSNAME", "").trim().to_string();
        let name = if header_name.is_empty() {
            self.xrecord_text(crate::dxf_ext::UCS_NAME_KEY).map(|n| n.trim().to_string()).unwrap_or_default()
        } else {
            header_name.clone()
        };
        let frame = (d.header.point("UCSORG"), d.header.point("UCSXDIR"), d.header.point("UCSYDIR"));
        let named = match frame {
            (Some(o), Some(x), Some(y)) => crate::dxf_ext::named_ucs(&d.ucss, &name, o, x, y).map(|u| u.name.clone()),
            _ => None,
        };
        match named {
            Some(n) => d.header.set_str("UCSNAME", &n),
            None if !header_name.is_empty() => d.header.set_str("UCSNAME", ""),
            None => {}
        }
    }

    /// Layouts' UCSs: the World UCS, unusable axes or no such layout leave it unset.
    fn apply_layout_ucss(&self, d: &mut Drawing, rx: &Rx) {
        let layout_at = super::document::layout_positions(d);
        let ucs_names = crate::dxf_ext::UcsNames::new(&d.ucss);
        for (name, origin, x, y, named) in &self.layout_ucss {
            let usable = origin.is_finite() && crate::dxf_ext::usable_axes(*x, *y);
            // The named UCS group 345 points at, only while the layout's frame is still that
            // record's: a valid frame with a stale reference is kept, unnamed.
            let ucs_name = named
                .as_ref()
                .and_then(|h| rx.ucss.get(&h.trim().to_ascii_uppercase()))
                .and_then(|n| ucs_names.named(n, *origin, *x, *y))
                .map(|u| u.name.clone())
                .unwrap_or_default();
            let world = origin.len() <= 1e-12 && (*x - Vec3::new(1.0, 0.0, 0.0)).len() <= 1e-12 && (*y - Vec3::new(0.0, 1.0, 0.0)).len() <= 1e-12;
            if !usable || (world && ucs_name.is_empty()) {
                continue;
            }
            if let Some(l) = layout_at.get(name).and_then(|&i| d.layouts.get_mut(i)) {
                l.ucs = Some(Ucs { name: ucs_name, origin: *origin, x_axis: *x, y_axis: *y });
            }
        }
    }

    fn apply_table_styles(&self, d: &mut Drawing) {
        // Table styles (named by their ACAD_TABLESTYLE dictionary entries); a later style of a
        // name replaces the first.
        let mut by_name = ByName::new(&d.table_styles, |s| &s.name);
        for (h, tags) in &self.table_styles {
            let Some(name) = self.names.get(h).filter(|n| !n.is_empty()) else { continue };
            let st = crate::dxf_table::read_table_style(name, tags);
            by_name.put(&mut d.table_styles, name, st);
        }
    }

    fn apply_table_style_fixes(&self, d: &mut Drawing, rx: &Rx) {
        for (h, sh) in &rx.table_style_fix {
            let name = self.names.get(sh).cloned();
            // A table from another writer has no scale of its own: its text height is its
            // style's, so every cell style height applies as it is.
            let height = {
                let style = name.as_deref().unwrap_or("Standard");
                d.table_styles.by_name(style).map_or(cadcraft_doc::TableStyle::default().text_height, |s| s.text_height)
            };
            let _ = d.modify_entity(*h, |e| {
                if let EntityKind::Table(t) = &mut e.kind {
                    if let Some(name) = name {
                        t.style = name;
                    }
                    t.text_height = height;
                }
            });
        }
    }

    /// Give each table of another program the groups and `*T` block it was read with, as the
    /// model stands after its style is known (#4178).
    fn apply_kept_tables(&self, d: &mut Drawing, rx: &Rx) {
        for (h, block, groups) in &rx.table_keep {
            // A block of two tables is no table's own display block: leave both to the model.
            if rx.table_block_claims.get(block) != Some(&1) {
                continue;
            }
            let Some(block) = rx.table_block_ents.get(block) else { continue };
            let modern = groups.iter().any(|g| g.code == 301);
            let Some(EntityKind::Table(now)) = d.entity(*h).map(|e| &e.kind) else { continue };
            // A table the reader cut down (declared size refused, cell budget used up) is not the
            // table the groups describe.
            let declared = |code: i32| groups.iter().find(|g| g.code == code).and_then(|g| g.value.trim().parse::<usize>().ok());
            if declared(91) != Some(now.row_heights.len()) || declared(92) != Some(now.col_widths.len()) {
                continue;
            }
            let style = d.table_styles.by_name(&now.style).cloned();
            let _ = d.modify_entity(*h, |e| {
                let layer = e.common.layer.clone();
                if let EntityKind::Table(t) = &mut e.kind {
                    t.kept = None;
                    let model = t.clone();
                    t.kept = Some(std::sync::Arc::new(cadcraft_doc::KeptTable {
                        model,
                        layer,
                        style,
                        groups: groups.clone(),
                        block: block.clone(),
                        modern,
                    }));
                }
            });
        }
    }

    fn apply_mleader_styles(&self, d: &mut Drawing, rx: &Rx) {
        // Multileader styles (named by their ACAD_MLEADERSTYLE dictionary entries); a later style
        // of a name replaces the first.
        let mut by_name = ByName::new(&d.mleader_styles, |s| &s.name);
        for (h, tags) in &self.mleader_styles {
            let Some(name) = self.names.get(h).filter(|n| !n.is_empty()) else { continue };
            let t = T(tags);
            let def = MLeaderStyle::default();
            let num = |code: i32, d: f64, min: f64| t.f(code).filter(|v| v.is_finite() && *v >= min).unwrap_or(d);
            let text_style = t.s(342).and_then(|sh| rx.styles.get(&sh.trim().to_ascii_uppercase()).cloned()).filter(|n| !n.is_empty());
            let st = MLeaderStyle {
                name: name.clone(),
                arrow_size: num(44, def.arrow_size, 0.0),
                text_height: t.f(45).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(def.text_height),
                landing_gap: num(42, def.landing_gap, 0.0),
                dogleg: num(43, def.dogleg, 0.0),
                text_style: text_style.unwrap_or(def.text_style),
                annotative: t.i(296).unwrap_or(0) != 0,
            };
            by_name.put(&mut d.mleader_styles, name, st);
        }
    }

    /// Add the groups named by the ACAD_GROUP dictionary entries, with the members that exist.
    /// A name already present (compared case-insensitively) is replaced by the later definition.
    fn apply_groups(&self, d: &mut Drawing) {
        // Names are matched through an index: a drawing can carry hundreds of thousands of
        // (often empty) anonymous groups, and a linear search per group made loading quadratic
        // (#862).
        let mut by_name: HashMap<String, usize> = HashMap::new();
        for (i, g) in d.groups.iter().enumerate() {
            by_name.entry(g.name.to_ascii_lowercase()).or_insert(i);
        }
        for (h, tags) in &self.groups {
            let Some(name) = self.names.get(h).filter(|n| !n.is_empty()) else { continue };
            let t = T(tags);
            let members: Vec<Handle> = tags
                .iter()
                .filter(|x| x.code == 340)
                .filter_map(|x| Handle::parse_hex(&x.str()))
                .filter(|m| d.entity(*m).is_some())
                .take(MAX_OBJECTS)
                .collect();
            let g = Group { name: name.clone(), description: t.s(300).unwrap_or_default(), selectable: t.i(71).unwrap_or(1) != 0, members };
            match by_name.get(&name.to_ascii_lowercase()).and_then(|&i| d.groups.get_mut(i)) {
                Some(x) => *x = g,
                None => {
                    by_name.insert(name.to_ascii_lowercase(), d.groups.len());
                    d.groups.push(g);
                }
            }
        }
    }

    /// MTEXT with an `ACAD_MTEXT_2008_RT` entry in its extension dictionary: AutoCAD keeps the
    /// real contents there (paragraph alignment such as `\\pxqc;`) and writes an approximation
    /// for older readers in the entity itself (a `\\pi` indent instead of centring). AutoCAD
    /// shows the XRECORD's contents, so they replace the entity's.
    fn apply_mtext_contents(&self, d: &mut Drawing) {
        for (xh, tags) in &self.xrecords {
            if self.names.get(xh).map(String::as_str) != Some(MTEXT_RT_KEY) {
                continue;
            }
            let Some(mtext) = owner_of(tags).and_then(|dict| self.dict_owner.get(&dict)).and_then(|h| Handle::parse_hex(h)) else { continue };
            let mut text = String::new();
            for t in tags.iter().filter(|t| t.code == 1 || t.code == 3) {
                if text.len() > crate::dxf_ext::MAX_PAYLOAD {
                    break;
                }
                text.push_str(&t.str());
            }
            if text.trim().is_empty() {
                continue;
            }
            let set = |e: &mut Entity| {
                if let EntityKind::MText(m) = &mut e.kind {
                    m.contents = text.clone();
                }
            };
            if d.modify_entity(mtext, set).is_err() {
                for b in d.blocks.values_mut() {
                    if std::sync::Arc::make_mut(b).entities.modify(mtext, set) {
                        break;
                    }
                }
            }
        }
    }

    pub(super) fn apply(self, d: &mut Drawing, rx: &Rx) {
        if let Some(v) = self.wipeout_frame {
            d.header.set_i64("WIPEOUTFRAME", v);
        }
        self.apply_mtext_contents(d);
        if let Some(style) = self.xrecord_text(crate::dxf_ext::MLEADER_STYLE_KEY).filter(|s| !s.trim().is_empty()) {
            d.header.set_str("CMLEADERSTYLE", &style);
        }
        self.apply_ucs_name(d);
        self.apply_table_styles(d);
        self.apply_table_style_fixes(d, rx);
        self.apply_kept_tables(d, rx);
        // Parametric constraints and parameters.
        if let Some((c, p)) = self.xrecord_text(crate::dxf_ext::CONSTRAINTS_KEY).and_then(|t| crate::dxf_ext::parse_constraints(&t)) {
            d.constraints = c;
            d.parametric = p;
        }
        // The annotation scale list (a metric drawing without one gets the metric defaults),
        // then CADCraft's annotative scaling record.
        if !self.scales.is_empty() {
            d.scales = self.scales.clone();
        } else if d.header.i64("MEASUREMENT", 0) == 1 {
            d.scales = cadcraft_doc::metric_scales();
        }
        if let Some(p) = self.xrecord_text(crate::dxf_ext::ANNOTATION_KEY).and_then(|t| crate::dxf_ext::parse_anno(&t)) {
            crate::dxf_ext::apply_anno(d, p);
        }
        // Saved layer states: AutoCAD's, then those of CADCraft's own record (a file of an
        // earlier version keeps them all there) that AutoCAD's doesn't hold.
        let mut states = self.acad_layer_states(d, rx);
        if let Some(own) = self.xrecord_text(crate::dxf_ext::LAYER_STATES_KEY).and_then(|t| crate::dxf_ext::parse_layer_states(&t)) {
            let mut names: std::collections::HashSet<String> = states.iter().map(|s| s.name.clone()).collect();
            for st in own {
                if states.len() < crate::dxf_ext::MAX_LAYER_STATES && names.insert(st.name.clone()) {
                    states.push(st);
                }
            }
        }
        d.layer_states = states;
        // The drawing's plot style tables.
        if let Some(tables) = self.xrecord_text(crate::dxf_ext::PLOT_STYLES_KEY).and_then(|t| crate::dxf_ext::parse_plot_styles(&t)) {
            d.plot_style_tables = tables;
        }
        self.apply_mleader_styles(d, rx);
        crate::dxf_mleader::apply(d, &rx.mleader_fix, &self.names);
        let layout_at = super::document::layout_positions(d);
        for (name, view) in &self.layout_views {
            if let Some(l) = layout_at.get(name).and_then(|&i| d.layouts.get_mut(i)) {
                l.view = Some(*view);
            }
        }
        self.apply_layout_ucss(d, rx);
        self.apply_groups(d);
        // Standard associativity, for dimensions without CADCraft's exact links.
        for tags in &self.dimassocs {
            dimassoc(d, tags);
        }
    }
}

/// An object's owner (its first group 330 outside a `102` group), upper case.
fn owner(tags: &[Tag]) -> Option<String> {
    let mut inside = false;
    for t in tags {
        match t.code {
            102 => inside = t.str().trim().starts_with('{'),
            330 if !inside => return Some(t.str().trim().to_ascii_uppercase()),
            100 => return None,
            _ => {}
        }
    }
    None
}

/// Page setup from a LAYOUT object's AcDbPlotSettings fields (sizes and margins in mm), and its
/// CADCraft xdata in the record's `tags`.
pub(super) fn page_setup(t: &T, tags: &[Tag]) -> PageSetup {
    let mut p = PageSetup::default();
    let mm = |code: i32, d: f64| {
        let v = t.fd(code, d);
        if v.is_finite() && (0.0..=100_000.0).contains(&v) { v } else { d }
    };
    let (w, h) = (mm(44, 0.0), mm(45, 0.0));
    if w > 0.0 && h > 0.0 {
        p.width_mm = w.min(h);
        p.height_mm = w.max(h);
    }
    p.margins_mm = [mm(40, p.margins_mm[0]), mm(41, p.margins_mm[1]), mm(42, p.margins_mm[2]), mm(43, p.margins_mm[3])];
    // CADCraft's paper units come first (PSUNITS xdata: 0 inches, 1 millimetres, 2 follows
    // MEASUREMENT), because plot paper units 0 cannot tell an explicit inch layout from an unset
    // one: earlier CADCraft versions wrote 0 for every layout, so 0 alone is left to MEASUREMENT.
    // Plot paper units 1 is millimetres (#3249).
    let units = crate::dxf_ext::xdata_list(crate::dxf_ext::xdata(tags, crate::dxf_ext::APP), "PSUNITS");
    p.paper_mm = match units.iter().find(|t| t.code == 1070).map(|t| t.i64()) {
        Some(0) => Some(false),
        Some(1) => Some(true),
        Some(2) => None,
        _ => (t.i(72) == Some(1)).then_some(true),
    };
    // Plot rotation 1 or 3 turns the media a quarter turn; media defined wider than tall is
    // already landscape.
    let rotated = matches!(t.i(73), Some(1 | 3));
    if w > 0.0 && h > 0.0 {
        p.landscape = rotated != (w > h);
        // Kept to be written back, so only a rotation the DXF Reference defines (0-3): any other
        // value reads as not rotated and is written so.
        p.file_paper = Some((w, h, t.i(73).filter(|r| (0..=3).contains(r)).unwrap_or(0)));
    } else if t.i(73).is_some() {
        p.landscape = rotated;
    }
    if let Some(name) = t.s(4).filter(|n| !n.is_empty()) {
        p.paper = name.replace('_', " ");
    }
    if let Some(dev) = t.s(2).map(|s| s.trim().to_string()) {
        p.device = if dev.is_empty() || dev.eq_ignore_ascii_case("none_device") { "None".into() } else { dev };
    }
    // Plot layout flags: 2 display plot styles, 4 centred, 16 standard scale (75 = 0: scaled
    // to fit), 128 lineweights.
    if let Some(flags) = t.i(70) {
        // Kept to be written back (a 16-bit group: only those bits).
        p.file_plot_flags = Some(flags & 0xFFFF);
        p.show_plot_styles = flags & 2 != 0;
        p.center = flags & 4 != 0;
        p.lineweights = flags & 128 != 0;
        p.scale_to_fit = flags & 16 != 0 && t.i(75) == Some(0);
    }
    // Custom scale: 142 paper units per 143 drawing units; 147 is the scale factor.
    let pos = |v: Option<f64>| v.filter(|v| v.is_finite() && *v > 0.0);
    let ratio = pos(t.f(142)).zip(pos(t.f(143))).map(|(n, d)| n / d);
    if let Some(s) = pos(ratio).or_else(|| pos(t.f(147))) {
        p.scale = s;
    }
    // A standard scale (flag 16, group 75 above 0: 0 is scaled to fit, the DXF Reference lists
    // 1 to 32), kept with the scale it stands for so a save can tell it was not changed.
    if t.i(70).is_some_and(|f| f & 16 != 0)
        && let Some(code) = t.i(75).filter(|c| (1..=32).contains(c))
    {
        p.file_standard_scale = Some((code, p.scale));
    }
    p.plot_area = match t.i(74) {
        Some(0) => "display",
        Some(1) => "extents",
        Some(2) => "limits",
        Some(3) => "view",
        Some(4) => "window",
        _ => "layout",
    }
    .into();
    p.plot_window = [t.fd(48, 0.0), t.fd(49, 0.0), t.fd(140, 0.0), t.fd(141, 0.0)].map(|v| if v.is_finite() { v } else { 0.0 });
    p.plot_style_table = t.s(7).unwrap_or_default();
    // Paper image origin: kept as the file has it, so a save puts the sheet back where it was (#2109).
    // 0,0 is what a page without one writes, so it reads back as none.
    p.image_origin =
        t.f(148).zip(t.f(149)).map(|(x, y)| Vec2::new(x, y)).filter(|o| o.is_finite() && o.x.abs() < 1e12 && o.y.abs() < 1e12 && *o != Vec2::ZERO);
    if let Some(start) = t.0.iter().position(|tag| tag.code == 100 && tag.str() == "AcDbPlotSettings") {
        p.file_plot_settings = Some(Box::new(cadcraft_doc::FilePlotSettings { tags: t.0[start + 1..].to_vec(), page: p.clone() }));
    }
    p
}

/// A layout's saved paper-space view (centre, height) from CADCraft xdata.
fn layout_view(tags: &[Tag]) -> Option<(Vec2, f64)> {
    let list = crate::dxf_ext::xdata_list(crate::dxf_ext::xdata(tags, crate::dxf_ext::APP), "PSVIEW");
    let g = |c: i32| list.iter().find(|t| t.code == c).map(Tag::f64).filter(|v| v.is_finite());
    Some((Vec2::new(g(1010)?, g(1020)?), g(1040)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file from another writer with one record of each kind [`Objects`] keeps until the drawing
    /// is built: a LINE, a linear DIMENSION whose DIMASSOC ties its first point to the line's
    /// start, and, named in the root dictionary, CADCraft's current multileader style record (an
    /// XRECORD), a table style, a multileader style and a group holding the line.
    const DXF: &str = "0\nSECTION\n2\nENTITIES\n\
        0\nLINE\n5\n1F\n8\n0\n10\n0\n20\n0\n30\n0\n11\n10\n21\n0\n31\n0\n\
        0\nDIMENSION\n5\n2A\n8\n0\n100\nAcDbDimension\n10\n10\n20\n5\n30\n0\n70\n0\n\
        100\nAcDbAlignedDimension\n13\n0\n23\n0\n33\n0\n14\n10\n24\n0\n34\n0\n100\nAcDbRotatedDimension\n\
        0\nENDSEC\n0\nSECTION\n2\nOBJECTS\n\
        0\nDICTIONARY\n5\nC\n330\n0\n100\nAcDbDictionary\n\
        3\nCADCRAFT_MLEADERSTYLE\n350\nA1\n3\nMine\n350\nA2\n3\nArrows\n350\nA4\n3\nPair\n350\nA5\n\
        0\nXRECORD\n5\nA1\n330\nC\n100\nAcDbXrecord\n280\n1\n1\nArrows\n\
        0\nTABLESTYLE\n5\nA2\n330\nC\n100\nAcDbTableStyle\n3\nmine\n\
        0\nDIMASSOC\n5\nA3\n330\n0\n100\nAcDbDimAssoc\n330\n2A\n90\n1\n1\nAcDbOsnapPointRef\n72\n13\n331\n1F\n\
        0\nMLEADERSTYLE\n5\nA4\n330\nC\n100\nAcDbMLeaderStyle\n44\n2.5\n\
        0\nGROUP\n5\nA5\n330\nC\n100\nAcDbGroup\n300\nnote\n70\n0\n71\n1\n340\n1F\n\
        0\nENDSEC\n0\nEOF\n";

    /// The kept records are slices of the file's tag list, not copies of it (#1922): a file of
    /// large records would otherwise hold their groups twice while it opens.
    #[test]
    fn kept_records_are_slices_of_the_tag_list() {
        let tags = craft_dxf::parse(DXF.as_bytes()).unwrap();
        let section = craft_dxf::section_slices(&tags).into_iter().find(|s| s.name == "OBJECTS").unwrap();
        let mut objs = Objects::default();
        crate::dxf_read::document::read_objects(section.tags, &mut objs, &mut Vec::new(), &mut crate::dxf_read::Rx::default()).unwrap();
        let list = tags.as_ptr_range();
        let kept: [(&str, &[Tag]); 5] = [
            ("XRECORD", objs.xrecords["A1"]),
            ("TABLESTYLE", objs.table_styles[0].1),
            ("DIMASSOC", objs.dimassocs[0]),
            ("MLEADERSTYLE", objs.mleader_styles[0].1),
            ("GROUP", objs.groups[0].1),
        ];
        for (kind, record) in kept {
            assert!(record.first().is_some_and(|t| t.code == 5), "{kind}: the whole record, from its handle");
            assert!(list.contains(&record.as_ptr()), "{kind} is a copy of the tag list");
        }
    }

    /// Each kind of kept record still reaches the drawing.
    #[test]
    fn each_kept_record_kind_reaches_the_drawing() {
        let d = crate::dxf_read::read(DXF.as_bytes()).unwrap();
        let line = Handle::parse_hex("1F").unwrap();
        assert_eq!(d.header.str("CMLEADERSTYLE", ""), "Arrows", "XRECORD");
        assert!(d.table_styles.iter().any(|s| s.name == "Mine"), "TABLESTYLE");
        let dim = d.entity(Handle::parse_hex("2A").unwrap()).map(|e| &e.kind);
        assert!(matches!(dim, Some(EntityKind::Dimension(dm)) if dm.assoc.iter().any(|a| a.handle == line && a.point == "p13")), "DIMASSOC: {dim:?}");
        assert!(d.mleader_styles.iter().any(|s| s.name == "Arrows" && (s.arrow_size - 2.5).abs() < 1e-9), "MLEADERSTYLE");
        assert!(d.groups.iter().any(|g| g.name == "Pair" && g.description == "note" && g.members == [line]), "GROUP");
    }
}
