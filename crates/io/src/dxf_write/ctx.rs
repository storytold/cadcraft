use super::{DimVal, Drawing, Entity, Handle, HashMap, K, MLeader, Tag, Vec3, Version, W, dxf_ext};
use crate::dxf_ext::ByName;
use crate::dxf_mleader::Level;

/// The `DIMASSOC` object of an associative dimension (stored in the dimension's extension
/// dictionary under `ACAD_DIMASSOC`).
pub(super) struct AssocObj {
    pub(super) xdict: String,
    pub(super) handle: String,
    /// Associativity flag (bit per point reference).
    pub(super) flags: i64,
    pub(super) refs: Vec<OsnapRef>,
}

/// An `AcDbOsnapPointRef` of a DIMASSOC object.
pub(super) struct OsnapRef {
    pub(super) osnap: i64,
    pub(super) main: Handle,
    /// The 1-based segment of a polyline the point is an end of (group 91, with subentity type
    /// 73 = 2, edge); 0 for an object made of one curve.
    pub(super) segment: i64,
    pub(super) param: f64,
    pub(super) point: Vec3,
    pub(super) other: Option<Handle>,
}

/// Handles and names the entity writer needs from the rest of the file.
#[derive(Default)]
pub(super) struct Ctx {
    /// Multiline styles: MLINESTYLE handles and their dictionary.
    pub(super) mlines: crate::dxf_mline::Plan,
    /// First viewport of each layout that has no paper-space viewport (id 1) → the layout's index;
    /// [`paper_view`] writes that layout's paper-space viewport ahead of it.
    pub(super) paper_views: HashMap<Handle, usize>,
    /// Dimension → anonymous `*D` block name.
    pub(super) dim_blocks: HashMap<Handle, String>,
    /// Dimensions whose `*D` block is written as it was read (unchanged since): their text
    /// midpoint (group 11) is written as read too.
    pub(super) dim_blocks_as_read: std::collections::HashSet<Handle>,
    /// Upper-case text style name → STYLE record handle.
    pub(super) styles: HashMap<String, String>,
    /// Upper-case arrow name (as stored in styles/overrides) → BLOCK_RECORD handle.
    pub(super) arrows: HashMap<String, String>,
    /// Upper-case linetype name → LTYPE record handle (DIMLTYPE, DIMLTEX1, DIMLTEX2).
    pub(super) ltypes: HashMap<String, String>,
    /// Associative dimension → its DIMASSOC object.
    pub(super) assoc: HashMap<Handle, AssocObj>,
    /// The GROUP objects' handles, in the drawing's group order (named groups only), allocated
    /// before the entities are written so each member can name its group as a reactor (#4578).
    pub(super) group_handles: Vec<String>,
    /// Table → (anonymous `*T` block name, BLOCK_RECORD handle).
    pub(super) tables: HashMap<Handle, (String, String)>,
    /// Table style name → TABLESTYLE handle (the first is the fallback).
    pub(super) table_styles: Vec<(String, String)>,
    /// The positions of [`Ctx::table_styles`] by name.
    pub(super) table_style_names: ByName,
    /// Multileader style name → MLEADERSTYLE handle (the first is the fallback): the drawing's
    /// multileader styles in order, or Standard alone when it has none.
    pub(super) mleader_styles: Vec<(String, String)>,
    /// The positions of [`Ctx::mleader_styles`] by name: those of the drawing's multileader styles
    /// too, when it has any.
    pub(super) mleader_style_names: ByName,
    /// Upper-case block name → BLOCK_RECORD handle (multileader block content).
    pub(super) block_records: HashMap<String, String>,
    /// Upper-case user block name → the name it is written under because a layout
    /// holds its own (references are pointed at the new name).
    pub(super) block_renames: HashMap<String, String>,
    /// Emitted dimension picture name → the linked block it was read with: its
    /// description, base point and BLOCK_RECORD properties are written from it
    /// even when the picture was renamed (or its `*D` name is one
    /// `kept_named_dim_block` rejects).
    pub(super) dim_block_props: HashMap<String, std::sync::Arc<cadcraft_doc::Block>>,
    /// Upper-case read picture name → the fresh `*D` name it was emitted under
    /// (raw-entity planning follows it there).
    pub(super) dim_block_renames: HashMap<String, String>,
    /// Raster images' IMAGEDEF, IMAGEDEF_REACTOR and dictionary handles.
    pub(super) images: crate::dxf_image::Plan,
    /// The version the file ends up in (the DWG version for a DWG save): it decides which
    /// entity types exist (MULTILEADER from 2007).
    pub(super) target: Version,
    pub(super) modern_table_values: bool,
    /// The text is for the DWG bridge, which reads a table's cells in either form.
    pub(super) bridge: bool,
    /// A VIEWPORT's frozen layers in group 341, as an R2000 DXF has them; otherwise 331 (DXF 2004
    /// and later, and the DWG bridge, which reads only 331).
    pub(super) frozen_341: bool,
    /// MTEXT columns as the legacy groups 75..79 even from R2018 (the groups AutoLISP lists).
    pub(super) legacy_columns: bool,
    /// A kept spline edge states its fit-point count: from 2010, and for the DWG bridge.
    pub(super) edge_fit_counts: bool,
    /// The MTEXTs that are a column of another.
    pub(super) linked_texts: std::collections::HashSet<Handle>,
    /// Annotative text, MText and dimensions: their annotation scale contexts.
    pub(super) anno: crate::dxf_anno::Plan,
    /// For the DWG bridge: the ratios of the scale list written ([`crate::dxf_anno::listed_ratios`]).
    pub(super) anno_ratios: HashMap<String, f64>,
    /// Saved layer states in AutoCAD's form (the LAYER table's extension dictionary).
    pub(super) layer_states: crate::dxf_layer_states::Plan,
}

impl Ctx {
    /// What another program's file held for the table `t` of entity `e`, while it is unchanged since
    /// it was read and its cells are in the form this file writes them in (#4178).
    pub(super) fn kept_table<'a>(&self, d: &Drawing, e: &Entity, t: &'a cadcraft_doc::Table) -> Option<&'a cadcraft_doc::KeptTable> {
        let uses_known = |k: &cadcraft_doc::KeptTable| {
            k.block.iter().all(|e| {
                use cadcraft_doc::EntityKind as K;
                // Only what the block writer writes for entities outside the drawing's stores,
                // with no foreign data of their own (the snapshot's entities are not in them).
                let plain = matches!(
                    e.kind,
                    K::Line(_)
                        | K::Arc(_)
                        | K::Circle(_)
                        | K::Ellipse(_)
                        | K::LwPolyline(_)
                        | K::Solid(_)
                        | K::Text(_)
                        | K::MText(_)
                        | K::Point(_)
                        | K::Face3d(_)
                ) && e.common.xdata.is_empty()
                    && !d.foreign.entities.contains_key(&e.handle);
                let lt = e.common.linetype.as_str();
                plain
                    && d.layer(&e.common.layer).is_some()
                    && (lt.is_empty() || lt.eq_ignore_ascii_case("ByLayer") || lt.eq_ignore_ascii_case("ByBlock") || d.linetype(lt).is_some())
                    && match &e.kind {
                        K::MText(m) => d.text_style(&m.style).is_some(),
                        // Group 7 names the style, so it must still exist; aligned and fit text
                        // take their height / width factor from the font it was read with, and
                        // retained entities get no fit records, so those are rebuilt.
                        K::Text(t) => {
                            d.text_style(&t.style).is_some() && !matches!(t.halign, cadcraft_doc::HAlign::Aligned | cadcraft_doc::HAlign::Fit)
                        }
                        _ => true,
                    }
            })
        };
        let has_xdict = || d.foreign.entities.get(&e.handle).is_some_and(|x| x.xdict.is_some());
        t.kept_for(&e.common.layer, d.table_styles.by_name(&t.style))
            .filter(|k| (self.bridge || k.modern == self.modern_table_values) && (!k.rows_in_xdict || has_xdict()) && uses_known(k))
    }
    /// Whether multileaders are written as MULTILEADER (AutoCAD 2007 / AC1021 and later);
    /// older files get LEADER + MTEXT/INSERT.
    pub(super) fn native_mleader(&self) -> bool {
        self.target >= Version::R2007
    }
    /// Set the ratios a DWG with annotation scale contexts is written with, for the drawing's
    /// annotative objects in `spaces`.
    pub(super) fn list_anno_ratios(&mut self, d: &Drawing, spaces: &[&cadcraft_doc::EntityStore]) {
        if self.bridge && self.target >= Version::R2007 {
            self.anno_ratios = crate::dxf_anno::listed_ratios(d, spaces.iter().flat_map(|s| s.iter()).map(|e| e.as_ref()));
        }
    }
    /// Whether `e` is written with annotation scale contexts: from the 2007 format, where the DWG
    /// writer keeps them too. CADCraft's own record holds the scales of the other objects.
    pub(super) fn writes_contexts(&self, d: &Drawing, e: &Entity) -> bool {
        self.target >= Version::R2007
            && crate::dxf_anno::has_contexts(e)
            && (!self.bridge || crate::dxf_anno::dwg_keeps_contexts(&self.anno_ratios, d, e))
    }
    /// Annotative object `e` as its groups are written: at its default annotation scale (`None`:
    /// not written with contexts, as it is).
    pub(super) fn at_default(&self, e: &Entity) -> Option<Entity> {
        self.anno.objs.get(&e.handle).map(|o| crate::dxf_anno::at_default(e, o))
    }
    /// A native MULTILEADER's groups after its `AcDbMLeader` marker.
    pub(super) fn mleader_tags(&self, d: &Drawing, m: &MLeader) -> Vec<Tag> {
        let refs = crate::dxf_mleader::Refs {
            style: self.mleader_style(&m.style),
            style_def: self.mleader_style_def(d, &m.style),
            text_style: m.text.as_ref().and_then(|t| self.style(&t.style)),
            block: m.block.as_ref().and_then(|b| {
                // Renamed for a layout collision: look the record up by its written name.
                let up = b.block.to_ascii_uppercase();
                let key = self.block_renames.get(&up).map(|n| n.to_ascii_uppercase()).unwrap_or(up);
                self.block_records.get(&key).cloned()
            }),
        };
        crate::dxf_mleader::entity_tags(d, m, &refs)
    }
    /// The groups the file gave multileader `e` after its `AcDbMLeader` marker, while it is as it
    /// was read (#4182), each handle pointed at the record that now has the role it named (the
    /// style, text style, linetype or block). None when the multileader was edited, is annotative,
    /// was read from a newer version than this file's, or names something this file has no
    /// record for: it is then written from the model.
    pub(super) fn mleader_kept(&self, d: &Drawing, e: &Entity, m: &MLeader) -> Option<Vec<Tag>> {
        if self.anno.objs.contains_key(&e.handle) || cadcraft_doc::is_annotative(e) {
            return None;
        }
        let kept = d.foreign.kept.get(&e.handle)?;
        if kept.fingerprint != crate::dxf_kept::mleader_fingerprint(d, m)
            || !crate::dxf_kept::fits_target(d.foreign.kept_version.as_deref(), self.target)
        {
            return None;
        }
        let (_, groups) = kept.parts.first()?;
        let mut out = Vec::with_capacity(groups.len());
        // A pointer code names another kind of record at each level of the sections.
        let mut level = Level::Entity;
        for g in groups {
            level = level.after(&crate::dxf_raw::tag(g));
            if !crate::dxf_raw::is_pointer(g.code) {
                out.push(crate::dxf_raw::tag(g));
                continue;
            }
            // A value that is no handle is no pointer to write: the model's groups stand.
            let new = match Handle::parse_hex(g.value.trim())? {
                Handle(0) => "0".to_string(),
                h => {
                    let (kind, name) = d.foreign.targets.get(&h)?;
                    // The group names the kind of record it points at: a handle of another kind
                    // (a source file's mistake) is not re-pointed by what it happens to name.
                    let expected: &[&str] = match (level, g.code) {
                        (Level::Entity, 340) => &["NOD/ACAD_MLEADERSTYLE"],
                        (Level::Entity, 341) | (Level::Line, 340) => &["LTYPE"],
                        (Level::Entity | Level::Context, 343) | (Level::Context, 340) => &["STYLE"],
                        // Block content, and arrowheads, which are blocks.
                        (Level::Entity, 342 | 344 | 345) | (Level::Context, 341) | (Level::Line, 341) => &["BLOCK_RECORD"],
                        // A group no level is known to hold: the model's groups stand.
                        _ => return None,
                    };
                    if !expected.contains(&kind.as_str()) {
                        return None;
                    }
                    match kind.as_str() {
                        "LTYPE" => self.ltypes.get(name)?.clone(),
                        "STYLE" => self.styles.get(name)?.clone(),
                        "BLOCK_RECORD" => self.block_records.get(name)?.clone(),
                        "NOD/ACAD_MLEADERSTYLE" => {
                            self.mleader_style_names.position(name)?;
                            self.mleader_style(name)
                        }
                        _ => return None,
                    }
                }
            };
            out.push(Tag::s(g.code, new));
        }
        Some(out)
    }
    /// `AcadAnnotative` xdata of an object written with contexts.
    pub(super) fn anno_xdata(&self, w: &mut W, e: &Entity) {
        if self.anno.objs.contains_key(&e.handle) {
            w.xdata(crate::dxf_anno::xdata());
        }
    }
    pub(super) fn style(&self, name: &str) -> Option<String> {
        self.styles.get(&name.to_ascii_uppercase()).cloned()
    }
    fn arrow(&self, name: &str) -> Option<String> {
        self.arrows.get(&name.trim().to_ascii_uppercase()).cloned()
    }
    pub(super) fn table_style(&self, name: &str) -> String {
        Self::named(&self.table_styles, &self.table_style_names, name)
    }
    pub(super) fn mleader_style(&self, name: &str) -> String {
        Self::named(&self.mleader_styles, &self.mleader_style_names, name)
    }
    /// The drawing's multileader style named `name` (the first of that name, ignoring case).
    pub(super) fn mleader_style_def<'d>(&self, d: &'d cadcraft_doc::Drawing, name: &str) -> Option<&'d cadcraft_doc::MLeaderStyle> {
        if self.mleader_styles.is_empty() {
            // No styles planned (one entity's groups, for AutoLISP): look in the drawing.
            return d.mleader_styles.iter().find(|s| s.name.eq_ignore_ascii_case(name));
        }
        self.mleader_style_names.position(name).and_then(|i| d.mleader_styles.get(i))
    }
    /// The handle of the style `name` in `styles` (the first of that name, ignoring case, found
    /// through `names`, their positions by name), or of the first one.
    fn named(styles: &[(String, String)], names: &ByName, name: &str) -> String {
        names.position(name).and_then(|i| styles.get(i)).or_else(|| styles.first()).map(|(_, h)| h.clone()).unwrap_or_else(|| "0".into())
    }
    /// A dimension variable encoded with this file's handles; integers outside the 16-bit
    /// range of their groups are dropped.
    pub(super) fn encode(&self, kind: K, v: &serde_json::Value) -> Option<DimVal> {
        let ltype = |n: &str| self.ltypes.get(&n.trim().to_ascii_uppercase()).cloned();
        dxf_ext::encode(kind, v, &|n| self.style(n), &|n| self.arrow(n), &ltype)
            .filter(|x| !matches!(x, DimVal::Int(i) if i16::try_from(*i).is_err()))
    }
}
