//! Keybinding dispatch from `crossterm::event::KeyEvent` to `AppState` actions.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::engine::MutationIntent;
use crate::tui::app::{AppState, Focus, ListItem, ModalState, ViewMode};

/// Processes a single keyboard event against `app`.
pub fn handle_key_event(app: &mut AppState, key: KeyEvent) {
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        app.should_quit = true;
        return;
    }

    match &app.modal {
        ModalState::Confirm { .. } => {
            match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter | KeyCode::Char(' ') => {
                    app.confirm_modal();
                }
                KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc | KeyCode::Char('q') => {
                    app.cancel_modal();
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
        ModalState::Help => {
            match key.code {
                KeyCode::Char('?') | KeyCode::Esc | KeyCode::Char('q') => {
                    app.modal = ModalState::None;
                }
                _ => {}
            }
            return;
        }
        ModalState::None => {}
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

    if app.view_mode == ViewMode::Preview {
        match key.code {
            KeyCode::Esc => {
                app.view_mode = ViewMode::List;
                app.preview_scroll = 0;
            }
            KeyCode::Char('q') => app.should_quit = true,
            KeyCode::Char('?') => app.modal = ModalState::Help,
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
            KeyCode::Char(' ') => toggle_selected(app),
            KeyCode::Char('u') => {
                if let Some(ListItem::Skill { name, .. }) = app.selected_item().cloned() {
                    app.begin_mutation(MutationIntent::UpdateSkills(vec![name]));
                }
            }
            KeyCode::Char('S') => app.begin_mutation(MutationIntent::Sync { update: false }),
            KeyCode::Char('i') => {
                app.begin_mutation(MutationIntent::UpdateGitignore { remove: false });
            }
            KeyCode::Char('r') => {
                if let Err(e) = app.refresh_from_skills_manager() {
                    app.toast = Some(format!("Refresh failed: {e}"));
                }
            }
            _ => {}
        }
        return;
    }

    match key.code {
        KeyCode::Char('q') => app.should_quit = true,
        KeyCode::Char('?') => app.modal = ModalState::Help,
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
        KeyCode::Char(' ') => toggle_selected(app),
        KeyCode::Char('u') => {
            if let Some(ListItem::Skill { name, .. }) = app.selected_item().cloned() {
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
            }
        }
    }
}
