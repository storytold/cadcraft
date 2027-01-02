mod acad_interop;
#[cfg(not(target_arch = "wasm32"))]
mod acis_data_store;
mod angle_header;
mod annotative_block_contexts;
mod annotative_orientation;
mod annotative_roundtrip;
mod annotative_text_contexts;
mod assoc_array_roundtrip;
mod assoc_dependency_prune;
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
mod assoc_param_marker;
mod attdef_insert_dwg;
mod attrib_modes;
mod attrib_props;
mod block_expansion;
mod block_units;
mod closed_spline;
mod codepages;
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
mod constraint_group_dwg;
mod dash_controls;
mod dim_block_resave_roundtrip;
mod dim_block_text;
mod dim_marks_roundtrip;
mod dim_text_below;
mod dim_text_frame;
mod dim_true_colours;
mod dimassoc_angular_radial;
mod dimassoc_header;
mod dimstyle_vars_roundtrip;
mod dimtfill_roundtrip;
mod drafting_spacing;
mod dwg_active_layout;
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
mod dwg_block_name_case;
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
mod dwg_hatch_ellipse;
#[cfg(not(target_arch = "wasm32"))]
mod dwg_header_vars;
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
mod dwg_kept_object_versions;
mod dwg_layout_owner;
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
mod dwg_polyline_vertex_order;
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
mod dwg_required_dictionaries;
#[cfg(not(target_arch = "wasm32"))]
mod dwg_roundtrip_losses;
#[cfg(not(target_arch = "wasm32"))]
mod dwg_table_cell_height;
#[cfg(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")))]
mod dwg_unavailable;
mod dwt_template;
mod dxf_fidelity;
mod dxf_versions;
mod dynblock_array;
mod dynblock_hidden_attribs;
mod dynblock_params;
mod dynblock_read;
mod dynblock_rotate_flip;
mod dynblock_scale_polar;
mod dynblock_visibility_position;
mod entity_props_roundtrip;
mod exhausted_handseed;
mod followups_626;
mod groups_roundtrip;
#[cfg(not(target_arch = "wasm32"))]
mod handle_exhaustion;
mod hard_owned_objects_kept;
mod hatch_assoc_roundtrip;
mod hatch_edge_chain;
mod hatch_elliptic_edge_dedup;
mod hatch_kept_edges;
mod hatch_loop_flags;
mod hatch_pattern_def;
mod helix_roundtrip;
mod imageframe;
mod kept_data_all_modelled;
mod large_radial_dimension;
mod layer_states_acad;
mod layout_flags;
mod layout_limits_roundtrip;
mod layout_paper_units;
mod layout_plot_flags;
#[cfg(not(target_arch = "wasm32"))]
mod layout_plot_settings;
mod layout_plot_window;
mod leader_dstyle_overrides;
mod leader_vertex_elevation;
mod line_end_links;
#[cfg(not(target_arch = "wasm32"))]
mod low_handseed;
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
mod ltype_dwg_dash_count;
mod ltype_element_cap;
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
mod lwpolyline_vertex_ids;
mod minsert_marker;
mod mleader_content;
mod mleader_kept_groups;
mod mleader_roundtrip;
mod mline_roundtrip;
#[cfg(not(target_arch = "wasm32"))]
mod model_layout_plot_type;
mod mtext_background_mask;
mod mtext_caret_spaces;
mod mtext_carriage_return;
mod mtext_chunk_caret_pair;
mod mtext_columns_roundtrip;
mod mtext_embedded_object;
mod mtext_kept_groups;
mod mtext_line_spacing;
mod mtext_relative_height;
mod multiline_attributes;
mod named_page_setups;
#[cfg(not(target_arch = "wasm32"))]
mod ole2frame_roundtrip;
#[cfg(not(target_arch = "wasm32"))]
mod ole_frame;
mod ordinate_direction;
mod paperview_marker;
mod passthrough_image_roundtrip;
mod pdf_fill_outline;
mod pdf_followups;
mod pdf_import;
mod pdf_layers;
#[path = "../support/pdf_read.rs"]
mod pdf_read;
mod pdf_text;
mod pdf_viewport_roundtrip;
mod plot_layout_scale;
mod plot_model_metric_units;
mod plot_model_png_scale;
mod plot_styles;
mod plot_window_cull;
mod plot_window_wide_infinite;
mod point_tick_angle;
mod polyface_roundtrip;
mod portable_fonts;
mod proxy_graphics;
mod proxy_layers;
mod raster_decode;
mod raster_foreign_files;
mod region_roundtrip;
mod registered_applications_kept;
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
mod registered_proxy;
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
mod render_settings_version;
mod roundtrip;
mod roundtrip_audit;
mod shx_text;
mod skipped_records;
mod sortents;
mod spline_fit_data;
mod split_entities_section;
mod style_typeface;
mod svg_arc_budget;
mod svg_cubic_chain;
mod svg_curves;
mod svg_ellipse_transform_axis;
mod svg_images;
mod svg_tiny_extents;
mod table_cellstyle_roundtrip;
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
mod table_content_edit;
mod table_header_row;
mod table_kept_roundtrip;
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
mod table_native_bridge;
mod tables_objects_roundtrip;
mod text_carets_roundtrip;
mod text_implicit_alignment;
mod text_left_justify;
mod tilted_plane_save;
mod tolerance_roundtrip;
mod ucs_roundtrip;
mod user_lin_pat_roundtrip;
mod view_centre_twist;
mod view_tables_roundtrip;
mod view_target;
mod viewport_clip_roundtrip;
mod viewport_layer_overrides;
mod viewport_ucs_roundtrip;
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
mod visualstyle_dwg;
mod vport_circle_sides;
mod window_plot_build;
mod wipeout_frame;
mod wipeout_rectangle;
mod xclip_roundtrip;
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
mod xdata_dwg_text_limit;
mod xref_roundtrip;
