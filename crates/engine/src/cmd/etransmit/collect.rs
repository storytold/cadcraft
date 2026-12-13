//! Dependency collection, path rewriting, and cloned-drawing preparation for ETRANSMIT.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use cadcraft_doc::{BUILTIN_PLOT_STYLE_TABLES, Drawing, EntityKind, Format, MAX_BLOCK_DEPTH, XrefStatus};

use super::super::bad;
use super::super::blocks::xref::load::Missing;
use super::super::file::{IoHooks, SaveAs};
use super::{
    BindMode, DepEntry, DepKind, DepStatus, MAX_ENTRY_BYTES, MAX_PACKAGE_FILES, MAX_TOTAL_BYTES, PackagedFile, PathMode, PlanSummary, REPORT_NAME,
    TransmittalOptions, TransmittalPlan, normalized_key, relative_archive_path, safe_relative_archive_path, stored_file_name,
};
use crate::{DocState, Result, Session};

/// Collect all dependencies from the active drawing (cloned, never mutated in `Session`),
/// prepare rewritten drawings, and assemble the [`TransmittalPlan`].
pub(super) fn plan(s: &Session, cmd: &str, opts: &TransmittalOptions, include_bytes: bool) -> Result<TransmittalPlan> {
    let st = s.state()?;
    let host_path = st.path.as_deref().map(Path::new);
    let mut root_doc = (**st.drawing()).clone();

    if opts.bind_xrefs != BindMode::None {
        bind_loaded_xrefs(cmd, &mut root_doc, opts.bind_xrefs == BindMode::Insert)?;
    }
    if opts.purge {
        super::super::blocks::purge::purge_unused(&mut root_doc);
    }

    let root_name = root_drawing_name(st.path.as_deref());
    let mut ctx = CollectCtx::new(cmd, opts, st, include_bytes);
    ctx.claim_reserved(&root_name);
    ctx.claim_reserved(REPORT_NAME);
    if let Some(host) = host_path {
        ctx.active_stack.push(normalized_key(host));
        ctx.visited_xrefs.insert(normalized_key(host), root_name.clone());
    }

    collect_drawing(&mut ctx, &mut root_doc, host_path, &root_name, 0)?;

    let hooks = super::super::file::io();
    let root_bytes = match hooks {
        Some(h) => Some(write_drawing_bytes(cmd, &mut root_doc, &root_name, &opts.save_as, h)?),
        None if include_bytes => {
            return Err(bad(cmd, "file formats are not available in this build"));
        }
        None => None,
    };

    let root_size = root_bytes.as_ref().map(Vec::len);
    if let Some(bytes) = root_bytes {
        ctx.push_packaged_bytes(root_name.clone(), bytes)?;
    }

    let mut files = vec![DepEntry {
        kind: DepKind::Drawing,
        stored_path: st.path.clone().unwrap_or_else(|| root_name.clone()),
        resolved_path: host_path.map(|p| p.to_string_lossy().into_owned()),
        archive_path: Some(root_name.clone()),
        status: DepStatus::Found,
        bytes: root_size,
        detail: None,
    }];
    files.extend(ctx.deps);

    let summary = summarize(&files);
    Ok(TransmittalPlan { drawing_name: root_name, files, summary, notes: ctx.notes, entries: ctx.entries })
}

struct CollectCtx<'a> {
    cmd: &'a str,
    opts: &'a TransmittalOptions,
    chosen_links: &'a HashMap<PathBuf, u64>,
    root_folder: Option<PathBuf>,
    include_bytes: bool,
    claimed_lower: HashSet<String>,
    /// Canonical path -> assigned archive path, so shared dependencies package once.
    by_canonical: HashMap<PathBuf, String>,
    /// Plot style name (lowercased) -> assigned archive path.
    by_plot_style: HashMap<String, String>,
    /// XREF canonical path -> assigned archive path (also used for cycle detection).
    visited_xrefs: HashMap<PathBuf, String>,
    /// Active recursion chain for cycle detection messages.
    active_stack: Vec<PathBuf>,
    seen_dep_keys: HashSet<(DepKind, String)>,
    deps: Vec<DepEntry>,
    entries: Vec<PackagedFile>,
    entry_count: usize,
    notes: Vec<String>,
    total_bytes: usize,
}

impl<'a> CollectCtx<'a> {
    fn new(cmd: &'a str, opts: &'a TransmittalOptions, st: &'a DocState, include_bytes: bool) -> Self {
        let host = st.path.as_deref().map(Path::new);
        Self {
            cmd,
            opts,
            chosen_links: &st.chosen_links,
            root_folder: crate::doc_path::drawing_folder(host),
            include_bytes,
            claimed_lower: HashSet::new(),
            by_canonical: HashMap::new(),
            by_plot_style: HashMap::new(),
            visited_xrefs: HashMap::new(),
            active_stack: Vec::new(),
            seen_dep_keys: HashSet::new(),
            deps: Vec::new(),
            entries: Vec::new(),
            entry_count: 0,
            notes: Vec::new(),
            total_bytes: 0,
        }
    }

    fn claim_reserved(&mut self, archive_path: &str) {
        self.claimed_lower.insert(archive_path.to_ascii_lowercase());
    }

    fn allocate_archive_path(&mut self, kind: DepKind, raw_stored: &str, resolved: Option<&Path>, host: Option<&Path>) -> Result<String> {
        let canon = resolved.map(normalized_key);
        if let Some(ref key) = canon
            && let Some(existing) = self.by_canonical.get(key)
        {
            return Ok(existing.clone());
        }
        let proposed = self.propose_path(kind, raw_stored, resolved, host);
        let assigned = self.claim_unique(proposed)?;
        if let Some(key) = canon {
            self.by_canonical.insert(key, assigned.clone());
        }
        Ok(assigned)
    }

    fn propose_path(&self, kind: DepKind, raw_stored: &str, resolved: Option<&Path>, host: Option<&Path>) -> String {
        let file_name =
            resolved.and_then(|p| p.file_name()).and_then(|s| s.to_str()).map(ToString::to_string).unwrap_or_else(|| stored_file_name(raw_stored));
        match self.opts.path_mode {
            PathMode::Flat => file_name,
            PathMode::Organized => organized_join(kind, &file_name),
            PathMode::Keep => {
                keep_relative_path(kind, raw_stored, resolved, host, &self.root_folder).unwrap_or_else(|| organized_join(kind, &file_name))
            }
        }
    }

    fn claim_unique(&mut self, proposed: String) -> Result<String> {
        let clean = safe_relative_archive_path(&proposed).ok_or_else(|| bad(self.cmd, format!("unsafe archive path `{proposed}`")))?;
        if self.claimed_lower.insert(clean.to_ascii_lowercase()) {
            return Ok(clean);
        }
        let (stem, ext) = split_archive_name(&clean);
        for n in 2..=MAX_PACKAGE_FILES + 10 {
            let candidate = if ext.is_empty() { format!("{stem}_{n}") } else { format!("{stem}_{n}.{ext}") };
            if !craft_zip::has_traversal_component(&candidate) && self.claimed_lower.insert(candidate.to_ascii_lowercase()) {
                return Ok(candidate);
            }
        }
        Err(bad(self.cmd, format!("too many filename collisions for `{clean}`")))
    }

    fn push_packaged_bytes(&mut self, archive_path: String, bytes: Vec<u8>) -> Result<()> {
        if self.entry_count + 1 >= MAX_PACKAGE_FILES {
            return Err(bad(self.cmd, format!("transmittal package exceeds {MAX_PACKAGE_FILES} files")));
        }
        if bytes.len() > MAX_ENTRY_BYTES {
            return Err(bad(self.cmd, format!("{archive_path} exceeds {} MiB entry limit", MAX_ENTRY_BYTES >> 20)));
        }
        let next_total = self
            .total_bytes
            .checked_add(bytes.len())
            .filter(|t| *t <= MAX_TOTAL_BYTES)
            .ok_or_else(|| bad(self.cmd, format!("transmittal package exceeds {} MiB total size limit", MAX_TOTAL_BYTES >> 20)))?;
        self.total_bytes = next_total;
        self.entry_count += 1;
        if self.include_bytes {
            self.entries.push(PackagedFile { archive_path, bytes });
        }
        Ok(())
    }

    fn record_dep(&mut self, entry: DepEntry) {
        let key_path = entry.resolved_path.clone().unwrap_or_else(|| entry.stored_path.clone());
        if self.seen_dep_keys.insert((entry.kind, key_path)) {
            self.deps.push(entry);
        }
    }
}

fn root_drawing_name(path: Option<&str>) -> String {
    let raw = path.and_then(|p| Path::new(p).file_name()).and_then(|s| s.to_str()).unwrap_or("Drawing.dxf");
    let clean = stored_file_name(raw);
    if clean.eq_ignore_ascii_case(REPORT_NAME) { format!("drawing_{clean}") } else { clean }
}

fn organized_join(kind: DepKind, file_name: &str) -> String {
    let dir = kind.subfolder();
    if dir.is_empty() { file_name.to_string() } else { format!("{dir}/{file_name}") }
}

fn keep_relative_path(
    kind: DepKind,
    raw_stored: &str,
    resolved: Option<&Path>,
    host: Option<&Path>,
    root_folder: &Option<PathBuf>,
) -> Option<String> {
    if let Some(root) = root_folder
        && let Some(res) = resolved
        && let Ok(rel) = normalized_key(res).strip_prefix(root)
    {
        let joined = rel.to_string_lossy();
        if let Some(safe) = safe_relative_archive_path(&joined) {
            return Some(safe);
        }
    }
    if host.is_some()
        && let Some(safe) = safe_relative_archive_path(raw_stored)
    {
        // Only preserve relative paths if resolved path isn't known to lie outside the drawing tree.
        if resolved.is_none() || root_folder.is_none() {
            return Some(safe);
        }
    }
    let _ = kind;
    None
}

fn split_archive_name(path: &str) -> (&str, &str) {
    let (dir_and_slash, file) = match path.rfind('/') {
        Some(idx) => (&path[..=idx], &path[idx + 1..]),
        None => ("", path),
    };
    let _ = dir_and_slash;
    match file.rfind('.') {
        Some(dot) if dot > 0 => {
            let abs_dot = path.len() - file.len() + dot;
            (&path[..abs_dot], &path[abs_dot + 1..])
        }
        _ => (path, ""),
    }
}

fn bind_loaded_xrefs(cmd: &str, d: &mut Drawing, insert: bool) -> Result<()> {
    let mut keys: Vec<String> =
        d.blocks.values().filter(|b| b.xref_path.is_some() && b.xref_status == XrefStatus::Loaded).map(|b| b.name.clone()).collect();
    keys.sort();
    for key in keys {
        super::super::blocks::xref::bind::bind(d, &key, insert).map_err(|e| bad(cmd, e))?;
    }
    Ok(())
}

fn collect_drawing(ctx: &mut CollectCtx<'_>, d: &mut Drawing, host: Option<&Path>, archive_path: &str, depth: usize) -> Result<()> {
    collect_xrefs(ctx, d, host, archive_path, depth)?;
    collect_images(ctx, d, host, archive_path)?;
    if ctx.opts.include_fonts {
        collect_fonts(ctx, d, host)?;
    }
    if ctx.opts.include_plot_styles {
        collect_plot_styles(ctx, d)?;
    }
    if ctx.opts.include_data_links {
        collect_data_links(ctx, d, host, archive_path)?;
    }
    Ok(())
}

fn collect_xrefs(ctx: &mut CollectCtx<'_>, d: &mut Drawing, host: Option<&Path>, drawing_archive: &str, depth: usize) -> Result<()> {
    let mut block_names: Vec<(String, String, bool)> = d
        .blocks
        .values()
        .filter_map(|b| {
            let p = b.xref_path.as_ref()?;
            if depth > 0 && b.xref_overlay {
                return None;
            }
            Some((b.name.clone(), p.clone(), b.xref_overlay))
        })
        .collect();
    block_names.sort_by(|a, b| a.0.cmp(&b.0));

    for (block_name, stored, _overlay) in block_names {
        let Some(new_stored) = collect_one_xref(ctx, &stored, host, drawing_archive, depth)? else {
            continue;
        };
        if ctx.opts.path_mode != PathMode::Keep
            && let Some(blk) = d.blocks.get_mut(&block_name)
        {
            Arc::make_mut(blk).xref_path = Some(new_stored);
        } else if ctx.opts.path_mode == PathMode::Keep
            && let Some(blk) = d.blocks.get_mut(&block_name)
            && new_stored != stored
        {
            Arc::make_mut(blk).xref_path = Some(new_stored);
        }
    }
    Ok(())
}

fn collect_one_xref(ctx: &mut CollectCtx<'_>, stored: &str, host: Option<&Path>, drawing_archive: &str, depth: usize) -> Result<Option<String>> {
    match super::super::blocks::xref::load::find(stored, host, false) {
        Ok(found) => {
            let key = normalized_key(&found);
            if let Some(existing_archive) = ctx.visited_xrefs.get(&key).cloned() {
                if ctx.active_stack.contains(&key) {
                    ctx.notes.push(format!("circular xref reference skipped re-traversal: {stored}"));
                }
                return Ok(Some(relative_archive_path(drawing_archive, &existing_archive)));
            }
            if depth >= MAX_BLOCK_DEPTH {
                ctx.notes.push(format!("xref nesting depth limit ({MAX_BLOCK_DEPTH}) reached at {stored}"));
                return Ok(None);
            }
            let raw_bytes = read_file_bytes(ctx.cmd, &found)?;
            let target_archive = ctx.allocate_archive_path(DepKind::Xref, stored, Some(&found), host)?;
            ctx.visited_xrefs.insert(key.clone(), target_archive.clone());
            ctx.active_stack.push(key);

            let final_bytes = package_xref_bytes(ctx, &found, &target_archive, raw_bytes, depth)?;

            ctx.active_stack.pop();
            let byte_len = final_bytes.len();
            ctx.push_packaged_bytes(target_archive.clone(), final_bytes)?;
            ctx.record_dep(DepEntry {
                kind: DepKind::Xref,
                stored_path: stored.to_string(),
                resolved_path: Some(found.to_string_lossy().into_owned()),
                archive_path: Some(target_archive.clone()),
                status: DepStatus::Found,
                bytes: Some(byte_len),
                detail: None,
            });
            Ok(Some(relative_archive_path(drawing_archive, &target_archive)))
        }
        Err(missing) => {
            ctx.record_dep(missing_dep(DepKind::Xref, stored, missing));
            Ok(None)
        }
    }
}

fn package_xref_bytes(ctx: &mut CollectCtx<'_>, found: &Path, archive_path: &str, raw_bytes: Vec<u8>, depth: usize) -> Result<Vec<u8>> {
    let Some(hooks) = super::super::file::io() else {
        return Ok(raw_bytes);
    };
    let fname = found.file_name().and_then(|s| s.to_str()).unwrap_or("xref.dxf");
    let Ok(mut child) = (hooks.read)(&raw_bytes, fname) else {
        ctx.notes.push(format!("could not parse xref `{}` for nested path rewriting; packaged verbatim", found.display()));
        return Ok(raw_bytes);
    };
    collect_drawing(ctx, &mut child, Some(found), archive_path, depth + 1)?;
    match write_drawing_bytes(ctx.cmd, &mut child, archive_path, &ctx.opts.save_as, hooks) {
        Ok(rewritten) => Ok(rewritten),
        Err(err) => {
            ctx.notes.push(format!("could not re-serialize xref `{}` ({err}); packaged verbatim", found.display()));
            Ok(raw_bytes)
        }
    }
}

fn collect_images(ctx: &mut CollectCtx<'_>, d: &mut Drawing, host: Option<&Path>, drawing_archive: &str) -> Result<()> {
    let paths: Vec<String> = collect_entity_paths(d, |k| match k {
        EntityKind::Image(img) if !img.path.trim().is_empty() => Some(img.path.clone()),
        _ => None,
    });

    let mut rewrites: HashMap<String, String> = HashMap::new();
    for stored in paths {
        if rewrites.contains_key(&stored) {
            continue;
        }
        match super::super::blocks::xref::load::find(&stored, host, false) {
            Ok(found) => {
                let archive_path = package_disk_dep(ctx, DepKind::Image, &stored, &found, host)?;
                rewrites.insert(stored, relative_archive_path(drawing_archive, &archive_path));
            }
            Err(missing) => {
                ctx.record_dep(missing_dep(DepKind::Image, &stored, missing));
            }
        }
    }

    if !rewrites.is_empty() {
        rewrite_entities(d, |k| {
            if let EntityKind::Image(img) = k
                && let Some(next) = rewrites.get(&img.path)
            {
                img.path = next.clone();
            }
        });
    }
    Ok(())
}

fn collect_fonts(ctx: &mut CollectCtx<'_>, d: &mut Drawing, host: Option<&Path>) -> Result<()> {
    let mut names = Vec::new();
    for style in &d.text_styles {
        if is_shx_font(&style.font, false) {
            names.push((style.font.clone(), false));
        }
        if !style.big_font.trim().is_empty() {
            names.push((style.big_font.clone(), true));
        }
    }

    let mut rewrites: HashMap<String, String> = HashMap::new();
    for (raw, is_big) in names {
        if rewrites.contains_key(&raw) {
            continue;
        }
        match find_shx_font(&raw, host, is_big) {
            FontLookup::Found(found) => {
                let archive_path = package_disk_dep(ctx, DepKind::Font, &raw, &found, host)?;
                let target_name = stored_file_name(&archive_path);
                if ctx.opts.path_mode != PathMode::Keep || raw.contains(['/', '\\']) {
                    rewrites.insert(raw, target_name);
                }
            }
            FontLookup::Refused(reason) => {
                ctx.record_dep(DepEntry {
                    kind: DepKind::Font,
                    stored_path: raw,
                    resolved_path: None,
                    archive_path: None,
                    status: DepStatus::Refused,
                    bytes: None,
                    detail: Some(reason),
                });
            }
            FontLookup::Missing => {
                ctx.record_dep(DepEntry {
                    kind: DepKind::Font,
                    stored_path: raw,
                    resolved_path: None,
                    archive_path: None,
                    status: DepStatus::Missing,
                    bytes: None,
                    detail: Some("SHX font file not found".into()),
                });
            }
        }
    }

    if !rewrites.is_empty() {
        for style in &mut d.text_styles {
            if let Some(next) = rewrites.get(&style.font) {
                style.font = next.clone();
            }
            if let Some(next) = rewrites.get(&style.big_font) {
                style.big_font = next.clone();
            }
        }
    }
    Ok(())
}

fn collect_plot_styles(ctx: &mut CollectCtx<'_>, d: &Drawing) -> Result<()> {
    let mut table_names: Vec<String> = Vec::new();
    if let Some(page) = &d.model_page
        && !cadcraft_doc::no_plot_style_table(&page.plot_style_table)
    {
        table_names.push(page.plot_style_table.clone());
    }
    for layout in &d.layouts {
        if !cadcraft_doc::no_plot_style_table(&layout.page.plot_style_table) {
            table_names.push(layout.page.plot_style_table.clone());
        }
    }

    for raw in table_names {
        let key = raw.trim().to_ascii_lowercase();
        if ctx.by_plot_style.contains_key(&key) {
            continue;
        }
        let in_drawing_or_folder = d.plot_style_tables.iter().any(|t| t.name.eq_ignore_ascii_case(raw.trim()))
            || cadcraft_doc::plot_style_folder_table(raw.trim()).is_some();
        let is_builtin = BUILTIN_PLOT_STYLE_TABLES.iter().any(|b| b.eq_ignore_ascii_case(raw.trim()));
        if is_builtin && !in_drawing_or_folder {
            continue;
        }
        match cadcraft_doc::plot_style_table(d, raw.trim()) {
            Some(table) => {
                let file_name = super::super::plotstyle_folder::file_name(&table.name);
                let bytes = table.to_file_text().into_bytes();
                let byte_len = bytes.len();
                let archive_path = ctx.allocate_archive_path(DepKind::PlotStyle, &file_name, None, None)?;
                ctx.by_plot_style.insert(key, archive_path.clone());
                ctx.push_packaged_bytes(archive_path.clone(), bytes)?;
                ctx.record_dep(DepEntry {
                    kind: DepKind::PlotStyle,
                    stored_path: table.name,
                    resolved_path: None,
                    archive_path: Some(archive_path),
                    status: DepStatus::Found,
                    bytes: Some(byte_len),
                    detail: None,
                });
            }
            None => {
                ctx.record_dep(DepEntry {
                    kind: DepKind::PlotStyle,
                    stored_path: raw,
                    resolved_path: None,
                    archive_path: None,
                    status: DepStatus::Missing,
                    bytes: None,
                    detail: Some("plot style table not found".into()),
                });
            }
        }
    }
    Ok(())
}

fn collect_data_links(ctx: &mut CollectCtx<'_>, d: &mut Drawing, host: Option<&Path>, drawing_archive: &str) -> Result<()> {
    let paths: Vec<String> = collect_entity_paths(d, |k| match k {
        EntityKind::Table(t) => t.data_link.as_ref().map(|dl| dl.path.clone()).filter(|p| !p.trim().is_empty()),
        _ => None,
    });

    let folder = crate::doc_path::drawing_folder(host);
    let mut rewrites: HashMap<String, String> = HashMap::new();
    for stored in paths {
        if rewrites.contains_key(&stored) {
            continue;
        }
        match resolve_data_link(&stored, host, folder.as_deref(), ctx.chosen_links) {
            LinkLookup::Found(found) => {
                let archive_path = package_disk_dep(ctx, DepKind::DataLink, &stored, &found, host)?;
                rewrites.insert(stored, relative_archive_path(drawing_archive, &archive_path));
            }
            LinkLookup::Refused(reason) => {
                ctx.record_dep(DepEntry {
                    kind: DepKind::DataLink,
                    stored_path: stored,
                    resolved_path: None,
                    archive_path: None,
                    status: DepStatus::Refused,
                    bytes: None,
                    detail: Some(reason),
                });
            }
            LinkLookup::Missing(reason) => {
                ctx.record_dep(DepEntry {
                    kind: DepKind::DataLink,
                    stored_path: stored,
                    resolved_path: None,
                    archive_path: None,
                    status: DepStatus::Missing,
                    bytes: None,
                    detail: Some(reason),
                });
            }
        }
    }

    if !rewrites.is_empty() {
        rewrite_entities(d, |k| {
            if let EntityKind::Table(t) = k
                && let Some(dl) = &mut t.data_link
                && let Some(next) = rewrites.get(&dl.path)
            {
                dl.path = next.clone();
            }
        });
    }
    Ok(())
}

fn package_disk_dep(ctx: &mut CollectCtx<'_>, kind: DepKind, stored: &str, found: &Path, host: Option<&Path>) -> Result<String> {
    let key = normalized_key(found);
    if let Some(existing) = ctx.by_canonical.get(&key).cloned() {
        return Ok(existing);
    }
    let bytes = read_file_bytes(ctx.cmd, found)?;
    let byte_len = bytes.len();
    let archive_path = ctx.allocate_archive_path(kind, stored, Some(found), host)?;
    ctx.push_packaged_bytes(archive_path.clone(), bytes)?;
    ctx.record_dep(DepEntry {
        kind,
        stored_path: stored.to_string(),
        resolved_path: Some(found.to_string_lossy().into_owned()),
        archive_path: Some(archive_path.clone()),
        status: DepStatus::Found,
        bytes: Some(byte_len),
        detail: None,
    });
    Ok(archive_path)
}

fn missing_dep(kind: DepKind, stored: &str, missing: Missing) -> DepEntry {
    match missing {
        Missing::NotFound => DepEntry {
            kind,
            stored_path: stored.to_string(),
            resolved_path: None,
            archive_path: None,
            status: DepStatus::Missing,
            bytes: None,
            detail: Some("file not found".into()),
        },
        Missing::Refused(r) => DepEntry {
            kind,
            stored_path: stored.to_string(),
            resolved_path: None,
            archive_path: None,
            status: DepStatus::Refused,
            bytes: None,
            detail: Some(r.to_string()),
        },
        Missing::OutsideRoots => DepEntry {
            kind,
            stored_path: stored.to_string(),
            resolved_path: None,
            archive_path: None,
            status: DepStatus::Refused,
            bytes: None,
            detail: Some("outside the automation read root".into()),
        },
    }
}

fn collect_entity_paths(d: &Drawing, extract: impl Fn(&EntityKind) -> Option<String>) -> Vec<String> {
    let mut out = Vec::new();
    for e in d.model.iter() {
        if let Some(p) = extract(&e.kind) {
            out.push(p);
        }
    }
    for layout in &d.layouts {
        for e in layout.entities.iter() {
            if let Some(p) = extract(&e.kind) {
                out.push(p);
            }
        }
    }
    for b in d.blocks.values().filter(|b| b.xref_path.is_none()) {
        for e in b.entities.iter() {
            if let Some(p) = extract(&e.kind) {
                out.push(p);
            }
        }
    }
    out
}

fn rewrite_entities(d: &mut Drawing, mut update: impl FnMut(&mut EntityKind)) {
    for h in d.model.handles() {
        d.model.modify(h, |e| update(&mut e.kind));
    }
    for layout in &mut d.layouts {
        for h in layout.entities.handles() {
            layout.entities.modify(h, |e| update(&mut e.kind));
        }
    }
    let block_keys: Vec<String> = d.blocks.values().filter(|b| b.xref_path.is_none()).map(|b| b.name.clone()).collect();
    for key in block_keys {
        if let Some(blk) = d.blocks.get_mut(&key) {
            let blk = Arc::make_mut(blk);
            for h in blk.entities.handles() {
                blk.entities.modify(h, |e| update(&mut e.kind));
            }
        }
    }
}

fn is_shx_font(raw: &str, is_big: bool) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case(cadcraft_fonts::BUILTIN_FONT) {
        return false;
    }
    is_big || trimmed.to_ascii_lowercase().ends_with(".shx")
}

enum FontLookup {
    Found(PathBuf),
    Missing,
    Refused(String),
}

fn find_shx_font(raw: &str, host: Option<&Path>, is_big: bool) -> FontLookup {
    let trimmed = raw.trim();
    let with_ext = if is_big && !trimmed.to_ascii_lowercase().ends_with(".shx") && !trimmed.contains('.') {
        format!("{trimmed}.shx")
    } else {
        trimmed.to_string()
    };

    if trimmed.contains(['/', '\\', ':']) {
        match crate::doc_path::resolve(&with_ext, host) {
            Ok(p) => {
                if crate::file_access::check_read(&p).is_err() {
                    return FontLookup::Refused("outside the automation read root".into());
                }
                if is_real_file(&p) {
                    return FontLookup::Found(p);
                }
            }
            Err(r) => return FontLookup::Refused(r.to_string()),
        }
    }

    let file_name = stored_file_name(&with_ext);
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(parent) = host.and_then(Path::parent).filter(|p| !p.as_os_str().is_empty()) {
        dirs.push(parent.to_path_buf());
    }
    for entry in cadcraft_fonts::shx::search_path().split([';', ':']) {
        let t = entry.trim();
        if !t.is_empty() {
            dirs.push(PathBuf::from(t));
        }
    }
    dirs.extend(cadcraft_fonts::shx::drawing_dirs());

    let mut saw_outside_root = false;
    for dir in dirs {
        let candidate = dir.join(&file_name);
        if crate::file_access::check_read(&candidate).is_err() {
            saw_outside_root = true;
            continue;
        }
        if let Some(matched) = match_case_in_dir(&dir, &file_name)
            && crate::file_access::check_read(&matched).is_ok()
        {
            return FontLookup::Found(matched);
        }
    }

    if saw_outside_root { FontLookup::Refused("outside the automation read root".into()) } else { FontLookup::Missing }
}

fn is_real_file(path: &Path) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        path.is_file()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        false
    }
}

fn match_case_in_dir(dir: &Path, target_name: &str) -> Option<PathBuf> {
    let exact = dir.join(target_name);
    if is_real_file(&exact) {
        return Some(exact);
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.take(2_000).flatten() {
            let p = entry.path();
            if p.file_name().and_then(|s| s.to_str()).is_some_and(|n| n.eq_ignore_ascii_case(target_name)) && p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

enum LinkLookup {
    Found(PathBuf),
    Missing(String),
    Refused(String),
}

fn resolve_data_link(stored: &str, host: Option<&Path>, drawing_folder: Option<&Path>, chosen_links: &HashMap<PathBuf, u64>) -> LinkLookup {
    let file = match crate::doc_path::resolve(stored, host) {
        Ok(p) => p,
        Err(r) => return LinkLookup::Refused(r.to_string()),
    };
    if crate::file_access::check_read(&file).is_err() {
        return LinkLookup::Refused("outside the automation read root".into());
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (drawing_folder, chosen_links);
        LinkLookup::Missing("file reads are not available in the web build".into())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Ok(real) = std::fs::canonicalize(&file) else {
            return LinkLookup::Missing("file not found".into());
        };
        if crate::file_access::check_read(&real).is_err() {
            return LinkLookup::Refused("outside the automation read root".into());
        }
        if drawing_folder.is_some_and(|f| real.starts_with(f)) || chosen_links.contains_key(&real) {
            LinkLookup::Found(real)
        } else {
            LinkLookup::Refused("data link target is outside the drawing's folder".into())
        }
    }
}

fn read_file_bytes(cmd: &str, path: &Path) -> Result<Vec<u8>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::capped_read::read_capped(path, MAX_ENTRY_BYTES).map_err(|e| bad(cmd, format!("{}: {e}", path.display())))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        Err(bad(cmd, "reading files from disk is not available in the web build"))
    }
}

fn write_drawing_bytes(cmd: &str, d: &mut Drawing, archive_name: &str, opts: &SaveAs, hooks: &IoHooks) -> Result<Vec<u8>> {
    if opts.binary && Format::from_path(archive_name) != Some(Format::Dxf) {
        return Err(bad(cmd, "binary applies to DXF files only"));
    }
    if opts.portable_fonts {
        d.portable_fonts = true;
    }
    if opts.version.is_none() && !opts.binary {
        super::super::file::write_noted(hooks, d, archive_name).map(|(bytes, _)| bytes).map_err(|e| bad(cmd, e))
    } else {
        let w =
            super::super::file::write_as().ok_or_else(|| bad(cmd, "saving at a chosen version or as binary DXF is not available in this build"))?;
        w(d, archive_name, opts).map_err(|e| bad(cmd, e))
    }
}

fn summarize(files: &[DepEntry]) -> PlanSummary {
    let mut s = PlanSummary { total: files.len(), ..PlanSummary::default() };
    for f in files {
        match f.status {
            DepStatus::Found => s.found += 1,
            DepStatus::Missing => s.missing += 1,
            DepStatus::Refused => s.refused += 1,
        }
        s.total_bytes = s.total_bytes.saturating_add(f.bytes.unwrap_or(0));
    }
    s
}

impl TransmittalPlan {
    pub(super) fn add_report(&mut self, cmd: &str, report: &str) -> Result<()> {
        let bytes = report.as_bytes().to_vec();
        if self.entries.len() >= MAX_PACKAGE_FILES {
            return Err(bad(cmd, format!("transmittal package exceeds {MAX_PACKAGE_FILES} files")));
        }
        let existing_bytes: usize = self.entries.iter().map(|e| e.bytes.len()).sum();
        if bytes.len() > MAX_ENTRY_BYTES || existing_bytes.saturating_add(bytes.len()) > MAX_TOTAL_BYTES {
            return Err(bad(cmd, "transmittal report exceeds package size limits"));
        }
        self.entries.push(PackagedFile { archive_path: REPORT_NAME.into(), bytes });
        Ok(())
    }
}
