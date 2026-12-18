//! Applying a change set to a drawing.

use cadcraft_doc::{Drawing, EntityStore, Handle, Layer, Layout};

use crate::CollabError;
use crate::change::{Anchor, Change};
use crate::table::{
    RecordKind, create_dim_style, create_group, create_layer, create_layer_state, create_linetype, create_mleader_style, create_plot_style,
    create_scale, create_table_style, create_text_style, create_ucs, create_view, create_vport, delete_dim_style, delete_group, delete_layer,
    delete_layer_state, delete_linetype, delete_mleader_style, delete_plot_style, delete_scale, delete_table_style, delete_text_style, delete_ucs,
    delete_view, delete_vport, prune_references, rename_dim_style, rename_group, rename_layer, rename_layer_state, rename_linetype,
    rename_mleader_style, rename_table_style, rename_text_style, rename_ucs, rename_view, rename_vport,
};

/// Apply a change set to `drawing`, in the order the changes are given.
///
/// This is the receiving side of [`crate::diff`]: applying `diff(before, after, space)` to a copy
/// of `before` yields a space equal to `after`. Nothing here records an undo step: the
/// authoritative server owns history (ADR 0010), and a remote change is not the client's to undo.
///
/// A change that does not fit (an unknown space or layer, an existing handle, a missing anchor)
/// returns [`CollabError`] and leaves the drawing partly changed; the caller must drop it and
/// resynchronise from a snapshot.
pub fn apply(drawing: &mut Drawing, changes: &[Change]) -> Result<(), CollabError> {
    for change in changes {
        match change {
            Change::EntityCreate { space, handle, order, entity } => {
                if entity.handle != *handle {
                    return Err(CollabError::HandleMismatch { change: *handle, entity: entity.handle });
                }
                if drawing.entity(*handle).is_some() {
                    return Err(CollabError::Duplicate(*handle));
                }
                if !drawing.layers.iter().any(|l| l.name.eq_ignore_ascii_case(&entity.common.layer)) {
                    return Err(CollabError::NoLayer(entity.common.layer.clone()));
                }
                let store = drawing.space_mut(space).ok_or_else(|| CollabError::NoSpace(space.clone()))?;
                store.push(entity.clone());
                place(store, *handle, order)?;
                // A later local command must not allocate this handle again.
                drawing.bump_handseed(*handle);
            }
            Change::EntityReplace { handle, entity } => {
                if entity.handle != *handle {
                    return Err(CollabError::HandleMismatch { change: *handle, entity: entity.handle });
                }
                drawing.modify_entity(*handle, |e| *e = entity.clone()).map_err(|_| CollabError::NoEntity(*handle))?;
            }
            Change::EntityDelete { handle } => {
                drawing.remove_entity(*handle).ok_or(CollabError::NoEntity(*handle))?;
            }
            Change::EntityOrder { handle, order } => {
                let space = drawing.space_of(*handle).ok_or(CollabError::NoEntity(*handle))?;
                let store = drawing.space_mut(&space).ok_or(CollabError::NoEntity(*handle))?;
                place(store, *handle, order)?;
            }
            Change::TableCreate { kind: RecordKind::Layer, name, properties, .. } => {
                create_layer(drawing, name)?;
                if let Some(properties) = properties
                    && let Ok(layer) = serde_json::from_value::<Layer>(properties.clone())
                    && let Some(slot) = drawing.layers.iter_mut().find(|l| l.name.eq_ignore_ascii_case(name))
                {
                    *slot = layer;
                    slot.name = name.clone();
                }
            }
            Change::TableCreate { kind: RecordKind::Linetype, name, properties, .. } => {
                create_linetype(drawing, name)?;
                if let Some(properties) = properties
                    && let Ok(linetype) = serde_json::from_value::<cadcraft_doc::Linetype>(properties.clone())
                    && let Some(slot) = drawing.linetypes.iter_mut().find(|l| l.name.eq_ignore_ascii_case(name))
                {
                    *slot = linetype;
                    slot.name = name.clone();
                }
            }
            Change::TableCreate { kind: RecordKind::TextStyle, name, properties, .. } => {
                create_text_style(drawing, name)?;
                if let Some(properties) = properties
                    && let Ok(style) = serde_json::from_value::<cadcraft_doc::TextStyle>(properties.clone())
                    && let Some(slot) = drawing.text_styles.iter_mut().find(|s| s.name.eq_ignore_ascii_case(name))
                {
                    *slot = style;
                    slot.name = name.clone();
                }
            }
            Change::TableCreate { kind: RecordKind::DimStyle, name, properties, .. } => {
                create_dim_style(drawing, name)?;
                if let Some(properties) = properties
                    && let Ok(style) = serde_json::from_value::<cadcraft_doc::DimStyle>(properties.clone())
                    && let Some(slot) = drawing.dim_styles.iter_mut().find(|s| s.name.eq_ignore_ascii_case(name))
                {
                    *slot = style;
                    slot.name = name.clone();
                }
            }
            Change::TableCreate { kind: RecordKind::MLeaderStyle, name, properties, .. } => {
                create_mleader_style(drawing, name)?;
                if let Some(properties) = properties
                    && let Ok(style) = serde_json::from_value::<cadcraft_doc::MLeaderStyle>(properties.clone())
                    && let Some(slot) = drawing.mleader_styles.iter_mut().find(|s| s.name.eq_ignore_ascii_case(name))
                {
                    *slot = style;
                    slot.name = name.clone();
                }
            }
            Change::TableCreate { kind: RecordKind::TableStyle, name, properties, .. } => {
                create_table_style(drawing, name)?;
                if let Some(properties) = properties
                    && let Ok(style) = serde_json::from_value::<cadcraft_doc::TableStyle>(properties.clone())
                    && let Some(slot) = drawing.table_styles.iter_mut().find(|s| s.name.eq_ignore_ascii_case(name))
                {
                    *slot = style;
                    slot.name = name.clone();
                }
            }
            Change::TableCreate { kind: RecordKind::Scale, name, properties, .. } => {
                create_scale(drawing, name)?;
                fill_scale(drawing, name, properties.as_ref())?;
            }
            Change::TableCreate { kind: RecordKind::PlotStyle, name, properties, .. } => {
                create_plot_style(drawing, name)?;
                fill_plot_style(drawing, name, properties.as_ref())?;
            }
            Change::TableCreate { kind: RecordKind::View, name, properties, .. } => {
                create_view(drawing, name)?;
                if let Some(properties) = properties
                    && let Ok(view) = serde_json::from_value::<cadcraft_doc::NamedView>(properties.clone())
                    && let Some(slot) = drawing.views.iter_mut().find(|v| v.name.eq_ignore_ascii_case(name))
                {
                    *slot = view;
                    slot.name = name.clone();
                }
            }
            Change::TableCreate { kind: RecordKind::Vport, name, properties, .. } => {
                create_vport(drawing, name)?;
                if let Some(properties) = properties
                    && let Ok(config) = serde_json::from_value::<cadcraft_doc::VportConfig>(properties.clone())
                    && let Some(slot) = drawing.vports.iter_mut().find(|c| c.name.eq_ignore_ascii_case(name))
                {
                    *slot = config;
                    slot.name = name.clone();
                }
            }
            Change::TableCreate { kind: RecordKind::Ucs, name, properties, .. } => {
                create_ucs(drawing, name)?;
                if let Some(properties) = properties
                    && let Ok(ucs) = serde_json::from_value::<cadcraft_doc::Ucs>(properties.clone())
                    && let Some(slot) = drawing.ucss.iter_mut().find(|u| u.name.eq_ignore_ascii_case(name))
                {
                    *slot = ucs;
                    slot.name = name.clone();
                }
            }
            Change::TableCreate { kind: RecordKind::LayerState, name, properties, .. } => {
                create_layer_state(drawing, name)?;
                if let Some(properties) = properties
                    && let Ok(state) = serde_json::from_value::<cadcraft_doc::LayerState>(properties.clone())
                    && let Some(slot) = drawing.layer_states.iter_mut().find(|s| s.name.eq_ignore_ascii_case(name))
                {
                    *slot = state;
                    slot.name = name.clone();
                }
            }
            Change::TableCreate { kind: RecordKind::Group, name, properties, .. } => {
                create_group(drawing, name)?;
                if let Some(properties) = properties
                    && let Ok(group) = serde_json::from_value::<cadcraft_doc::Group>(properties.clone())
                    && let Some(slot) = drawing.groups.iter_mut().find(|g| g.name.eq_ignore_ascii_case(name))
                {
                    *slot = group;
                    slot.name = name.clone();
                }
            }
            Change::TableCreate { kind: RecordKind::Layout, .. } => {
                return Err(CollabError::InvalidName("a layout is created with `layout.create`".into()));
            }
            Change::TableCreate { kind: RecordKind::Block, .. } => {
                return Err(CollabError::InvalidName("a block is created with `block`".into()));
            }
            Change::TableRename { kind: RecordKind::Layer, from, to, .. } => rename_layer(drawing, from, to)?,
            Change::TableRename { kind: RecordKind::Linetype, from, to, .. } => rename_linetype(drawing, from, to)?,
            Change::TableRename { kind: RecordKind::TextStyle, from, to, .. } => rename_text_style(drawing, from, to)?,
            Change::TableRename { kind: RecordKind::DimStyle, from, to, .. } => rename_dim_style(drawing, from, to)?,
            Change::TableRename { kind: RecordKind::MLeaderStyle, from, to, .. } => rename_mleader_style(drawing, from, to)?,
            Change::TableRename { kind: RecordKind::TableStyle, from, to, .. } => rename_table_style(drawing, from, to)?,
            Change::TableRename { kind: RecordKind::View, from, to, .. } => rename_view(drawing, from, to)?,
            Change::TableRename { kind: RecordKind::Vport, from, to, .. } => rename_vport(drawing, from, to)?,
            Change::TableRename { kind: RecordKind::Ucs, from, to, .. } => rename_ucs(drawing, from, to)?,
            Change::TableRename { kind: RecordKind::LayerState, from, to, .. } => rename_layer_state(drawing, from, to)?,
            Change::TableRename { kind: RecordKind::Group, from, to, .. } => rename_group(drawing, from, to)?,
            Change::TableRename { kind: RecordKind::Scale, .. } => {
                return Err(CollabError::InvalidName("a scale is not renamed; SCALELISTEDIT adds a new one and deletes the old".into()));
            }
            Change::TableRename { kind: RecordKind::PlotStyle, .. } => {
                return Err(CollabError::InvalidName("a plot style table is not renamed; loading it under another name creates a new table".into()));
            }
            Change::TableRename { kind: RecordKind::Layout, .. } => {
                return Err(CollabError::InvalidName("a layout is renamed with `layout.rename`".into()));
            }
            Change::TableRename { kind: RecordKind::Block, .. } => {
                return Err(CollabError::InvalidName("a block is not renamed through the record registry".into()));
            }
            Change::RecordUpdate { kind: RecordKind::Layer, name, properties, .. } => {
                if let Some(properties) = properties {
                    let saved: Layer = serde_json::from_value(properties.clone())
                        .map_err(|_| CollabError::InvalidName(format!("the properties of layer `{name}` could not be read")))?;
                    let slot = drawing
                        .layers
                        .iter_mut()
                        .find(|l| l.name.eq_ignore_ascii_case(name))
                        .ok_or_else(|| CollabError::NoRecord(RecordKind::Layer, name.clone()))?;
                    *slot = saved;
                    // The change names the record after any rename in the same set.
                    slot.name = name.clone();
                }
            }
            Change::RecordUpdate { kind: RecordKind::Linetype, name, properties, .. } => {
                if let Some(properties) = properties {
                    let saved: cadcraft_doc::Linetype = serde_json::from_value(properties.clone())
                        .map_err(|_| CollabError::InvalidName(format!("the properties of linetype `{name}` could not be read")))?;
                    let slot = drawing
                        .linetypes
                        .iter_mut()
                        .find(|l| l.name.eq_ignore_ascii_case(name))
                        .ok_or_else(|| CollabError::NoRecord(RecordKind::Linetype, name.clone()))?;
                    *slot = saved;
                    slot.name = name.clone();
                }
            }
            Change::RecordUpdate { kind: RecordKind::TextStyle, name, properties, .. } => {
                if let Some(properties) = properties {
                    let saved: cadcraft_doc::TextStyle = serde_json::from_value(properties.clone())
                        .map_err(|_| CollabError::InvalidName(format!("the properties of text style `{name}` could not be read")))?;
                    let slot = drawing
                        .text_styles
                        .iter_mut()
                        .find(|s| s.name.eq_ignore_ascii_case(name))
                        .ok_or_else(|| CollabError::NoRecord(RecordKind::TextStyle, name.clone()))?;
                    *slot = saved;
                    slot.name = name.clone();
                }
            }
            Change::RecordUpdate { kind: RecordKind::DimStyle, name, properties, .. } => {
                if let Some(properties) = properties {
                    let saved: cadcraft_doc::DimStyle = serde_json::from_value(properties.clone())
                        .map_err(|_| CollabError::InvalidName(format!("the properties of dimension style `{name}` could not be read")))?;
                    let slot = drawing
                        .dim_styles
                        .iter_mut()
                        .find(|s| s.name.eq_ignore_ascii_case(name))
                        .ok_or_else(|| CollabError::NoRecord(RecordKind::DimStyle, name.clone()))?;
                    *slot = saved;
                    slot.name = name.clone();
                }
            }
            Change::RecordUpdate { kind: RecordKind::MLeaderStyle, name, properties, .. } => {
                if let Some(properties) = properties {
                    let saved: cadcraft_doc::MLeaderStyle = serde_json::from_value(properties.clone())
                        .map_err(|_| CollabError::InvalidName(format!("the properties of multileader style `{name}` could not be read")))?;
                    let slot = drawing
                        .mleader_styles
                        .iter_mut()
                        .find(|s| s.name.eq_ignore_ascii_case(name))
                        .ok_or_else(|| CollabError::NoRecord(RecordKind::MLeaderStyle, name.clone()))?;
                    *slot = saved;
                    slot.name = name.clone();
                }
            }
            Change::RecordUpdate { kind: RecordKind::TableStyle, name, properties, .. } => {
                if let Some(properties) = properties {
                    let saved: cadcraft_doc::TableStyle = serde_json::from_value(properties.clone())
                        .map_err(|_| CollabError::InvalidName(format!("the properties of table style `{name}` could not be read")))?;
                    let slot = drawing
                        .table_styles
                        .iter_mut()
                        .find(|s| s.name.eq_ignore_ascii_case(name))
                        .ok_or_else(|| CollabError::NoRecord(RecordKind::TableStyle, name.clone()))?;
                    *slot = saved;
                    slot.name = name.clone();
                }
            }
            Change::RecordUpdate { kind: RecordKind::Scale, name, properties, .. } => {
                if !drawing.scales.iter().any(|s| s.name.eq_ignore_ascii_case(name)) {
                    return Err(CollabError::NoRecord(RecordKind::Scale, name.clone()));
                }
                fill_scale(drawing, name, properties.as_ref())?;
            }
            Change::RecordUpdate { kind: RecordKind::PlotStyle, name, properties, .. } => {
                if !drawing.plot_style_tables.iter().any(|t| t.name.eq_ignore_ascii_case(name)) {
                    return Err(CollabError::NoRecord(RecordKind::PlotStyle, name.clone()));
                }
                fill_plot_style(drawing, name, properties.as_ref())?;
            }
            Change::RecordUpdate { kind: RecordKind::View, name, properties, .. } => {
                if let Some(properties) = properties {
                    let saved: cadcraft_doc::NamedView = serde_json::from_value(properties.clone())
                        .map_err(|_| CollabError::InvalidName(format!("the properties of view `{name}` could not be read")))?;
                    let slot = drawing
                        .views
                        .iter_mut()
                        .find(|v| v.name.eq_ignore_ascii_case(name))
                        .ok_or_else(|| CollabError::NoRecord(RecordKind::View, name.clone()))?;
                    *slot = saved;
                    slot.name = name.clone();
                }
            }
            Change::RecordUpdate { kind: RecordKind::Vport, name, properties, .. } => {
                if let Some(properties) = properties {
                    let saved: cadcraft_doc::VportConfig = serde_json::from_value(properties.clone())
                        .map_err(|_| CollabError::InvalidName(format!("the properties of viewport configuration `{name}` could not be read")))?;
                    let slot = drawing
                        .vports
                        .iter_mut()
                        .find(|c| c.name.eq_ignore_ascii_case(name))
                        .ok_or_else(|| CollabError::NoRecord(RecordKind::Vport, name.clone()))?;
                    *slot = saved;
                    slot.name = name.clone();
                }
            }
            Change::RecordUpdate { kind: RecordKind::Ucs, name, properties, .. } => {
                if let Some(properties) = properties {
                    let saved: cadcraft_doc::Ucs = serde_json::from_value(properties.clone())
                        .map_err(|_| CollabError::InvalidName(format!("the properties of UCS `{name}` could not be read")))?;
                    let slot = drawing
                        .ucss
                        .iter_mut()
                        .find(|u| u.name.eq_ignore_ascii_case(name))
                        .ok_or_else(|| CollabError::NoRecord(RecordKind::Ucs, name.clone()))?;
                    *slot = saved;
                    slot.name = name.clone();
                }
            }
            Change::RecordUpdate { kind: RecordKind::LayerState, name, properties, .. } => {
                if let Some(properties) = properties {
                    let saved: cadcraft_doc::LayerState = serde_json::from_value(properties.clone())
                        .map_err(|_| CollabError::InvalidName(format!("the properties of layer state `{name}` could not be read")))?;
                    let slot = drawing
                        .layer_states
                        .iter_mut()
                        .find(|s| s.name.eq_ignore_ascii_case(name))
                        .ok_or_else(|| CollabError::NoRecord(RecordKind::LayerState, name.clone()))?;
                    *slot = saved;
                    slot.name = name.clone();
                }
            }
            Change::RecordUpdate { kind: RecordKind::Group, name, properties, .. } => {
                if let Some(properties) = properties {
                    let saved: cadcraft_doc::Group = serde_json::from_value(properties.clone())
                        .map_err(|_| CollabError::InvalidName(format!("the properties of group `{name}` could not be read")))?;
                    let slot = drawing
                        .groups
                        .iter_mut()
                        .find(|g| g.name.eq_ignore_ascii_case(name))
                        .ok_or_else(|| CollabError::NoRecord(RecordKind::Group, name.clone()))?;
                    *slot = saved;
                    slot.name = name.clone();
                }
            }
            Change::RecordUpdate { kind: RecordKind::Layout, name, properties, .. } => {
                if let Some(properties) = properties {
                    let saved: Layout = serde_json::from_value(properties.clone())
                        .map_err(|_| CollabError::InvalidName(format!("the properties of layout `{name}` could not be read")))?;
                    let slot = drawing
                        .layouts
                        .iter_mut()
                        .find(|l| l.name.eq_ignore_ascii_case(name))
                        .ok_or_else(|| CollabError::NoRecord(RecordKind::Layout, name.clone()))?;
                    // The objects are the space's own and travel as entity changes; the layout's
                    // UCS history is never written to a file and stays on the replica.
                    slot.tab_order = saved.tab_order;
                    slot.page = saved.page;
                    slot.view = saved.view;
                    slot.ucs = saved.ucs;
                    slot.limits = saved.limits;
                }
            }
            Change::RecordUpdate { kind: RecordKind::Block, .. } => {
                return Err(CollabError::InvalidName("a block travels whole; its changes are not property updates".into()));
            }
            Change::TableDelete { kind: RecordKind::Layer, name, .. } => {
                // The server applied the delete, so its current layer was not this one. A replica
                // whose local `CLAYER` still names it moves to the default layer first.
                if drawing.header.str("CLAYER", "0").eq_ignore_ascii_case(name) {
                    drawing.header.set_str("CLAYER", "0");
                }
                delete_layer(drawing, name)?;
            }
            Change::TableDelete { kind: RecordKind::Linetype, name, .. } => delete_linetype(drawing, name)?,
            Change::TableDelete { kind: RecordKind::TextStyle, name, .. } => delete_text_style(drawing, name)?,
            Change::TableDelete { kind: RecordKind::DimStyle, name, .. } => delete_dim_style(drawing, name)?,
            Change::TableDelete { kind: RecordKind::MLeaderStyle, name, .. } => delete_mleader_style(drawing, name)?,
            Change::TableDelete { kind: RecordKind::TableStyle, name, .. } => delete_table_style(drawing, name)?,
            Change::TableDelete { kind: RecordKind::Scale, name, .. } => delete_scale(drawing, name)?,
            Change::TableDelete { kind: RecordKind::PlotStyle, name, .. } => delete_plot_style(drawing, name)?,
            Change::TableDelete { kind: RecordKind::View, name, .. } => delete_view(drawing, name)?,
            Change::TableDelete { kind: RecordKind::Vport, name, .. } => delete_vport(drawing, name)?,
            Change::TableDelete { kind: RecordKind::Ucs, name, .. } => delete_ucs(drawing, name)?,
            Change::TableDelete { kind: RecordKind::LayerState, name, .. } => delete_layer_state(drawing, name)?,
            Change::TableDelete { kind: RecordKind::Group, name, .. } => delete_group(drawing, name)?,
            Change::TableDelete { kind: RecordKind::Layout, .. } => {
                return Err(CollabError::InvalidName("a layout is deleted with `layout.delete`".into()));
            }
            Change::TableDelete { kind: RecordKind::Block, .. } => {
                return Err(CollabError::InvalidName("a block travels whole; it is not deleted through the record registry".into()));
            }
            Change::HeaderSet { name, value } => {
                let key = crate::change::canonical_header(name);
                if !crate::change::is_shared_header(&key) {
                    return Err(CollabError::InvalidName(format!("header variable `{name}` is not shared")));
                }
                match value {
                    Some(value) => drawing.header.set(&key, value.clone()),
                    None => {
                        let _ = drawing.header.vars.remove(&key);
                    }
                }
            }
            Change::ActiveLayout { name } => {
                drawing.active_layout = match name {
                    None => None,
                    Some(name) => {
                        let layout = drawing
                            .layouts
                            .iter()
                            .find(|layout| layout.name.eq_ignore_ascii_case(name))
                            .ok_or_else(|| CollabError::NoRecord(RecordKind::Layout, name.clone()))?;
                        Some(layout.name.clone())
                    }
                };
            }
            Change::LayoutCreate { name, tab_order, properties, .. } => {
                if drawing.layouts.iter().any(|l| l.name.eq_ignore_ascii_case(name)) {
                    return Err(CollabError::DuplicateName(RecordKind::Layout, name.clone()));
                }
                let mut layout = Layout::new(name, *tab_order);
                if let Some(properties) = properties
                    && let Ok(saved) = serde_json::from_value::<Layout>(properties.clone())
                {
                    layout.page = saved.page;
                    layout.view = saved.view;
                    layout.limits = saved.limits;
                    layout.ucs = saved.ucs;
                }
                drawing.layouts.push(layout);
            }
            Change::LayoutRename { from, to, .. } => {
                if drawing.layouts.iter().all(|l| !l.name.eq_ignore_ascii_case(from)) {
                    return Err(CollabError::NoRecord(RecordKind::Layout, from.clone()));
                }
                // A rename that only changes the casing names the layout being renamed: the check
                // must not refuse it, as `rename_layer` already allows (CodeRabbit on #2935).
                if drawing.layouts.iter().any(|l| l.name.eq_ignore_ascii_case(to) && !l.name.eq_ignore_ascii_case(from)) {
                    return Err(CollabError::DuplicateName(RecordKind::Layout, to.clone()));
                }
                if let Some(layout) = drawing.layouts.iter_mut().find(|l| l.name.eq_ignore_ascii_case(from)) {
                    layout.name = to.clone();
                }
                if drawing.active_layout.as_deref().is_some_and(|name| name.eq_ignore_ascii_case(from)) {
                    drawing.active_layout = Some(to.clone());
                }
            }
            Change::LayoutDelete { name, .. } => {
                let Some(position) = drawing.layouts.iter().position(|layout| layout.name.eq_ignore_ascii_case(name)) else {
                    return Err(CollabError::NoRecord(RecordKind::Layout, name.clone()));
                };
                let gone: std::collections::BTreeSet<Handle> = drawing.layouts[position].entities.iter().map(|entity| entity.handle).collect();
                drawing.layouts.remove(position);
                if drawing.active_layout.as_deref().is_some_and(|active| active.eq_ignore_ascii_case(name)) {
                    drawing.active_layout = None;
                }
                // The sheet's objects go with it, and so does every reference to them: the
                // cascade follows the handles, not a position in a list.
                prune_references(drawing, &gone);
            }
            Change::BlockCreate { name, properties, entities } => {
                let key = drawing.blocks.keys().find(|k| k.eq_ignore_ascii_case(name)).cloned().unwrap_or_else(|| name.clone());
                let mut block: cadcraft_doc::Block = serde_json::from_value(properties.clone())
                    .map_err(|_| CollabError::InvalidName(format!("the definition of block `{name}` could not be read")))?;
                block.name = key.clone();
                block.entities = EntityStore::default();
                for entity in entities {
                    if !drawing.layers.iter().any(|l| l.name.eq_ignore_ascii_case(&entity.common.layer)) {
                        return Err(CollabError::NoLayer(entity.common.layer.clone()));
                    }
                    block.entities.push(entity.clone());
                    // The server chose the handle; a later local allocation must not reuse it.
                    drawing.bump_handseed(entity.handle);
                }
                drawing.blocks.insert(key, std::sync::Arc::new(block));
            }
            Change::BlockDelete { name } => {
                let key = drawing.blocks.keys().find(|k| k.eq_ignore_ascii_case(name)).cloned();
                let key = key.ok_or_else(|| CollabError::NoRecord(RecordKind::Block, name.clone()))?;
                drawing.blocks.remove(&key);
            }
            Change::ConstraintCreate { constraint } => {
                // The server's solver chose the identifier and checked that the objects exist; the
                // replica only records the result. Solving here would move the geometry a second
                // time, away from the authoritative drawing.
                if drawing.constraints.iter().any(|c| c.id == constraint.id) {
                    return Err(CollabError::DuplicateConstraint(constraint.id));
                }
                drawing.constraints.push(constraint.clone());
            }
            Change::ConstraintUpdate { id, constraint } => {
                if constraint.id != *id {
                    return Err(CollabError::ConstraintMismatch { change: *id, constraint: constraint.id });
                }
                let slot = drawing.constraints.iter_mut().find(|c| c.id == *id).ok_or(CollabError::NoConstraint(*id))?;
                *slot = constraint.clone();
            }
            Change::ConstraintDelete { id } => {
                let before = drawing.constraints.len();
                drawing.constraints.retain(|c| c.id != *id);
                if drawing.constraints.len() == before {
                    return Err(CollabError::NoConstraint(*id));
                }
            }
            Change::ParametricSet { parametric } => drawing.parametric = parametric.clone(),
        }
    }
    Ok(())
}

/// Fill the plot style table `name` from the properties a change carries.
///
/// The properties are the whole table; a change that carries none leaves the record as it is.
/// An unreadable table is a protocol error, like the other records' properties.
fn fill_plot_style(drawing: &mut Drawing, name: &str, properties: Option<&serde_json::Value>) -> Result<(), CollabError> {
    let Some(properties) = properties else { return Ok(()) };
    let saved: cadcraft_doc::PlotStyleTable = serde_json::from_value(properties.clone())
        .map_err(|_| CollabError::InvalidName(format!("the properties of plot style table `{name}` could not be read")))?;
    if let Some(slot) = drawing.plot_style_tables.iter_mut().find(|t| t.name.eq_ignore_ascii_case(name)) {
        *slot = saved;
        slot.name = name.to_string();
    }
    Ok(())
}

/// Fill the annotation scale `name` from the properties a change carries.
///
/// The properties are the whole record (its two units); a change that carries none leaves the
/// record as it is. `SCALELISTEDIT` accepts only positive, finite units, so a ratio the engine
/// could not have produced is a protocol error rather than a silently read scale.
fn fill_scale(drawing: &mut Drawing, name: &str, properties: Option<&serde_json::Value>) -> Result<(), CollabError> {
    let Some(properties) = properties else { return Ok(()) };
    let saved: cadcraft_doc::AnnoScale = serde_json::from_value(properties.clone())
        .map_err(|_| CollabError::InvalidName(format!("the properties of scale `{name}` could not be read")))?;
    if !saved.is_valid() {
        return Err(CollabError::InvalidName(format!("the units of scale `{name}` must be positive")));
    }
    if let Some(slot) = drawing.scales.iter_mut().find(|s| s.name.eq_ignore_ascii_case(name)) {
        *slot = saved;
        slot.name = name.to_string();
    }
    Ok(())
}

/// Put `handle` at `anchor` in `store`.
fn place(store: &mut EntityStore, handle: Handle, anchor: &Anchor) -> Result<(), CollabError> {
    match anchor {
        Anchor::Top => {
            store.bring_to_front(handle);
            Ok(())
        }
        Anchor::Bottom => {
            store.send_to_back(handle);
            Ok(())
        }
        Anchor::After { handle: below } => {
            if store.move_next_to(handle, *below, true) {
                Ok(())
            } else {
                Err(CollabError::NoAnchor(*below))
            }
        }
        Anchor::Before { handle: above } => {
            if store.move_next_to(handle, *above, false) {
                Ok(())
            } else {
                Err(CollabError::NoAnchor(*above))
            }
        }
    }
}
