//! Implementation of `SHEETSET` sub-actions: CRUD, renumbering, attribute synchronization,
//! batch PDF publishing, and multi-sheet eTransmit packaging.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use cadcraft_doc::{Drawing, EntityKind, EntityStore};
use serde_json::{Value, json};

use super::super::bad;
use super::super::blocks::attedit::set_value as set_attrib_value;
use super::super::etransmit::{
    self, DepEntry, DepKind, DepStatus, MAX_PACKAGE_FILES, MAX_TOTAL_BYTES, PackageFormat, PackagedFile, PlanSummary, REPORT_NAME, TransmittalPlan,
};
use super::model::{
    CSET_VERSION, MAX_CSET_FILE_BYTES, MAX_CUSTOM_PROPS, MAX_SHEETS, MAX_SUBSETS, MAX_TEXT_LEN, Sheet, SheetSet, SheetSetState, Subset,
};
use super::{map_engine_err, opt_path_str, opt_str, req_path_str, req_str, strict_bool};
use crate::{Result, Session};

pub(super) fn info_json(s: &Session) -> Value {
    match &s.sheet_set {
        Some(st) => json!({
            "open": true,
            "path": st.file_path,
            "dirty": st.dirty,
            "sheetSet": st.data,
        }),
        None => json!({
            "open": false,
            "dirty": false,
        }),
    }
}

fn require_state_mut<'a>(s: &'a mut Session, cmd: &str) -> Result<&'a mut SheetSetState> {
    s.sheet_set.as_mut().ok_or_else(|| bad(cmd, "no sheet set is open (use `new` or `open` first)"))
}

pub(super) fn run_new(s: &mut Session, cmd: &str, p: &Value) -> Result<Value> {
    let name = opt_str(cmd, p, "name")?.unwrap_or_else(|| "New Sheet Set".into());
    let description = opt_str(cmd, p, "description")?.unwrap_or_default();
    let root_folder = opt_path_str(cmd, p, "rootFolder")?;
    let save_path = opt_path_str(cmd, p, "path")?;
    let overwrite = strict_bool(cmd, p, "overwrite", true)?;

    let data = SheetSet { version: CSET_VERSION, name, description, root_folder, ..SheetSet::default() };
    data.validate(cmd)?;
    let file_path = if let Some(raw_path) = save_path {
        let host = s.try_state().and_then(|st| st.path.clone());
        let resolved = resolve_output_path(cmd, host.as_deref(), &raw_path)?;
        let bytes = serialize_cset_bounded(cmd, &data)?;
        write_bytes_to_disk(cmd, &resolved, &bytes, overwrite)?;
        Some(resolved.to_string_lossy().into_owned())
    } else {
        None
    };

    s.sheet_set = Some(SheetSetState { file_path, dirty: false, revision: 0, data });
    Ok(info_json(s))
}

pub(super) fn run_open(s: &mut Session, cmd: &str, p: &Value) -> Result<Value> {
    let raw_path = req_path_str(cmd, p, "path")?;
    let base_hint = s.try_state().and_then(|st| st.file_path_str()).or_else(|| s.try_state().and_then(|st| st.path.as_deref()));
    let path = resolve_existing_path(cmd, base_hint, &raw_path)?;
    let bytes = read_capped_bytes(cmd, &path, MAX_CSET_FILE_BYTES)?;
    let data = SheetSet::from_bytes(cmd, &bytes)?;
    s.sheet_set = Some(SheetSetState { file_path: Some(path.to_string_lossy().into_owned()), dirty: false, revision: 0, data });
    Ok(info_json(s))
}

pub(super) fn run_save(s: &mut Session, cmd: &str, p: &Value) -> Result<Value> {
    let overwrite = strict_bool(cmd, p, "overwrite", true)?;
    let target = match opt_path_str(cmd, p, "path")? {
        Some(raw) => raw,
        None => require_state_mut(s, cmd)?.file_path.clone().ok_or_else(|| bad(cmd, "pass `path` when saving a new sheet set"))?,
    };
    save_to_path(s, cmd, &target, overwrite)?;
    Ok(info_json(s))
}

fn serialize_cset_bounded(cmd: &str, data: &SheetSet) -> Result<Vec<u8>> {
    data.validate(cmd)?;
    let bytes = serde_json::to_vec_pretty(data).map_err(|e| bad(cmd, format!("failed to serialize sheet set: {e}")))?;
    if bytes.len() > MAX_CSET_FILE_BYTES {
        return Err(bad(cmd, format!("serialized sheet set exceeds {MAX_CSET_FILE_BYTES} bytes")));
    }
    Ok(bytes)
}

fn save_to_path(s: &mut Session, cmd: &str, raw_path: &str, overwrite: bool) -> Result<()> {
    let host = s.try_state().and_then(|st| st.path.clone());
    let resolved = resolve_output_path(cmd, host.as_deref(), raw_path)?;
    let new_base = resolved.parent().filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf);
    let mut rebased = {
        let st = s.sheet_set.as_ref().ok_or_else(|| bad(cmd, "no sheet set is open"))?;
        st.data.clone()
    };
    let old_base = s
        .sheet_set
        .as_ref()
        .and_then(|st| st.file_path.as_deref())
        .and_then(|p| Path::new(p).parent())
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .or_else(|| host.as_deref().and_then(|p| Path::new(p).parent()).filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf));
    if let (Some(ob), Some(nb)) = (old_base.as_deref(), new_base.as_deref())
        && normalized_cmp_path(&ob.to_string_lossy()) != normalized_cmp_path(&nb.to_string_lossy())
    {
        if let Some(ref mut rf) = rebased.root_folder {
            if Path::new(rf).is_relative() {
                *rf = rebase_rel_path(ob, nb, rf);
            }
        } else {
            for sh in &mut rebased.sheets {
                if Path::new(&sh.drawing_path).is_relative() {
                    sh.drawing_path = rebase_rel_path(ob, nb, &sh.drawing_path);
                }
            }
        }
    }
    let bytes = serialize_cset_bounded(cmd, &rebased)?;
    write_bytes_to_disk(cmd, &resolved, &bytes, overwrite)?;
    if let Some(st) = s.sheet_set.as_mut() {
        st.data = rebased;
        st.file_path = Some(resolved.to_string_lossy().into_owned());
        st.dirty = false;
        st.revision = st.revision.wrapping_add(1);
    }
    Ok(())
}

pub(super) fn run_update_meta(s: &mut Session, cmd: &str, p: &Value) -> Result<Value> {
    let name = opt_str(cmd, p, "name")?;
    let desc = p.get("description").map(|_| opt_str(cmd, p, "description")).transpose()?;
    let root = p.get("rootFolder").map(|_| opt_path_str(cmd, p, "rootFolder")).transpose()?;
    let ps = p.get("pageSetupOverride").map(|_| opt_str(cmd, p, "pageSetupOverride")).transpose()?;
    if ps.as_ref().is_some_and(Option::is_some) {
        return Err(bad(cmd, "page setup overrides are not supported during batch plot in this build"));
    }

    let st = require_state_mut(s, cmd)?;
    let mut candidate = st.data.clone();
    if let Some(n) = name {
        candidate.name = n;
    }
    if let Some(d) = desc {
        candidate.description = d.unwrap_or_default();
    }
    if let Some(r) = root {
        candidate.root_folder = r;
    }
    if let Some(o) = ps {
        candidate.page_setup_override = o;
    }
    candidate.validate(cmd)?;
    st.data = candidate;
    st.mark_dirty();
    Ok(info_json(s))
}

pub(super) fn run_add_subset(s: &mut Session, cmd: &str, p: &Value) -> Result<Value> {
    let name = req_str(cmd, p, "name")?;
    let given_id = opt_str(cmd, p, "id")?;
    let parent_id = opt_str(cmd, p, "parentId")?;

    let st = require_state_mut(s, cmd)?;
    if st.data.subsets.len() >= MAX_SUBSETS {
        return Err(bad(cmd, format!("at most {MAX_SUBSETS} subsets allowed")));
    }
    let id = given_id.unwrap_or_else(|| st.data.next_subset_id());
    if st.data.subsets.iter().any(|x| x.id == id) {
        return Err(bad(cmd, format!("subset `{id}` already exists")));
    }
    if let Some(pid) = &parent_id
        && !st.data.subsets.iter().any(|x| &x.id == pid)
    {
        return Err(bad(cmd, format!("unknown parent subset `{pid}`")));
    }
    let subset = Subset { id, name, parent_id };
    st.data.subsets.push(subset.clone());
    st.mark_dirty();
    let mut out = info_json(s);
    if let Some(obj) = out.as_object_mut() {
        obj.insert("subset".into(), json!(subset));
    }
    Ok(out)
}

pub(super) fn run_remove_subset(s: &mut Session, cmd: &str, p: &Value) -> Result<Value> {
    let id = req_str(cmd, p, "id")?;
    let st = require_state_mut(s, cmd)?;
    let Some(pos) = st.data.subsets.iter().position(|x| x.id == id) else {
        return Err(bad(cmd, format!("unknown subset `{id}`")));
    };
    let parent_fallback = st.data.subsets[pos].parent_id.clone();

    let mut drop_ids = HashSet::new();
    drop_ids.insert(id.clone());
    loop {
        let before = drop_ids.len();
        for sub in &st.data.subsets {
            if let Some(pid) = &sub.parent_id
                && drop_ids.contains(pid)
            {
                drop_ids.insert(sub.id.clone());
            }
        }
        if drop_ids.len() == before {
            break;
        }
    }

    st.data.subsets.retain(|x| !drop_ids.contains(&x.id));
    for sh in &mut st.data.sheets {
        if sh.subset_id.as_ref().is_some_and(|sid| drop_ids.contains(sid)) {
            sh.subset_id = parent_fallback.clone();
        }
    }
    st.mark_dirty();
    Ok(info_json(s))
}

pub(super) fn run_add_sheet(s: &mut Session, cmd: &str, p: &Value) -> Result<Value> {
    let drawing_path = req_path_str(cmd, p, "drawingPath")?;
    let subset_id = opt_str(cmd, p, "subsetId")?;
    let layout = opt_str(cmd, p, "layout")?;
    let description = opt_str(cmd, p, "description")?.unwrap_or_default();
    let revision = opt_str(cmd, p, "revision")?.unwrap_or_default();
    let given_id = opt_str(cmd, p, "id")?;
    let explicit_title = opt_str(cmd, p, "title")?;
    let explicit_number = opt_str(cmd, p, "number")?;

    let st = require_state_mut(s, cmd)?;
    if st.data.sheets.len() >= MAX_SHEETS {
        return Err(bad(cmd, format!("at most {MAX_SHEETS} sheets allowed")));
    }
    if let Some(sid) = &subset_id
        && !st.data.subsets.iter().any(|x| &x.id == sid)
    {
        return Err(bad(cmd, format!("unknown subset `{sid}`")));
    }
    let id = given_id.unwrap_or_else(|| st.data.next_sheet_id());
    if st.data.sheets.iter().any(|x| x.id == id) {
        return Err(bad(cmd, format!("sheet `{id}` already exists")));
    }
    let number = explicit_number.unwrap_or_else(|| next_sheet_number(&st.data.sheets));
    let title = explicit_title
        .unwrap_or_else(|| Path::new(&drawing_path).file_stem().and_then(|v| v.to_str()).filter(|v| !v.is_empty()).unwrap_or("Sheet").to_string());
    let sheet = Sheet { id, subset_id, number, title, description, drawing_path, layout, revision, properties: Default::default() };
    st.data.sheets.push(sheet.clone());
    st.mark_dirty();
    let mut out = info_json(s);
    if let Some(obj) = out.as_object_mut() {
        obj.insert("sheet".into(), json!(sheet));
    }
    Ok(out)
}

pub(super) fn run_update_sheet(s: &mut Session, cmd: &str, p: &Value) -> Result<Value> {
    let id = req_str(cmd, p, "id")?;
    let title = opt_str(cmd, p, "title")?;
    let number = p.get("number").map(|_| opt_str(cmd, p, "number")).transpose()?;
    let drawing_path = opt_path_str(cmd, p, "drawingPath")?;
    let layout = p.get("layout").map(|_| opt_str(cmd, p, "layout")).transpose()?;
    let subset_id = p.get("subsetId").map(|_| opt_str(cmd, p, "subsetId")).transpose()?;
    let description = p.get("description").map(|_| opt_str(cmd, p, "description")).transpose()?;
    let revision = p.get("revision").map(|_| opt_str(cmd, p, "revision")).transpose()?;

    let st = require_state_mut(s, cmd)?;
    if let Some(Some(sid)) = &subset_id
        && !st.data.subsets.iter().any(|x| &x.id == sid)
    {
        return Err(bad(cmd, format!("unknown subset `{sid}`")));
    }
    let Some(sh) = st.data.sheets.iter_mut().find(|x| x.id == id) else {
        return Err(bad(cmd, format!("unknown sheet `{id}`")));
    };
    if let Some(v) = title {
        sh.title = v;
    }
    if let Some(v) = number {
        sh.number = v.unwrap_or_default();
    }
    if let Some(v) = drawing_path {
        sh.drawing_path = v;
    }
    if let Some(v) = layout {
        sh.layout = v;
    }
    if let Some(v) = subset_id {
        sh.subset_id = v;
    }
    if let Some(v) = description {
        sh.description = v.unwrap_or_default();
    }
    if let Some(v) = revision {
        sh.revision = v.unwrap_or_default();
    }
    let updated = sh.clone();
    st.mark_dirty();
    let mut out = info_json(s);
    if let Some(obj) = out.as_object_mut() {
        obj.insert("sheet".into(), json!(updated));
    }
    Ok(out)
}

pub(super) fn run_remove_sheet(s: &mut Session, cmd: &str, p: &Value) -> Result<Value> {
    let id = req_str(cmd, p, "id")?;
    let st = require_state_mut(s, cmd)?;
    let before = st.data.sheets.len();
    st.data.sheets.retain(|x| x.id != id);
    if st.data.sheets.len() == before {
        return Err(bad(cmd, format!("unknown sheet `{id}`")));
    }
    st.mark_dirty();
    let mut out = info_json(s);
    if let Some(obj) = out.as_object_mut() {
        obj.insert("removed".into(), json!(id));
    }
    Ok(out)
}

pub(super) fn run_reorder_sheets(s: &mut Session, cmd: &str, p: &Value) -> Result<Value> {
    let arr = p.get("ids").and_then(Value::as_array).ok_or_else(|| bad(cmd, "pass `ids` array"))?;
    let mut ids = Vec::with_capacity(arr.len());
    for item in arr {
        let id = item.as_str().ok_or_else(|| bad(cmd, "`ids` entries must be strings"))?;
        ids.push(id.to_string());
    }
    let st = require_state_mut(s, cmd)?;
    if ids.len() != st.data.sheets.len() {
        return Err(bad(cmd, "`ids` must contain every sheet id exactly once"));
    }
    let existing: HashSet<&str> = st.data.sheets.iter().map(|sh| sh.id.as_str()).collect();
    let mut seen = HashSet::with_capacity(ids.len());
    for id in &ids {
        if !existing.contains(id.as_str()) || !seen.insert(id.as_str()) {
            return Err(bad(cmd, format!("invalid or duplicate sheet id `{id}` in `ids`")));
        }
    }
    let mut by_id: HashMap<String, Sheet> = st.data.sheets.drain(..).map(|sh| (sh.id.clone(), sh)).collect();
    let mut next = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(sh) = by_id.remove(&id) {
            next.push(sh);
        }
    }
    st.data.sheets = next;
    st.mark_dirty();
    Ok(info_json(s))
}

pub(super) fn run_renumber(s: &mut Session, cmd: &str, p: &Value) -> Result<Value> {
    let subset_id = opt_str(cmd, p, "subsetId")?;
    let prefix = opt_str(cmd, p, "prefix")?.unwrap_or_default();
    let start = match p.get("start") {
        None | Some(Value::Null) => 1u64,
        Some(Value::Number(n)) => n.as_u64().ok_or_else(|| bad(cmd, "`start` must be a non-negative integer"))?,
        Some(_) => return Err(bad(cmd, "`start` must be a non-negative integer")),
    };
    let pad = match p.get("pad") {
        None | Some(Value::Null) => 2usize,
        Some(Value::Number(n)) => {
            let v = n.as_u64().ok_or_else(|| bad(cmd, "`pad` must be an integer 0..=8"))?;
            usize::try_from(v).ok().filter(|&v| v <= 8).ok_or_else(|| bad(cmd, "`pad` must be 0..=8"))?
        }
        Some(_) => return Err(bad(cmd, "`pad` must be an integer 0..=8")),
    };

    let st = require_state_mut(s, cmd)?;
    if let Some(sid) = &subset_id
        && !st.data.subsets.iter().any(|x| &x.id == sid)
    {
        return Err(bad(cmd, format!("unknown subset `{sid}`")));
    }
    let indices: Vec<usize> = st
        .data
        .sheets
        .iter()
        .enumerate()
        .filter(|(_, sh)| subset_id.as_ref().is_none_or(|sid| sh.subset_id.as_ref() == Some(sid)))
        .map(|(i, _)| i)
        .collect();
    let mut planned = Vec::with_capacity(indices.len());
    if !indices.is_empty() {
        let span = u64::try_from(indices.len() - 1).map_err(|_| bad(cmd, "renumber range overflows `u64`"))?;
        if start.checked_add(span).is_none() {
            return Err(bad(cmd, "renumber range exceeds `u64::MAX`"));
        }
        let mut n = start;
        for _ in &indices {
            let formatted = format!("{prefix}{n:0width$}", width = pad);
            if formatted.len() > MAX_TEXT_LEN {
                return Err(bad(cmd, format!("formatted sheet number exceeds {MAX_TEXT_LEN} bytes")));
            }
            planned.push(formatted);
            n = n.saturating_add(1);
        }
    }
    let updated = indices.len();
    for (idx, num) in indices.into_iter().zip(planned) {
        if let Some(sh) = st.data.sheets.get_mut(idx) {
            sh.number = num;
        }
    }
    if updated > 0 {
        st.mark_dirty();
    }
    let mut out = info_json(s);
    if let Some(obj) = out.as_object_mut() {
        obj.insert("updated".into(), json!(updated));
    }
    Ok(out)
}

pub(super) fn run_set_property(s: &mut Session, cmd: &str, p: &Value) -> Result<Value> {
    let name = req_str(cmd, p, "name")?;
    let value = opt_str(cmd, p, "value")?;
    let sheet_id = opt_str(cmd, p, "sheetId")?;

    let st = require_state_mut(s, cmd)?;
    let target_map = match sheet_id {
        Some(sid) => {
            let sh = st.data.sheets.iter_mut().find(|x| x.id == sid).ok_or_else(|| bad(cmd, format!("unknown sheet `{sid}`")))?;
            &mut sh.properties
        }
        None => &mut st.data.properties,
    };
    match value {
        Some(v) => {
            if !target_map.contains_key(&name) && target_map.len() >= MAX_CUSTOM_PROPS {
                return Err(bad(cmd, format!("at most {MAX_CUSTOM_PROPS} custom properties allowed")));
            }
            target_map.insert(name, v);
        }
        None => {
            target_map.remove(&name);
        }
    }
    st.mark_dirty();
    Ok(info_json(s))
}

pub(super) fn run_sync_attributes(s: &mut Session, cmd: &str, p: &Value) -> Result<Value> {
    let filter_ids = sheet_id_filter(cmd, p)?;
    let (file_path, data) = {
        let st = s.sheet_set.as_ref().ok_or_else(|| bad(cmd, "no sheet set is open"))?;
        (st.file_path.clone(), st.data.clone())
    };
    let hooks = super::super::file::io().ok_or_else(|| bad(cmd, "file formats are not available in this build"))?;

    let targets = select_sheets(cmd, &data, filter_ids.as_ref())?;
    let mut processed = 0usize;
    let mut updated_attrs = 0usize;
    let mut skipped = Vec::new();

    for sheet in targets {
        let Ok(resolved) = resolve_sheet_drawing_path(cmd, file_path.as_deref(), data.root_folder.as_deref(), &sheet.drawing_path) else {
            skipped.push(sheet.id.clone());
            continue;
        };
        let bytes = read_capped_bytes(cmd, &resolved, MAX_CSET_FILE_BYTES * 8)?;
        let disk_stamp = crate::disk_stamp::DiskStamp::of(&bytes);
        let resolved_canon = normalized_cmp_path(&resolved.to_string_lossy());
        let matching_docs: Vec<usize> = s
            .docs
            .iter()
            .enumerate()
            .filter(|(_, d)| d.path.as_deref().is_some_and(|dp| normalized_cmp_path(dp) == resolved_canon))
            .map(|(i, _)| i)
            .collect();
        for &idx in &matching_docs {
            if let Some(d) = s.docs.get(idx) {
                if d.block_edit.is_some() {
                    return Err(bad(cmd, format!("drawing `{}` has a block editor session open; close it before syncing", resolved.display())));
                }
                if d.disk.is_some_and(|st| st != disk_stamp) {
                    return Err(bad(
                        cmd,
                        format!("drawing `{}` changed on disk after it was opened; reconcile it before syncing", resolved.display()),
                    ));
                }
            }
        }
        let fname = resolved.file_name().and_then(|v| v.to_str()).unwrap_or("sheet.dxf");
        let mut doc = (hooks.read)(&bytes, fname).map_err(|e| bad(cmd, format!("{}: {e}", resolved.display())))?;
        let replacements = build_tag_map(&data, sheet);
        let changed = apply_sheet_tags_to_drawing(&mut doc, sheet.layout.as_deref(), &replacements);
        processed += 1;
        if changed > 0 {
            crate::file_access::check_write(&resolved).map_err(|e| bad(cmd, e))?;
            let out_bytes = (hooks.write)(&doc, fname).map_err(|e| bad(cmd, format!("{}: {e}", resolved.display())))?;
            write_bytes_to_disk(cmd, &resolved, &out_bytes, true)?;
            let new_stamp = crate::disk_stamp::DiskStamp::of(&out_bytes);
            updated_attrs += changed;
            for idx in matching_docs {
                if let Some(d) = s.docs.get_mut(idx) {
                    if d.is_dirty() {
                        apply_sheet_tags_to_drawing(Arc::make_mut(&mut d.saved), sheet.layout.as_deref(), &replacements);
                        apply_sheet_tags_to_drawing(Arc::make_mut(&mut d.doc), sheet.layout.as_deref(), &replacements);
                    } else {
                        d.doc = Arc::new(doc.clone());
                        d.saved = d.doc.clone();
                    }
                    d.disk = Some(new_stamp);
                    d.revision = d.revision.saturating_add(1);
                    d.expire_names();
                }
            }
        }
    }

    Ok(json!({
        "sheetsProcessed": processed,
        "attributesUpdated": updated_attrs,
        "skipped": skipped,
    }))
}

fn build_tag_map(set: &SheetSet, sheet: &Sheet) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for (k, v) in &set.properties {
        map.insert(k.to_ascii_uppercase(), v.clone());
    }
    for (k, v) in &sheet.properties {
        map.insert(k.to_ascii_uppercase(), v.clone());
    }
    let layout_val = sheet.layout.clone().unwrap_or_default();
    for (tag, val) in [
        ("SHEETNUMBER", &sheet.number),
        ("SHEET_NUMBER", &sheet.number),
        ("SHEETTITLE", &sheet.title),
        ("SHEET_TITLE", &sheet.title),
        ("SHEETDESC", &sheet.description),
        ("SHEET_DESC", &sheet.description),
        ("REVISION", &sheet.revision),
        ("SHEETSET", &set.name),
        ("SHEET_SET", &set.name),
        ("LAYOUT", &layout_val),
    ] {
        map.insert(tag.to_string(), val.clone());
    }
    map
}

fn apply_sheet_tags_to_drawing(doc: &mut Drawing, target_layout: Option<&str>, replacements: &HashMap<String, String>) -> usize {
    match target_layout.map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) if name.eq_ignore_ascii_case("model") => apply_tags_to_store(&mut doc.model, replacements),
        Some(name) => {
            doc.layouts.iter_mut().filter(|l| l.name.eq_ignore_ascii_case(name)).map(|l| apply_tags_to_store(&mut l.entities, replacements)).sum()
        }
        None => {
            let mut changed = apply_tags_to_store(&mut doc.model, replacements);
            for layout in &mut doc.layouts {
                changed += apply_tags_to_store(&mut layout.entities, replacements);
            }
            changed
        }
    }
}

fn apply_tags_to_store(store: &mut EntityStore, replacements: &HashMap<String, String>) -> usize {
    let mut updated = Vec::new();
    let mut changed = 0usize;
    for arc_entity in store.iter() {
        if !matches!(arc_entity.kind, EntityKind::Insert(_)) {
            continue;
        }
        let mut entity = (**arc_entity).clone();
        let EntityKind::Insert(ref mut ins) = entity.kind else {
            continue;
        };
        let mut entity_changed = 0usize;
        for attr in &mut ins.attribs {
            if attr.constant {
                continue;
            }
            let key = attr.tag.to_ascii_uppercase();
            if let Some(val) = replacements.get(&key)
                && attr.text.value != *val
            {
                set_attrib_value(&mut attr.text, val.clone());
                entity_changed += 1;
            }
        }
        if entity_changed > 0 {
            changed += entity_changed;
            updated.push(entity);
        }
    }
    for e in updated {
        store.replace(e);
    }
    changed
}

pub(super) fn run_publish_sheetset(s: &mut Session, cmd: &str, p: &Value) -> Result<Value> {
    let filter_ids = sheet_id_filter(cmd, p)?;
    let out_base = opt_path_str(cmd, p, "path")?;
    let overwrite = strict_bool(cmd, p, "overwrite", false)?;
    let (file_path, data) = {
        let st = s.sheet_set.as_ref().ok_or_else(|| bad(cmd, "no sheet set is open"))?;
        (st.file_path.clone(), st.data.clone())
    };
    if data.page_setup_override.as_ref().is_some_and(|ps| !ps.trim().is_empty()) {
        return Err(bad(cmd, "page setup overrides are not supported during batch plot in this build"));
    }
    let targets = select_sheets(cmd, &data, filter_ids.as_ref())?;
    if targets.is_empty() {
        return Err(bad(cmd, "there are no sheets to publish"));
    }

    let base_parts = out_base.as_deref().map(|raw| {
        let pb = Path::new(raw);
        let stem = pb.file_stem().and_then(|v| v.to_str()).filter(|v| !v.is_empty()).unwrap_or(&data.name).to_string();
        let dir = if pb.extension().is_none() && (raw.ends_with('/') || raw.ends_with('\\') || pb.is_dir()) {
            pb.to_path_buf()
        } else {
            pb.parent().map(Path::to_path_buf).unwrap_or_default()
        };
        (dir, stem)
    });

    let mut used_pdf_names = HashSet::new();
    let mut planned_pdfs = Vec::with_capacity(targets.len());
    for sheet in &targets {
        let planned = base_parts.as_ref().map(|(dir, stem)| {
            let num = safe_filename_part(&sheet.number);
            let title = safe_filename_part(&sheet.title);
            let base = if num.is_empty() { format!("{stem}-{title}.pdf") } else { format!("{stem}-{num}-{title}.pdf") };
            let unique = claim_unique_ci(&mut used_pdf_names, &base);
            dir.join(unique).to_string_lossy().into_owned()
        });
        if let Some(ref dest) = planned {
            let dest_p = Path::new(dest);
            crate::file_access::check_write(dest_p).map_err(|e| bad(cmd, e))?;
            #[cfg(not(target_arch = "wasm32"))]
            if !overwrite && dest_p.exists() {
                return Err(bad(cmd, format!("destination file already exists: `{dest}` (pass `overwrite: true` to replace)")));
            }
        }
        planned_pdfs.push(planned);
    }

    let mut published = Vec::with_capacity(targets.len());
    for (sheet, planned_path) in targets.into_iter().zip(planned_pdfs) {
        let resolved = resolve_sheet_drawing_path(cmd, file_path.as_deref(), data.root_folder.as_deref(), &sheet.drawing_path)?;
        let mut tmp = Session::empty();
        tmp.execute("open", &json!({ "path": resolved.to_string_lossy() })).map_err(|e| map_engine_err(cmd, e))?;
        let layout_name = resolve_sheet_layout(&tmp, sheet.layout.as_deref())?;
        let mut plot_args = json!({ "layout": layout_name });
        if let Some(out) = planned_path {
            plot_args["path"] = json!(out);
        }
        let mut res = tmp.execute("plot", &plot_args).map_err(|e| bad(cmd, format!("sheet `{}`: {e}", sheet.id)))?;
        if let Some(obj) = res.as_object_mut() {
            obj.insert("sheetId".into(), json!(sheet.id));
            obj.insert("layout".into(), json!(layout_name));
        }
        published.push(res);
    }

    let message = format!("Published {} sheet(s) from `{}`", published.len(), data.name);
    Ok(json!({ "sheets": published, "message": message }))
}

fn resolve_sheet_layout(tmp: &Session, preferred: Option<&str>) -> Result<String> {
    let doc = tmp.doc()?;
    if let Some(name) = preferred {
        if name.eq_ignore_ascii_case("model") {
            return Ok("Model".into());
        }
        return doc.layout(name).map(|l| l.name.clone()).ok_or_else(|| bad("sheetset", format!("layout `{name}` not found")));
    }
    let mut layouts: Vec<_> = doc.layouts.iter().collect();
    layouts.sort_by_key(|l| l.tab_order);
    Ok(layouts.first().map(|l| l.name.clone()).unwrap_or_else(|| "Model".into()))
}

pub(super) fn run_etransmit_sheetset(s: &mut Session, cmd: &str, p: &Value) -> Result<Value> {
    let filter_ids = sheet_id_filter(cmd, p)?;
    let opts = etransmit::parse_options(cmd, p)?;
    let out_path = etransmit::parse_out_path(cmd, p)?;
    if opts.format == PackageFormat::Folder && out_path.is_none() {
        return Err(bad(cmd, "pass `path` for folder packages"));
    }

    let (file_path, data) = {
        let st = s.sheet_set.as_ref().ok_or_else(|| bad(cmd, "no sheet set is open"))?;
        (st.file_path.clone(), st.data.clone())
    };
    let targets = select_sheets(cmd, &data, filter_ids.as_ref())?;
    if targets.is_empty() {
        return Err(bad(cmd, "there are no sheets to package"));
    }

    let mut state = MergeState::default();
    let mut sheet_archive_by_canon: HashMap<PathBuf, String> = HashMap::new();
    let mut resolved_by_sheet: HashMap<String, PathBuf> = HashMap::new();

    for sheet in targets {
        let resolved = resolve_sheet_drawing_path(cmd, file_path.as_deref(), data.root_folder.as_deref(), &sheet.drawing_path)?;
        let key = normalized_cmp_path(&resolved.to_string_lossy());
        resolved_by_sheet.insert(sheet.id.clone(), key.clone());
        if sheet_archive_by_canon.contains_key(&key) {
            continue;
        }
        let mut tmp = Session::empty();
        tmp.execute("open", &json!({ "path": resolved.to_string_lossy() })).map_err(|e| map_engine_err(cmd, e))?;
        let plan = etransmit::collect::plan(&tmp, cmd, &opts, true)?;
        let root_archive = merge_sheet_plan(cmd, &mut state, plan)?;
        if let Some(arch) = root_archive {
            sheet_archive_by_canon.insert(key, arch);
        }
    }

    let mut packaged_manifest = data.clone();
    packaged_manifest.root_folder = None;
    packaged_manifest.sheets.retain(|sh| resolved_by_sheet.contains_key(&sh.id));
    for sh in &mut packaged_manifest.sheets {
        if let Some(canon) = resolved_by_sheet.get(&sh.id)
            && let Some(arch) = sheet_archive_by_canon.get(canon)
        {
            sh.drawing_path = arch.clone();
        }
    }
    let parent_by_id: HashMap<&str, Option<&str>> = data.subsets.iter().map(|s| (s.id.as_str(), s.parent_id.as_deref())).collect();
    let mut keep_subsets: HashSet<String> = HashSet::new();
    for sh in &packaged_manifest.sheets {
        let mut cur = sh.subset_id.as_deref();
        while let Some(sid) = cur {
            if !keep_subsets.insert(sid.to_string()) {
                break;
            }
            cur = parent_by_id.get(sid).and_then(|p| *p);
        }
    }
    packaged_manifest.subsets.retain(|sub| keep_subsets.contains(&sub.id));
    if let Ok(cset_bytes) = serde_json::to_vec_pretty(&packaged_manifest)
        && cset_bytes.len() <= MAX_TOTAL_BYTES
    {
        let cset_name = format!("{}.cset", safe_filename_part(&data.name));
        let dest = claim_unique_ci(&mut state.claimed_paths_lower, &cset_name);
        state.add_entry(cmd, PackagedFile { archive_path: dest, bytes: cset_bytes })?;
    }

    let summary = summarize_deps(&state.files);
    let temp_plan = TransmittalPlan {
        drawing_name: format!("{}.cset", safe_filename_part(&data.name)),
        files: std::mem::take(&mut state.files),
        summary,
        notes: std::mem::take(&mut state.notes),
        entries: Vec::new(),
    };
    let report = etransmit::package::render_report(&temp_plan, &opts);
    state.claimed_paths_lower.insert(REPORT_NAME.to_ascii_lowercase());
    state.add_entry(cmd, PackagedFile { archive_path: REPORT_NAME.into(), bytes: report.as_bytes().to_vec() })?;
    let combined = TransmittalPlan { entries: state.entries, ..temp_plan };
    etransmit::package::deliver_package(cmd, &combined, &opts, out_path.as_deref(), report)
}

#[derive(Default)]
struct MergeState {
    files: Vec<DepEntry>,
    notes: Vec<String>,
    entries: Vec<PackagedFile>,
    claimed_paths_lower: HashSet<String>,
    total_bytes: usize,
}

impl MergeState {
    fn add_entry(&mut self, cmd: &str, entry: PackagedFile) -> Result<()> {
        if self.entries.len() >= MAX_PACKAGE_FILES {
            return Err(bad(cmd, format!("sheet set transmittal exceeds {MAX_PACKAGE_FILES} files")));
        }
        self.total_bytes = self.total_bytes.saturating_add(entry.bytes.len());
        if self.total_bytes > MAX_TOTAL_BYTES {
            return Err(bad(cmd, format!("sheet set transmittal exceeds {MAX_TOTAL_BYTES} bytes")));
        }
        self.entries.push(entry);
        Ok(())
    }
}

fn conflicts_with_claimed(claimed_lower: &HashSet<String>, candidate_lower: &str) -> bool {
    claimed_lower.iter().any(|existing| {
        existing == candidate_lower
            || existing.strip_prefix(candidate_lower).is_some_and(|rest| rest.starts_with('/'))
            || candidate_lower.strip_prefix(existing.as_str()).is_some_and(|rest| rest.starts_with('/'))
    })
}

fn merge_sheet_plan(cmd: &str, state: &mut MergeState, plan: TransmittalPlan) -> Result<Option<String>> {
    let mut payload_by_path: HashMap<String, Vec<u8>> = plan.entries.into_iter().map(|e| (e.archive_path, e.bytes)).collect();
    let mut root_archive: Option<String> = None;
    for mut dep in plan.files {
        if let Some(orig_archive) = dep.archive_path.clone() {
            let lower = orig_archive.to_ascii_lowercase();
            if state.claimed_paths_lower.contains(&lower) {
                if dep.kind == DepKind::Drawing {
                    let unique = claim_unique_ci(&mut state.claimed_paths_lower, &orig_archive);
                    if root_archive.is_none() {
                        root_archive = Some(unique.clone());
                    }
                    if let Some(bytes) = payload_by_path.remove(&orig_archive) {
                        state.add_entry(cmd, PackagedFile { archive_path: unique.clone(), bytes })?;
                    }
                    dep.archive_path = Some(unique);
                    state.files.push(dep);
                }
                continue;
            }
            if conflicts_with_claimed(&state.claimed_paths_lower, &lower) {
                return Err(bad(cmd, format!("archive path `{orig_archive}` conflicts with another packaged file or directory")));
            }
            state.claimed_paths_lower.insert(lower);
            if dep.kind == DepKind::Drawing && root_archive.is_none() {
                root_archive = Some(orig_archive.clone());
            }
            if let Some(bytes) = payload_by_path.remove(&orig_archive) {
                state.add_entry(cmd, PackagedFile { archive_path: orig_archive, bytes })?;
            }
        }
        state.files.push(dep);
    }
    state.notes.extend(plan.notes);
    Ok(root_archive)
}

fn claim_unique_ci(claimed_lower: &mut HashSet<String>, desired: &str) -> String {
    let desired_lower = desired.to_ascii_lowercase();
    if !conflicts_with_claimed(claimed_lower, &desired_lower) {
        claimed_lower.insert(desired_lower);
        return desired.to_string();
    }
    let p = Path::new(desired);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = p.extension().and_then(|s| s.to_str());
    let parent = p.parent().and_then(|s| s.to_str()).unwrap_or("");
    let mut i = 2usize;
    loop {
        let name = match ext {
            Some(e) => format!("{stem}-{i}.{e}"),
            None => format!("{stem}-{i}"),
        };
        let candidate = if parent.is_empty() { name } else { format!("{parent}/{name}") };
        let cand_lower = candidate.to_ascii_lowercase();
        if !conflicts_with_claimed(claimed_lower, &cand_lower) {
            claimed_lower.insert(cand_lower);
            return candidate;
        }
        i += 1;
    }
}

fn summarize_deps(files: &[DepEntry]) -> PlanSummary {
    let mut sum = PlanSummary { total: files.len(), ..Default::default() };
    for f in files {
        match f.status {
            DepStatus::Found => sum.found += 1,
            DepStatus::Missing => sum.missing += 1,
            DepStatus::Refused => sum.refused += 1,
        }
        if let Some(b) = f.bytes {
            sum.total_bytes = sum.total_bytes.saturating_add(b);
        }
    }
    sum
}

fn sheet_id_filter(cmd: &str, p: &Value) -> Result<Option<HashSet<String>>> {
    let Some(val) = p.get("sheetIds").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let arr = val.as_array().ok_or_else(|| bad(cmd, "`sheetIds` must be an array of sheet IDs"))?;
    if arr.len() > MAX_SHEETS {
        return Err(bad(cmd, format!("`sheetIds` exceeds {MAX_SHEETS} entries")));
    }
    let mut set = HashSet::with_capacity(arr.len());
    for v in arr {
        let s = v.as_str().ok_or_else(|| bad(cmd, "`sheetIds` entries must be strings"))?;
        set.insert(s.trim().to_string());
    }
    Ok(Some(set))
}

fn select_sheets<'a>(cmd: &str, data: &'a SheetSet, filter: Option<&HashSet<String>>) -> Result<Vec<&'a Sheet>> {
    match filter {
        None => Ok(data.sheets.iter().collect()),
        Some(ids) => {
            for id in ids {
                if !data.sheets.iter().any(|s| &s.id == id) {
                    return Err(bad(cmd, format!("unknown sheet `{id}`")));
                }
            }
            Ok(data.sheets.iter().filter(|s| ids.contains(&s.id)).collect())
        }
    }
}

trait DocPathExt {
    fn file_path_str(&self) -> Option<&str>;
}

impl DocPathExt for crate::DocState {
    fn file_path_str(&self) -> Option<&str> {
        self.path.as_deref()
    }
}

fn safe_filename_part(raw: &str) -> String {
    let s: String = raw.chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '_' }).collect();
    s.trim_matches('_').to_string()
}

fn normalized_cmp_path(raw: &str) -> PathBuf {
    let p = Path::new(raw);
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(canon) = std::fs::canonicalize(p) {
        return canon;
    }
    p.to_path_buf()
}

fn resolve_sheet_drawing_path(cmd: &str, cset_path: Option<&str>, root_folder: Option<&str>, raw: &str) -> Result<PathBuf> {
    let p = Path::new(raw);
    if p.is_absolute() {
        crate::file_access::check_read(p).map_err(|e| bad(cmd, e))?;
        return Ok(p.to_path_buf());
    }
    let base_dir: Option<PathBuf> = match (cset_path.map(Path::new).and_then(Path::parent), root_folder) {
        (Some(cdir), Some(rf)) => {
            let rfp = Path::new(rf);
            Some(if rfp.is_absolute() { rfp.to_path_buf() } else { cdir.join(rfp) })
        }
        (None, Some(rf)) => Some(PathBuf::from(rf)),
        (Some(cdir), None) => Some(cdir.to_path_buf()),
        (None, None) => None,
    };
    let joined = match base_dir {
        Some(dir) => dir.join(p),
        None => p.to_path_buf(),
    };
    let abs = absolutize(cmd, &joined)?;
    crate::file_access::check_read(&abs).map_err(|e| bad(cmd, e))?;
    Ok(abs)
}

fn resolve_existing_path(cmd: &str, host: Option<&str>, raw: &str) -> Result<PathBuf> {
    let host_p = host.map(Path::new);
    let resolved = match crate::doc_path::resolve(raw, host_p) {
        Ok(p) => p,
        Err(crate::doc_path::Refused::Invalid) if host_p.is_none() => absolutize(cmd, Path::new(raw))?,
        Err(refused) => return Err(bad(cmd, format!("{raw}: {refused}"))),
    };
    crate::file_access::check_read(&resolved).map_err(|e| bad(cmd, e))?;
    Ok(resolved)
}

fn resolve_output_path(cmd: &str, host: Option<&str>, raw: &str) -> Result<PathBuf> {
    let host_p = host.map(Path::new);
    let resolved = match crate::doc_path::resolve(raw, host_p) {
        Ok(p) => p,
        Err(crate::doc_path::Refused::Invalid) if host_p.is_none() => absolutize(cmd, Path::new(raw))?,
        Err(refused) => return Err(bad(cmd, format!("{raw}: {refused}"))),
    };
    crate::file_access::check_write(&resolved).map_err(|e| bad(cmd, e))?;
    Ok(resolved)
}

fn absolutize(cmd: &str, path: &Path) -> Result<PathBuf> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = cmd;
        Ok(path.to_path_buf())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::path::absolute(path).map_err(|e| bad(cmd, format!("{}: {e}", path.display())))
    }
}

fn read_capped_bytes(cmd: &str, path: &Path, max_bytes: usize) -> Result<Vec<u8>> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (path, max_bytes);
        Err(bad(cmd, "reading sheet set files from disk is not available in the web build"))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::capped_read::read_capped(path, max_bytes).map_err(|e| bad(cmd, format!("{}: {e}", path.display())))
    }
}

fn write_bytes_to_disk(cmd: &str, path: &Path, bytes: &[u8], overwrite: bool) -> Result<()> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (path, bytes, overwrite);
        Err(bad(cmd, "writing sheet set files to disk is not available in the web build"))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let res = if overwrite {
            crate::atomic_write::write_atomic_making_folders(path, bytes)
        } else {
            crate::atomic_write::write_new_making_folders(path, bytes)
        };
        res.map_err(|e| bad(cmd, format!("{}: {e}", path.display())))
    }
}

fn next_sheet_number(sheets: &[Sheet]) -> String {
    if let Some(start) = sheets.iter().filter_map(|s| s.number.trim().parse::<usize>().ok()).max().unwrap_or(sheets.len()).checked_add(1) {
        let mut n = Some(start);
        while let Some(v) = n {
            let candidate = format!("{v:02}");
            if !sheets.iter().any(|s| s.number.eq_ignore_ascii_case(&candidate)) {
                return candidate;
            }
            n = v.checked_add(1);
        }
    }
    for v in 1..=sheets.len().saturating_add(1) {
        let candidate = format!("{v:02}");
        if !sheets.iter().any(|s| s.number.eq_ignore_ascii_case(&candidate)) {
            return candidate;
        }
    }
    format!("{}", sheets.len().saturating_add(1))
}

fn rebase_rel_path(old_base: &Path, new_base: &Path, raw: &str) -> String {
    let target = normalize_lexical(&old_base.join(raw));
    let base = normalize_lexical(new_base);
    let t_comps: Vec<Component<'_>> = target.components().collect();
    let b_comps: Vec<Component<'_>> = base.components().collect();
    let common = t_comps.iter().zip(b_comps.iter()).take_while(|(a, b)| a == b).count();
    if common == 0 && (t_comps.first() != b_comps.first()) {
        return target.to_string_lossy().into_owned();
    }
    let mut parts: Vec<String> = Vec::new();
    for comp in &b_comps[common..] {
        if matches!(comp, Component::Normal(_)) {
            parts.push("..".to_string());
        }
    }
    for comp in &t_comps[common..] {
        if let Component::Normal(s) = comp {
            parts.push(s.to_string_lossy().into_owned());
        }
    }
    if parts.is_empty() { ".".to_string() } else { parts.join("/") }
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp);
                }
            }
            c => out.push(c),
        }
    }
    out
}
