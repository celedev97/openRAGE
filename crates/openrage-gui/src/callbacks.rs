//! Connects the window's callbacks to the code that handles them.

use crate::*;

mod plugin_actions;

pub(crate) fn wire_callbacks(ui: &AppWindow) {
    wire_navigation(ui);
    wire_files(ui);
    wire_list(ui);
    wire_model(ui);
    wire_plugins(ui);
    crate::names_ui::wire_names(ui);
    wire_asi(ui);
    wire_tools(ui);
    wire_settings(ui);
    crate::tour::wire(ui);
    wire_sound(ui);
    wire_archive(ui);
    wire_mods(ui);
    wire_about(ui);
    wire_setup(ui);
    crate::update_ui::wire_update(ui);
    crate::assets_ui::wire_assets(ui);
}

/// The address bar, back/forward/up and the folder tree.
fn wire_navigation(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_navigate(move |path| with_ui(&w, |ui| navigate(ui, &path, true)));
    let w = ui.as_weak();
    ui.on_crumb_children_requested(move |path| with_ui(&w, |ui| show_crumb_children(ui, &path)));
    let w = ui.as_weak();
    ui.on_go_back(move || {
        with_ui(&w, |ui| {
            if let Some(p) = with_app(|a| a.history.back()) {
                navigate(ui, &p, false);
            }
        })
    });
    let w = ui.as_weak();
    ui.on_go_forward(move || {
        with_ui(&w, |ui| {
            if let Some(p) = with_app(|a| a.history.forward()) {
                navigate(ui, &p, false);
            }
        })
    });
    let w = ui.as_weak();
    ui.on_go_up(move || {
        with_ui(&w, |ui| {
            let parent = with_app(|a| a.listing.as_ref().and_then(|l| browser::parent(&l.vpath)));
            if let Some(p) = parent {
                navigate(ui, &p, true);
            }
        })
    });
    let w = ui.as_weak();
    ui.on_tree_toggle(move |i| with_ui(&w, |ui| toggle_tree_node(ui, i as usize)));
    let w = ui.as_weak();
    ui.on_tree_action(move |i, action| {
        with_ui(&w, |ui| {
            let Some(vpath) = with_app(|a| a.tree.nodes.get(i as usize).map(|n| n.vpath.clone())) else { return };
            match action.as_str() {
                "extract" => navigate_then(ui, &vpath, true, start_extract),
                "duplicate" => duplicate_ui::duplicate_tree_node(ui, &vpath),
                "reveal" => reveal_vpath(ui, &vpath, false),
                a if a == "favourite" || a.starts_with("favourite:") || a == "favourite-pick" => {
                    favourites_ui::add_by_action(ui, openrage_app::favourites::Place::at(&vpath), a)
                }
                "copy-path" => {
                    let msg = match copy_to_clipboard(&vpath) {
                        Ok(()) => format!("Copied {vpath}"),
                        Err(e) => format!("Cannot copy to the clipboard: {e}"),
                    };
                    ui.set_status(msg.into());
                }
                _ => {}
            }
        })
    });
    let w = ui.as_weak();
    ui.on_tree_activate(move |i| {
        with_ui(&w, |ui| {
            if let Some(p) = with_app(|a| a.tree.nodes.get(i as usize).map(|n| n.vpath.clone())) {
                navigate(ui, &p, true);
            }
        })
    });
}

/// Selecting, opening and acting on files in the list.
fn wire_files(ui: &AppWindow) {
    wire_file_select(ui);
    wire_file_marks(ui);
    wire_file_open(ui);
    wire_row_action(ui);
}

fn wire_file_select(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_file_select(move |i| {
        with_ui(&w, |ui| {
            // A click on the selected row (e.g. the first click of a
            // double-click) must not reload its preview.
            if ui.get_file_selected() == i && with_app(|a| a.selected.is_some()) {
                return;
            }
            with_app(|a| a.play_when_ready = false);
            select_row(ui, i as usize)
        })
    });
}

/// Selecting several rows, and "Extract as" on them.
fn wire_file_marks(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_file_mark(move |i, range| with_ui(&w, |ui| marks::mark_row(ui, i as usize, range)));
    let w = ui.as_weak();
    ui.on_mark_all(move || with_ui(&w, marks::mark_all));
    let w = ui.as_weak();
    ui.on_extract_as(move |format| with_ui(&w, |ui| batch_ui::extract_as(ui, &format)));
}

fn wire_file_open(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_file_open(move |i| with_ui(&w, |ui| open_row(ui, i)));
    let w = ui.as_weak();
    ui.on_folder_action(move |action| with_ui(&w, |ui| folder_action(ui, &action)));
}

fn wire_row_action(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_row_action(move |i, action| with_ui(&w, |ui| row_action(ui, i as usize, &action)));
}

/// Runs `f` on the listing and the item of the visible row `i`.
fn with_row<R>(i: i32, f: impl FnOnce(&Listing, &Item) -> Option<R>) -> Option<R> {
    with_app(|a| {
        let listing = a.listing.as_ref()?;
        let item = &listing.items[*a.visible.get(i as usize)?];
        f(listing, item)
    })
}

/// Whether the item of the visible row `i` satisfies `pred`.
fn row_matches(i: i32, pred: impl FnOnce(&Item) -> bool) -> bool {
    with_row(i, |_, item| Some(pred(item))) == Some(true)
}

/// The virtual path of the item of the visible row `i`, if it satisfies `pred`.
fn row_vpath_if(i: i32, pred: impl FnOnce(&Item) -> bool) -> Option<String> {
    with_row(i, |listing, item| {
        pred(item).then(|| item.vpath.clone().unwrap_or_else(|| browser::join(&listing.vpath, &item.name)))
    })
}

fn select_row_if_other(ui: &AppWindow, i: i32) {
    if ui.get_file_selected() != i {
        select_row(ui, i as usize);
    }
}

/// Double click / Enter on a row.
fn open_row(ui: &AppWindow, i: i32) {
    let handled = open_sound_row(ui, i)
        || (container_window::enabled() && open_container_window_row(ui, i))
        || open_scene_row(ui, i)
        || open_document_row(ui, i)
        || open_video_row(ui, i)
        || open_audio_container_row(ui, i)
        || open_clip_dictionary_row(ui, i)
        || open_viewable_row(ui, i);
    if handled {
        return;
    }
    if let Some(p) = open_target(i) {
        navigate(ui, &p, true);
    }
}

/// A texture dictionary or audio container: in its own window.
fn open_container_window_row(ui: &AppWindow, i: i32) -> bool {
    let target = with_row(i, |listing, item| {
        container_window::kind_of(item).map(|kind| (browser::join(&listing.vpath, &item.name), kind))
    });
    let Some((vpath, kind)) = target else { return false };
    select_row_if_other(ui, i);
    container_window::open(ui, &vpath, kind);
    true
}

/// The context menu's other way to open a texture dictionary or audio container than a double-click's.
fn open_other_way(ui: &AppWindow, i: i32) {
    if !container_window::enabled() {
        open_container_window_row(ui, i);
    } else if let Some(p) = open_target(i) {
        navigate(ui, &p, true);
    }
}

fn open_sound_row(ui: &AppWindow, i: i32) -> bool {
    if !row_matches(i, |item| item.kind == ItemKind::Sound) {
        return false;
    }
    if ui.get_file_selected() != i {
        with_app(|a| a.play_when_ready = true);
        select_row(ui, i as usize);
        opens_when_loaded(ui);
    } else {
        stop_sound(ui);
        toggle_sound(ui);
    }
    true
}

fn open_scene_row(ui: &AppWindow, i: i32) -> bool {
    // GTA IV placement files open as a 3D scene (before the text check:
    // they can also be edited as text, through the context menu).
    let placement =
        row_vpath_if(i, |item| item.kind == ItemKind::File && item.name.to_ascii_lowercase().ends_with(".wpl"));
    if let Some(vpath) = placement {
        scene::open_map(ui, vpath);
        return true;
    }
    // GTA IV cutscenes play in a scene (their text stays in the context menu).
    let cutscene = row_vpath_if(i, |item| {
        item.kind == ItemKind::File && item.mark != Some(Mark::Removed) && navigate::is_gta4_cutscene(item)
    });
    if let Some(vpath) = cutscene {
        scene::open_gta4(ui, vpath);
        return true;
    }
    false
}

fn open_document_row(ui: &AppWindow, i: i32) -> bool {
    if let Some(vpath) = row_vpath_if(i, navigate::is_particle_file) {
        open_editor(ui, vpath);
        return true;
    }
    if let Some(vpath) = row_vpath_if(i, is_text_file) {
        open_text_file(ui, vpath);
        return true;
    }
    if let Some(vpath) = row_vpath_if(i, is_meta_file) {
        open_xml_view(ui, vpath);
        return true;
    }
    let script = row_vpath_if(i, |item| {
        let name = item.name.to_ascii_lowercase();
        (item.kind == ItemKind::Resource && name.ends_with(".ysc"))
            || (item.kind == ItemKind::File && name.ends_with(".sco"))
    });
    if let Some(vpath) = script {
        open_script_view(ui, vpath);
        return true;
    }
    // A file a plugin previews by its type: what the plugin makes of it, in a window.
    let previewed = row_vpath_if(i, |item| {
        matches!(item.kind, ItemKind::File | ItemKind::Resource) && item.mark != Some(Mark::Removed)
    });
    if previewed.is_some_and(|vpath| plugins_ui::open_plugin_view(ui, &vpath)) {
        return true;
    }
    // GTA VI files that are shown as a list of what they hold.
    let listed = row_vpath_if(i, |item| {
        matches!(item.kind, ItemKind::File | ItemKind::Resource)
            && item.mark != Some(Mark::Removed)
            && openrage_app::gta6::facts::is_listed(&item.name.to_ascii_lowercase())
    });
    listed.is_some_and(|vpath| docs::open_contents_list(ui, &vpath))
}

fn open_video_row(ui: &AppWindow, i: i32) -> bool {
    let is_video = row_matches(i, |item| {
        item.kind == ItemKind::File && browser::is_video(&item.name) && item.mark != Some(Mark::Removed)
    });
    // Or a file without a name that turned out to be one.
    if is_video || (ui.get_file_selected() == i && ui.get_video_mode()) {
        select_row_if_other(ui, i);
        player::open_selected(ui);
        return true;
    }
    if ui.get_file_selected() == i && ui.get_preview_loading() && may_be_video(i as usize) {
        with_app(|a| a.play_when_ready = true);
        opens_when_loaded(ui);
        return true;
    }
    false
}

/// An audio container with one sound: the row plays it (it is
/// selected, so the sound is loaded or about to be).
fn open_audio_container_row(ui: &AppWindow, i: i32) -> bool {
    if !row_matches(i, |item| item.kind == ItemKind::File && item.vpath.is_none() && browser::is_audio(&item.name)) {
        return false;
    }
    select_row_if_other(ui, i);
    if ui.get_audio_mode() {
        toggle_sound(ui);
        return true;
    }
    // Still decoding; a container with several has its list by now.
    if ui.get_preview_loading() {
        with_app(|a| a.play_when_ready = true);
        opens_when_loaded(ui);
        return true;
    }
    false
}

fn open_clip_dictionary_row(ui: &AppWindow, i: i32) -> bool {
    let Some(vpath) = row_vpath_if(i, |item| is_clip_dictionary(item) && item.mark != Some(Mark::Removed)) else {
        return false;
    };
    select_row_if_other(ui, i);
    model_ui::open_clip_dictionary(ui, vpath);
    true
}

fn open_viewable_row(ui: &AppWindow, i: i32) -> bool {
    if !row_matches(i, |item| is_viewable(item) && !is_openable(item)) {
        return false;
    }
    select_row_if_other(ui, i);
    open_viewer(ui);
    true
}

/// Where a row that opens like a folder (or jumps elsewhere) leads.
fn open_target(i: i32) -> Option<String> {
    with_row(i, |listing, item| {
        if matches!(listing.location, Location::History) {
            return None;
        }
        if let Some(vpath) = &item.vpath {
            // Search hit or change: jump to its location (removed entries: their folder).
            return if item.mark == Some(Mark::Removed) { browser::parent(vpath) } else { Some(vpath.clone()) };
        }
        let opens = item.kind.is_container()
            || (item.kind == ItemKind::Resource && browser::is_texture_dict(&item.name))
            || (item.kind == ItemKind::File && browser::is_audio(&item.name));
        opens.then(|| browser::join(&listing.vpath, &item.name))
    })
}

/// Sorting, filtering, search, language, the mods overlay and extracting.
fn wire_list(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_sort_by(move |col| {
        with_ui(&w, |ui| {
            with_app(|a| {
                if a.sort_column == col {
                    a.sort_descending = !a.sort_descending;
                } else {
                    a.sort_column = col;
                    a.sort_descending = false;
                }
            });
            refresh_files(ui, None);
        })
    });
    let w = ui.as_weak();
    ui.on_settings_requested(move |tab| with_ui(&w, |ui| settings_ui::open(ui, tab)));
    let w = ui.as_weak();
    ui.on_favourites_requested(move || with_ui(&w, favourites_ui::open_window));
    let w = ui.as_weak();
    ui.on_favourite_add(move || with_ui(&w, favourites_ui::add_current));
    let w = ui.as_weak();
    ui.on_favourite_import(move || with_ui(&w, favourites_ui::import));
    let w = ui.as_weak();
    ui.on_favourite_open(move |i| with_ui(&w, |ui| favourites_ui::open(ui, i)));
    let w = ui.as_weak();
    ui.on_favourite_remove(move |i| with_ui(&w, |ui| favourites_ui::remove(ui, i)));
    let w = ui.as_weak();
    ui.on_favourite_move(move |i, delta| with_ui(&w, |ui| favourites_ui::shift(ui, i, delta)));
    let w = ui.as_weak();
    ui.on_favourite_edited(move |i, name, group| with_ui(&w, |ui| favourites_ui::edit(ui, i, &name, &group)));
    let w = ui.as_weak();
    ui.on_favourite_pick_accepted(move |folder| with_ui(&w, |ui| favourites_ui::pick_accepted(ui, &folder)));
    let w = ui.as_weak();
    ui.on_favourite_missing_answered(move |answer| with_ui(&w, |ui| favourites_ui::missing_answered(ui, answer)));
    let w = ui.as_weak();
    ui.on_group_toggled(move |group| with_ui(&w, |ui| groups::toggle(ui, group)));
    let w = ui.as_weak();
    ui.on_groups_fold(move |fold| with_ui(&w, |ui| groups::fold_all(ui, fold)));
    let w = ui.as_weak();
    ui.on_group_by_chosen(move |by| with_ui(&w, |ui| groups::choose(ui, by)));
    let w = ui.as_weak();
    ui.on_tile_layout(move |per_line| with_ui(&w, |ui| groups::lay_out_tiles(ui, per_line)));
    ui.on_list_line_of(|row| with_app(|a| groups::list_line_of(&a.groups, row.max(0) as usize)) as i32);
    let w = ui.as_weak();
    ui.on_tile_line_of(move |row| {
        let per_line = w.upgrade().map_or(1, |ui| ui.get_per_line().max(1)) as usize;
        with_app(|a| groups::tile_line_of(&a.groups, row.max(0) as usize, per_line)) as i32
    });
    let w = ui.as_weak();
    ui.on_filter_edited(move |text| {
        with_ui(&w, |ui| {
            with_app(|a| a.filter = text.to_string());
            refresh_files(ui, None);
        })
    });
    let w = ui.as_weak();
    ui.on_search(move |text| {
        with_ui(&w, |ui| {
            let q = text.trim();
            if !q.is_empty() {
                navigate(ui, &format!("?{q}"), true);
            }
        })
    });
    let w = ui.as_weak();
    ui.on_search_requested(move |text| with_ui(&w, |ui| search_ui::open(ui, &text)));
    let w = ui.as_weak();
    ui.on_language_picked(move |i| {
        with_ui(&w, |ui| {
            let query = with_app(|a| {
                a.language = (i > 0).then(|| LANGUAGES[i as usize - 1].to_owned());
                match a.listing.as_ref().map(|l| &l.location) {
                    Some(Location::Search { query, .. }) => Some(query.clone()),
                    _ => None,
                }
            });
            if let Some(q) = query {
                navigate(ui, &format!("?{q}"), false);
            }
        })
    });
    let w = ui.as_weak();
    ui.on_overlay_toggled(move |on| {
        with_ui(&w, |ui| {
            with_app(|a| a.overlay = on);
            let current = with_app(|a| a.listing.as_ref().map(|l| l.vpath.clone())).unwrap_or_default();
            rebuild_tree(ui);
            navigate(ui, &current, false);
        })
    });
    let w = ui.as_weak();
    ui.on_show_changes(move || with_ui(&w, |ui| navigate(ui, browser::CHANGES_PATH, true)));
    let w = ui.as_weak();
    ui.on_extract_selected(move || with_ui(&w, start_extract));
}

/// The model preview: camera, suggestions, export and the viewer window.
fn wire_model(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_model_orbit(move |dx, dy| {
        with_ui(&w, |ui| {
            with_app(|a| {
                a.model_view.yaw -= dx * 0.01;
                a.model_view.pitch = (a.model_view.pitch + dy * 0.01).clamp(-1.5, 1.5);
            });
            render_model(ui);
        })
    });
    let w = ui.as_weak();
    ui.on_model_zoom(move |delta| {
        with_ui(&w, |ui| {
            with_app(|a| a.model_view.zoom = (a.model_view.zoom * 1.1f32.powf(delta / 120.0)).clamp(0.2, 20.0));
            render_model(ui);
        })
    });
    let w = ui.as_weak();
    ui.on_suggestion_open(move |i| {
        with_ui(&w, |ui| {
            let pick = with_app(|a| {
                Some((a.suggestions.get(i as usize)?.clone(), a.suggest_ycd.clone(), a.suggest_awc.clone()))
            });
            match pick {
                // A sound of the selected audio container: open it and play.
                Some((sound, _, awc)) if !awc.is_empty() => {
                    with_app(|a| a.play_when_ready = true);
                    navigate(ui, &browser::join(&awc, &sound), true);
                }
                Some((model, ycd, _)) => open_model_with_animation(ui, model, ycd),
                None => {}
            }
        })
    });
    let w = ui.as_weak();
    ui.on_audio_data_search(move |text| with_ui(&w, |ui| audiodata_ui::search(ui, &text)));
    let w = ui.as_weak();
    ui.on_audio_data_pick(move |row| with_ui(&w, |ui| audiodata_ui::pick(ui, row)));
    let w = ui.as_weak();
    ui.on_model_resized(move || with_ui(&w, render_model));
    let w = ui.as_weak();
    ui.on_model_axis(move |axis| {
        with_ui(&w, |ui| {
            with_app(|a| a.model_view = axis_view(axis, a.model_view));
            render_model(ui);
        })
    });
    let w = ui.as_weak();
    ui.on_export_gltf(move || with_ui(&w, export_gltf));
    let w = ui.as_weak();
    ui.on_open_viewer(move || with_ui(&w, open_viewer));
    let w = ui.as_weak();
    ui.on_open_model_textures(move || {
        with_ui(&w, |ui| {
            if let Some(model) = with_app(|a| a.model_textures_path.clone()) {
                navigate(ui, &format!("{model}/{}", browser::MODEL_TEXTURES), true);
            }
        })
    });
}

/// The plugin list and plugin packages.
fn wire_plugins(ui: &AppWindow) {
    refresh_plugin_rows(ui);
    let w = ui.as_weak();
    ui.on_plugin_toggled(move |id, on| with_ui(&w, |ui| plugin_actions::toggle_plugin(ui, &id, on)));
    let w = ui.as_weak();
    ui.on_reload_plugins(move || with_ui(&w, plugin_actions::reload_plugins));
    let w = ui.as_weak();
    ui.on_pick_plugin_package(move || plugin_actions::pick_plugin_package(w.clone()));
    let w = ui.as_weak();
    ui.on_plugin_pkg_confirm(move || with_ui(&w, plugin_actions::confirm_plugin_package));
    let w = ui.as_weak();
    ui.on_uninstall_plugin(move |id| with_ui(&w, |ui| plugin_actions::uninstall_plugin(ui, &id)));
    let w = ui.as_weak();
    ui.on_open_plugin_folder(move || with_ui(&w, plugin_actions::open_plugin_folder));
    let w = ui.as_weak();
    ui.on_open_game_folder(move || with_ui(&w, plugin_actions::open_game_folder));
}

/// Settings, appearance, quitting and cancelling work.
fn wire_settings(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_ask_game_changed(move |ask| {
        with_ui(&w, |ui| {
            let saved = with_app(|a| {
                a.cfg.default_game = if ask { None } else { a.game_dir.clone() };
                a.cfg.save()
            });
            refresh_games(ui);
            if let Err(e) = saved {
                show_error(ui, format!("Could not save the settings: {e}"));
            }
        })
    });
    let w = ui.as_weak();
    ui.on_accent_chosen(move |mode, color| {
        accent::set(mode, color);
        with_app(|a| a.cfg.accent = Some(accent::to_setting(mode, color)));
        if let Some(ui) = w.upgrade() {
            save_settings(&ui);
            accent::apply(&ui);
        }
        viewer::set_accent();
        player::set_accent();
        container_window::set_accent();
        editor::set_accent();
        xmlview::set_accent();
        history::set_accent();
        favourites_ui::set_accent();
        search_ui::set_accent();
        legend::set_accent();
        dlc_pack_ui::set_accent();
        oiv_create_ui::set_accent();
        oiv_install_ui::set_accent();
    });
    let w = ui.as_weak();
    ui.on_icon_style_chosen(move |colourful| {
        accent::set_colour_icons(colourful);
        with_app(|a| a.cfg.icon_style = Some(accent::icon_style(colourful).to_owned()));
        if let Some(ui) = w.upgrade() {
            save_settings(&ui);
            accent::apply(&ui);
        }
        viewer::set_accent();
        player::set_accent();
        container_window::set_accent();
        editor::set_accent();
        xmlview::set_accent();
        history::set_accent();
        favourites_ui::set_accent();
        search_ui::set_accent();
        legend::set_accent();
        dlc_pack_ui::set_accent();
        oiv_create_ui::set_accent();
        oiv_install_ui::set_accent();
    });
    let w = ui.as_weak();
    ui.on_text_scale_chosen(move |scale| {
        accent::set_text_scale(scale);
        with_app(|a| a.cfg.text_size = Some(accent::text_size_setting()));
        if let Some(ui) = w.upgrade() {
            save_settings(&ui);
            accent::apply(&ui);
        }
        viewer::set_accent();
        player::set_accent();
        container_window::set_accent();
        editor::set_accent();
        xmlview::set_accent();
        history::set_accent();
        favourites_ui::set_accent();
        search_ui::set_accent();
        legend::set_accent();
        dlc_pack_ui::set_accent();
        oiv_create_ui::set_accent();
        oiv_install_ui::set_accent();
    });
    let w = ui.as_weak();
    ui.on_reduce_motion_changed(move |on| {
        accent::set_reduce_motion(on);
        with_app(|a| a.cfg.reduce_motion = Some(on));
        if let Some(ui) = w.upgrade() {
            save_settings(&ui);
            accent::apply(&ui);
        }
        viewer::set_accent();
        player::set_accent();
        container_window::set_accent();
        editor::set_accent();
        xmlview::set_accent();
        history::set_accent();
        favourites_ui::set_accent();
        search_ui::set_accent();
        legend::set_accent();
        dlc_pack_ui::set_accent();
        oiv_create_ui::set_accent();
        oiv_install_ui::set_accent();
    });
    let w = ui.as_weak();
    ui.on_view_mode_changed(move |mode| {
        with_app(|a| a.cfg.file_view = Some(view_name(mode).to_owned()));
        with_ui(&w, save_settings);
    });
    let w = ui.as_weak();
    ui.on_ui_language_changed(move |index| {
        let setting = i18n::setting(index);
        if let Some(ui) = w.upgrade() {
            i18n::apply(&ui, setting);
            with_app(|a| a.cfg.ui_language = setting.map(str::to_owned));
            save_settings(&ui);
        }
    });
    ui.on_color_hex(accent::hex_string);
    ui.on_parse_hex(|s| accent::parse_hex(&s).unwrap_or(slint::Color::from_argb_u8(0, 0, 0, 0)));
    let w = ui.as_weak();
    ui.on_theme_changed(move |mode| {
        with_app(|a| a.cfg.theme = Some(theme_name(mode).to_owned()));
        with_ui(&w, save_settings);
        viewer::set_theme(mode);
        player::set_theme(mode);
        container_window::set_theme(mode);
        editor::set_theme(mode);
        xmlview::set_theme(mode);
        history::set_theme(mode);
        favourites_ui::set_theme(mode);
        search_ui::set_theme(mode);
        legend::set_theme(mode);
        dlc_pack_ui::set_theme(mode);
        oiv_create_ui::set_theme(mode);
        oiv_install_ui::set_theme(mode);
    });
    let w = ui.as_weak();
    ui.on_edit_mode_changed(move |on| {
        editor::set_editable(on);
        asi_ui::set_edit_mode(on);
        dlc_pack_ui::set_edit_mode(on);
        oiv_install_ui::set_edit_mode(on);
        crate::particles_ui::set_editable(on);
        if let Some(ui) = w.upgrade() {
            history::refresh(&ui);
        }
    });
    ui.on_quit(|| {
        let _ = slint::quit_event_loop();
    });
    ui.on_cancel_task(|| with_app(|a| a.cancel.store(true, Ordering::Relaxed)));
}

/// Sound playback.
fn wire_sound(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_open_world_map(move || with_ui(&w, |ui| scene::open_map(ui, String::new())));
    let w = ui.as_weak();
    ui.on_open_player(move || with_ui(&w, player::open_selected));
    let w = ui.as_weak();
    ui.on_index_stop(move || with_ui(&w, stop_index_update));
    let w = ui.as_weak();
    ui.on_index_resume(move || with_ui(&w, start_index_update));
    let w = ui.as_weak();
    ui.on_audio_toggle(move || with_ui(&w, toggle_sound));
    let w = ui.as_weak();
    ui.on_audio_stop(move || with_ui(&w, stop_sound));
    let w = ui.as_weak();
    ui.on_audio_seek(move |f| with_ui(&w, |ui| seek_sound(ui, f)));
    let w = ui.as_weak();
    ui.on_audio_save_wav(move || with_ui(&w, save_wav));
    let w = ui.as_weak();
    ui.on_audio_step(move |d| {
        with_ui(&w, |ui| {
            step_sound(ui, d, true);
        })
    });
    let w = ui.as_weak();
    ui.on_audio_skip(move |secs| {
        with_ui(&w, |ui| {
            let Some(pcm) = with_app(|a| a.sound.clone()) else { return };
            let total = pcm.duration_secs().max(0.001);
            let now = with_app(|a| match &a.output {
                Some(o) if Arc::ptr_eq(o.pcm(), &pcm) && !o.finished() => o.position().as_secs_f32(),
                _ => a.sound_start,
            });
            seek_sound(ui, ((now + secs) / total).clamp(0.0, 1.0));
        })
    });
}

/// Changing archives and textures, undo and where changes are written.
pub(crate) fn wire_archive(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_archive_import(move || with_ui(&w, |ui| archive_import(ui, None)));
    let w = ui.as_weak();
    ui.on_files_dropped(move |data| {
        let paths: Vec<PathBuf> = data.file_paths().map(|it| it.map(Path::to_path_buf).collect()).unwrap_or_default();
        with_ui(&w, |ui| {
            if paths.is_empty() {
                ui.set_status("Only files and folders can be dropped here.".into());
            } else {
                drop_ui::files_dropped(ui, paths);
            }
        })
    });
    let w = ui.as_weak();
    ui.on_drop_copy(move |to_mods| with_ui(&w, |ui| drop_ui::drop_copy(ui, to_mods)));
    let w = ui.as_weak();
    ui.on_archive_replace(move || with_ui(&w, archive_replace));
    let w = ui.as_weak();
    ui.on_archive_delete(move || with_ui(&w, archive_delete));
    let w = ui.as_weak();
    ui.on_trash_selected(move || with_ui(&w, trash_ui::ask));
    let w = ui.as_weak();
    ui.on_trash_confirm(move || with_ui(&w, trash_ui::confirm));
    let w = ui.as_weak();
    ui.on_archive_rename(move || {
        with_ui(&w, |ui| {
            if disk_edit::active() {
                return disk_edit::ask_rename(ui);
            }
            let Some((vpath, name)) = selected_entry() else { return };
            open_prompt(ui, Prompt::Rename { vpath }, "Rename to", &name);
        })
    });
    let w = ui.as_weak();
    ui.on_archive_new_folder(move || {
        with_ui(&w, |ui| {
            if disk_edit::active() {
                return disk_edit::ask_new_folder(ui);
            }
            let Some(dir) = with_app(|a| a.listing.as_ref().map(|l| l.vpath.clone())) else { return };
            open_prompt(ui, Prompt::NewFolder { dir }, "New folder name", "new_folder");
        })
    });
    let w = ui.as_weak();
    ui.on_archive_new(move || with_ui(&w, new_archive_ui::archive_new));
    let w = ui.as_weak();
    ui.on_archive_pack_folder(move || with_ui(&w, new_archive_ui::archive_pack_folder));
    let w = ui.as_weak();
    ui.on_dlc_pack_new(move || with_ui(&w, dlc_pack_ui::open));
    let w = ui.as_weak();
    ui.on_oiv_create_new(move || with_ui(&w, oiv_create_ui::open));
    let w = ui.as_weak();
    ui.on_prompt_accepted(move |text| with_ui(&w, |ui| prompt_accepted(ui, text.trim())));
    let w = ui.as_weak();
    ui.on_undo(move || with_ui(&w, start_undo));
    let w = ui.as_weak();
    ui.on_write_target_changed(move |on| {
        with_ui(&w, |ui| {
            let Some(game_dir) = with_app(|a| a.game_dir.clone()) else { return };
            let target = if on { install::WriteTarget::Game } else { install::WriteTarget::Overlay };
            match install::set_write_target(&game_dir, target) {
                Ok(()) => ui.set_status(
                    if on {
                        "Changes now go into the game files; originals are kept and can be restored in History."
                            .to_owned()
                    } else {
                        format!("Changes now go into the {} folder.", overlay_name())
                    }
                    .into(),
                ),
                Err(e) => show_error(ui, format!("{e:#}")),
            }
            show_write_target(ui);
        })
    });
    let w = ui.as_weak();
    ui.on_texture_replace(move || with_ui(&w, |ui| edit_texture(ui, TextureAction::Replace)));
    let w = ui.as_weak();
    ui.on_texture_add(move || with_ui(&w, |ui| edit_texture(ui, TextureAction::Add)));
    let w = ui.as_weak();
    ui.on_texture_remove(move || with_ui(&w, |ui| edit_texture(ui, TextureAction::Remove)));
}

/// The history of changes and OpenIV packages.
fn wire_mods(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_show_history(move || {
        with_ui(&w, |ui| {
            if ui.get_history_in_window() {
                history::open(ui);
            } else {
                navigate(ui, browser::HISTORY_PATH, true);
            }
        })
    });
    let w = ui.as_weak();
    ui.on_history_window_changed(move |on| {
        with_app(|a| a.cfg.history_window = Some(on));
        with_ui(&w, save_settings);
    });
    let w = ui.as_weak();
    ui.on_own_windows_changed(move |on| {
        with_app(|a| a.cfg.own_windows = Some(on));
        container_window::set_enabled(on);
        with_ui(&w, |ui| {
            save_settings(ui);
            // The context menu offers the other way.
            refresh_files(ui, None);
        });
    });
    let w = ui.as_weak();
    ui.on_preview_visible_changed(move |on| {
        with_app(|a| a.cfg.preview_pane = Some(on));
        with_ui(&w, save_settings);
    });
    let w = ui.as_weak();
    ui.on_x11_for_drops_changed(move |on| {
        with_app(|a| a.cfg.x11_for_drops = Some(on));
        with_ui(&w, save_settings);
    });
    let w = ui.as_weak();
    ui.on_drop_hint_dismiss(move || {
        with_app(|a| a.cfg.drop_hint_off = Some(true));
        with_ui(&w, |ui| {
            ui.set_drop_hint(false);
            save_settings(ui);
        });
    });
    let w = ui.as_weak();
    ui.on_keep_originals_changed(move |on| {
        with_app(|a| a.cfg.keep_originals = Some(on));
        with_ui(&w, save_settings);
    });
    let w = ui.as_weak();
    ui.on_install_oiv(move || with_ui(&w, pick_package));
    let w = ui.as_weak();
    ui.on_uninstall_group(move || with_ui(&w, uninstall_selected_group));
}

/// Settings → Log: the level, applied at once and kept for the next start.
fn wire_log_level(ui: &AppWindow) {
    let labels: Vec<SharedString> = crate::logging::LEVELS.iter().map(|(_, label)| (*label).into()).collect();
    ui.set_log_levels(ModelRc::new(VecModel::from(labels)));
    ui.set_log_level_index(with_app(|a| crate::logging::level_index(a.cfg.log_level.as_deref())) as i32);
    let w = ui.as_weak();
    ui.on_log_level_changed(move |i| {
        let Some((level, _)) = usize::try_from(i).ok().and_then(|i| crate::logging::LEVELS.get(i)) else { return };
        crate::logging::set_level(*level);
        with_app(|a| a.cfg.log_level = Some(crate::logging::level_name(*level)));
        with_ui(&w, save_settings);
    });
}

/// The About dialog, the log and loading native names.
fn wire_about(ui: &AppWindow) {
    register_about(ui);
    let w = ui.as_weak();
    ui.on_open_log(move || with_ui(&w, plugin_actions::open_log));
    let w = ui.as_weak();
    ui.on_open_log_folder(move || with_ui(&w, plugin_actions::open_log_folder));
    wire_log_level(ui);
    legend::register_legend(ui);
    let w = ui.as_weak();
    ui.on_load_natives(move || {
        let w = w.clone();
        std::thread::spawn(move || {
            let Some(file) = rfd::FileDialog::new()
                .set_title("Load native names (natives.json in NativeDB format)")
                .add_filter("JSON", &["json"])
                .pick_file()
            else {
                return;
            };
            let msg = match openrage_app::natives::import(&file) {
                Ok(n) => format!("Loaded {n} native names; script disassemblies show them from now on."),
                Err(e) => format!("Cannot load native names: {e:#}"),
            };
            let _ = w.upgrade_in_event_loop(move |ui| ui.set_status(msg.into()));
        });
    });
}

/// Choosing a game and the setup dialog.
fn wire_setup(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_game_chosen(move |i, remember| with_ui(&w, |ui| open_game(ui, i as usize, remember)));
    let w = ui.as_weak();
    ui.on_open_setup(move || with_ui(&w, |ui| show_setup(ui, true)));
    let w = ui.as_weak();
    ui.on_setup_pick_detected(move |value| {
        with_ui(&w, |ui| {
            ui.set_setup_game_dir(value);
            show_folder_hint(ui);
        })
    });
    let w = ui.as_weak();
    ui.on_setup_game_dir_edited(move || with_ui(&w, show_folder_hint));
    let w = ui.as_weak();
    ui.on_setup_browse_game(move || {
        pick_path(w.clone(), false, "Select the game folder", |ui, p| {
            ui.set_setup_game_dir(p.display().to_string().into());
            show_folder_hint(ui);
        })
    });
    let w = ui.as_weak();
    ui.on_setup_browse_magic(move || {
        pick_path(w.clone(), true, "Select magic.dat", |ui, p| ui.set_setup_magic_path(p.display().to_string().into()))
    });
    let w = ui.as_weak();
    ui.on_setup_download_magic(move || download_magic(w.clone()));
    let w = ui.as_weak();
    ui.on_setup_run(move || with_ui(&w, run_setup));
    let w = ui.as_weak();
    ui.on_setup_leave(move || with_ui(&w, leave_setup));
}

pub(crate) fn theme_name(mode: i32) -> &'static str {
    match mode {
        1 => "light",
        2 => "dark",
        _ => "system",
    }
}

/// The file list view of the setting `file_view`: 0 list, 1 icons, 2 large icons.
pub(crate) fn view_mode(name: Option<&str>) -> i32 {
    match name {
        Some("icons") => 1,
        Some("large-icons") => 2,
        _ => 0,
    }
}

fn view_name(mode: i32) -> &'static str {
    match mode {
        1 => "icons",
        2 => "large-icons",
        _ => "list",
    }
}

pub(crate) fn theme_mode(name: Option<&str>) -> i32 {
    match name {
        Some("light") => 1,
        Some("dark") => 2,
        _ => 0,
    }
}

/// The virtual path of the item of `row`.
fn row_vpath(row: usize) -> Option<String> {
    with_app(|a| {
        let listing = a.listing.as_ref()?;
        let item = listing.items.get(*a.visible.get(row)?)?;
        Some(item.vpath.clone().unwrap_or_else(|| browser::join(&listing.vpath, &item.name)))
    })
}

/// Whether the item of `row` is one of several rows selected together.
fn row_is_marked(row: usize) -> bool {
    with_app(|a| {
        let listing = a.listing.as_ref()?;
        let idx = *a.visible.get(row)?;
        Some(a.marks.items(listing).contains(&idx))
    }) == Some(true)
}

/// Context-menu action on a file row.
pub(crate) fn row_action(ui: &AppWindow, row: usize, action: &str) {
    focus_row(ui, row, action);
    if let Some(index) = action.strip_prefix("plugin:").and_then(|i| i.parse::<usize>().ok()) {
        row_plugin_action(ui, row, index);
        return;
    }
    if let Some(export) = exports::Export::of_action(action) {
        row_export(ui, row, export);
        return;
    }
    match action {
        // The right click itself: `focus_row` above has selected the row.
        "focus" => {}
        "reveal" => {
            if let Some(vpath) = row_vpath(row) {
                reveal_vpath(ui, &vpath, false);
            }
        }
        "open" | "open-other" | "play" | "view" | "edit" | "system" | "extract" | "openformats-import" => {
            row_view_action(ui, row, action)
        }
        "xml-view" => {
            if let Some(vpath) = row_vpath(row) {
                open_xml_view(ui, vpath);
            }
        }
        "import" | "replace" | "rename" | "delete" | "trash" | "uninstall" => row_archive_action(ui, action),
        _ => row_other_action(ui, row, action),
    }
}

/// The rest of the row actions: names, favourites, duplicating and "Extract as".
fn row_other_action(ui: &AppWindow, row: usize, action: &str) {
    match action {
        "copy-hash" | "search-name" | "show-in-folder" => row_name_action(ui, row, action),
        "copy-name" | "copy-path" => row_copy_action(ui, row, action),
        a if a == "favourite" || a.starts_with("favourite:") || a == "favourite-pick" => {
            favourites_ui::add_row(ui, row, a)
        }
        "duplicate" => duplicate_ui::duplicate_row(ui, row),
        _ => row_extract_as(ui, action),
    }
}

/// Makes `row` the selected one before an action on it. Extracting, deleting and moving to the trash work on
/// all rows selected together when the clicked one is among them; then the selection stays as it is.
fn focus_row(ui: &AppWindow, row: usize, action: &str) {
    if on_selection(ui, action) && row_is_marked(row) {
        return;
    }
    marks::drop_marks(ui);
    if ui.get_file_selected() != row as i32 {
        select_row(ui, row);
    }
}

/// Whether a context-menu action works on all rows selected together (removing textures works on one).
fn on_selection(ui: &AppWindow, action: &str) -> bool {
    match action {
        "extract" | "trash" => true,
        // The textures selected in an open dictionary; files selected together have the "Export to" menu instead.
        "export:png" | "export:dds" => ui.get_texture_mode(),
        "delete" => !ui.get_texture_mode(),
        _ => action.starts_with("extract-as:"),
    }
}

/// "Extract as" entries of the context menu (`extract-as:png`, …).
fn row_extract_as(ui: &AppWindow, action: &str) {
    if let Some(format) = action.strip_prefix("extract-as:") {
        batch_ui::extract_as(ui, format);
    }
}

fn row_plugin_action(ui: &AppWindow, row: usize, index: usize) {
    let target = with_app(|a| {
        let listing = a.listing.as_ref()?;
        let item = listing.items.get(*a.visible.get(row)?)?;
        let vpath = item.vpath.clone().unwrap_or_else(|| browser::join(&listing.vpath, &item.name));
        Some((item.name.clone(), vpath, plugin_target(item)?))
    });
    if let Some((name, vpath, folder)) = target {
        match plugins::action_at(&name, folder, index) {
            Some(action) => run_plugin_action(ui, action, vpath),
            None => ui.set_status("This plugin action is no longer available.".into()),
        }
    }
}

fn row_view_action(ui: &AppWindow, row: usize, action: &str) {
    match action {
        "open" => ui.invoke_file_open(row as i32),
        "open-other" => open_other_way(ui, row as i32),
        "play" => player::open_selected(ui),
        "view" => open_viewer(ui),
        "edit" | "system" => row_edit_action(ui, row, action),
        "extract" => ui.invoke_extract_selected(),
        "openformats-import" => openformats_ui::import(ui),
        _ => {}
    }
}

fn row_edit_action(ui: &AppWindow, row: usize, action: &str) {
    if let Some(vpath) = row_vpath(row) {
        if action == "edit" {
            open_editor(ui, vpath);
        } else {
            open_with_system(ui, vpath);
        }
    }
}

/// "Export to …" of the context menu on the file of `row`.
fn row_export(ui: &AppWindow, row: usize, export: exports::Export) {
    use exports::Export;
    let Some(vpath) = row_vpath(row) else { return };
    match export {
        Export::Gltf => row_export_gltf(ui, row),
        Export::OpenFormats => openformats_ui::export(ui, vpath),
        Export::Xml => export_xml(ui, vpath),
        Export::Text => export_text_table(ui, vpath),
        Export::Swf => export_swf(ui, vpath),
        Export::Png | Export::Dds | Export::Wav => batch_ui::extract_as(ui, export.batch().unwrap_or_default()),
    }
}

/// A model as glTF: as the viewer shows it (parts, livery) once it has loaded there, otherwise converted the way
/// "Export to" converts the models of a folder. A ped is only ever put together by the viewer.
fn row_export_gltf(ui: &AppWindow, row: usize) {
    let (loaded, ped) = with_app(|a| {
        let item = a.listing.as_ref().and_then(|l| l.items.get(*a.visible.get(row)?));
        let loaded = item.is_some_and(|i| a.model.as_ref().is_some_and(|m| m.name.eq_ignore_ascii_case(&i.name)));
        (loaded, item.is_some_and(|i| i.kind == ItemKind::Ped))
    });
    if loaded {
        ui.invoke_export_gltf();
    } else if ped {
        ui.set_status("The model is still loading.".into());
    } else {
        batch_ui::extract_as(ui, "glb");
    }
}

/// "Show in File Explorer": the file or folder on disk that holds `vpath` (for a file inside an archive, the
/// archive), selected in the system's file manager. With `open_folder`, a folder on disk opens instead.
pub(crate) fn reveal_vpath(ui: &AppWindow, vpath: &str, open_folder: bool) {
    let found = with_app(|a| {
        let game_dir = a.game_dir.as_deref()?;
        let mods = if a.overlay { rage_mods::mods_dir(game_dir) } else { None };
        file_manager::disk_path(game_dir, mods.as_deref(), vpath)
    });
    let Some(path) = found else {
        return ui.set_status("This is not on disk or in an archive on disk.".into());
    };
    let shown = if open_folder && path.is_dir() { file_manager::open(&path) } else { file_manager::reveal(&path) };
    if let Err(e) = shown {
        show_error(ui, e);
    }
}

fn row_archive_action(ui: &AppWindow, action: &str) {
    let textures = ui.get_texture_mode();
    match (action, textures) {
        ("replace", true) => ui.invoke_texture_replace(),
        ("delete", true) => ui.invoke_texture_remove(),
        _ => row_entry_action(ui, action),
    }
}

/// The actions on an entry of an archive, a sound of a container or a file on disk.
fn row_entry_action(ui: &AppWindow, action: &str) {
    match action {
        "replace" => ui.invoke_archive_replace(),
        "import" => ui.invoke_archive_import(),
        "rename" => ui.invoke_archive_rename(),
        "delete" => ui.invoke_archive_delete(),
        "trash" => ui.invoke_trash_selected(),
        "uninstall" => ui.invoke_uninstall_group(),
        _ => {}
    }
}

fn row_name_action(ui: &AppWindow, row: usize, action: &str) {
    let item = with_app(|a| {
        let listing = a.listing.as_ref()?;
        let item = listing.items.get(*a.visible.get(row)?)?;
        Some((item.name.clone(), item.vpath.clone()))
    });
    let Some((name, vpath)) = item else { return };
    let stem = name.split('.').next().unwrap_or(&name).to_owned();
    match action {
        "copy-hash" => copy_hash(ui, &stem),
        "search-name" => search_ui::open(ui, &stem),
        _ => {
            if let Some(v) = vpath {
                show_in_folder(ui, &v);
            }
        }
    }
}

fn copy_hash(ui: &AppWindow, stem: &str) {
    let text = format!("0x{:08X}", rage_core::hash::joaat(&stem.to_ascii_lowercase()));
    let msg = match copy_to_clipboard(&text) {
        Ok(()) => format!("Copied {text} (hash of {stem})"),
        Err(e) => format!("Cannot copy to the clipboard: {e}"),
    };
    ui.set_status(msg.into());
}

pub(crate) fn show_in_folder(ui: &AppWindow, v: &str) {
    let folder = browser::parent(v).unwrap_or_default();
    let file = v.rsplit('/').next().unwrap_or(v).to_owned();
    navigate_then(ui, &folder, true, move |ui| jump_to_file(ui, &file));
}

/// Selects the file named `file` in the folder on show and brings its row to about the middle of the list. If its
/// group is folded away, it is unfolded first.
pub(crate) fn jump_to_file(ui: &AppWindow, file: &str) {
    if with_app(|a| groups::unfold(a, file)) {
        refresh_files(ui, None);
    }
    let row = with_app(|a| {
        let l = a.listing.as_ref()?;
        a.visible.iter().position(|&i| l.items.get(i).is_some_and(|it| it.name.eq_ignore_ascii_case(file)))
    });
    if let Some(row) = row {
        ui.invoke_jump_to_row(row as i32);
    }
}

fn row_copy_action(ui: &AppWindow, row: usize, action: &str) {
    let text = with_app(|a| {
        let listing = a.listing.as_ref()?;
        let item = listing.items.get(*a.visible.get(row)?)?;
        Some(if action == "copy-name" {
            item.name.clone()
        } else {
            item.vpath.clone().unwrap_or_else(|| browser::join(&listing.vpath, &item.name))
        })
    });
    if let Some(text) = text {
        let msg = match copy_to_clipboard(&text) {
            Ok(()) => format!("Copied {text}"),
            Err(e) => format!("Cannot copy to the clipboard: {e}"),
        };
        ui.set_status(msg.into());
    }
}

#[cfg(test)]
mod tests;

/// Collapses a tree node at once, or expands it: an archive is opened for that, so its children are read in the
/// background (the status bar shows a spinner meanwhile) and shown when they are there.
fn toggle_tree_node(ui: &AppWindow, idx: usize) {
    if with_app(|a| a.tree.collapse_if_expanded(idx)) {
        refresh_tree(ui, None);
        return;
    }
    let Some((dir, keys, overlay, (vpath, depth))) =
        with_app(|a| Some((a.game_dir.clone()?, a.keys.clone(), a.overlay, a.tree.to_expand(idx)?)))
    else {
        return;
    };
    let loading = loading::file(ui, &vpath);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let children = browser::read_children(&dir, &vpath, depth, keys, overlay);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let _loading = loading;
            // A tree built anew meanwhile (another game, the overlay switched) has no such node.
            if with_app(|a| a.game_dir.as_deref() == Some(dir.as_path()) && a.tree.insert_children(&vpath, children)) {
                refresh_tree(&ui, None);
            }
        });
    });
}
