mod accessibility_names;
mod agents_window;
mod alias_dialog;
mod animation_effects;
mod appload_dialog;
mod attedit_dialog;
mod block_description_palette;
mod chrome_geometry;
mod clipboard_between_drawings;
mod context_menu;
mod context_menus;
mod control_cmdline;
mod control_cmdline_key;
mod control_methods;
mod cursor_over_menus;
mod dialog_dispatch;
mod dimcon_inline_edit;
mod dimension_menu;
mod dimstyle_dialog;
mod display_names;
mod docking_workflows;
mod drafting_polar_increment;
mod drafting_settings_scroll;
mod drafting_spacing;
mod drawing_tab_keys;
mod file_tab_close;
mod file_tab_titles;
mod flatpak_updates;
mod hidden_command_line;
mod hidden_object_grips;
mod insert_attrib_dialog;
mod instant_modals;
mod keyboard_zoom;
mod layer_list_keys;
mod lisp_esc_at_prompt;
mod lisp_files;
mod measure_distance_snapping;
mod menubar_hover;
mod menubar_toolbar;
mod moving_clicks;
mod mspace_viewport_view;
mod mtext_double_click;
mod named_viewports_dialog;
mod native_menu_text_keys;
mod native_windows;
mod offset_clicks;
mod options_dialog;
mod options_right_click;
mod page_setup_paper_units;
mod parameters_rename;
mod pdf_import_dialog;
mod pickdrag;
mod press_first_clicks;
mod properties_described;
mod properties_units;
mod quickcalc_toggle;
mod rapid_clicks;
mod realtime_nav_release;
mod recovery_dialog;
mod save_changed_on_disk;
mod selection_cycling;
mod shared_controls;
mod shortcut_menus;
mod shortcut_recorder_esc;
mod shortcuts_checked;
mod slow_clicks;
mod snap_tab_cycling;
mod space_at_options;
mod status_bar_toggles;
mod style_dialogs;
mod system_cursor;
mod tab_strip_menubar;
#[path = "../support/temp_dir.rs"]
mod temp_dir;
mod text_double_click;
mod text_edit_in_place;
mod toolsets_gear;
mod toolsets_parametric;
mod toolsets_responsive;
mod typed_open;
mod typed_window_rubber_band;
mod ucs_settings;
mod viewport_double_click_selection;
mod viewport_frozen_grips;
mod workspace_focus;
mod zoomed_far_in;

/// One fixture for clipboard, OPEN, QSAVE and SAVEAS (including version options).
/// A test needing a different reader or writer belongs in a separate binary.
mod file_fixture {
    use cadcraft_engine::cmd::file::{IoHooks, set_io, set_write_as};
    pub const WRITTEN: &[u8] = b"0\nSECTION\n0\nENDSEC\n0\nEOF\n";

    pub fn install() {
        static INSTALL: std::sync::Once = std::sync::Once::new();
        INSTALL.call_once(|| {
            assert!(set_io(IoHooks { read: |_, _| Ok(cadcraft_engine::doc::Drawing::new_metric()), write: |_, _| Ok(WRITTEN.to_vec()), plot: None }));
            assert!(set_write_as(|_, _, _| Ok(WRITTEN.to_vec())));
        });
    }
}
