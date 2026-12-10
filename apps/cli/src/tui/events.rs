//! Dispatches terminal input to TUI actions.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Position;

use crate::tui::app::{
    AppState, ListItem, MainTab, ModalState, PresetFold, StatusFilter, ViewMode,
};
use agent_env::engine::MutationIntent;

use super::ui::MouseTargets;

pub(super) fn handle_mouse_event(
    app: &mut AppState,
    targets: &MouseTargets,
    mouse: MouseEvent,
) -> bool {
    let delta: i16 = match mouse.kind {
        MouseEventKind::ScrollUp => -3,
        MouseEventKind::ScrollDown => 3,
        MouseEventKind::Down(MouseButton::Left) => 0,
        _ => return false,
    };
    let position = Position::new(mouse.column, mouse.row);
    if let ModalState::StatusFilter { highlighted } = &mut app.modal {
        if delta != 0 {
            *highlighted = highlighted.move_highlight(isize::from(delta.signum()));
        } else if let Some(filter) = targets
            .status_filter_options
            .row_at(position)
            .and_then(|index| StatusFilter::OPTIONS.get(index))
        {
            app.apply_status_filter(*filter);
        } else {
            app.modal = ModalState::None;
        }
        return true;
    }
    if !matches!(app.modal, ModalState::None) {
        if matches!(
            app.modal,
            ModalState::Confirm { .. } | ModalState::Partial { .. }
        ) {
            app.preview_scroll = app.preview_scroll.saturating_add_signed(delta);
        }
        return delta != 0;
    }

    if delta != 0 {
        if targets.main.contains(position) {
            match (app.tab, app.view_mode) {
                (_, ViewMode::Preview) => {
                    let limit = targets.preview_max_scroll;
                    app.preview_scroll = app
                        .preview_scroll
                        .min(limit)
                        .saturating_add_signed(delta)
                        .min(limit);
                }
                (MainTab::Project, ViewMode::List) => app.move_selection(isize::from(delta)),
                (MainTab::Settings, ViewMode::List) => {
                    app.settings_cursor = app
                        .settings_cursor
                        .saturating_add_signed(isize::from(delta))
                        .min(app.state.agents.len());
                }
            }
        }
        return targets.main.contains(position);
    }

    if targets.project_tab.contains(position) {
        select_tab(app, MainTab::Project);
    } else if targets.settings_tab.contains(position) {
        select_tab(app, MainTab::Settings);
    } else if targets.status_filter_button.contains(position) {
        app.open_status_filter();
    } else if targets.search_input.contains(position) {
        app.focus_search();
    } else if let Some(index) = targets.rows.row_at(position) {
        match app.tab {
            MainTab::Project
                if app
                    .filtered_items
                    .get(index)
                    .is_some_and(ListItem::is_selectable) =>
            {
                app.selected_idx = index;
                app.search_cursor = None;
                app.preview_scroll = 0;
                if targets.rows.is_disclosure_column(position) {
                    app.fold_selected_preset(PresetFold::Toggle);
                }
                app.refresh_selected_doc_cache();
            }
            MainTab::Settings if index <= app.state.agents.len() => {
                app.settings_cursor = index;
            }
            _ => {}
        }
    } else {
        return false;
    }
    true
}

fn select_tab(app: &mut AppState, tab: MainTab) {
    if app.tab == tab {
        return;
    }
    app.tab = tab;
    app.search_cursor = None;
    app.view_mode = ViewMode::List;
    app.preview_scroll = 0;
}

fn switch_tab(app: &mut AppState) {
    let tab = match app.tab {
        MainTab::Project => MainTab::Settings,
        MainTab::Settings => MainTab::Project,
    };
    select_tab(app, tab);
}

/// Processes a single keyboard event against `app`.
pub fn handle_key_event(app: &mut AppState, key: KeyEvent) {
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        app.request_quit();
        return;
    }

    if app.search_cursor.is_none()
        && key.modifiers.is_empty()
        && matches!(
            app.modal,
            ModalState::None | ModalState::StatusFilter { .. }
        )
    {
        let tab = match key.code {
            KeyCode::Char('1') => Some(MainTab::Project),
            KeyCode::Char('2') => Some(MainTab::Settings),
            _ => None,
        };
        if let Some(tab) = tab {
            app.modal = ModalState::None;
            select_tab(app, tab);
            return;
        }
    }

    match &mut app.modal {
        ModalState::StatusFilter { highlighted } => {
            match key.code {
                KeyCode::Up | KeyCode::Char('k') => *highlighted = highlighted.move_highlight(-1),
                KeyCode::Down | KeyCode::Char('j') => *highlighted = highlighted.move_highlight(1),
                KeyCode::Home => *highlighted = StatusFilter::All,
                KeyCode::End => *highlighted = StatusFilter::Available,
                KeyCode::Enter | KeyCode::Char(' ') => {
                    let filter = *highlighted;
                    app.apply_status_filter(filter);
                }
                KeyCode::Esc | KeyCode::Char('t') => app.modal = ModalState::None,
                KeyCode::Tab | KeyCode::BackTab => {
                    app.modal = ModalState::None;
                    switch_tab(app);
                }
                _ => {}
            }
            return;
        }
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
        ModalState::None => {}
    }

    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return;
    }

    if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) {
        switch_tab(app);
        return;
    }

    if let Some(cursor) = app.search_cursor {
        edit_search(app, cursor, key.code);
        return;
    }

    match key.code {
        KeyCode::Char('q') => app.request_quit(),
        KeyCode::Char('?') => app.modal = ModalState::Help,
        KeyCode::Char('r') => app.sync_selected(),
        KeyCode::Char(' ') => toggle_selected(app),
        KeyCode::Char('R') => {
            if let Err(e) = app.refresh_from_skills_manager() {
                app.toast = Some(format!("Refresh failed: {e}"));
            } else {
                app.toast
                    .get_or_insert_with(|| "Refreshed catalog and project state".into());
            }
        }
        _ => handle_navigation(app, key),
    }
}

fn edit_search(app: &mut AppState, cursor: usize, key: KeyCode) {
    let previous = cursor
        - app.search_query[..cursor]
            .chars()
            .next_back()
            .map_or(0, char::len_utf8);
    let next = cursor
        + app.search_query[cursor..]
            .chars()
            .next()
            .map_or(0, char::len_utf8);

    match key {
        KeyCode::Left => app.search_cursor = Some(previous),
        KeyCode::Right => app.search_cursor = Some(next),
        KeyCode::Home => app.search_cursor = Some(0),
        KeyCode::End => app.search_cursor = Some(app.search_query.len()),
        KeyCode::Enter => app.search_cursor = None,
        KeyCode::Esc => {
            app.search_cursor = None;
            app.search_query.clear();
            app.rebuild_filtered_items();
        }
        KeyCode::Backspace if previous != cursor => {
            app.search_query.replace_range(previous..cursor, "");
            app.search_cursor = Some(previous);
            app.rebuild_filtered_items();
        }
        KeyCode::Delete if next != cursor => {
            app.search_query.replace_range(cursor..next, "");
            app.rebuild_filtered_items();
        }
        KeyCode::Char(character) => {
            app.search_query.insert(cursor, character);
            app.search_cursor = Some(cursor + character.len_utf8());
            app.rebuild_filtered_items();
        }
        _ => {}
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

    if key.code == KeyCode::Enter {
        let has_preview_target = match app.tab {
            MainTab::Project => app.selected_item().is_some(),
            MainTab::Settings => app.selected_agent().is_some(),
        };
        if has_preview_target {
            app.preview_scroll = 0;
            app.view_mode = ViewMode::Preview;
        }
        return;
    }

    if app.tab == MainTab::Settings {
        let last = app.state.agents.len();
        match key.code {
            KeyCode::Esc => app.tab = MainTab::Project,
            KeyCode::Char('j' | 'l') | KeyCode::Down | KeyCode::Right => {
                app.settings_cursor = app.settings_cursor.saturating_add(1).min(last);
            }
            KeyCode::Char('k' | 'h') | KeyCode::Up | KeyCode::Left => {
                app.settings_cursor = app.settings_cursor.saturating_sub(1);
            }
            KeyCode::Char('g') => app.settings_cursor = 0,
            KeyCode::Char('G') => app.settings_cursor = last,
            _ => {}
        }
        return;
    }

    match key.code {
        KeyCode::Esc => {
            if !app.search_query.is_empty() {
                app.search_query.clear();
                app.rebuild_filtered_items();
            }
        }
        KeyCode::Char('/') => app.focus_search(),
        KeyCode::Char('t') => app.open_status_filter(),
        KeyCode::Left => app.fold_selected_preset(PresetFold::Collapse),
        KeyCode::Right => app.fold_selected_preset(PresetFold::Expand),
        KeyCode::Char('j') | KeyCode::Down => app.move_selection(1),
        KeyCode::Char('k') | KeyCode::Up => app.move_selection(-1),
        KeyCode::Char('g') => app.jump_top(),
        KeyCode::Char('G') => app.jump_bottom(),
        _ => {}
    }
}

fn toggle_selected(app: &mut AppState) {
    use agent_env::library::Kind;

    match app.tab {
        MainTab::Settings if app.gitignore_selected() => {
            app.apply_change(MutationIntent::SetGitignore {
                enabled: !app.manifest.gitignore,
            });
        }
        MainTab::Settings => {
            if let Some(agent) = app.selected_agent() {
                let key = agent.info.key.clone();
                let intent = if agent.project_disabled {
                    MutationIntent::EnableAgents(vec![key])
                } else {
                    MutationIntent::DisableAgents(vec![key])
                };
                app.apply_change(intent);
            }
        }
        MainTab::Project => {
            if let Some(ListItem::Preset {
                name,
                mcp_id: Some(mcp_id),
                ..
            }) = app.selected_item().cloned()
            {
                let skill_row = app
                    .library
                    .get(&Kind::SkillPreset)
                    .and_then(|items| items.get(&name));
                let mcp_row = app
                    .library
                    .get(&Kind::McpPreset)
                    .and_then(|items| items.get(&mcp_id));
                if let (Some(s), Some(m)) = (skill_row, mcp_row)
                    && s.editable
                    && m.editable
                {
                    let both_enabled = s.draft.enabled && m.draft.enabled;
                    app.apply_preset_pair(name, mcp_id, Some(!both_enabled));
                }
                return;
            }
            let (kind, id) = match app.selected_item().cloned() {
                Some(ListItem::Preset { name, .. }) => (Kind::SkillPreset, name),
                Some(ListItem::Skill { name, .. }) => (Kind::Skill, name),
                Some(ListItem::McpPreset { id }) => (Kind::McpPreset, id),
                Some(ListItem::McpServer { id, .. }) => (Kind::McpServer, id),
                _ => return,
            };
            if let Some(row) = app.library.get(&kind).and_then(|items| items.get(&id))
                && row.editable
            {
                app.apply_item(kind, id, Some(!row.draft.enabled));
            }
        }
    }
}
