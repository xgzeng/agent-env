//! Keybinding dispatch from `crossterm::event::KeyEvent` to `AppState` actions.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::engine::MutationIntent;
use crate::tui::app::{AppState, Focus, ListItem, ModalState, QuitChoice, ViewMode};

/// Processes a single keyboard event against `app`.
pub fn handle_key_event(app: &mut AppState, key: KeyEvent) {
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        app.request_quit();
        return;
    }

    match &mut app.modal {
        ModalState::Confirm { .. } => {
            match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter | KeyCode::Char(' ') => {
                    app.confirm_modal();
                }
                KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc | KeyCode::Char('q') => {
                    app.cancel_modal();
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    app.preview_scroll = app.preview_scroll.saturating_sub(1)
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    app.preview_scroll = app.preview_scroll.saturating_add(1)
                }
                _ => {}
            }
            return;
        }
        ModalState::HardError { .. } => {
            match key.code {
                KeyCode::Enter | KeyCode::Esc | KeyCode::Char('q') => {
                    app.modal = ModalState::None;
                }
                _ => {}
            }
            return;
        }
        ModalState::Partial { .. } => {
            match key.code {
                KeyCode::Enter | KeyCode::Esc => app.modal = ModalState::None,
                KeyCode::Up | KeyCode::Char('k') => {
                    app.preview_scroll = app.preview_scroll.saturating_sub(1)
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    app.preview_scroll = app.preview_scroll.saturating_add(1)
                }
                _ => {}
            }
            return;
        }
        ModalState::Help => {
            match key.code {
                KeyCode::Char('?') | KeyCode::Esc | KeyCode::Char('q') => {
                    app.modal = ModalState::None;
                }
                _ => {}
            }
            return;
        }
        ModalState::QuitUnsaved { selected } => {
            let choice = match key.code {
                KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right => {
                    *selected = selected.other();
                    return;
                }
                KeyCode::Enter => *selected,
                KeyCode::Char('s') | KeyCode::Char('S') => QuitChoice::Save,
                KeyCode::Char('d') | KeyCode::Char('D') => QuitChoice::Discard,
                KeyCode::Esc => {
                    app.modal = ModalState::None;
                    return;
                }
                _ => return,
            };
            match choice {
                QuitChoice::Save => app.save_pending_and_quit(),
                QuitChoice::Discard => app.should_quit = true,
            }
            return;
        }
        ModalState::None => {}
    }

    if key.modifiers.contains(KeyModifiers::CONTROL) {
        if key.code == KeyCode::Char('s') {
            app.save_pending();
        }
        return;
    }

    if app.search_mode {
        match key.code {
            KeyCode::Esc => {
                app.search_query.clear();
                app.search_mode = false;
                app.rebuild_filtered_items();
            }
            KeyCode::Enter => {
                app.search_mode = false;
            }
            KeyCode::Backspace => {
                app.search_query.pop();
                app.rebuild_filtered_items();
            }
            KeyCode::Char(c) => {
                app.search_query.push(c);
                app.rebuild_filtered_items();
            }
            _ => {}
        }
        return;
    }

    match key.code {
        KeyCode::Char('q') => app.request_quit(),
        KeyCode::Char('?') => app.modal = ModalState::Help,
        KeyCode::Char('s') => app.save_pending(),
        KeyCode::Char('d') => app.discard_pending(),
        KeyCode::Char(' ') => toggle_selected(app),
        KeyCode::Char('u') => {
            if app.focus == Focus::List
                && let Some(ListItem::Skill { name, .. }) = app.selected_item().cloned()
            {
                app.begin_mutation(MutationIntent::UpdateSkills(vec![name]));
            }
        }
        KeyCode::Char('S') => app.begin_mutation(MutationIntent::Sync { update: false }),
        KeyCode::Char('i') => app.begin_mutation(MutationIntent::UpdateGitignore { remove: false }),
        KeyCode::Char('r') => {
            if let Err(e) = app.refresh_from_skills_manager() {
                app.toast = Some(format!("Refresh failed: {e}"));
            }
        }
        _ => handle_navigation(app, key),
    }
}

fn handle_navigation(app: &mut AppState, key: KeyEvent) {
    if app.view_mode == ViewMode::Preview {
        match key.code {
            KeyCode::Esc => {
                app.view_mode = ViewMode::List;
                app.preview_scroll = 0;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                app.preview_scroll = app.preview_scroll.saturating_add(1);
            }
            KeyCode::Char('k') | KeyCode::Up => {
                app.preview_scroll = app.preview_scroll.saturating_sub(1);
            }
            KeyCode::Char('J') | KeyCode::PageDown => {
                app.preview_scroll = app.preview_scroll.saturating_add(10);
            }
            KeyCode::Char('K') | KeyCode::PageUp => {
                app.preview_scroll = app.preview_scroll.saturating_sub(10);
            }
            KeyCode::Char('g') => {
                app.preview_scroll = 0;
            }
            _ => {}
        }
        return;
    }

    match key.code {
        KeyCode::Char('a') => {
            app.focus = match app.focus {
                Focus::List => Focus::AgentsStrip,
                Focus::AgentsStrip => Focus::List,
            };
        }
        KeyCode::Esc => {
            if !app.search_query.is_empty() {
                app.search_query.clear();
                app.rebuild_filtered_items();
            } else {
                app.focus = Focus::List;
            }
        }
        KeyCode::Char('/') => {
            app.focus = Focus::List;
            app.search_mode = true;
        }
        KeyCode::Tab => {
            app.status_filter = app.status_filter.next();
            app.rebuild_filtered_items();
        }
        KeyCode::Char('f') => {
            app.cycle_facet_filter();
        }
        KeyCode::Char('j') | KeyCode::Down => app.move_selection(1),
        KeyCode::Char('k') | KeyCode::Up => app.move_selection(-1),
        KeyCode::Char('g') => app.jump_top(),
        KeyCode::Char('G') => app.jump_bottom(),
        KeyCode::Char('h') | KeyCode::Left if app.focus == Focus::AgentsStrip => {
            if !app.state.agents.is_empty() && app.agent_cursor > 0 {
                app.agent_cursor -= 1;
            }
        }
        KeyCode::Char('l') | KeyCode::Right if app.focus == Focus::AgentsStrip => {
            if !app.state.agents.is_empty() && app.agent_cursor + 1 < app.state.agents.len() {
                app.agent_cursor += 1;
            }
        }
        KeyCode::Char('R') if app.focus == Focus::AgentsStrip => {
            app.begin_mutation(MutationIntent::ResetAgents);
        }
        KeyCode::Enter => {
            let has_preview_target = match app.focus {
                Focus::AgentsStrip => app.state.agents.get(app.agent_cursor).is_some(),
                Focus::List => app.selected_item().is_some(),
            };
            if has_preview_target {
                app.preview_scroll = 0;
                app.view_mode = ViewMode::Preview;
            }
        }
        _ => {}
    }
}

fn toggle_selected(app: &mut AppState) {
    match app.focus {
        Focus::AgentsStrip => {
            if let Some(agent) = app.state.agents.get(app.agent_cursor) {
                let key = agent.info.key.clone();
                let intent = if agent.project_disabled {
                    MutationIntent::EnableAgents(vec![key])
                } else {
                    MutationIntent::DisableAgents(vec![key])
                };
                app.begin_mutation(intent);
            }
        }
        Focus::List => {
            let Some(item) = app.selected_item().cloned() else {
                return;
            };
            match item {
                ListItem::Preset { name, .. } => {
                    let intent = if app.manifest.presets.enabled.contains(&name) {
                        MutationIntent::DisablePresets(vec![name])
                    } else {
                        MutationIntent::EnablePresets(vec![name])
                    };
                    app.begin_mutation(intent);
                }
                ListItem::VirtualGroup { .. } => {}
                ListItem::Skill { name, .. } => {
                    let enabled = app.state.effective_enabled.contains(&name);
                    let intent = if enabled {
                        MutationIntent::DisableSkills(vec![name])
                    } else {
                        MutationIntent::EnableSkills(vec![name])
                    };
                    app.begin_mutation(intent);
                }
                ListItem::McpPreset { id } => {
                    use crate::mcp::commands::SelectionChange;
                    if let Some(registry_path) = &app.registry_path {
                        let change = if app.manifest.mcp.presets.enabled.contains(&id) {
                            SelectionChange::DisablePreset(id)
                        } else {
                            SelectionChange::EnablePreset(id)
                        };
                        app.begin_mutation(MutationIntent::McpSelection {
                            change,
                            registry_path: registry_path.clone(),
                        });
                    }
                }
                ListItem::McpServer { id, .. } => {
                    use crate::mcp::commands::SelectionChange;
                    if let Some(registry_path) = &app.registry_path {
                        let change = if app.mcp_selection().enabled_servers.contains(&id) {
                            SelectionChange::DisableServer(id)
                        } else {
                            SelectionChange::EnableServer(id)
                        };
                        app.begin_mutation(MutationIntent::McpSelection {
                            change,
                            registry_path: registry_path.clone(),
                        });
                    }
                }
            }
        }
    }
}
