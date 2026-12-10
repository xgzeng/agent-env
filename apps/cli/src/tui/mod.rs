//! Interactive TUI entrypoint, RAII `TerminalGuard`, and panic-safe terminal restoration.

pub mod app;
pub mod events;
pub mod ui;

use std::io::{self, Stdout};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crossterm::event::{self, DisableMouseCapture, EnableMouseCapture, Event};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

use agent_env::skills_manager::Catalog;

use app::AppState;

static TERMINAL_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Restores terminal raw mode, mouse capture, and alternate screen on drop or panic.
pub fn restore_terminal_state() {
    if TERMINAL_ACTIVE.swap(false, Ordering::SeqCst) {
        let _ = disable_raw_mode();
        let mut stdout = io::stdout();
        let _ = execute!(stdout, DisableMouseCapture);
        let _ = execute!(stdout, LeaveAlternateScreen);
    }
}

/// RAII guard managing raw mode, alternate screen, and panic hook installation.
pub struct TerminalGuard {
    terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl TerminalGuard {
    /// Installs a panic-restoring hook, enables raw mode, and enters the alternate screen.
    pub fn enter() -> anyhow::Result<Self> {
        install_panic_hook();
        enable_raw_mode()?;
        TERMINAL_ACTIVE.store(true, Ordering::SeqCst);
        let mut stdout = io::stdout();
        if let Err(err) = execute!(stdout, EnterAlternateScreen, EnableMouseCapture) {
            restore_terminal_state();
            return Err(err.into());
        }

        let backend = CrosstermBackend::new(stdout);
        match Terminal::new(backend) {
            Ok(terminal) => Ok(Self { terminal }),
            Err(err) => {
                restore_terminal_state();
                Err(err.into())
            }
        }
    }

    pub fn terminal_mut(&mut self) -> &mut Terminal<CrosstermBackend<Stdout>> {
        &mut self.terminal
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal_state();
    }
}

fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal_state();
        default_hook(info);
    }));
}

/// Launches the interactive TUI for `project_root` and `catalog`.
pub fn run(project_root: &Path, catalog: Catalog) -> anyhow::Result<()> {
    run_with_catalog_path(project_root, catalog, None)
}

pub(crate) fn run_with_catalog_path(
    project_root: &Path,
    catalog: Catalog,
    cli_override: Option<PathBuf>,
) -> anyhow::Result<()> {
    let mut app = AppState::new(project_root, catalog, cli_override)?;
    let mut guard = TerminalGuard::enter()?;

    let mut targets = ui::MouseTargets::default();
    let mut redraw = true;
    while !app.should_quit {
        if redraw {
            guard.terminal_mut().draw(|frame| {
                targets = ui::draw_with_mouse_targets(frame, &app);
            })?;
        }
        redraw = if event::poll(Duration::from_millis(200))? {
            match event::read()? {
                Event::Key(key) => {
                    events::handle_key_event(&mut app, key);
                    true
                }
                Event::Mouse(mouse) => events::handle_mouse_event(&mut app, &targets, mouse),
                Event::Resize(_, _) => true,
                _ => false,
            }
        } else {
            false
        };
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::time::Instant;

    use crossterm::event::{
        KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::layout::Position;
    use tempfile::TempDir;

    use agent_env::config::Manifest;
    use agent_env::engine::MutationIntent;
    use agent_env::engine::exec::FaultHook;
    use agent_env::skills_manager::{AgentInfo, Catalog, PresetInfo, SkillInfo};

    use super::app::{AfterSave, AppState, ListItem, MainTab, ModalState, StatusFilter, ViewMode};
    use super::events::{handle_key_event, handle_mouse_event};
    use super::ui::{MouseTargets, draw_with_mouse_targets, render_to_test_buffer};
    use super::{TERMINAL_ACTIVE, restore_terminal_state};

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn assert_preset_status_count(app: &AppState, label: &str, count: &str) {
        let buffer = render_to_test_buffer(app, 120, 30);
        let label = format!("{label} ");
        let row = buffer
            .content()
            .chunks(usize::from(buffer.area.width))
            .map(|cells| cells.iter().map(|cell| cell.symbol()).collect::<String>())
            .find(|row| {
                row.strip_prefix('│').is_some_and(|value| {
                    value
                        .strip_prefix("▾ ")
                        .or_else(|| value.strip_prefix("▸ "))
                        .unwrap_or(value)
                        .starts_with(&label)
                })
            })
            .expect("preset row should be visible");
        let (_, after_selection) = row
            .split_once(['●', '◐', '○'])
            .expect("preset has a selection indicator");
        assert_eq!(
            after_selection.split_whitespace().next(),
            Some(count),
            "got: {row}"
        );
    }

    #[test]
    fn folds_presets_without_regrouping_their_hidden_members() {
        let project = TempDir::new().unwrap();
        let root = project.path();
        let registry = root.join("mcp.toml");
        fs::write(
            &registry,
            r#"version = 1
[presets.Core]
members = ["tool"]
[presets.overlap]
members = ["tool"]
[servers.tool.connection]
transport = "stdio"
command = "fixture"
"#,
        )
        .unwrap();
        let catalog = build_large_catalog(&root.join("lib"), 1, 4);
        let mut app = AppState::new_with_protected(root, catalog, None, vec![]).unwrap();
        app.set_mcp_registry_path(registry);

        handle_key_event(&mut app, key(KeyCode::Left));
        assert!(
            matches!(app.selected_item(), Some(ListItem::Preset { name, mcp_id: Some(mcp), .. }) if name == "Core" && mcp == "Core")
        );
        assert!(
            !app.filtered_items
                .iter()
                .any(|item| matches!(item, ListItem::Skill { .. }))
        );
        // Combined Core preset has 4 skills + 1 MCP server = 5 members
        assert_preset_status_count(&app, "Core", "0/5");
        let mcp_rows = |app: &AppState| {
            app.filtered_items
                .iter()
                .filter(|item| matches!(item, ListItem::McpServer { .. }))
                .count()
        };
        // Core is folded so its MCP member is hidden; overlap is still expanded -> 1 MCP row
        assert_eq!(mcp_rows(&app), 1);

        handle_key_event(&mut app, key(KeyCode::Down));
        assert!(matches!(app.selected_item(), Some(ListItem::McpPreset { id }) if id == "overlap"));
        handle_key_event(&mut app, key(KeyCode::Left));
        assert_eq!(mcp_rows(&app), 0);
        handle_key_event(&mut app, key(KeyCode::Right));
        assert_eq!(mcp_rows(&app), 1);

        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        let mut targets = MouseTargets::default();
        terminal
            .draw(|frame| targets = draw_with_mouse_targets(frame, &app))
            .unwrap();
        handle_mouse_event(
            &mut app,
            &targets,
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: targets.main.x + 1,
                row: targets.main.y + 5,
                modifiers: KeyModifiers::NONE,
            },
        );
        assert!(
            app.filtered_items
                .iter()
                .any(|item| matches!(item, ListItem::Skill { .. }))
        );
        assert_eq!(mcp_rows(&app), 2);
        assert!(!app.has_pending_changes());
    }

    #[test]
    fn filter_text_box_supports_click_focus_and_edits_at_the_caret() {
        let project = TempDir::new().unwrap();
        let catalog = build_large_catalog(&project.path().join("lib"), 1, 4);
        let mut app = AppState::new_with_protected(project.path(), catalog, None, vec![]).unwrap();
        let mut terminal = Terminal::new(TestBackend::new(80, 22)).unwrap();
        let mut targets = MouseTargets::default();
        terminal
            .draw(|frame| targets = draw_with_mouse_targets(frame, &app))
            .unwrap();

        handle_mouse_event(
            &mut app,
            &targets,
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: targets.search_input.x + 1,
                row: targets.search_input.y + 1,
                modifiers: KeyModifiers::NONE,
            },
        );
        assert_eq!(app.search_cursor, Some(0));
        for character in "skill-00é1".chars() {
            handle_key_event(&mut app, key(KeyCode::Char(character)));
        }
        handle_key_event(&mut app, key(KeyCode::Left));
        handle_key_event(&mut app, key(KeyCode::Backspace));
        assert_eq!(app.search_query, "skill-001");
        assert!(
            app.filtered_items.iter().any(|item| {
                matches!(item, ListItem::Skill { name, .. } if name == "skill-001")
            })
        );
        handle_key_event(&mut app, key(KeyCode::End));
        handle_key_event(&mut app, key(KeyCode::Char('2')));
        assert_eq!(app.search_query, "skill-0012");
        assert_eq!(app.tab, MainTab::Project);
        handle_key_event(&mut app, key(KeyCode::Backspace));
        handle_key_event(&mut app, key(KeyCode::Enter));
        assert_eq!(app.search_cursor, None);
        assert_eq!(app.search_query, "skill-001");
        handle_key_event(&mut app, key(KeyCode::Char('2')));
        assert_eq!(app.tab, MainTab::Settings);
        handle_key_event(&mut app, key(KeyCode::Char('1')));
        assert_eq!(app.tab, MainTab::Project);
    }

    #[test]
    fn status_dropdown_supports_keyboard_cancel_and_mouse_selection() {
        let project = TempDir::new().unwrap();
        let catalog = build_large_catalog(&project.path().join("lib"), 1, 4);
        let mut app = AppState::new_with_protected(project.path(), catalog, None, vec![]).unwrap();
        handle_key_event(&mut app, key(KeyCode::Char('t')));
        handle_key_event(&mut app, key(KeyCode::End));
        assert!(matches!(
            app.modal,
            ModalState::StatusFilter {
                highlighted: StatusFilter::Available
            }
        ));
        handle_key_event(&mut app, key(KeyCode::Esc));
        assert_eq!(app.status_filter, StatusFilter::All);

        let mut terminal = Terminal::new(TestBackend::new(80, 22)).unwrap();
        let mut render = |app: &AppState| {
            let mut targets = MouseTargets::default();
            terminal
                .draw(|frame| targets = draw_with_mouse_targets(frame, app))
                .unwrap();
            targets
        };
        let click = |column, row| MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        let targets = render(&app);
        let button = targets.status_filter_button;
        assert!(!button.is_empty());
        handle_mouse_event(&mut app, &targets, click(button.x, button.y));
        assert!(matches!(
            app.modal,
            ModalState::StatusFilter {
                highlighted: StatusFilter::All
            }
        ));
        let targets = render(&app);
        let global = Position::new(button.x + 1, button.bottom() + 4);
        assert_eq!(
            targets.status_filter_options.row_at(global),
            Some(StatusFilter::Global.index())
        );
        handle_mouse_event(&mut app, &targets, click(global.x, global.y));
        assert_eq!(app.status_filter, StatusFilter::Global);
        assert_eq!(app.modal, ModalState::None);
        assert!(!app.has_pending_changes());
    }

    #[test]
    fn mouse_switches_tabs_selects_visible_rows_and_scrolls() {
        let project = TempDir::new().unwrap();
        let catalog = build_large_catalog(&project.path().join("lib"), 4, 24);
        let mut app = AppState::new_with_protected(project.path(), catalog, None, vec![]).unwrap();
        let mut terminal = Terminal::new(TestBackend::new(80, 18)).unwrap();
        let mut render = |app: &AppState| {
            let mut targets = MouseTargets::default();
            terminal
                .draw(|frame| targets = draw_with_mouse_targets(frame, app))
                .unwrap();
            targets
        };
        let mouse = |kind, column, row| MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        let click = |column, row| mouse(MouseEventKind::Down(MouseButton::Left), column, row);

        let targets = render(&app);
        app.modal = ModalState::Help;
        handle_mouse_event(
            &mut app,
            &targets,
            click(targets.settings_tab.x, targets.settings_tab.y),
        );
        assert_eq!(app.tab, MainTab::Project);
        app.modal = ModalState::None;
        handle_mouse_event(
            &mut app,
            &targets,
            click(targets.settings_tab.x, targets.settings_tab.y),
        );
        assert_eq!(app.tab, MainTab::Settings);
        let targets = render(&app);
        handle_mouse_event(&mut app, &targets, click(2, targets.main.y + 3));
        assert_eq!(app.settings_cursor, 1);
        handle_mouse_event(
            &mut app,
            &targets,
            mouse(MouseEventKind::ScrollDown, 2, targets.main.y + 3),
        );
        assert_eq!(app.settings_cursor, 4);
        assert!(!app.has_pending_changes());

        handle_mouse_event(
            &mut app,
            &targets,
            click(targets.project_tab.x, targets.project_tab.y),
        );
        handle_key_event(&mut app, key(KeyCode::Char('G')));
        let targets = render(&app);
        let row_start = targets.main.y + 5;
        let first_visible = targets.rows.row_at(Position::new(2, row_start)).unwrap();
        assert!(first_visible > 0);
        handle_mouse_event(&mut app, &targets, click(2, row_start));
        assert_eq!(app.selected_idx, first_visible);
        handle_mouse_event(
            &mut app,
            &targets,
            mouse(MouseEventKind::ScrollUp, 2, row_start),
        );
        assert!(app.selected_idx < first_visible);

        handle_key_event(&mut app, key(KeyCode::Char('g')));
        handle_key_event(&mut app, key(KeyCode::Enter));
        let targets = render(&app);
        assert_eq!(app.view_mode, ViewMode::Preview);
        assert!(targets.preview_max_scroll > 0);
        for _ in 0..=targets.preview_max_scroll {
            handle_mouse_event(
                &mut app,
                &targets,
                mouse(MouseEventKind::ScrollDown, 2, targets.main.y + 2),
            );
        }
        assert_eq!(app.preview_scroll, targets.preview_max_scroll);
    }

    fn build_large_catalog(lib: &Path, num_agents: usize, num_skills: usize) -> Catalog {
        let agents = (0..num_agents)
            .map(|i| AgentInfo {
                key: format!("agent_{i}"),
                display_name: format!("Agent {i}"),
                installed: true,
                enabled: true,
                skills_dir: None,
                project_relative_skills_dir: Some(format!(".agent{i}/skills")),
                is_custom: false,
                category: Some("coding".into()),
            })
            .collect();

        let presets = vec![PresetInfo {
            id: "p1".into(),
            name: "Core".into(),
            description: Some("Core preset".into()),
            icon: None,
            sort_order: 0,
            skill_count: 10,
            active: true,
        }];

        let skills = (0..num_skills)
            .map(|i| {
                let name = format!("skill-{i:03}");
                let dir = lib.join(&name);
                fs::create_dir_all(&dir).unwrap();
                fs::write(
                    dir.join("SKILL.md"),
                    format!("---\nname: {name}\n---\n# {name}\nBody line.\n"),
                )
                .unwrap();
                SkillInfo {
                    id: format!("id-{i}"),
                    name,
                    description: Some(format!("Description for skill {i}")),
                    path: dir,
                    enabled: true,
                    tags: vec![if i % 2 == 0 {
                        "rust".into()
                    } else {
                        "docs".into()
                    }],
                    source_type: Some("local".into()),
                    source_ref: None,
                    preset_ids: vec![],
                    presets: if i < 10 { vec!["Core".into()] } else { vec![] },
                    deployed_to: if i % 5 == 0 {
                        vec!["agent_0".into()]
                    } else {
                        vec![]
                    },
                }
            })
            .collect();

        Catalog {
            agents,
            skills,
            presets,
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn tui_mcp_reviews_staged_and_registry_only_actions_and_rechecks_changed_review() {
        let tmp = TempDir::new().unwrap();
        let project = tmp.path().join("project");
        fs::create_dir(&project).unwrap();
        let registry = tmp.path().join("mcp.toml");
        let write_registry = |command: &str| {
            fs::write(
                &registry,
                format!(
                    r#"
version = 1
[presets.core]
name = "Core"
members = ["tool"]
[presets.overlap]
members = ["tool"]
[servers.tool]
name = "skill-000"
[servers.tool.connection]
transport = "stdio"
command = "{command}"
"#
                ),
            )
            .unwrap();
        };
        write_registry("first-command");
        let mut catalog = build_large_catalog(&tmp.path().join("lib"), 1, 1);
        catalog.agents[0].key = "codex".into();
        catalog.agents[0].project_relative_skills_dir = Some(".agents/skills".into());
        let mut manifest = Manifest::default();
        manifest.presets.enable("Core");
        manifest.presets.enable("overlap");
        manifest.skills.disable("skill-000");
        manifest.save(&project, &[]).unwrap();

        let mut app = AppState::new_with_protected(&project, catalog, None, Vec::new()).unwrap();
        app.set_mcp_registry_path(registry.clone());
        // Merged Core preset has 1 skill (overridden off) + 1 MCP server (enabled) -> 1/2
        assert_preset_status_count(&app, "Core", "1/2");
        assert_preset_status_count(&app, "overlap", "1/1");
        app.search_query = "skill-000".into();
        app.rebuild_filtered_items();
        assert!(
            app.filtered_items
                .iter()
                .any(|item| matches!(item, ListItem::Skill { name, .. } if name == "skill-000"))
        );
        assert_eq!(
            app.filtered_items
                .iter()
                .filter(|item| matches!(item, ListItem::McpServer { id, .. } if id == "tool"))
                .count(),
            2
        );
        assert!(!app.has_pending_changes());
        app.save_pending();
        assert!(matches!(
            app.modal,
            ModalState::Confirm { revised: false, .. }
        ));
        app.cancel_modal();
        let native = project.join(".codex/config.toml");
        assert!(!native.exists());

        app.save_pending();
        write_registry("revised-command");
        app.confirm_modal();
        assert!(matches!(app.modal, ModalState::None));
        app.save_pending();
        assert!(!native.exists());
        let ownership = project.join(agent_env::mcp::journal::STATE_PATH);
        let manual_config =
            b"# User-managed configuration\n[mcp_servers.tool]\ncommand = 'revised-command'\n";
        fs::create_dir_all(native.parent().unwrap()).unwrap();
        fs::write(&native, manual_config).unwrap();
        app.confirm_modal();
        assert!(matches!(app.modal, ModalState::None));
        app.save_pending();
        let ModalState::Confirm {
            revised: false,
            plan,
            ..
        } = &app.modal
        else {
            panic!("expected renewed review for adoption");
        };
        let actions: Vec<_> = plan
            .mcp
            .as_ref()
            .unwrap()
            .files
            .iter()
            .flat_map(|file| file.actions.iter().map(|action| action.kind))
            .collect();
        assert_eq!(actions, [agent_env::mcp::plan::ActionKind::Adopt]);
        assert_eq!(
            agent_env::mcp::journal::State::load(&project, &[]).unwrap(),
            agent_env::mcp::journal::State::default()
        );
        assert_eq!(fs::read(&native).unwrap(), manual_config);
        app.confirm_modal();
        assert!(ownership.exists());
        assert_eq!(fs::read(&native).unwrap(), manual_config);

        write_registry("registry-only-change");
        app.save_pending();
        assert!(matches!(
            app.modal,
            ModalState::Confirm { revised: false, .. }
        ));
        app.cancel_modal();
        assert!(
            fs::read_to_string(&native)
                .unwrap()
                .contains("revised-command")
        );

        app.begin_mutation(MutationIntent::EnableSkills(vec!["skill-000".into()]));
        app.save_pending();
        assert!(
            matches!(&app.modal, ModalState::Confirm { plan, .. } if plan.mcp.as_ref().is_some_and(agent_env::mcp::plan::Plan::has_changes))
        );
        app.cancel_modal();
        assert!(app.has_pending_changes());
        assert!(!project.join(".agents/skills/skill-000").exists());

        let valid = fs::read(&native).unwrap();
        fs::write(&native, "malformed native MCP config").unwrap();
        app.save_pending();
        app.confirm_modal();
        assert!(matches!(app.modal, ModalState::HardError { .. }));
        assert!(app.has_pending_changes());
        assert!(!project.join(".agents/skills/skill-000").exists());
        fs::write(&native, valid).unwrap();
        app.cancel_modal();

        app.save_pending();
        app.confirm_modal();

        app.selected_idx = app
            .filtered_items
            .iter()
            .position(|item| matches!(item, ListItem::McpServer { .. }))
            .unwrap();
        handle_key_event(&mut app, key(KeyCode::Char(' ')));
        assert!(app.manifest.mcps.is_disabled("skill-000"));
        assert!(!app.mcp_selection().enabled_servers.contains("tool"));
        app.save_pending();
        app.confirm_modal();
        assert!(
            !fs::read_to_string(&native)
                .unwrap()
                .contains("revised-command")
        );
        assert!(
            Manifest::load(&project)
                .unwrap()
                .mcps
                .is_disabled("skill-000")
        );
        handle_key_event(&mut app, key(KeyCode::Tab));
        app.settings_cursor = app
            .state
            .agents
            .iter()
            .position(|agent| agent.info.key == "codex")
            .unwrap()
            + 1;
        handle_key_event(&mut app, key(KeyCode::Char(' ')));
        assert!(app.manifest.agents.is_disabled("codex"));
        app.save_pending();
        assert!(
            Manifest::load(&project)
                .unwrap()
                .agents
                .is_disabled("codex")
        );
        assert!(project.join(".agents/skills/skill-000/SKILL.md").is_file());
    }

    #[test]
    fn settings_applies_gitignore_management_and_preserves_user_rules() {
        let project = TempDir::new().unwrap();
        let root = project.path();
        let gitignore = root.join(".gitignore");
        let initial = format!(
            "target/\n{}\n/.agent-env.lock\n{}\n",
            agent_env::git::GITIGNORE_START_MARKER,
            agent_env::git::GITIGNORE_END_MARKER,
        );
        fs::write(&gitignore, &initial).unwrap();
        let mut app = AppState::new_with_protected(root, Catalog::default(), None, vec![]).unwrap();

        handle_key_event(&mut app, key(KeyCode::Tab));
        handle_key_event(&mut app, key(KeyCode::Char('i')));
        assert!(!app.has_pending_changes());
        handle_key_event(&mut app, key(KeyCode::Char(' ')));
        assert!(!app.has_pending_changes());
        assert!(!Manifest::load(root).unwrap().gitignore);
        assert_eq!(fs::read_to_string(&gitignore).unwrap(), "target/\n");

        handle_key_event(&mut app, key(KeyCode::Char(' ')));
        assert!(Manifest::load(root).unwrap().gitignore);
        let saved = fs::read_to_string(&gitignore).unwrap();
        assert!(saved.starts_with("target/\n"));
        assert!(saved.contains(agent_env::git::GITIGNORE_START_MARKER));
    }

    #[test]
    fn tui_with_bad_registry_still_saves_skills_in_legacy_projects() {
        let tmp = TempDir::new().unwrap();
        let project = tmp.path().join("project");
        fs::create_dir(&project).unwrap();
        let registry = tmp.path().join("mcp.toml");
        fs::write(&registry, "invalid private registry").unwrap();
        let catalog = build_large_catalog(&tmp.path().join("lib"), 1, 1);
        let mut app = AppState::new_with_protected(&project, catalog, None, Vec::new()).unwrap();
        app.set_mcp_registry_path(registry);
        assert!(
            app.toast
                .as_deref()
                .unwrap()
                .contains("invalid MCP registry")
        );
        app.begin_mutation(MutationIntent::EnableSkills(vec!["skill-000".into()]));
        app.save_pending();
        assert!(project.join(".agents/skills/skill-000/SKILL.md").exists());
        assert_eq!(Manifest::load(&project).unwrap().version, 1);
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn tui_partial_result_loads_saved_selection_and_keeps_pending_deployment() {
        let tmp = TempDir::new().unwrap();
        let project = tmp.path().join("project");
        fs::create_dir(&project).unwrap();
        let registry = tmp.path().join("mcp.toml");
        fs::write(&registry, "version = 1\n[servers.tool.connection]\ntransport = 'stdio'\ncommand = 'fixture-tool'\n").unwrap();
        let mut catalog = build_large_catalog(&tmp.path().join("library"), 1, 1);
        catalog.agents[0].key = "codex".into();
        let mut manifest = Manifest::default();
        manifest.mcps.enable("tool");
        manifest.save(&project, &[]).unwrap();
        let mut app = AppState::new_with_protected(&project, catalog, None, Vec::new()).unwrap();
        app.set_mcp_registry_path(registry);
        app.begin_mutation(MutationIntent::EnableSkills(vec!["skill-000".into()]));
        app.save_pending();
        assert!(matches!(&app.modal, ModalState::Confirm { .. }));
        app.confirm_modal_with_hook(&mut FaultHook::FailAfterNthSkill(1));
        assert!(
            matches!(&app.modal, ModalState::Partial { summary, pending, .. }
            if summary.manifest_written && pending.iter().any(|action| action.contains(".codex/config.toml")))
        );
        assert!(app.has_pending_changes());
        assert_eq!(
            Manifest::load(&project)
                .unwrap()
                .skills
                .enabled_keys()
                .collect::<Vec<_>>(),
            ["skill-000"]
        );
        assert!(!project.join(".codex/config.toml").exists());
        handle_key_event(&mut app, key(KeyCode::Esc));
        app.save_pending();
        app.confirm_modal();
        assert!(project.join(".codex/config.toml").is_file());
        assert!(!app.has_pending_changes());
    }

    #[test]
    fn empty_save_reads_registry_again_and_staged_save_detects_manifest_edit() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("project");
        fs::create_dir(&root).unwrap();
        let registry = tmp.path().join("registry");
        fs::write(&registry, "version=1").unwrap();
        let mut catalog = build_large_catalog(&tmp.path().join("library"), 1, 1);
        catalog.agents[0].key = "codex".into();
        let mut manifest = Manifest::default();
        manifest.mcps.enable("new");
        manifest.save(&root, &[]).unwrap();
        let mut app = AppState::new_with_protected(&root, catalog, None, vec![]).unwrap();
        app.set_mcp_registry_path(registry.clone());
        fs::write(
            &registry,
            "version=1\n[servers.new.connection]\ntransport='stdio'\ncommand='fixture'",
        )
        .unwrap();
        app.save_pending();
        if agent_env::mcp::paths::Target::Codex.has_verified_mappings() {
            assert!(matches!(
                app.modal,
                ModalState::Confirm { revised: false, .. }
            ));
        } else {
            assert!(matches!(app.modal, ModalState::HardError { .. }));
        }
        assert!(!root.join(".codex/config.toml").exists());
        app.cancel_modal();
        manifest.mcps.clear();
        manifest.save(&root, &[]).unwrap();
        app.refresh_local().unwrap();
        app.begin_mutation(MutationIntent::EnableSkills(vec!["skill-000".into()]));
        manifest.gitignore = !manifest.gitignore;
        manifest.save(&root, &[]).unwrap();
        app.save_pending();
        assert!(matches!(app.modal, ModalState::HardError { .. }));
        assert!(app.has_pending_changes() && !root.join(".agents/skills/skill-000").exists());
        app.cancel_modal();
        app.save_pending();
        assert!(root.join(".agents/skills/skill-000").exists());
        assert_eq!(Manifest::load(&root).unwrap().gitignore, manifest.gitignore);
    }

    #[test]
    fn partial_save_replays_targeted_updates_after_selections_reach_disk() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("project");
        fs::create_dir(&root).unwrap();
        let catalog = build_large_catalog(&tmp.path().join("library"), 1, 2);
        let central = catalog
            .find_skill("skill-001")
            .unwrap()
            .path
            .join("SKILL.md");
        let mut app = AppState::new_with_protected(&root, catalog, None, vec![]).unwrap();
        app.set_mcp_registry_path(tmp.path().join("registry"));
        app.begin_mutation(MutationIntent::EnableSkills(vec!["skill-001".into()]));
        app.save_pending();
        fs::write(&central, "version two").unwrap();
        app.refresh_local().unwrap();
        app.begin_mutation(MutationIntent::EnableSkills(vec!["skill-000".into()]));
        app.begin_mutation(MutationIntent::UpdateSkills(vec!["skill-001".into()]));
        app.save_draft(AfterSave::KeepEditing, &mut FaultHook::FailAfterNthSkill(1));
        assert!(
            matches!(&app.modal, ModalState::Partial {summary, pending,..} if summary.manifest_written && pending.iter().any(|line|line.contains("skill-001")))
        );
        let deployed = root.join(".agents/skills/skill-001/SKILL.md");
        assert_ne!(fs::read_to_string(&deployed).unwrap(), "version two");
        app.cancel_modal();
        app.save_pending();
        assert_eq!(fs::read_to_string(&deployed).unwrap(), "version two");
        assert!(!app.has_pending_changes());
        app.begin_mutation(MutationIntent::Sync { update: false });
        app.save_pending();
        assert_eq!(app.toast.as_deref(), Some("Already in sync"));
    }

    #[test]
    fn app_state_key_handling_search_filters_and_revised_confirmation() {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("proj");
        let lib = tmp.path().join("lib");
        fs::create_dir_all(&proj).unwrap();

        let catalog = build_large_catalog(&lib, 3, 12);
        let mut app = AppState::new_with_protected(&proj, catalog, None, vec![]).unwrap();

        // Preset member skills appear nested under their preset and never standalone;
        // skills not covered by any preset appear under the virtual "Other" group.
        assert_eq!(
            app.filtered_items[0],
            ListItem::Preset {
                name: "Core".into(),
                missing: false,
                mcp_id: None,
            }
        );
        assert_eq!(
            app.filtered_items[1],
            ListItem::Skill {
                name: "skill-000".into(),
                preset: Some("Core".into())
            }
        );
        assert!(!app.filtered_items.contains(&ListItem::Skill {
            name: "skill-000".into(),
            preset: None
        }));
        assert_eq!(
            app.filtered_items[11],
            ListItem::VirtualGroup {
                name: "Other".into()
            }
        );
        assert_eq!(
            app.filtered_items[12],
            ListItem::Skill {
                name: "skill-010".into(),
                preset: None
            }
        );

        // Fuzzy search narrows list
        handle_key_event(&mut app, key(KeyCode::Char('/')));
        assert!(app.search_cursor.is_some());
        handle_key_event(&mut app, key(KeyCode::Char('0')));
        handle_key_event(&mut app, key(KeyCode::Char('0')));
        handle_key_event(&mut app, key(KeyCode::Char('3')));
        handle_key_event(&mut app, key(KeyCode::Enter));
        assert!(app.search_cursor.is_none());
        assert!(app.filtered_items.contains(&ListItem::Skill {
            name: "skill-003".into(),
            preset: Some("Core".into())
        }));

        handle_key_event(&mut app, key(KeyCode::Char('/')));
        handle_key_event(&mut app, key(KeyCode::Tab));
        assert_eq!(app.tab, MainTab::Settings);
        assert!(app.search_cursor.is_none());
        assert_eq!(app.search_query, "003");
        handle_key_event(&mut app, key(KeyCode::Tab));

        // Clear search, cycle filters, and switch tabs.
        handle_key_event(&mut app, key(KeyCode::Esc));
        assert!(app.search_query.is_empty());
        handle_key_event(&mut app, key(KeyCode::Char('t')));
        handle_key_event(&mut app, key(KeyCode::Down));
        handle_key_event(&mut app, key(KeyCode::Enter));
        assert_eq!(app.status_filter, StatusFilter::ProjectEnabled);
        handle_key_event(&mut app, key(KeyCode::Char('t')));
        handle_key_event(&mut app, key(KeyCode::Home));
        handle_key_event(&mut app, key(KeyCode::Enter));
        assert_eq!(app.status_filter, StatusFilter::All);

        let catalog_selection = app.selected_idx;
        handle_key_event(&mut app, key(KeyCode::Tab));
        assert_eq!(app.tab, MainTab::Settings);
        let settings_buf = render_to_test_buffer(&app, 90, 24);
        let settings_text: String = settings_buf.content().iter().map(|c| c.symbol()).collect();
        assert!(settings_text.contains("Project settings"));
        assert!(settings_text.contains("Managed .gitignore"));
        assert!(settings_text.contains("No Git repository."));
        assert!(!settings_text.contains("Details"));
        assert!(settings_text.contains("Agent 0"));
        assert!(!settings_text.contains(" Search skills and MCP"));
        assert!(!settings_text.contains(" Filter "));
        handle_key_event(&mut app, key(KeyCode::Down));
        assert_eq!(app.settings_cursor, 1);
        handle_key_event(&mut app, key(KeyCode::Char('t')));
        assert_eq!(app.status_filter, StatusFilter::All);
        handle_key_event(&mut app, key(KeyCode::Enter));
        assert_eq!(app.view_mode, ViewMode::Preview);
        handle_key_event(&mut app, key(KeyCode::Esc));
        assert_eq!(app.tab, MainTab::Settings);
        assert_eq!(app.view_mode, ViewMode::List);
        handle_key_event(&mut app, key(KeyCode::Enter));
        handle_key_event(&mut app, key(KeyCode::BackTab));
        assert_eq!(app.tab, MainTab::Project);
        assert_eq!(app.selected_idx, catalog_selection);

        // Single-pane layout: List by default, Enter switches to Preview, Esc returns to List.
        assert_eq!(app.view_mode, ViewMode::List);
        let list_buf = render_to_test_buffer(&app, 120, 30);
        let list_text: String = list_buf.content().iter().map(|c| c.symbol()).collect();
        assert!(list_text.contains("Presets, Skills & MCP"));
        assert!(list_text.contains("Status: All"));
        assert!(!list_text.contains("[f: "));
        assert!(!list_text.contains("Managed .gitignore"));
        let tab_bar: String = (0..list_buf.area.width)
            .map(|x| list_buf[(x, 0)].symbol())
            .collect();
        assert!(tab_bar.contains("1 Project"));
        assert!(tab_bar.contains("2 Settings"));
        assert!(!tab_bar.contains("Tab: switch"));
        assert!(!list_text.contains(" enabled · "));
        assert!(list_text.contains("Name"));
        assert!(list_text.contains("On"));
        assert!(list_text.contains("  |- S skill-000"));
        assert!(list_text.contains("Status"));
        assert!(list_text.contains("Description"));
        assert!(!list_text.contains("Provenance"));
        assert!(!list_text.contains("Preview (Esc: back)"));

        handle_key_event(&mut app, key(KeyCode::Enter));
        assert_eq!(app.view_mode, ViewMode::Preview);
        handle_key_event(&mut app, key(KeyCode::Char('j')));
        assert_eq!(app.preview_scroll, 1);
        let preview_buf = render_to_test_buffer(&app, 120, 30);
        let preview_text: String = preview_buf.content().iter().map(|c| c.symbol()).collect();
        assert!(preview_text.contains("Preview (Esc: back)"));
        assert!(!preview_text.contains("Presets, Skills & MCP"));

        handle_key_event(&mut app, key(KeyCode::Esc));
        assert_eq!(app.view_mode, ViewMode::List);
        assert_eq!(app.preview_scroll, 0);

        app.apply_item(
            agent_env::library::Kind::Skill,
            "skill-000".into(),
            Some(true),
        );
        assert!(app.state.effective_enabled.contains("skill-000"));
        let local_md = proj.join(".agents/skills/skill-000/SKILL.md");
        fs::write(&local_md, "# Modified v1\n").unwrap();
        app.refresh_local().unwrap();
        app.apply_item(agent_env::library::Kind::Skill, "skill-000".into(), None);
        assert!(matches!(
            app.modal,
            ModalState::Confirm { revised: false, .. }
        ));
        assert_eq!(fs::read_to_string(&local_md).unwrap(), "# Modified v1\n");

        let local_md_clone = local_md.clone();
        let mut hook = FaultHook::BeforeLockRePreflight(Some(Box::new(move || {
            fs::write(&local_md_clone, "# Modified v2 during dialog\n").unwrap();
            Ok(())
        })));
        app.confirm_modal_with_hook(&mut hook);
        assert!(matches!(
            app.modal,
            ModalState::Confirm {
                revised: true,
                after_save: AfterSave::Immediate,
                ..
            }
        ));
        assert!(!app.should_quit);

        handle_key_event(&mut app, key(KeyCode::Esc));
        assert!(matches!(app.modal, ModalState::None));
        assert!(!app.has_pending_changes());
        assert_eq!(
            fs::read_to_string(&local_md).unwrap(),
            "# Modified v2 during dialog\n"
        );

        app.apply_item(agent_env::library::Kind::Skill, "skill-000".into(), None);
        handle_key_event(&mut app, key(KeyCode::Char('y')));
        assert!(!app.has_pending_changes());
        assert_eq!(
            fs::read(&local_md).unwrap(),
            fs::read(lib.join("skill-000/SKILL.md")).unwrap()
        );
    }

    #[test]
    fn tui_applies_item_and_agent_toggles_before_quitting() {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("proj");
        fs::create_dir(&proj).unwrap();
        let catalog = build_large_catalog(&tmp.path().join("lib"), 2, 12);
        let mut app = AppState::new_with_protected(&proj, catalog, None, vec![]).unwrap();

        handle_key_event(&mut app, key(KeyCode::Char(' '))); // enable Core
        assert_eq!(
            Manifest::load(&proj)
                .unwrap()
                .presets
                .enabled_keys()
                .collect::<Vec<_>>(),
            ["Core"]
        );
        handle_key_event(&mut app, key(KeyCode::Char('j')));
        handle_key_event(&mut app, key(KeyCode::Char(' '))); // exclude skill-000
        assert_eq!(
            Manifest::load(&proj)
                .unwrap()
                .skills
                .disabled_keys()
                .collect::<Vec<_>>(),
            ["skill-000"]
        );
        handle_key_event(&mut app, key(KeyCode::Tab));
        handle_key_event(&mut app, key(KeyCode::Down));
        handle_key_event(&mut app, key(KeyCode::Char(' '))); // disable agent_0
        assert_eq!(
            Manifest::load(&proj)
                .unwrap()
                .agents
                .disabled_keys()
                .collect::<Vec<_>>(),
            ["agent_0"]
        );
        assert!(proj.join(".agent1/skills/skill-001").is_symlink());
        assert!(!proj.join(".agent0/skills/skill-001").is_symlink());
        assert!(!proj.join(".agents/skills/skill-000").exists());
        assert!(!app.has_pending_changes());
        handle_key_event(&mut app, key(KeyCode::Char('q')));
        assert!(app.should_quit);
    }

    #[test]
    fn repair_key_repairs_only_the_selected_skill() {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("proj");
        fs::create_dir(&proj).unwrap();
        let catalog = build_large_catalog(&tmp.path().join("lib"), 2, 12);
        let mut app = AppState::new_with_protected(&proj, catalog, None, vec![]).unwrap();

        handle_key_event(&mut app, key(KeyCode::Char(' '))); // enable Core
        let first = proj.join(".agent1/skills/skill-000");
        let second = proj.join(".agent1/skills/skill-001");
        fs::remove_file(&first).unwrap();
        fs::remove_file(&second).unwrap();
        app.refresh_local().unwrap();
        assert!(app.skill_is_drifted("skill-000") && app.skill_is_drifted("skill-001"));
        handle_key_event(&mut app, key(KeyCode::Char('j')));
        handle_key_event(&mut app, key(KeyCode::Char('r')));
        assert!(first.is_symlink());
        assert!(!second.exists());
        assert!(app.skill_is_drifted("skill-001"));
    }

    #[test]
    fn terminal_restore_resets_active_flag_and_cold_start_under_150ms() {
        TERMINAL_ACTIVE.store(false, std::sync::atomic::Ordering::SeqCst);
        restore_terminal_state();
        assert!(!TERMINAL_ACTIVE.load(std::sync::atomic::Ordering::SeqCst));

        // Representative 55 agents / 120 skills catalog cold start to first rendered frame
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("proj");
        let lib = tmp.path().join("lib");
        fs::create_dir_all(&proj).unwrap();
        let catalog = build_large_catalog(&lib, 55, 120);

        let start = Instant::now();
        let app = AppState::new_with_protected(&proj, catalog, None, vec![]).unwrap();
        let buf = render_to_test_buffer(&app, 120, 40);
        let elapsed = start.elapsed();

        assert!(buf.area.width == 120);
        assert!(
            elapsed.as_millis() < 150,
            "cold-start took {} ms (budget < 150 ms)",
            elapsed.as_millis()
        );
    }

    #[test]
    fn virtual_other_group_is_non_selectable_and_distinctly_colored() {
        use ratatui::style::Color;

        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("proj");
        let lib = tmp.path().join("lib");
        fs::create_dir_all(&proj).unwrap();

        // 12 skills: skill-000..skill-009 in "Core", skill-010..skill-011 uncovered ("Other").
        let catalog = build_large_catalog(&lib, 1, 12);
        let mut app = AppState::new_with_protected(&proj, catalog, None, vec![]).unwrap();

        let other_idx = app
            .filtered_items
            .iter()
            .position(|item| {
                item == &ListItem::VirtualGroup {
                    name: "Other".into(),
                }
            })
            .expect("Other virtual group should be present");
        assert_eq!(other_idx, 11);

        // Moving down from the last preset skill skips "Other" and lands on skill-010.
        app.selected_idx = other_idx - 1;
        handle_key_event(&mut app, key(KeyCode::Char('j')));
        assert_eq!(app.selected_idx, other_idx + 1);
        assert_eq!(
            app.selected_item(),
            Some(&ListItem::Skill {
                name: "skill-010".into(),
                preset: None,
            })
        );

        // Moving up from skill-010 skips "Other" and returns to skill-009.
        handle_key_event(&mut app, key(KeyCode::Char('k')));
        assert_eq!(app.selected_idx, other_idx - 1);
        assert_eq!(
            app.selected_item(),
            Some(&ListItem::Skill {
                name: "skill-009".into(),
                preset: Some("Core".into()),
            })
        );

        // Render and verify "Other" uses a different foreground color than presets,
        // and that skills under "Other" are indented like preset skills.
        // Select skill-000 so neither "Core" nor "Other" is highlighted.
        app.selected_idx = 1;
        let buf = render_to_test_buffer(&app, 120, 30);
        let rendered: String = buf.content().iter().map(|c| c.symbol()).collect();
        assert!(rendered.contains("Other"));
        assert!(rendered.contains("  |- S skill-010"));

        let find_word_fg = |word: &str| -> Option<Color> {
            for y in 0..buf.area.height {
                let row: String = (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect();
                if let Some(col) = row.find(word) {
                    return Some(buf[(col as u16, y)].fg);
                }
            }
            None
        };
        let preset_fg = find_word_fg("Core").expect("Core preset should be rendered");
        let other_fg = find_word_fg("Other").expect("Other virtual group should be rendered");
        assert_ne!(
            preset_fg, other_fg,
            "Other group color ({other_fg:?}) should differ from preset color ({preset_fg:?})"
        );
        assert_eq!(other_fg, Color::Cyan);

        // When filtering leaves only uncovered skills, "Other" is at index 0
        // and selection must start on index 1 and never move onto index 0.
        handle_key_event(&mut app, key(KeyCode::Char('/')));
        for c in "010".chars() {
            handle_key_event(&mut app, key(KeyCode::Char(c)));
        }
        handle_key_event(&mut app, key(KeyCode::Enter));
        assert_eq!(
            app.filtered_items,
            vec![
                ListItem::VirtualGroup {
                    name: "Other".into()
                },
                ListItem::Skill {
                    name: "skill-010".into(),
                    preset: None
                },
            ]
        );
        assert_eq!(app.selected_idx, 1);
        handle_key_event(&mut app, key(KeyCode::Char('k')));
        assert_eq!(app.selected_idx, 1);
        handle_key_event(&mut app, key(KeyCode::Char('g')));
        assert_eq!(app.selected_idx, 1);

        // When filtering leaves only preset-covered skills, "Other" is not emitted.
        handle_key_event(&mut app, key(KeyCode::Esc));
        handle_key_event(&mut app, key(KeyCode::Char('/')));
        for c in "003".chars() {
            handle_key_event(&mut app, key(KeyCode::Char(c)));
        }
        handle_key_event(&mut app, key(KeyCode::Enter));
        assert!(
            !app.filtered_items
                .iter()
                .any(|item| matches!(item, ListItem::VirtualGroup { .. }))
        );
    }

    #[test]
    fn status_line_explains_selected_preset_skill_agent_and_empty_state() {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("proj");
        let lib = tmp.path().join("lib");
        fs::create_dir_all(&proj).unwrap();

        let mut catalog = build_large_catalog(&lib, 2, 12);
        // Add a second agent sharing agent_0's directory to verify shared-dir status explanation.
        catalog.agents.push(AgentInfo {
            key: "agent_0_peer".into(),
            display_name: "Agent 0 Peer".into(),
            installed: true,
            enabled: true,
            skills_dir: None,
            project_relative_skills_dir: Some(".agent0/skills".into()),
            is_custom: false,
            category: Some("coding".into()),
        });

        let mut app = AppState::new_with_protected(&proj, catalog, None, vec![]).unwrap();

        let status_row = |app: &AppState| -> String {
            let buf = render_to_test_buffer(app, 200, 30);
            let border_y = buf.area.height - 3;
            assert_eq!(buf[(0, border_y)].symbol(), "└");
            let y = border_y - 1;
            assert_eq!(buf[(0, y)].symbol(), "│");
            (0..buf.area.width)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
        };

        // 1. Preset selected (disabled initially)
        assert_eq!(app.selected_idx, 0);
        assert_preset_status_count(&app, "Core", "0/10");
        let row = status_row(&app);
        assert!(row.contains("Preset Core"), "got: {row}");
        assert!(row.contains("Disabled"), "got: {row}");
        assert!(row.contains("10 member skill(s) available"), "got: {row}");

        // 2. GlobalOnly skill selected (skill-000 has deployed_to = ["agent_0"])
        handle_key_event(&mut app, key(KeyCode::Char('j')));
        let row = status_row(&app);
        assert!(row.contains("skill-000"), "got: {row}");
        assert!(row.contains("Global Only"), "got: {row}");
        assert!(row.contains("deployed globally (agent_0)"), "got: {row}");

        // 3. LibraryOnly skill selected (skill-001)
        handle_key_event(&mut app, key(KeyCode::Char('j')));
        let row = status_row(&app);
        assert!(row.contains("skill-001"), "got: {row}");
        assert!(row.contains("Library Only"), "got: {row}");
        assert!(row.contains("available in central library"), "got: {row}");

        // 4. Enable Core preset -> Preset status shows Enabled, skill-000 shows Enabled (In Sync) + preset + global
        app.begin_mutation(MutationIntent::EnablePresets(vec!["Core".into()]));
        app.save_pending();
        app.selected_idx = 0;
        let row = status_row(&app);
        assert!(row.contains("Preset Core"), "got: {row}");
        assert!(row.contains("Enabled"), "got: {row}");
        assert!(
            row.contains("10/10 skills active and in sync"),
            "got: {row}"
        );

        app.selected_idx = 1; // skill-000
        let row = status_row(&app);
        assert!(row.contains("Enabled (In Sync)"), "got: {row}");
        assert!(row.contains("matches central library"), "got: {row}");
        assert!(row.contains("via preset Core"), "got: {row}");
        assert!(row.contains("also global (agent_0)"), "got: {row}");

        let buffer = render_to_test_buffer(&app, 120, 30);
        let mut rows = buffer
            .content()
            .chunks(usize::from(buffer.area.width))
            .map(|cells| cells.iter().map(|cell| cell.symbol()).collect::<String>());
        let header = rows
            .find(|row| row.contains("Description"))
            .expect("catalog header should be visible");
        assert_eq!(
            header
                .trim_matches('│')
                .split_whitespace()
                .collect::<Vec<_>>(),
            ["Name", "On", "Status", "Description"],
        );
        let skill = rows
            .find(|row| row.contains("|- S skill-000"))
            .expect("in-sync skill should be visible");
        let (_, after_selection) = skill.split_once('●').expect("skill should be enabled");
        assert_eq!(
            after_selection.trim_end_matches('│').trim(),
            "Description for skill 0"
        );

        // 5. Modify skill-000 locally -> Enabled (Modified)
        fs::write(proj.join(".agents/skills/skill-000/SKILL.md"), "# Edited\n").unwrap();
        app.refresh_local().unwrap();
        let row = status_row(&app);
        assert!(row.contains("Enabled (Modified)"), "got: {row}");
        assert!(row.contains("locally edited"), "got: {row}");

        // 6. Remove a symlink on skill-001 -> Enabled (NeedRepair) with missing link detail
        fs::remove_file(proj.join(".agent1/skills/skill-001")).unwrap();
        app.refresh_local().unwrap();
        app.selected_idx = 2; // skill-001
        let row = status_row(&app);
        assert!(row.contains("Enabled (NeedRepair)"), "got: {row}");
        assert!(
            row.contains("missing link: .agent1/skills/skill-001"),
            "got: {row}"
        );

        // 7. Disable skill-002 (override off) -> Disabled (Override) and Preset shows Partial
        app.begin_mutation(MutationIntent::DisableSkills(vec!["skill-002".into()]));
        app.save_pending();
        app.selected_idx = 3; // skill-002
        let row = status_row(&app);
        assert!(row.contains("Disabled (Override)"), "got: {row}");
        assert!(row.contains("excluded via [skills] disabled"), "got: {row}");

        app.selected_idx = 0; // Core preset
        assert_preset_status_count(&app, "Core", "9/10");
        let row = status_row(&app);
        assert!(row.contains("Partial"), "got: {row}");
        assert!(row.contains("9/10 skills active"), "got: {row}");
        assert!(row.contains("1 overridden off"), "got: {row}");

        // 8. Settings shows an active agent and explains the shared directory after disabling it.
        handle_key_event(&mut app, key(KeyCode::Tab));
        assert_eq!(app.tab, MainTab::Settings);
        app.settings_cursor = 1; // agent_0 shares .agent0/skills with agent_0_peer
        let row = status_row(&app);
        assert!(row.contains("Agent 0 (agent_0)"), "got: {row}");
        assert!(row.contains("Active"), "got: {row}");
        assert!(row.contains("shared with agent_0_peer"), "got: {row}");

        let narrow = render_to_test_buffer(&app, 48, 24);
        let bottom = narrow.area.height - 3;
        let status_top = (0..bottom)
            .rev()
            .find(|&y| narrow[(0, y)].symbol() == "┌")
            .expect("status frame should have a top border");
        let title: String = (0..narrow.area.width)
            .map(|x| narrow[(x, status_top)].symbol())
            .collect();
        assert!(title.contains("Status"), "got: {title}");
        assert!(bottom - status_top > 2, "long status should wrap");
        let status: String = (status_top + 1..bottom)
            .map(|y| {
                assert_eq!(narrow[(0, y)].symbol(), "│");
                assert_eq!(narrow[(narrow.area.width - 1, y)].symbol(), "│");
                let row: String = (1..narrow.area.width - 1)
                    .map(|x| narrow[(x, y)].symbol())
                    .collect();
                row.trim().to_owned()
            })
            .collect::<Vec<_>>()
            .join(" ");
        assert!(status.contains("shared with agent_0_peer"), "got: {status}");
        assert!(status.ends_with("always deployed"), "got: {status}");
        assert_eq!(narrow[(0, bottom)].symbol(), "└");
        assert_eq!(narrow[(0, bottom + 1)].symbol(), "↑");

        let short = render_to_test_buffer(&app, 48, 14);
        let bottom = short.area.height - 3;
        let border: String = (0..short.area.width)
            .map(|x| short[(x, bottom)].symbol())
            .collect();
        assert!(border.contains('…'), "got: {border}");
        assert_eq!(short[(0, bottom - 2)].symbol(), "┌");
        assert_eq!(short[(0, bottom + 1)].symbol(), "↑");

        app.apply_change(MutationIntent::DisableAgents(vec!["agent_0".into()]));
        let row = status_row(&app);
        assert!(row.contains("Disabled"), "got: {row}");
        assert!(
            row.contains(".agent0/skills stays linked via agent_0_peer"),
            "got: {row}"
        );

        // 9. Empty search results -> No selection message
        handle_key_event(&mut app, key(KeyCode::Tab));
        handle_key_event(&mut app, key(KeyCode::Char('/')));
        for c in "zzz-no-match".chars() {
            handle_key_event(&mut app, key(KeyCode::Char(c)));
        }
        handle_key_event(&mut app, key(KeyCode::Enter));
        let row = status_row(&app);
        assert!(row.contains("No selection"), "got: {row}");
        assert!(row.contains("no items match"), "got: {row}");
    }

    #[test]
    fn mcp_items_render_like_skill_items_merge_presets_and_hide_uids() {
        use ratatui::style::Color;

        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("proj");
        let lib = tmp.path().join("lib");
        fs::create_dir_all(&proj).unwrap();

        let core_uid = "11111111-2222-3333-4444-555555555555";
        let search_uid = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
        let docs_uid = "99999999-8888-7777-6666-555555555555";
        let cli_uid = "12345678-1234-1234-1234-123456789abc";

        let registry = tmp.path().join("mcp.toml");
        fs::write(
            &registry,
            format!(
                r#"version = 1
[presets.{core_uid}]
name = "Core"
description = "Core MCP servers"
members = ["{docs_uid}"]

[presets.{search_uid}]
name = "Search Kit"
description = "Curated search servers"
members = ["{docs_uid}"]

[servers.{docs_uid}]
name = "Docs API"
description = "Query online docs"
[servers.{docs_uid}.connection]
transport = "http"
url = "https://docs.example.test/mcp"
bearer_token_env_var = "DOCS_TOKEN"

[servers.{cli_uid}]
name = "Local CLI"
[servers.{cli_uid}.connection]
transport = "stdio"
command = "mcp-cli"
args = ["--stdio"]
env = {{ CLI_KEY = "HOST_CLI_KEY" }}
"#
            ),
        )
        .unwrap();

        let mut catalog = build_large_catalog(&lib, 1, 2);
        catalog.agents[0].key = "codex".into();
        catalog.skills[1].presets.clear(); // skill-001 is uncovered ("Other")

        let mut manifest = Manifest::default();
        manifest.presets.enable("Search Kit");
        manifest.save(&proj, &[]).unwrap();

        let mut app = AppState::new_with_protected(&proj, catalog, None, vec![]).unwrap();
        app.set_mcp_registry_path(registry);

        // Verify same-name Core preset merged both skill and MCP presets!
        assert_eq!(
            app.filtered_items,
            vec![
                ListItem::Preset {
                    name: "Core".into(),
                    missing: false,
                    mcp_id: Some(core_uid.into()),
                },
                ListItem::Skill {
                    name: "skill-000".into(),
                    preset: Some("Core".into()),
                },
                ListItem::McpServer {
                    id: docs_uid.into(),
                    preset: Some("Core".into()),
                },
                ListItem::McpPreset {
                    id: search_uid.into(),
                },
                ListItem::McpServer {
                    id: docs_uid.into(),
                    preset: Some(search_uid.into()),
                },
                ListItem::VirtualGroup {
                    name: "Other".into(),
                },
                ListItem::Skill {
                    name: "skill-001".into(),
                    preset: None,
                },
                ListItem::McpServer {
                    id: cli_uid.into(),
                    preset: None,
                },
            ]
        );

        let buf = render_to_test_buffer(&app, 140, 28);
        let text: String = buf.content().iter().map(|c| c.symbol()).collect();
        assert!(text.contains("1 Project"));
        assert!(text.contains("Curated search servers"));
        assert!(text.contains("Query online docs"));
        assert!(text.contains("  |- S skill-000"));
        assert!(text.contains("  |- M Docs API"));
        assert!(text.contains("  |- M Local CLI"));
        assert!(text.contains("stdio: mcp-cli --stdio"));
        // Ensure zero UIDs leak into rendered TUI table or status panel
        for uid in [core_uid, search_uid, docs_uid, cli_uid] {
            assert!(!text.contains(uid), "UID {uid} leaked into TUI list view");
        }

        // Verify MCP preset enabled dot is Green like skill presets.
        let mut found_green_dot = false;
        for y in 0..buf.area.height {
            let row_str: String = (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect();
            if row_str.contains("Search Kit") {
                for x in 0..buf.area.width {
                    if buf[(x, y)].symbol() == "●" {
                        assert_eq!(buf[(x, y)].fg, Color::Green);
                        found_green_dot = true;
                    }
                }
            }
        }
        assert!(found_green_dot, "MCP preset ● should be styled Green");

        // Select merged Core preset and inspect Preview
        app.selected_idx = 0;
        handle_key_event(&mut app, key(KeyCode::Enter));
        let core_preview = render_to_test_buffer(&app, 120, 26);
        let core_text: String = core_preview.content().iter().map(|c| c.symbol()).collect();
        assert!(core_text.contains("Preset (S + M): Core"));
        assert!(core_text.contains("Member skills (S):"));
        assert!(core_text.contains("  - S skill-000:"));
        assert!(core_text.contains("Member servers (M):"));
        assert!(core_text.contains("  - M Docs API:"));
        for uid in [core_uid, search_uid, docs_uid, cli_uid] {
            assert!(
                !core_text.contains(uid),
                "UID {uid} leaked into merged preset preview"
            );
        }
        handle_key_event(&mut app, key(KeyCode::Esc));

        // Toggling merged Core preset enables both skill preset and MCP preset with a single name!
        handle_key_event(&mut app, key(KeyCode::Char(' ')));
        let saved_manifest = Manifest::load(&proj).unwrap();
        assert_eq!(
            saved_manifest.presets.enabled_keys().collect::<Vec<_>>(),
            ["Core", "Search Kit"]
        );
        assert!(!saved_manifest.presets.contains(core_uid));
        assert!(!saved_manifest.presets.contains(search_uid));

        // Select MCP-only Search Kit preset and inspect Preview
        app.selected_idx = 3;
        handle_key_event(&mut app, key(KeyCode::Enter));
        let preview_buf = render_to_test_buffer(&app, 120, 26);
        let preview_text: String = preview_buf.content().iter().map(|c| c.symbol()).collect();
        assert!(preview_text.contains("Preset (M): Search Kit"));
        assert!(preview_text.contains("Description: Curated search servers"));
        assert!(preview_text.contains("Enabled in project: true"));
        assert!(preview_text.contains("Member servers (M):"));
        assert!(preview_text.contains("  - M Docs API:"));
        for uid in [core_uid, search_uid, docs_uid, cli_uid] {
            assert!(
                !preview_text.contains(uid),
                "UID {uid} leaked into MCP preset preview"
            );
        }
        handle_key_event(&mut app, key(KeyCode::Esc));

        // Select standalone MCP server under Other and inspect Preview + Status
        app.selected_idx = 7;
        handle_key_event(&mut app, key(KeyCode::Enter));
        let server_buf = render_to_test_buffer(&app, 120, 26);
        let server_text: String = server_buf.content().iter().map(|c| c.symbol()).collect();
        assert!(server_text.contains("M Local CLI"));
        assert!(server_text.contains("Status: Available in Registry"));
        assert!(server_text.contains("Transport: stdio"));
        assert!(server_text.contains("Command: stdio: mcp-cli --stdio"));
        assert!(server_text.contains("Environment mappings: CLI_KEY <- $HOST_CLI_KEY"));
        for uid in [core_uid, search_uid, docs_uid, cli_uid] {
            assert!(
                !server_text.contains(uid),
                "UID {uid} leaked into MCP server preview"
            );
        }
        handle_key_event(&mut app, key(KeyCode::Esc));

        // Fuzzy search matches MCP description
        app.search_query = "online docs".into();
        app.rebuild_filtered_items();
        assert!(
            app.filtered_items
                .iter()
                .any(|item| matches!(item, ListItem::McpServer { id, .. } if id == docs_uid))
        );
    }
}
