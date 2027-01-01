mod accessibility_names;
mod agents_window;
mod alias_dialog;
mod animation_effects;
mod appload_dialog;
mod attdef_dialog;
mod attedit_dialog;
mod block_description_palette;
mod chrome_geometry;
mod clipboard_between_drawings;
mod command_line_paste;
mod context_menu;
mod context_menus;
mod control_cmdline;
mod control_cmdline_key;
mod control_methods;
mod craft_ui_audit;
mod cursor_over_menus;
mod dialog_dispatch;
mod dialog_edits_stay_in_drawing;
mod dimcon_inline_edit;
mod dimension_menu;
mod dimstyle_dialog;
mod display_names;
mod docked_command_line;
mod docking_workflows;
mod drafting_polar_increment;
mod drafting_settings_scroll;
mod drafting_spacing;
mod drawing_tab_keys;
mod fast_drag;
mod file_tab_close;
mod file_tab_overflow;
mod file_tab_titles;
mod find_window;
mod flatpak_updates;
mod gpu_origin_stability;
mod gpu_viewport_stencil;
mod hatch_ok_hint;
mod hidden_command_line;
mod hidden_object_grips;
mod hover_highlight_gpu;
mod image_adjust_window;
mod image_attach_picker;
mod insert_attrib_dialog;
mod insert_drawing_file;
mod instant_modals;
mod keyboard_zoom;
mod layer_list_keys;
mod layer_state_dropdown;
mod layout_lineweights;
mod layout_mode;
mod layout_template_window;
mod lisp_esc_at_prompt;
mod lisp_files;
mod lisp_over_alias;
mod lisp_shortcuts;
mod measure_distance_snapping;
mod menubar_hover;
mod menubar_toolbar;
mod mlstyle_dialog;
mod moving_clicks;
mod mspace_viewport_view;
mod mtext_double_click;
mod named_viewports_dialog;
mod native_menu_text_keys;
mod native_windows;
mod offset_clicks;
mod options_button;
mod options_dialog;
mod options_dimensions;
mod options_right_click;
mod page_setup_custom_size;
mod page_setup_paper_units;
mod pagesetup_multi;
mod parameters_delete;
mod parameters_rename;
mod pdf_import_dialog;
mod pickdrag;
mod plot_scale_list;
mod press_first_clicks;
mod preview_zoom;
mod properties_described;
mod properties_polyline3d;
mod properties_typed_value;
mod properties_units;
mod qselect_dialog;
mod quick_properties;
mod quickcalc_toggle;
mod rapid_clicks;
mod realtime_nav_release;
mod restore_interface;
mod save_changed_on_disk;
mod selection_cycling;
mod shared_controls;
mod shortcut_menus;
mod shortcut_recorder_esc;
mod shortcuts_checked;
mod slow_clicks;
mod snap_tab_cycling;
mod software_gpu;
mod space_at_options;
mod spacemouse_questions;
mod status_bar_toggles;
mod style_dialogs;
mod system_cursor;
mod tab_wheel;
#[path = "../support/temp_dir.rs"]
mod temp_dir;
mod text_double_click;
mod text_edit_in_place;
mod textstyle_dialog;
mod toolsets_gear;
mod toolsets_parametric;
mod trackpad_scroll;
mod typed_open;
mod typed_window_rubber_band;
mod viewport_double_click_selection;
mod viewport_frozen_grips;
mod workspace_focus;
mod zoomed_far_in;

/// Plot Preview plots through a process-wide hook that `preview_zoom` records. The tests that open
/// the preview take this lock, so one never plots while the other counts.
pub(crate) static PLOT_PREVIEW: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The process-wide io hooks, set once by whichever test runs first, so every test that sets them
/// sets these: a DXF writer stub for the clipboard text, and a plot that `preview_zoom` records.
pub(crate) fn shared_io() -> cadcraft_engine::cmd::file::IoHooks {
    cadcraft_engine::cmd::file::IoHooks {
        read: |_, _| Ok(cadcraft_engine::doc::Drawing::new_metric()),
        write: |_, _| Ok(b"0\nSECTION\n0\nENDSEC\n0\nEOF\n".to_vec()),
        plot: Some(preview_zoom::recording_plot),
    }
}
