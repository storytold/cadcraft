//! Browser panel layout storage, independent of drawings and native workspace files.

use cadcraft_ui_egui::{
    UiState,
    cmdline::{self, MAX_LINES},
    docking,
};
use serde_json::{Value, json};

#[cfg(any(test, target_arch = "wasm32"))]
pub fn storage_key(version: u32) -> String {
    format!("cadcraft.panel-layout.v{version}")
}

/// Read the current version first, then earlier versions, then the unversioned key.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn storage_keys(version: u32) -> impl Iterator<Item = String> {
    (1..=version).rev().map(storage_key).chain(std::iter::once("cadcraft.panel-layout".into()))
}
const MAX_BYTES: usize = 64 * 1024;

/// Serialize validated panel placement, visibility and command history height, with a bounded record size.
pub fn save(ui: &UiState) -> Result<String, String> {
    docking::validate(&ui.docking)?;
    if ui.history_lines > MAX_LINES {
        return Err("historyLines must be between 0 and 12".into());
    }
    let saved = json!({
        "version": docking::LAYOUT_VERSION,
        "docking": ui.docking,
        "showToolsets": ui.show_toolsets,
        "showPalettes": ui.show_palettes,
        "historyLines": ui.history_lines,
        "cmdlineWidth": ui.cmdline_width,
    })
    .to_string();
    if saved.len() > MAX_BYTES {
        return Err("panel layout exceeds 64 KiB".into());
    }
    Ok(saved)
}

/// Validate the entire optional record before changing any UI field.
pub fn restore(ui: &mut UiState, saved: &str) -> Result<(), String> {
    if saved.len() > MAX_BYTES {
        return Err("panel layout exceeds 64 KiB".into());
    }
    let value: Value = serde_json::from_str(saved).map_err(|error| error.to_string())?;
    if !value.get("version").and_then(Value::as_u64).is_some_and(docking::supports_layout_version) {
        return Err("unsupported panel layout version".into());
    }
    let workspace: docking::Workspace =
        serde_json::from_value(value.get("docking").cloned().ok_or("missing panel layout")?).map_err(|error| error.to_string())?;
    docking::validate(&workspace)?;
    let tools = value.get("showToolsets").and_then(Value::as_bool).ok_or("invalid Tool Sets visibility")?;
    let palettes = value.get("showPalettes").and_then(Value::as_bool).ok_or("invalid palette visibility")?;
    // Records written before history height was persisted leave the current value alone.
    let history_lines = match value.get("historyLines") {
        Some(lines) => lines.as_u64().filter(|&n| n <= MAX_LINES as u64).ok_or("historyLines must be a whole number from 0 to 12")? as usize,
        None => ui.history_lines,
    };
    // So do records written before the width was; null is the automatic width.
    let cmdline_width = match value.get("cmdlineWidth") {
        Some(Value::Null) => None,
        Some(width) => Some(width.as_f64().and_then(cmdline::valid_width).ok_or("cmdlineWidth must be a number or null")?),
        None => ui.cmdline_width,
    };
    ui.docking = workspace;
    ui.show_toolsets = tools;
    ui.show_palettes = palettes;
    ui.history_lines = history_lines;
    ui.cmdline_width = cmdline_width;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_engine::Session;
    use cadcraft_ui_egui::{CadApp, Services};

    #[test]
    fn floating_and_hidden_panels_survive_storage_without_replacing_drawing_state() {
        let mut source = CadApp::new(Session::default(), Services::default());
        source.run("ui.dock", json!({"operation":"float","panel":"toolSets","rect":[120,90,340,410]})).unwrap();
        source.run("ui.dock", json!({"operation":"close","panel":"properties"})).unwrap();
        source.run("ui.cmdline.lines", json!({"lines":5})).unwrap();
        source.run("ui.cmdline.width", json!({"width":900})).unwrap();
        let saved = save(&source.ui).unwrap();
        let mut destination = CadApp::new(Session::default(), Services::default());
        destination.session.start("line").unwrap();
        let before = destination.session.doc().unwrap().clone();
        restore(&mut destination.ui, &saved).unwrap();
        assert_eq!(destination.ui.docking, source.ui.docking);
        assert_eq!(destination.ui.show_toolsets, source.ui.show_toolsets);
        assert_eq!(destination.ui.show_palettes, source.ui.show_palettes);
        assert_eq!(destination.ui.history_lines, 5);
        assert_eq!(destination.ui.cmdline_width, Some(900.0));
        assert_eq!(destination.session.running.as_ref().map(|command| command.id.as_str()), Some("line"));
        assert_eq!(destination.session.doc().unwrap(), &before);
    }

    #[test]
    fn panel_layout_storage_prefers_the_latest_version() {
        let keys: Vec<_> = storage_keys(docking::LAYOUT_VERSION).collect();
        assert_eq!(
            keys,
            [
                "cadcraft.panel-layout.v5",
                "cadcraft.panel-layout.v4",
                "cadcraft.panel-layout.v3",
                "cadcraft.panel-layout.v2",
                "cadcraft.panel-layout.v1",
                "cadcraft.panel-layout"
            ]
        );
    }

    /// A build from before the command line's width saves the version 3 record without it (#5224).
    #[test]
    fn the_command_line_width_survives_an_older_build_saving_its_layout() {
        let mut storage = std::collections::HashMap::new();
        let old_record = || {
            let mut record: Value = serde_json::from_str(&save(&UiState::default()).unwrap()).unwrap();
            record["version"] = json!(3);
            record.as_object_mut().unwrap().remove("cmdlineWidth");
            (storage_key(3), record.to_string())
        };
        let mut ui = UiState::default();
        ui.cmdline_width = Some(900.0);
        storage.insert(storage_key(docking::LAYOUT_VERSION), save(&ui).unwrap());
        storage.extend([old_record()]);
        let saved = storage_keys(docking::LAYOUT_VERSION).find_map(|key| storage.get(&key)).unwrap();
        let mut restored = UiState::default();
        restore(&mut restored, saved).unwrap();
        assert_eq!(restored.cmdline_width, ui.cmdline_width);
    }

    #[test]
    fn version_four_panel_layout_is_imported_and_images_round_trip() {
        let mut app = CadApp::new(Session::default(), Services::default());
        app.ui.cmdline_width = Some(900.0);
        app.run("ui.dock", json!({"operation":"open","panel":"textStyles"})).unwrap();
        app.run("ui.dock", json!({"operation":"float","panel":"textStyles","rect":[120,90,340,410]})).unwrap();
        let mut record: Value = serde_json::from_str(&save(&app.ui).unwrap()).unwrap();
        record["version"] = json!(4);
        let mut restored = UiState::default();
        restore(&mut restored, &record.to_string()).unwrap();
        assert_eq!(restored.docking, app.ui.docking);
        assert_eq!(restored.cmdline_width, app.ui.cmdline_width);
        app.ui = restored;
        app.run("ui.dock", json!({"operation":"open","panel":"images"})).unwrap();
        app.run("ui.dock", json!({"operation":"float","panel":"images","rect":[440,160,340,410]})).unwrap();
        let saved = save(&app.ui).unwrap();
        let mut restored = UiState::default();
        restore(&mut restored, &saved).unwrap();
        assert_eq!(restored.docking, app.ui.docking);
        assert!(restored.docking.layout().contains(&docking::Panel::Images));
        assert_eq!(restored.cmdline_width, app.ui.cmdline_width);
    }

    #[test]
    fn version_two_panel_layout_is_imported_without_losing_placement() {
        let mut source = CadApp::new(Session::default(), Services::default());
        source.run("ui.dock", json!({"operation":"float","panel":"toolSets","rect":[120,90,340,410]})).unwrap();
        let mut saved: Value = serde_json::from_str(&save(&source.ui).unwrap()).unwrap();
        saved["version"] = json!(2);
        saved.as_object_mut().unwrap().remove("historyLines");
        let mut restored = UiState::default();
        let original_height = restored.history_lines;
        restore(&mut restored, &saved.to_string()).unwrap();
        assert_eq!(restored.docking, source.ui.docking);
        assert_eq!(restored.show_toolsets, source.ui.show_toolsets);
        assert_eq!(restored.history_lines, original_height);
    }

    #[test]
    fn history_height_accepts_both_limits_and_rejects_invalid_values_atomically() {
        let mut source = UiState::default();
        let mut restored = UiState::default();
        source.show_palettes = !restored.show_palettes;
        for lines in [0, 12] {
            source.history_lines = lines;
            let saved = save(&source).unwrap();
            restored.history_lines = 5;
            restore(&mut restored, &saved).unwrap();
            assert_eq!(restored.history_lines, lines);
        }

        let valid: Value = serde_json::from_str(&save(&source).unwrap()).unwrap();
        restored.show_palettes = !source.show_palettes;
        let before = serde_json::to_value(&restored).unwrap();
        for bad in [json!(13), json!(-1), json!("5"), json!(1.5), Value::Null] {
            let mut invalid = valid.clone();
            invalid["historyLines"] = bad;
            assert!(restore(&mut restored, &invalid.to_string()).is_err());
            assert_eq!(serde_json::to_value(&restored).unwrap(), before);
        }
        source.history_lines = 13;
        assert!(save(&source).is_err());
    }

    #[test]
    fn malformed_or_unsupported_storage_is_rejected_atomically() {
        let mut ui = UiState::default();
        let before = serde_json::to_value(&ui).unwrap();
        let valid: Value = serde_json::from_str(&save(&ui).unwrap()).unwrap();
        for (field, bad) in [
            ("version", json!(0)),
            ("version", json!(docking::LAYOUT_VERSION + 1)),
            ("docking", json!({})),
            ("showToolsets", json!("false")),
            ("showPalettes", Value::Null),
        ] {
            let mut invalid = valid.clone();
            invalid[field] = bad;
            assert!(restore(&mut ui, &invalid.to_string()).is_err());
            assert_eq!(serde_json::to_value(&ui).unwrap(), before);
        }
        for invalid in ["not json".to_string(), " ".repeat(MAX_BYTES + 1)] {
            assert!(restore(&mut ui, &invalid).is_err());
            assert_eq!(serde_json::to_value(&ui).unwrap(), before);
        }
    }

    #[test]
    fn storage_cannot_remove_the_document_view() {
        let mut ui = UiState::default();
        let before = serde_json::to_value(&ui).unwrap();
        let mut invalid = ui.clone();
        invalid.docking = cadcraft_ui_egui::docking::Workspace::default();
        assert!(save(&invalid).is_err());
        let mut record: Value = serde_json::from_str(&save(&ui).unwrap()).unwrap();
        record["docking"] = serde_json::to_value(&invalid.docking).unwrap();
        assert!(restore(&mut ui, &record.to_string()).is_err());
        assert_eq!(serde_json::to_value(&ui).unwrap(), before);
    }
}
