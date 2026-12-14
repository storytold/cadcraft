//! Dependency collection, path rewriting, and cloned-drawing preparation for ETRANSMIT.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use cadcraft_doc::{BUILTIN_PLOT_STYLE_TABLES, Drawing, EntityKind, Format, Handle, MAX_BLOCK_DEPTH, XrefStatus};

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
pub(in crate::cmd) fn plan(s: &Session, cmd: &str, opts: &TransmittalOptions, include_bytes: bool) -> Result<TransmittalPlan> {
    let st = s.state()?;
    let host_path = st.path.as_deref().map(Path::new);
    let mut root_doc = (**st.drawing()).clone();
    let root_name = root_drawing_name(st.path.as_deref());

    let mut ctx = CollectCtx::new(cmd, opts, st, include_bytes);
    ctx.claim_reserved(&root_name);
    ctx.claim_reserved(REPORT_NAME);
    if let Some(host) = host_path {
        ctx.active_stack.push(normalized_key(host));
        ctx.visited_xrefs
            .insert(normalized_key(host), VisitedXref { archive_path: root_name.clone(), depth: 0, entry_idx: None, dep_idx: None, prev_bytes: 0 });
    }

    if opts.bind_xrefs != BindMode::None {
        prepare_bound_xref_assets(&mut ctx, &mut root_doc, host_path, &root_name)?;
        bind_loaded_xrefs(cmd, &mut root_doc, opts.bind_xrefs == BindMode::Insert)?;
    }
    if opts.purge {
        super::super::blocks::purge::purge_unused(&mut root_doc);
    }

    collect_drawing(&mut ctx, &mut root_doc, host_path, &root_name, 0)?;

    let hooks = super::super::file::io();
    let root_bytes = match hooks {
        Some(h) => {
            let (bytes, notes) = write_drawing_bytes(cmd, &mut root_doc, &root_name, &opts.save_as, h, true)?;
            ctx.notes.extend(notes);
            Some(bytes)
        }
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

#[derive(Clone)]
struct VisitedXref {
    archive_path: String,
    depth: usize,
    entry_idx: Option<usize>,
    dep_idx: Option<usize>,
    prev_bytes: usize,
}

struct CollectCtx<'a> {
    cmd: &'a str,
    opts: &'a TransmittalOptions,
    chosen_links: &'a HashMap<PathBuf, u64>,
    root_folder: Option<PathBuf>,
    include_bytes: bool,
    claimed_lower: HashSet<String>,
    /// `(canonical_path, scope_dir)` -> assigned archive path so identical files share entries.
    by_canonical: HashMap<(PathBuf, String), String>,
    /// `(table_name_lower, serialized_text)` -> assigned archive path.
    by_plot_style: HashMap<(String, String), String>,
    /// XREF canonical path -> assignment & shallowest expanded depth.
    visited_xrefs: HashMap<PathBuf, VisitedXref>,
    /// Active recursion chain for cycle detection messages.
    active_stack: Vec<PathBuf>,
    /// Bound XREF entities whose paths were already resolved against the XREF's source directory.
    handled_handles: HashSet<Handle>,
    /// Source folders of bound XREFs for SHX font fallback lookup.
    extra_font_dirs: Vec<PathBuf>,
    seen_dep_keys: HashMap<(DepKind, String), usize>,
    deps: Vec<DepEntry>,
    entries: Vec<PackagedFile>,
    entry_count: usize,
    notes: Vec<String>,
    total_bytes: usize,
    pending_raw_bytes: usize,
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
            handled_handles: HashSet::new(),
            extra_font_dirs: Vec::new(),
            seen_dep_keys: HashMap::new(),
            deps: Vec::new(),
            entries: Vec::new(),
            entry_count: 0,
            notes: Vec::new(),
            total_bytes: 0,
            pending_raw_bytes: 0,
        }
    }

    fn claim_reserved(&mut self, archive_path: &str) {
        self.claimed_lower.insert(archive_path.to_ascii_lowercase());
    }

    fn reserve_pending(&mut self, len: usize) -> Result<()> {
        if len > MAX_ENTRY_BYTES {
            return Err(bad(self.cmd, format!("dependency exceeds {} MiB entry limit", MAX_ENTRY_BYTES >> 20)));
        }
        let combined = self.total_bytes.saturating_add(self.pending_raw_bytes);
        let next = combined
            .checked_add(len)
            .filter(|n| *n <= MAX_TOTAL_BYTES)
            .ok_or_else(|| bad(self.cmd, format!("transmittal package exceeds {} MiB total size limit", MAX_TOTAL_BYTES >> 20)))?;
        let _ = next;
        self.pending_raw_bytes = self.pending_raw_bytes.saturating_add(len);
        Ok(())
    }

    fn release_pending(&mut self, len: usize) {
        self.pending_raw_bytes = self.pending_raw_bytes.saturating_sub(len);
    }

    fn allocate_archive_path(
        &mut self,
        kind: DepKind,
        raw_stored: &str,
        resolved: Option<&Path>,
        host: Option<&Path>,
        scope_dir: &str,
    ) -> Result<String> {
        let canon = resolved.map(normalized_key);
        if let Some(ref key) = canon
            && let Some(existing) = self.by_canonical.get(&(key.clone(), scope_dir.to_string()))
        {
            return Ok(existing.clone());
        }
        let file_name =
            resolved.and_then(|p| p.file_name()).and_then(|s| s.to_str()).map(ToString::to_string).unwrap_or_else(|| stored_file_name(raw_stored));
        let proposed = self.propose_path(kind, raw_stored, resolved, host, scope_dir, &file_name);
        let assigned = self.claim_unique(kind, proposed, &file_name, scope_dir)?;
        if let Some(key) = canon {
            self.by_canonical.insert((key, scope_dir.to_string()), assigned.clone());
        }
        Ok(assigned)
    }

    fn propose_path(
        &self,
        kind: DepKind,
        raw_stored: &str,
        resolved: Option<&Path>,
        host: Option<&Path>,
        scope_dir: &str,
        file_name: &str,
    ) -> String {
        match self.opts.path_mode {
            PathMode::Flat => file_name.to_string(),
            PathMode::Organized => scoped_organized_join(kind, scope_dir, file_name),
            PathMode::Keep => {
                if let Some(kept) = keep_relative_path(raw_stored, resolved, host, &self.root_folder) {
                    let inside_scope = scope_dir.is_empty() || kept.strip_prefix(scope_dir).is_some_and(|rest| rest.starts_with('/'));
                    if inside_scope { kept } else { scoped_organized_join(kind, scope_dir, file_name) }
                } else {
                    scoped_organized_join(kind, scope_dir, file_name)
                }
            }
        }
    }

    fn conflicts_with_claimed(&self, candidate_lower: &str) -> bool {
        self.claimed_lower.iter().any(|existing| {
            existing == candidate_lower
                || existing.strip_prefix(candidate_lower).is_some_and(|rest| rest.starts_with('/'))
                || candidate_lower.strip_prefix(existing.as_str()).is_some_and(|rest| rest.starts_with('/'))
        })
    }

    fn claim_unique(&mut self, kind: DepKind, proposed: String, file_name: &str, scope_dir: &str) -> Result<String> {
        let clean = safe_relative_archive_path(&proposed).ok_or_else(|| bad(self.cmd, format!("unsafe archive path `{proposed}`")))?;
        let base = if self.conflicts_with_claimed(&clean.to_ascii_lowercase()) && !self.claimed_lower.contains(&clean.to_ascii_lowercase()) {
            scoped_organized_join(kind, scope_dir, file_name)
        } else {
            clean
        };
        if !self.conflicts_with_claimed(&base.to_ascii_lowercase()) {
            self.claimed_lower.insert(base.to_ascii_lowercase());
            return Ok(base);
        }
        let (stem, ext) = split_archive_name(&base);
        for n in 2..=MAX_PACKAGE_FILES + 10 {
            let candidate = if ext.is_empty() { format!("{stem}_{n}") } else { format!("{stem}_{n}.{ext}") };
            let cand_lower = candidate.to_ascii_lowercase();
            if !craft_zip::has_traversal_component(&candidate) && !self.conflicts_with_claimed(&cand_lower) {
                self.claimed_lower.insert(cand_lower);
                return Ok(candidate);
            }
        }
        Err(bad(self.cmd, format!("too many filename collisions for `{base}`")))
    }

    fn push_packaged_bytes(&mut self, archive_path: String, bytes: Vec<u8>) -> Result<Option<usize>> {
        if self.entry_count + 1 >= MAX_PACKAGE_FILES {
            return Err(bad(self.cmd, format!("transmittal package exceeds {MAX_PACKAGE_FILES} files")));
        }
        if bytes.len() > MAX_ENTRY_BYTES {
            return Err(bad(self.cmd, format!("{archive_path} exceeds {} MiB entry limit", MAX_ENTRY_BYTES >> 20)));
        }
        let next_total = self
            .total_bytes
            .checked_add(self.pending_raw_bytes)
            .and_then(|n| n.checked_add(bytes.len()))
            .filter(|t| *t <= MAX_TOTAL_BYTES)
            .ok_or_else(|| bad(self.cmd, format!("transmittal package exceeds {} MiB total size limit", MAX_TOTAL_BYTES >> 20)))?;
        let _ = next_total;
        self.total_bytes = self.total_bytes.saturating_add(bytes.len());
        self.entry_count += 1;
        if self.include_bytes {
            let idx = self.entries.len();
            self.entries.push(PackagedFile { archive_path, bytes });
            Ok(Some(idx))
        } else {
            Ok(None)
        }
    }

    fn replace_packaged_bytes(&mut self, entry_idx: Option<usize>, prev_bytes: usize, archive_path: &str, bytes: Vec<u8>) -> Result<()> {
        if bytes.len() > MAX_ENTRY_BYTES {
            return Err(bad(self.cmd, format!("{archive_path} exceeds {} MiB entry limit", MAX_ENTRY_BYTES >> 20)));
        }
        let base_total = self.total_bytes.saturating_sub(prev_bytes);
        let next_total = base_total
            .checked_add(self.pending_raw_bytes)
            .and_then(|n| n.checked_add(bytes.len()))
            .filter(|t| *t <= MAX_TOTAL_BYTES)
            .ok_or_else(|| bad(self.cmd, format!("transmittal package exceeds {} MiB total size limit", MAX_TOTAL_BYTES >> 20)))?;
        let _ = next_total;
        self.total_bytes = base_total.saturating_add(bytes.len());
        if let Some(idx) = entry_idx
            && let Some(slot) = self.entries.get_mut(idx)
        {
            slot.bytes = bytes;
        }
        Ok(())
    }

    fn record_dep(&mut self, source_drawing: &str, entry: DepEntry) -> usize {
        let key_path = entry.archive_path.as_ref().map(|p| format!("arch:{}", p.to_ascii_lowercase())).unwrap_or_else(|| {
            format!("src:{}\0{}", source_drawing.to_ascii_lowercase(), entry.resolved_path.clone().unwrap_or_else(|| entry.stored_path.clone()))
        });
        if let Some(&idx) = self.seen_dep_keys.get(&(entry.kind, key_path.clone())) {
            return idx;
        }
        let idx = self.deps.len();
        self.seen_dep_keys.insert((entry.kind, key_path), idx);
        self.deps.push(entry);
        idx
    }
}

fn root_drawing_name(path: Option<&str>) -> String {
    let raw = path.and_then(|p| Path::new(p).file_name()).and_then(|s| s.to_str()).unwrap_or("Drawing.dxf");
    let clean = stored_file_name(raw);
    if clean.eq_ignore_ascii_case(REPORT_NAME) { format!("drawing_{clean}") } else { clean }
}

fn scoped_organized_join(kind: DepKind, scope_dir: &str, file_name: &str) -> String {
    let sub = kind.subfolder();
    match (scope_dir.is_empty(), sub.is_empty()) {
        (true, true) => file_name.to_string(),
        (true, false) => format!("{sub}/{file_name}"),
        (false, true) => format!("{scope_dir}/{file_name}"),
        (false, false) => format!("{scope_dir}/{sub}/{file_name}"),
    }
}

fn drawing_dir_str(archive_path: &str) -> &str {
    match archive_path.rfind('/') {
        Some(idx) => &archive_path[..idx],
        None => "",
    }
}

fn keep_relative_path(raw_stored: &str, resolved: Option<&Path>, host: Option<&Path>, root_folder: &Option<PathBuf>) -> Option<String> {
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
        && (resolved.is_none() || root_folder.is_none())
    {
        return Some(safe);
    }
    None
}

fn is_host_block(b: &cadcraft_doc::Block) -> bool {
    b.xref_path.is_none() && !b.name.contains('|')
}

fn split_archive_name(path: &str) -> (&str, &str) {
    let file = match path.rfind('/') {
        Some(idx) => &path[idx + 1..],
        None => path,
    };
    let lower = file.to_ascii_lowercase();
    for compound in [".ctb.json", ".stb.json"] {
        if lower.ends_with(compound) && file.len() > compound.len() {
            let abs_dot = path.len() - compound.len();
            return (&path[..abs_dot], &path[abs_dot + 1..]);
        }
    }
    match file.rfind('.') {
        Some(dot) if dot > 0 => {
            let abs_dot = path.len() - file.len() + dot;
            (&path[..abs_dot], &path[abs_dot + 1..])
        }
        _ => (path, ""),
    }
}

/// Resolve and rewrite assets belonging to loaded XREFs against each XREF's own source directory
/// before [`bind_loaded_xrefs`] promotes their blocks into the host drawing.
fn prepare_bound_xref_assets(ctx: &mut CollectCtx<'_>, d: &mut Drawing, host: Option<&Path>, root_archive: &str) -> Result<()> {
    let mut keys: Vec<(String, String)> = d
        .blocks
        .values()
        .filter(|b| b.xref_path.is_some() && b.xref_status == XrefStatus::Loaded)
        .filter_map(|b| b.xref_path.as_ref().map(|p| (b.name.clone(), p.clone())))
        .collect();
    keys.sort_by(|a, b| a.0.cmp(&b.0));

    for (block_name, stored) in keys {
        let Ok(xref_file) = super::super::blocks::xref::load::find(&stored, host, false) else {
            continue;
        };
        if let Some(parent) = xref_file.parent().filter(|p| !p.as_os_str().is_empty())
            && !ctx.extra_font_dirs.iter().any(|d| d == parent)
        {
            ctx.extra_font_dirs.push(parent.to_path_buf());
        }
        let Some(blk) = d.blocks.get(&block_name).cloned() else { continue };
        let img_rewrites = resolve_store_images(ctx, &blk.entities, Some(&xref_file), root_archive)?;
        let link_rewrites =
            if ctx.opts.include_data_links { resolve_store_links(ctx, &blk.entities, Some(&xref_file), root_archive, 0)? } else { HashMap::new() };
        if let Some(blk_mut) = d.blocks.get_mut(&block_name) {
            let store = &mut Arc::make_mut(blk_mut).entities;
            apply_image_rewrites_in_store(store, &img_rewrites, None, Some(&mut ctx.handled_handles));
            apply_link_rewrites_in_store(store, &link_rewrites, None, Some(&mut ctx.handled_handles));
        }
    }
    Ok(())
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
        collect_fonts(ctx, d, host, archive_path)?;
    }
    if ctx.opts.include_plot_styles {
        collect_plot_styles(ctx, d, archive_path)?;
    }
    if ctx.opts.include_data_links {
        collect_data_links(ctx, d, host, archive_path, depth)?;
    }
    Ok(())
}

fn collect_xrefs(ctx: &mut CollectCtx<'_>, d: &mut Drawing, host: Option<&Path>, drawing_archive: &str, depth: usize) -> Result<()> {
    let mut block_names: Vec<(String, String)> = d
        .blocks
        .values()
        .filter_map(|b| {
            let p = b.xref_path.as_ref()?;
            if depth > 0 && b.xref_overlay {
                return None;
            }
            Some((b.name.clone(), p.clone()))
        })
        .collect();
    block_names.sort_by(|a, b| a.0.cmp(&b.0));

    for (block_name, stored) in block_names {
        let Some(new_stored) = collect_one_xref(ctx, &stored, host, drawing_archive, depth)? else {
            continue;
        };
        if (ctx.opts.path_mode != PathMode::Keep || new_stored != stored)
            && let Some(blk) = d.blocks.get_mut(&block_name)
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
            if let Some(prev) = ctx.visited_xrefs.get(&key).cloned() {
                if ctx.active_stack.contains(&key) {
                    ctx.notes.push(format!("circular xref reference skipped re-traversal: {stored}"));
                    return Ok(Some(relative_archive_path(drawing_archive, &prev.archive_path)));
                }
                if depth >= prev.depth {
                    return Ok(Some(relative_archive_path(drawing_archive, &prev.archive_path)));
                }
                let raw_bytes = read_file_bytes(ctx.cmd, &found)?;
                let raw_len = raw_bytes.len();
                ctx.reserve_pending(raw_len)?;
                ctx.active_stack.push(key.clone());
                let res = package_xref_bytes(ctx, &found, &prev.archive_path, raw_bytes, depth);
                ctx.active_stack.pop();
                ctx.release_pending(raw_len);
                let final_bytes = res?;
                let byte_len = final_bytes.len();
                ctx.replace_packaged_bytes(prev.entry_idx, prev.prev_bytes, &prev.archive_path, final_bytes)?;
                if let Some(dep_idx) = prev.dep_idx
                    && let Some(dep) = ctx.deps.get_mut(dep_idx)
                {
                    dep.bytes = Some(byte_len);
                }
                ctx.visited_xrefs.insert(key, VisitedXref { depth, prev_bytes: byte_len, ..prev.clone() });
                return Ok(Some(relative_archive_path(drawing_archive, &prev.archive_path)));
            }

            if depth >= MAX_BLOCK_DEPTH {
                ctx.notes.push(format!("xref nesting depth limit ({MAX_BLOCK_DEPTH}) reached at {stored}"));
                return Ok(None);
            }

            let raw_bytes = read_file_bytes(ctx.cmd, &found)?;
            let raw_len = raw_bytes.len();
            ctx.reserve_pending(raw_len)?;
            let target_archive = ctx.allocate_archive_path(DepKind::Xref, stored, Some(&found), host, "")?;
            ctx.visited_xrefs
                .insert(key.clone(), VisitedXref { archive_path: target_archive.clone(), depth, entry_idx: None, dep_idx: None, prev_bytes: 0 });
            ctx.active_stack.push(key.clone());

            let res = package_xref_bytes(ctx, &found, &target_archive, raw_bytes, depth);
            ctx.active_stack.pop();
            ctx.release_pending(raw_len);
            let final_bytes = res?;

            let byte_len = final_bytes.len();
            let entry_idx = ctx.push_packaged_bytes(target_archive.clone(), final_bytes)?;
            let dep_idx = ctx.record_dep(
                drawing_archive,
                DepEntry {
                    kind: DepKind::Xref,
                    stored_path: stored.to_string(),
                    resolved_path: Some(found.to_string_lossy().into_owned()),
                    archive_path: Some(target_archive.clone()),
                    status: DepStatus::Found,
                    bytes: Some(byte_len),
                    detail: None,
                },
            );
            ctx.visited_xrefs
                .insert(key, VisitedXref { archive_path: target_archive.clone(), depth, entry_idx, dep_idx: Some(dep_idx), prev_bytes: byte_len });
            Ok(Some(relative_archive_path(drawing_archive, &target_archive)))
        }
        Err(missing) => {
            ctx.record_dep(drawing_archive, missing_dep(DepKind::Xref, stored, missing));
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
    match write_drawing_bytes(ctx.cmd, &mut child, archive_path, &ctx.opts.save_as, hooks, false) {
        Ok((rewritten, notes)) => {
            ctx.notes.extend(notes);
            Ok(rewritten)
        }
        Err(err) => {
            ctx.notes.push(format!("could not re-serialize xref `{}` ({err}); packaged verbatim", found.display()));
            Ok(raw_bytes)
        }
    }
}

fn collect_images(ctx: &mut CollectCtx<'_>, d: &mut Drawing, host: Option<&Path>, drawing_archive: &str) -> Result<()> {
    let paths: Vec<String> = collect_entity_paths(d, &ctx.handled_handles, |k| match k {
        EntityKind::Image(img) if !img.path.trim().is_empty() => Some(img.path.clone()),
        _ => None,
    });

    let rewrites = resolve_image_paths(ctx, &paths, host, drawing_archive)?;
    if !rewrites.is_empty() {
        apply_image_rewrites_in_store(&mut d.model, &rewrites, None, None);
        for layout in &mut d.layouts {
            apply_image_rewrites_in_store(&mut layout.entities, &rewrites, None, None);
        }
        let block_keys: Vec<String> = d.blocks.values().filter(|b| is_host_block(b)).map(|b| b.name.clone()).collect();
        for key in block_keys {
            if let Some(blk) = d.blocks.get(&key)
                && store_needs_image_rewrite(&blk.entities, &rewrites, Some(&ctx.handled_handles))
                && let Some(blk_mut) = d.blocks.get_mut(&key)
            {
                apply_image_rewrites_in_store(&mut Arc::make_mut(blk_mut).entities, &rewrites, Some(&ctx.handled_handles), None);
            }
        }
    }
    Ok(())
}

fn resolve_store_images(
    ctx: &mut CollectCtx<'_>,
    store: &cadcraft_doc::EntityStore,
    host: Option<&Path>,
    drawing_archive: &str,
) -> Result<HashMap<String, String>> {
    let paths: Vec<String> = store
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Image(img) if !img.path.trim().is_empty() => Some(img.path.clone()),
            _ => None,
        })
        .collect();
    resolve_image_paths(ctx, &paths, host, drawing_archive)
}

fn resolve_image_paths(ctx: &mut CollectCtx<'_>, paths: &[String], host: Option<&Path>, drawing_archive: &str) -> Result<HashMap<String, String>> {
    let mut rewrites = HashMap::new();
    for stored in paths {
        if rewrites.contains_key(stored) {
            continue;
        }
        match super::super::blocks::xref::load::find(stored, host, false) {
            Ok(found) => {
                let archive_path = package_disk_dep(ctx, drawing_archive, DepKind::Image, stored, &found, host, "")?;
                rewrites.insert(stored.clone(), relative_archive_path(drawing_archive, &archive_path));
            }
            Err(missing) => {
                ctx.record_dep(drawing_archive, missing_dep(DepKind::Image, stored, missing));
            }
        }
    }
    Ok(rewrites)
}

fn store_needs_image_rewrite(store: &cadcraft_doc::EntityStore, rewrites: &HashMap<String, String>, skip: Option<&HashSet<Handle>>) -> bool {
    store.iter().any(|e| {
        if skip.is_some_and(|s| s.contains(&e.handle)) {
            return false;
        }
        matches!(&e.kind, EntityKind::Image(img) if rewrites.get(&img.path).is_some_and(|next| *next != img.path))
    })
}

fn apply_image_rewrites_in_store(
    store: &mut cadcraft_doc::EntityStore,
    rewrites: &HashMap<String, String>,
    skip: Option<&HashSet<Handle>>,
    mut handled: Option<&mut HashSet<Handle>>,
) {
    let mut to_mark = Vec::new();
    let mut targets = Vec::new();
    for e in store.iter() {
        if skip.is_some_and(|s| s.contains(&e.handle)) {
            continue;
        }
        if let EntityKind::Image(img) = &e.kind
            && let Some(next) = rewrites.get(&img.path)
        {
            to_mark.push(e.handle);
            if *next != img.path {
                targets.push(e.handle);
            }
        }
    }
    if let Some(ref mut set) = handled {
        set.extend(to_mark);
    }
    for h in targets {
        store.modify(h, |e| {
            if let EntityKind::Image(img) = &mut e.kind
                && let Some(next) = rewrites.get(&img.path)
            {
                img.path = next.clone();
            }
        });
    }
}

fn collect_fonts(ctx: &mut CollectCtx<'_>, d: &mut Drawing, host: Option<&Path>, drawing_archive: &str) -> Result<()> {
    let mut names = Vec::new();
    for style in &d.text_styles {
        let trimmed = style.font.trim();
        if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case(cadcraft_fonts::BUILTIN_FONT) {
            let explicit = trimmed.to_ascii_lowercase().ends_with(".shx");
            let extensionless = !stored_file_name(trimmed).contains('.');
            if explicit || extensionless {
                names.push((style.font.clone(), false, explicit));
            }
        }
        if !style.big_font.trim().is_empty() {
            names.push((style.big_font.clone(), true, true));
        }
    }

    let mut rewrites: HashMap<String, String> = HashMap::new();
    for (raw, is_big, required) in names {
        if rewrites.contains_key(&raw) {
            continue;
        }
        match find_shx_font(&raw, host, is_big, !required, &ctx.extra_font_dirs) {
            FontLookup::Found(found) => {
                let archive_path = package_disk_dep(ctx, drawing_archive, DepKind::Font, &raw, &found, host, "")?;
                let target_name = stored_file_name(&archive_path);
                let orig_base = stored_file_name(&raw);
                if ctx.opts.path_mode != PathMode::Keep || raw.contains(['/', '\\']) || !required || !target_name.eq_ignore_ascii_case(&orig_base) {
                    rewrites.insert(raw, target_name);
                }
            }
            FontLookup::Refused(reason) if required => {
                ctx.record_dep(
                    drawing_archive,
                    DepEntry {
                        kind: DepKind::Font,
                        stored_path: raw,
                        resolved_path: None,
                        archive_path: None,
                        status: DepStatus::Refused,
                        bytes: None,
                        detail: Some(reason),
                    },
                );
            }
            FontLookup::Missing if required => {
                ctx.record_dep(
                    drawing_archive,
                    DepEntry {
                        kind: DepKind::Font,
                        stored_path: raw,
                        resolved_path: None,
                        archive_path: None,
                        status: DepStatus::Missing,
                        bytes: None,
                        detail: Some("SHX font file not found".into()),
                    },
                );
            }
            FontLookup::Missing | FontLookup::Refused(_) => {}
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

fn collect_plot_styles(ctx: &mut CollectCtx<'_>, d: &mut Drawing, drawing_archive: &str) -> Result<()> {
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

    let ext = super::super::plotstyle_folder::file_name("");
    let mut rewrites: HashMap<String, String> = HashMap::new();
    for raw in table_names {
        let name_lower = raw.trim().to_ascii_lowercase();
        let in_drawing_or_folder = d.plot_style_tables.iter().any(|t| t.name.eq_ignore_ascii_case(raw.trim()))
            || cadcraft_doc::plot_style_folder_table(raw.trim()).is_some();
        let is_builtin = BUILTIN_PLOT_STYLE_TABLES.iter().any(|b| b.eq_ignore_ascii_case(raw.trim()));
        if is_builtin && !in_drawing_or_folder {
            continue;
        }
        match cadcraft_doc::plot_style_table(d, raw.trim()) {
            Some(mut table) => {
                let orig_text = table.to_file_text();
                let dedup_key = (name_lower, orig_text.clone());
                let archive_path = if let Some(existing) = ctx.by_plot_style.get(&dedup_key) {
                    existing.clone()
                } else {
                    let file_name = super::super::plotstyle_folder::file_name(&table.name);
                    let archive_path = ctx.allocate_archive_path(DepKind::PlotStyle, &file_name, None, None, "")?;
                    let target_file = stored_file_name(&archive_path);
                    let target_name = target_file.strip_suffix(&ext).unwrap_or(&target_file).to_string();
                    let bytes = if target_name.eq_ignore_ascii_case(&table.name) {
                        orig_text.into_bytes()
                    } else {
                        table.name = target_name.clone();
                        table.to_file_text().into_bytes()
                    };
                    let byte_len = bytes.len();
                    ctx.by_plot_style.insert(dedup_key, archive_path.clone());
                    ctx.push_packaged_bytes(archive_path.clone(), bytes)?;
                    ctx.record_dep(
                        drawing_archive,
                        DepEntry {
                            kind: DepKind::PlotStyle,
                            stored_path: target_name,
                            resolved_path: None,
                            archive_path: Some(archive_path.clone()),
                            status: DepStatus::Found,
                            bytes: Some(byte_len),
                            detail: None,
                        },
                    );
                    archive_path
                };
                let target_file = stored_file_name(&archive_path);
                let target_name = target_file.strip_suffix(&ext).unwrap_or(&target_file).to_string();
                if !target_name.eq_ignore_ascii_case(raw.trim()) {
                    rewrites.insert(raw.trim().to_ascii_lowercase(), target_name);
                }
            }
            None => {
                ctx.record_dep(
                    drawing_archive,
                    DepEntry {
                        kind: DepKind::PlotStyle,
                        stored_path: raw,
                        resolved_path: None,
                        archive_path: None,
                        status: DepStatus::Missing,
                        bytes: None,
                        detail: Some("plot style table not found".into()),
                    },
                );
            }
        }
    }
    if !rewrites.is_empty() {
        if let Some(page) = &mut d.model_page
            && let Some(next) = rewrites.get(&page.plot_style_table.trim().to_ascii_lowercase())
        {
            page.plot_style_table = next.clone();
        }
        for layout in &mut d.layouts {
            if let Some(next) = rewrites.get(&layout.page.plot_style_table.trim().to_ascii_lowercase()) {
                layout.page.plot_style_table = next.clone();
            }
        }
        for table in &mut d.plot_style_tables {
            if let Some(next) = rewrites.get(&table.name.trim().to_ascii_lowercase()) {
                table.name = next.clone();
            }
        }
    }
    Ok(())
}

fn collect_data_links(ctx: &mut CollectCtx<'_>, d: &mut Drawing, host: Option<&Path>, drawing_archive: &str, depth: usize) -> Result<()> {
    let paths: Vec<String> = collect_entity_paths(d, &ctx.handled_handles, |k| match k {
        EntityKind::Table(t) => t.data_link.as_ref().map(|dl| dl.path.clone()).filter(|p| !p.trim().is_empty()),
        _ => None,
    });

    let rewrites = resolve_link_paths(ctx, &paths, host, drawing_archive, depth)?;
    if !rewrites.is_empty() {
        apply_link_rewrites_in_store(&mut d.model, &rewrites, None, None);
        for layout in &mut d.layouts {
            apply_link_rewrites_in_store(&mut layout.entities, &rewrites, None, None);
        }
        let block_keys: Vec<String> = d.blocks.values().filter(|b| is_host_block(b)).map(|b| b.name.clone()).collect();
        for key in block_keys {
            if let Some(blk) = d.blocks.get(&key)
                && store_needs_link_rewrite(&blk.entities, &rewrites, Some(&ctx.handled_handles))
                && let Some(blk_mut) = d.blocks.get_mut(&key)
            {
                apply_link_rewrites_in_store(&mut Arc::make_mut(blk_mut).entities, &rewrites, Some(&ctx.handled_handles), None);
            }
        }
    }
    Ok(())
}

fn resolve_store_links(
    ctx: &mut CollectCtx<'_>,
    store: &cadcraft_doc::EntityStore,
    host: Option<&Path>,
    drawing_archive: &str,
    depth: usize,
) -> Result<HashMap<String, String>> {
    let paths: Vec<String> = store
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Table(t) => t.data_link.as_ref().map(|dl| dl.path.clone()).filter(|p| !p.trim().is_empty()),
            _ => None,
        })
        .collect();
    resolve_link_paths(ctx, &paths, host, drawing_archive, depth)
}

fn resolve_link_paths(
    ctx: &mut CollectCtx<'_>,
    paths: &[String],
    host: Option<&Path>,
    drawing_archive: &str,
    depth: usize,
) -> Result<HashMap<String, String>> {
    let folder = crate::doc_path::drawing_folder(host);
    let child_dir = if depth > 0 { drawing_dir_str(drawing_archive) } else { "" };
    let mut rewrites = HashMap::new();
    for stored in paths {
        if rewrites.contains_key(stored) {
            continue;
        }
        match resolve_data_link(stored, host, folder.as_deref(), ctx.chosen_links) {
            LinkLookup::Found(found) => {
                let scope_dir = if depth > 0 {
                    match ctx.opts.path_mode {
                        PathMode::Organized => child_dir,
                        PathMode::Keep => {
                            let kept = keep_relative_path(stored, Some(&found), host, &ctx.root_folder);
                            let inside_child = child_dir.is_empty()
                                || kept.as_deref().is_some_and(|rel| rel.strip_prefix(child_dir).is_some_and(|rest| rest.starts_with('/')));
                            if inside_child { "" } else { child_dir }
                        }
                        PathMode::Flat => "",
                    }
                } else {
                    ""
                };
                let archive_path = package_disk_dep(ctx, drawing_archive, DepKind::DataLink, stored, &found, host, scope_dir)?;
                rewrites.insert(stored.clone(), relative_archive_path(drawing_archive, &archive_path));
            }
            LinkLookup::Refused(reason) => {
                ctx.record_dep(
                    drawing_archive,
                    DepEntry {
                        kind: DepKind::DataLink,
                        stored_path: stored.clone(),
                        resolved_path: None,
                        archive_path: None,
                        status: DepStatus::Refused,
                        bytes: None,
                        detail: Some(reason),
                    },
                );
            }
            LinkLookup::Missing(reason) => {
                ctx.record_dep(
                    drawing_archive,
                    DepEntry {
                        kind: DepKind::DataLink,
                        stored_path: stored.clone(),
                        resolved_path: None,
                        archive_path: None,
                        status: DepStatus::Missing,
                        bytes: None,
                        detail: Some(reason),
                    },
                );
            }
        }
    }
    Ok(rewrites)
}

fn store_needs_link_rewrite(store: &cadcraft_doc::EntityStore, rewrites: &HashMap<String, String>, skip: Option<&HashSet<Handle>>) -> bool {
    store.iter().any(|e| {
        if skip.is_some_and(|s| s.contains(&e.handle)) {
            return false;
        }
        matches!(&e.kind, EntityKind::Table(t) if t.data_link.as_ref().is_some_and(|dl| rewrites.get(&dl.path).is_some_and(|next| *next != dl.path)))
    })
}

fn apply_link_rewrites_in_store(
    store: &mut cadcraft_doc::EntityStore,
    rewrites: &HashMap<String, String>,
    skip: Option<&HashSet<Handle>>,
    mut handled: Option<&mut HashSet<Handle>>,
) {
    let mut to_mark = Vec::new();
    let mut targets = Vec::new();
    for e in store.iter() {
        if skip.is_some_and(|s| s.contains(&e.handle)) {
            continue;
        }
        if let EntityKind::Table(t) = &e.kind
            && let Some(dl) = &t.data_link
            && let Some(next) = rewrites.get(&dl.path)
        {
            to_mark.push(e.handle);
            if *next != dl.path {
                targets.push(e.handle);
            }
        }
    }
    if let Some(ref mut set) = handled {
        set.extend(to_mark);
    }
    for h in targets {
        store.modify(h, |e| {
            if let EntityKind::Table(t) = &mut e.kind
                && let Some(dl) = &mut t.data_link
                && let Some(next) = rewrites.get(&dl.path)
            {
                dl.path = next.clone();
            }
        });
    }
}

fn package_disk_dep(
    ctx: &mut CollectCtx<'_>,
    drawing_archive: &str,
    kind: DepKind,
    stored: &str,
    found: &Path,
    host: Option<&Path>,
    scope_dir: &str,
) -> Result<String> {
    let key = normalized_key(found);
    if let Some(existing) = ctx.by_canonical.get(&(key, scope_dir.to_string())).cloned() {
        return Ok(existing);
    }
    let bytes = read_file_bytes(ctx.cmd, found)?;
    let byte_len = bytes.len();
    let archive_path = ctx.allocate_archive_path(kind, stored, Some(found), host, scope_dir)?;
    ctx.push_packaged_bytes(archive_path.clone(), bytes)?;
    ctx.record_dep(
        drawing_archive,
        DepEntry {
            kind,
            stored_path: stored.to_string(),
            resolved_path: Some(found.to_string_lossy().into_owned()),
            archive_path: Some(archive_path.clone()),
            status: DepStatus::Found,
            bytes: Some(byte_len),
            detail: None,
        },
    );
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

fn collect_entity_paths(d: &Drawing, skip: &HashSet<Handle>, extract: impl Fn(&EntityKind) -> Option<String>) -> Vec<String> {
    let mut out = Vec::new();
    for e in d.model.iter().filter(|e| !skip.contains(&e.handle)) {
        if let Some(p) = extract(&e.kind) {
            out.push(p);
        }
    }
    for layout in &d.layouts {
        for e in layout.entities.iter().filter(|e| !skip.contains(&e.handle)) {
            if let Some(p) = extract(&e.kind) {
                out.push(p);
            }
        }
    }
    for b in d.blocks.values().filter(|b| is_host_block(b)) {
        for e in b.entities.iter().filter(|e| !skip.contains(&e.handle)) {
            if let Some(p) = extract(&e.kind) {
                out.push(p);
            }
        }
    }
    out
}

enum FontLookup {
    Found(PathBuf),
    Missing,
    Refused(String),
}

fn find_shx_font(raw: &str, host: Option<&Path>, is_big: bool, add_shx_ext: bool, extra_dirs: &[PathBuf]) -> FontLookup {
    let trimmed = raw.trim();
    let with_ext = if (is_big || add_shx_ext) && !trimmed.to_ascii_lowercase().ends_with(".shx") && !stored_file_name(trimmed).contains('.') {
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
        let fonts_sub = parent.join("Fonts");
        if is_real_dir(&fonts_sub) {
            dirs.push(fonts_sub);
        }
        dirs.push(parent.to_path_buf());
    }
    dirs.extend(extra_dirs.iter().cloned());
    for entry in cadcraft_fonts::shx::search_path().split(';') {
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

fn is_real_dir(path: &Path) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        path.is_dir()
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

fn write_drawing_bytes(
    cmd: &str,
    d: &mut Drawing,
    archive_name: &str,
    opts: &SaveAs,
    hooks: &IoHooks,
    is_root: bool,
) -> Result<(Vec<u8>, Vec<String>)> {
    let is_dxf = Format::from_path(archive_name) == Some(Format::Dxf);
    if is_root && opts.binary && !is_dxf {
        return Err(bad(cmd, "binary applies to DXF files only"));
    }
    let eff = if !is_root && opts.binary && !is_dxf { SaveAs { binary: false, ..*opts } } else { *opts };
    if eff.portable_fonts {
        d.portable_fonts = true;
    }
    let version = eff.version.unwrap_or_else(|| super::super::file::own_version(d, archive_name));
    let lost = super::super::file::lost_writing(d, archive_name, version);
    let mut notes = Vec::new();
    if let Some(msg) = super::super::file::lost_message(archive_name, version, &lost) {
        notes.push(format!("{archive_name}: {msg}"));
    }
    if super::super::file::drops_unknown(archive_name) {
        for note in super::super::file::dwg_notes(d) {
            notes.push(format!("{archive_name}: {note}"));
        }
    }
    if eff.version.is_none() && !eff.binary {
        let (bytes, writer_notes) = super::super::file::write_noted(hooks, d, archive_name).map_err(|e| bad(cmd, e))?;
        for note in writer_notes {
            notes.push(format!("{archive_name}: {note}"));
        }
        Ok((bytes, notes))
    } else {
        let w =
            super::super::file::write_as().ok_or_else(|| bad(cmd, "saving at a chosen version or as binary DXF is not available in this build"))?;
        let bytes = w(d, archive_name, &eff).map_err(|e| bad(cmd, e))?;
        Ok((bytes, notes))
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
