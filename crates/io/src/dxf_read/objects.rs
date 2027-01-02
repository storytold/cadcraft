use std::collections::HashSet;

use super::common::T;
use super::dimassoc::dimassoc;
use super::document::sortents_table;
use super::{Drawing, EntityKind, Group, Handle, HashMap, MLeaderStyle, PageSetup, Rx, Tag, Ucs, Vec2, Vec3};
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
    /// TABLECONTENT objects.
    table_contents: Vec<&'a [Tag]>,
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
    /// PLOTSETTINGS objects: handle → groups (the first object with that handle). Those the
    /// `ACAD_PLOTSETTINGS` dictionary lists are the named page setups.
    plot_settings: HashMap<Handle, &'a [Tag]>,
    /// The named object dictionary's handle (upper case): the first object of the section, when
    /// it is a dictionary.
    root: Option<String>,
    /// DICTIONARY objects: handle -> groups (the first object with that handle).
    dictionaries: HashMap<Handle, &'a [Tag]>,
    /// Whether an object has been read (so the next is not the first).
    started: bool,
}

pub(super) const MAX_OBJECTS: usize = 1_000_000;

impl<'a> Objects<'a> {
    pub(super) fn add(&mut self, kind: &str, tags: &'a [Tag]) {
        let h = T(tags).s(5).map(|h| h.trim().to_ascii_uppercase()).unwrap_or_default();
        let first = !std::mem::replace(&mut self.started, true);
        match kind {
            "SCALE" if self.scales.len() < cadcraft_doc::MAX_SCALES => {
                if let Some(s) = crate::dxf_ext::read_scale(tags)
                    && !self.scales.iter().any(|x| x.name.eq_ignore_ascii_case(&s.name))
                {
                    self.scales.push(s);
                }
            }
            "DICTIONARY" => {
                if first {
                    self.root = Some(h.clone());
                }
                if self.dictionaries.len() < MAX_OBJECTS
                    && let Some(k) = Handle::parse_hex(&h)
                {
                    self.dictionaries.entry(k).or_insert(tags);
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
            "TABLECONTENT" if self.table_contents.len() < MAX_OBJECTS => self.table_contents.push(tags),
            "DIMASSOC" if self.dimassocs.len() < MAX_OBJECTS => self.dimassocs.push(tags),
            "MLEADERSTYLE" if self.mleader_styles.len() < MAX_OBJECTS => self.mleader_styles.push((h, tags)),
            "GROUP" if self.groups.len() < MAX_OBJECTS => self.groups.push((h, tags)),
            "PLOTSETTINGS" if self.plot_settings.len() < MAX_OBJECTS => {
                if let Some(k) = Handle::parse_hex(&h) {
                    self.plot_settings.entry(k).or_insert(tags);
                }
            }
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

    /// The handles in the 340 groups of the XRECORD under `key`.
    pub(super) fn xrecord_pointers(&self, key: &str) -> HashSet<Handle> {
        let tags = self.names.iter().find(|(_, n)| n.as_str() == key).and_then(|(h, _)| self.xrecords.get(h).copied()).unwrap_or(&[]);
        tags.iter().filter(|t| t.code == 340).filter_map(|t| Handle::parse_hex(t.str().trim())).collect()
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

    fn apply_table_styles(&self, d: &mut Drawing, from_dwg: bool, ours: bool) {
        // Older DWG saves lost even custom styles' xdata (#3132). Use the file's order for
        // unmarked styles, including those another program added after a CADCraft save.
        let old_file = ours
            && !self
                .table_styles
                .iter()
                .any(|(h, tags)| self.names.get(h).is_some_and(|n| !n.is_empty()) && crate::dxf_table::title_first(tags) == Some(true));
        // Table styles (named by their ACAD_TABLESTYLE dictionary entries); a later style of a
        // name replaces the first.
        let mut by_name = ByName::new(&d.table_styles, |s| &s.name);
        for (h, tags) in &self.table_styles {
            let Some(name) = self.names.get(h).filter(|n| !n.is_empty()) else { continue };
            let mut st = crate::dxf_table::read_table_style(name, tags, old_file);
            if from_dwg {
                st.cell_styles.iter_mut().for_each(|c| c.text_style = crate::dxf_table::text_style_of_bridge(&c.text_style));
            }
            by_name.put(&mut d.table_styles, name, st);
        }
    }

    /// Give the tables of other programs their style, and their title and header rows. Returns the
    /// tables whose rows would be others without their table content.
    fn apply_table_style_fixes(&self, d: &mut Drawing, rx: &Rx) -> HashSet<Handle> {
        let mut from_content = HashSet::new();
        let contents = if rx.table_style_fix.is_empty() { HashMap::new() } else { self.table_contents_by_table() };
        for (h, sh, off, heights) in &rx.table_style_fix {
            let name = self.names.get(sh).cloned();
            // A table from another writer has no scale of its own: its text height is its
            // style's, so every cell style height applies as it is.
            let (height, title, header) = {
                let default = cadcraft_doc::TableStyle::default();
                let style = d.table_styles.by_name(name.as_deref().unwrap_or("Standard")).unwrap_or(&default);
                (style.text_height, style.title, style.header)
            };
            let suppressed = (off.0.unwrap_or(!title), off.1.unwrap_or(!header));
            let rows = contents.get(h).map(|tags| crate::dxf_table::content_row_styles(tags)).unwrap_or_default();
            let _ = d.modify_entity(*h, |e| {
                if let EntityKind::Table(t) = &mut e.kind {
                    if let Some(name) = name {
                        t.style = name;
                    }
                    t.text_height = height;
                    // What the table says of its title goes before the guess from the merged cells.
                    if let Some(off) = off.0 {
                        t.title = !off;
                    }
                    let mut inferred = (!rows.is_empty()).then(|| t.clone());
                    crate::dxf_table::set_row_kinds(t, &rows, suppressed);
                    if let Some(inferred) = &mut inferred {
                        crate::dxf_table::set_row_kinds(inferred, &[], suppressed);
                        if !inferred.same_model(t) {
                            from_content.insert(*h);
                        }
                    }
                    crate::dxf_table::set_row_text_heights(t, *heights);
                }
            });
        }
        from_content
    }

    /// The TABLECONTENT of each table: it belongs to an XRECORD (`ACAD_XREC_ROUNDTRIP`) in the
    /// table's extension dictionary, so its owners lead to the table.
    fn table_contents_by_table(&self) -> HashMap<Handle, &'a [Tag]> {
        let mut out = HashMap::new();
        // Many of them can name the same record or dictionary, whose groups are read once.
        let (mut records, mut dictionaries) = (HashMap::new(), HashMap::new());
        for tags in &self.table_contents {
            let Some(record) = owner(tags) else { continue };
            let dictionary: &Option<Handle> =
                records.entry(record).or_insert_with_key(|record| owner(self.xrecords.get(record)?).and_then(|h| Handle::parse_hex(&h)));
            let Some(dictionary) = *dictionary else { continue };
            let table: &Option<Handle> =
                dictionaries.entry(dictionary).or_insert_with(|| owner(self.dictionaries.get(&dictionary)?).and_then(|h| Handle::parse_hex(&h)));
            if let Some(table) = *table {
                out.entry(table).or_insert(*tags);
            }
        }
        out
    }

    /// Give each table of another program the groups and `*T` block it was read with, as the
    /// model stands after its style is known (#4178).
    fn apply_kept_tables(&self, d: &mut Drawing, rx: &Rx, from_content: &HashSet<Handle>) {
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
                        rows_in_xdict: from_content.contains(h),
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

    /// The named page setups: the PLOTSETTINGS objects the named object dictionary's (first)
    /// `ACAD_PLOTSETTINGS` dictionary lists and owns, in its order, each named by its key in that
    /// dictionary (the first, for an object listed again: the key a save writes it under). Every
    /// entry is one setup, also one whose name another entry has too: the object stays in the
    /// drawing as read ([`cadcraft_doc::FileNamedPageSetup`]), and the model holds each of them.
    /// An object without the AcDbPlotSettings subclass is not one: it stays as read.
    fn apply_page_setups(&self, d: &mut Drawing) {
        // Handles are compared as numbers: the writer matches them so, whatever their digits.
        let Some(root) = self.root.as_deref().and_then(Handle::parse_hex).and_then(|h| self.dictionaries.get(&h)) else { return };
        let key = crate::dxf_ext::PLOT_SETTINGS_KEY;
        let Some((_, dictionary)) = dictionary_entries(root).into_iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) else { return };
        let Some(entries) = self.dictionaries.get(&dictionary) else { return };
        let mut taken = std::collections::HashSet::new();
        let mut objects = Vec::new();
        for (name, handle) in dictionary_entries(entries) {
            if d.page_setups.len() >= MAX_OBJECTS {
                break;
            }
            let Some(tags) = self.plot_settings.get(&handle).copied() else {
                continue;
            };
            // The plot settings end where the object's xdata starts: that is not a plot setting.
            let end = tags.iter().position(|t| t.code == 1001).unwrap_or(tags.len());
            // As `page_setup` finds it (its plot settings start there).
            let subclass = tags[..end].iter().any(|t| t.code == 100 && t.str() == "AcDbPlotSettings");
            // An object listed twice is one setup.
            if !subclass || owner(tags).as_deref().and_then(Handle::parse_hex) != Some(dictionary) || !taken.insert(handle) {
                continue;
            }
            let t = T(&tags[..end]);
            let model = t.i(70).is_some_and(|f| f & 1024 != 0);
            let page = page_setup(&t, tags);
            let file = cadcraft_doc::FileNamedPageSetup { handle, name: name.clone(), model, page: page.clone() };
            d.page_setups.push(cadcraft_doc::NamedPageSetup { name, model, page, file: Some(file) });
            objects.push(handle);
        }
        if !objects.is_empty() {
            d.file_page_setups = Some(cadcraft_doc::FilePageSetups { dictionary, objects });
        }
    }

    pub(super) fn apply(self, d: &mut Drawing, rx: &Rx, ours: bool) {
        self.apply_page_setups(d);
        if let Some(v) = self.wipeout_frame {
            d.header.set_i64("WIPEOUTFRAME", v);
        }
        if let Some(style) = self.xrecord_text(crate::dxf_ext::MLEADER_STYLE_KEY).filter(|s| !s.trim().is_empty()) {
            d.header.set_str("CMLEADERSTYLE", &style);
        }
        self.apply_ucs_name(d);
        self.apply_table_styles(d, rx.from_dwg, ours);
        let from_content = self.apply_table_style_fixes(d, rx);
        self.apply_kept_tables(d, rx, &from_content);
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
        if let Some(tables) = crate::dxf_ext::read_plot_style_records(|key| self.xrecord_text(key)) {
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

/// A dictionary's entries in order: (key, entry handle), a key (group 3) paired with the next 350
/// or 360 group (an entry whose handle doesn't parse is left out).
fn dictionary_entries(tags: &[Tag]) -> Vec<(String, Handle)> {
    let mut out = Vec::new();
    let mut name: Option<String> = None;
    for t in tags {
        match t.code {
            3 => name = Some(t.str()),
            350 | 360 => {
                if let (Some(n), Some(h)) = (name.take(), Handle::parse_hex(&t.str())) {
                    out.push((n, h));
                }
            }
            _ => {}
        }
    }
    out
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
    // The file has the margins on the unturned media, the page on the sheet as it lies.
    if let Some(turns @ 1..=3) = t.i(73) {
        p.margins_mm.rotate_right(turns as usize);
    }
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
    // Keep CADCraft's previous custom scale only while the 1:1 fit fallback is unchanged.
    // Another program may have replaced that fallback with a real fitted ratio.
    let fit_scale = crate::dxf_ext::xdata_list(crate::dxf_ext::xdata(tags, crate::dxf_ext::APP), "PSFITSCALE");
    if p.scale_to_fit
        && p.scale == 1.0
        && let Some(s) = fit_scale.iter().find(|t| t.code == 1040).map(Tag::f64).filter(|s| s.is_finite() && *s > 0.0)
    {
        p.scale = s;
        p.fit_scale_pending = true;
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
    // Plot origin offset (groups 46, 47), in millimetres. The pair is kept when both values are
    // sane lengths, as a plot takes it, else it reads as none: a group that is there but is not a
    // finite number counts as bad, one that is missing as 0. A page setup that sets an offset asks
    // the same rule of the kept groups.
    p.plot_offset = cadcraft_doc::plot_offset_from_tags(t.0, cadcraft_render::paper::MAX_PLOT_OFFSET_MM).unwrap_or([0.0; 2]);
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
