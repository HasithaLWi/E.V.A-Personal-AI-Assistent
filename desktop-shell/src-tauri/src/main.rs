#![windows_subsystem = "windows"]

mod brain_supervisor;
mod commands;
mod win32_float;

use brain_supervisor::BrainSupervisor;
use commands::DesktopState;
use eva_core::config::EvaConfig;
use eva_core::memory::BrainStore;
use eva_core::rag;
use eva_core::skills;
use eva_core::watchdog;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, RunEvent};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

fn main() {
    let cfg = EvaConfig::default();
    let _ = cfg.ensure_dirs();
    let panic_log_dir = cfg.log_dir.clone();
    std::panic::set_hook(Box::new(move |info| {
        commands::append_studio_log(&panic_log_dir, &format!("PANIC: {}", info));
    }));

    let overrides_path = cfg.memory_dir.join("active_overrides.json");
    let _ = win32_float::recover_crashed_overrides(&overrides_path);

    let supervisor = BrainSupervisor::new();
    let bg_cfg = cfg.clone();
    let bg_sup = Arc::clone(&supervisor);

    // Non-blocking startup: attach/start local Vulkan llama-server quickly, then defer heavy Watchdog/RAG
    thread::spawn(move || {
        {
            let mut sup = bg_sup.lock().unwrap();
            let _ = sup.start_brain(&bg_cfg, "vulkan");
        }
        thread::sleep(Duration::from_secs(6));
        loop {
            match BrainStore::open(&bg_cfg.db_path) {
                Ok(mut store) => {
                    let _ = skills::ensure_default_skills(&bg_cfg, &store);
                    let stopped = store.is_global_stop_active().unwrap_or(false);
                    if let Err(e) = rag::ingest_knowledge_dir(&bg_cfg, &mut store, None) {
                        commands::append_studio_log(&bg_cfg.log_dir, &format!("RAG tick error: {}", e));
                    }
                    if let Err(e) = watchdog::run_watchdog_tick_with_notify(&bg_cfg, &store, !stopped) {
                        commands::append_studio_log(&bg_cfg.log_dir, &format!("Watchdog tick error: {}", e));
                    }
                    if !stopped {
                        let _ = watchdog::record_auto_work_sessions(&bg_cfg, &store);
                    }
                }
                Err(e) => {
                    commands::append_studio_log(&bg_cfg.log_dir, &format!("Background DB open error: {}", e));
                }
            }
            thread::sleep(Duration::from_secs(300));
        }
    });

    let exit_sup = Arc::clone(&supervisor);
    let exit_overrides = overrides_path.clone();

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            commands::open_full_studio(app.clone());
        }))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(DesktopState {
            config: cfg,
            supervisor,
            overrides_path,
            last_capture: Mutex::new(None),
            sticky_images: Mutex::new(HashMap::new()),
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_studio_status,
            commands::start_local_brain,
            commands::stop_local_brain,
            commands::select_model_ui,
            commands::toggle_global_stop,
            commands::run_watchdog_now,
            commands::get_chat_history,
            commands::new_conversation,
            commands::switch_conversation,
            commands::rename_conversation,
            commands::send_chat_message,
            commands::resolve_pending_action,
            commands::submit_feedback,
            commands::browse_vault,
            commands::save_knowledge_note,
            commands::clean_personalai_temp,
            commands::scan_temp_storage,
            commands::scan_duplicates,
            commands::quarantine_files_ui,
            commands::list_quarantine_and_moves,
            commands::restore_quarantine_ui,
            commands::organize_folder_ui,
            commands::undo_organize_ui,
            commands::get_guardian_data,
            commands::discover_installed_apps,
            commands::allow_app_ui,
            commands::protect_app_ui,
            commands::close_process_ui,
            commands::get_brain_data,
            commands::approve_world_fact,
            commands::add_world_fact_ui,
            commands::search_knowledge_ui,
            commands::run_brain_gc_ui,
            commands::get_coding_data,
            commands::add_project_ui,
            commands::project_git_diff_ui,
            commands::run_project_tests_ui,
            commands::run_skill_ui,
            commands::get_cloud_data,
            commands::add_provider_ui,
            commands::set_provider_key_ui,
            commands::scrape_webpage_ui,
            commands::consult_provider_ui,
            commands::get_training_and_models,
            commands::approve_training_example_ui,
            commands::export_training_ui,
            commands::register_and_activate_model,
            commands::activate_model_ui,
            commands::voice_speak_ui,
            commands::voice_listen_ui,
            commands::switch_to_orb,
            commands::open_full_studio,
            commands::toggle_hud_from_orb,
            commands::list_open_windows_ui,
            commands::pin_window_ui,
            commands::snap_window_ui,
            commands::restore_all_windows_ui,
            commands::capture_foreground_window_ui,
            commands::get_last_capture,
            commands::get_sticky_payload,
            commands::open_sticky_note,
            commands::open_companion_tool,
            commands::log_ui_error,
        ])
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                match window.label() {
                    "main" => {
                        window.app_handle().exit(0);
                    }
                    "orb" | "hud" => {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                    _ => {}
                }
            }
        })
        .setup(|app| {
            // Tray Menu
            let open_studio = MenuItem::with_id(app, "open_studio", "Open E.V.A. Studio", true, None::<&str>)?;
            let to_orb = MenuItem::with_id(app, "to_orb", "Minimize to Floating Orb", true, None::<&str>)?;
            let reset_wins = MenuItem::with_id(app, "reset_wins", "Reset Pinned Windows", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit E.V.A. Safely", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open_studio, &to_orb, &reset_wins, &quit_item])?;

            let mut tray_builder = TrayIconBuilder::new().menu(&menu);
            if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }
            let _tray = tray_builder
                .tooltip("E.V.A. — Evolving Virtual Assistant")
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        commands::open_full_studio(tray.app_handle().clone());
                    }
                })
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "open_studio" => commands::open_full_studio(app.clone()),
                    "to_orb" => commands::switch_to_orb(app.clone()),
                    "reset_wins" => {
                        let st = app.state::<DesktopState>();
                        let _ = win32_float::restore_all_overrides(&st.overrides_path);
                    }
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                })
                .build(app)?;

            // Global Hotkeys (ported from FloatDeck): Alt+Shift+Space, Alt+Shift+S, Alt+Shift+R
            let sc_toggle = Shortcut::new(Some(Modifiers::ALT | Modifiers::SHIFT), Code::Space);
            let sc_capture = Shortcut::new(Some(Modifiers::ALT | Modifiers::SHIFT), Code::KeyS);
            let sc_reset = Shortcut::new(Some(Modifiers::ALT | Modifiers::SHIFT), Code::KeyR);

            let _ = app.global_shortcut().on_shortcuts(
                [sc_toggle, sc_capture, sc_reset],
                move |app, shortcut, event| {
                    if event.state != ShortcutState::Pressed {
                        return;
                    }
                    if *shortcut == sc_toggle {
                        let main_vis = app
                            .get_webview_window("main")
                            .and_then(|w| w.is_visible().ok())
                            .unwrap_or(false);
                        if main_vis {
                            commands::switch_to_orb(app.clone());
                        } else {
                            commands::open_full_studio(app.clone());
                        }
                    } else if *shortcut == sc_capture {
                        let st = app.state::<DesktopState>();
                        if let Some(fg) = win32_float::get_foreground_window(std::process::id()) {
                            if let Ok(cap) = win32_float::capture_window_png(
                                fg.hwnd,
                                &fg.title,
                                &st.config.captures_dir,
                            ) {
                                *st.last_capture.lock().unwrap() = Some(cap.clone());
                                let _ = app.emit("eva://capture-ready", cap);
                            }
                        }
                    } else if *shortcut == sc_reset {
                        let st = app.state::<DesktopState>();
                        let _ = win32_float::restore_all_overrides(&st.overrides_path);
                    }
                },
            );

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error building E.V.A. Desktop Studio");

    app.run(move |_app, event| {
        if let RunEvent::ExitRequested { .. } | RunEvent::Exit = event {
            let _ = win32_float::restore_all_overrides(&exit_overrides);
            if let Ok(mut sup) = exit_sup.lock() {
                sup.stop_brain();
            }
        }
    });
}
