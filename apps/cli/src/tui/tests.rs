use std::fs;
use std::path::Path;
use std::time::Instant;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Position;
use tempfile::TempDir;

use agent_env::project::Request;
use agent_env::project::exec::FaultHook;
use agent_env::project::manifest::Manifest;
use agent_env::registry::Registry;
use agent_env::skill::Skill;

use super::app::{AppState, ListItem, ModalState, StatusFilter, ViewMode};
use super::events::{handle_key_event, handle_mouse_event};
use super::ui::{MouseTargets, draw_with_mouse_targets, render_to_test_buffer};
use super::{KEYBOARD_ENHANCED, TERMINAL_ACTIVE, restore_terminal_state};

fn confirm_initialization(app: &mut AppState) {
    assert!(
        matches!(&app.modal, ModalState::Confirm { plan, blockers, .. } if plan.creates_manifest() && blockers.len() == 1)
    );
    assert!(!Manifest::path_in(app.project.root()).exists());
    handle_key_event(app, key(KeyCode::Char('y')));
    assert!(Manifest::path_in(app.project.root()).exists());
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl_key(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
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
        .split_once(['●', '○'])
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
    let registry = root.join("agent-env");
    fs::create_dir_all(agent_env::registry::mcps_dir(&registry)).unwrap();
    fs::write(
        agent_env::registry::presets_path(&registry),
        r#"version = 1
[presets.Core]
skills = ["skill-000", "skill-001", "skill-002", "skill-003"]
mcps = ["tool"]
[presets.overlap]
mcps = ["tool"]
"#,
    )
    .unwrap();
    fs::write(
        agent_env::registry::server_path(&registry, "tool"),
        "version = 1\ntransport = \"stdio\"\ncommand = \"fixture\"\n",
    )
    .unwrap();
    let catalog = build_large_catalog(&root.join("lib"), 4);
    let mut app = AppState::new_with_protected(root, catalog, None, vec![]).unwrap();
    app.set_mcp_registry_path(registry);

    handle_key_event(&mut app, key(KeyCode::Left));
    assert!(matches!(
        app.selected_item(),
        Some(ListItem::Preset {
            name,
            missing: false
        }) if name == "Core"
    ));
    assert!(
        !app.filtered_items
            .iter()
            .any(|item| matches!(item, ListItem::Skill { .. }))
    );
    // Unified Core preset has 4 skills + 1 MCP server = 5 members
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
    assert!(matches!(
        app.selected_item(),
        Some(ListItem::Preset {
            name,
            missing: false
        }) if name == "overlap"
    ));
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
}

#[test]
fn filter_text_box_supports_click_focus_and_edits_at_the_caret() {
    let project = TempDir::new().unwrap();
    let catalog = build_large_catalog(&project.path().join("lib"), 4);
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
        app.filtered_items
            .iter()
            .any(|item| { matches!(item, ListItem::Skill { name, .. } if name == "skill-001") })
    );
    handle_key_event(&mut app, key(KeyCode::End));
    handle_key_event(&mut app, key(KeyCode::Char('2')));
    assert_eq!(app.search_query, "skill-0012");
    handle_key_event(&mut app, key(KeyCode::Backspace));
    let initially_enabled = app.project.manifest().agents.contains("codex");
    handle_key_event(&mut app, ctrl_key('1'));
    confirm_initialization(&mut app);
    assert_ne!(
        app.project.manifest().agents.contains("codex"),
        initially_enabled
    );
    assert_eq!(app.search_query, "skill-001");
    handle_key_event(&mut app, key(KeyCode::Enter));
    assert_eq!(app.search_cursor, None);
    assert_eq!(app.search_query, "skill-001");
    handle_key_event(&mut app, ctrl_key('1'));
    assert_eq!(
        app.project.manifest().agents.contains("codex"),
        initially_enabled
    );
}

#[test]
fn status_dropdown_supports_keyboard_cancel_and_mouse_selection() {
    let project = TempDir::new().unwrap();
    let catalog = build_large_catalog(&project.path().join("lib"), 4);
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
    let available = Position::new(button.x + 1, button.bottom() + 4);
    assert_eq!(
        targets.status_filter_options.row_at(available),
        Some(StatusFilter::Available.index())
    );
    handle_mouse_event(&mut app, &targets, click(available.x, available.y));
    assert_eq!(app.status_filter, StatusFilter::Available);
    assert_eq!(app.modal, ModalState::None);
}

#[test]
fn mouse_toggles_agents_gitignore_selects_visible_rows_and_scrolls() {
    let project = TempDir::new().unwrap();
    let catalog = build_large_catalog(&project.path().join("lib"), 24);
    let mut app = AppState::new_with_protected(project.path(), catalog, None, vec![]).unwrap();
    app.set_mcp_registry_path(write_core_registry(project.path(), 10));
    let mut terminal = Terminal::new(TestBackend::new(80, 22)).unwrap();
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
    assert!(!targets.gitignore_toggle.is_empty());
    assert_eq!(targets.agent_toggles.len(), 3);
    // .gitignore sits at the right edge of the Agents pane on the same row at width 80.
    assert_eq!(targets.gitignore_toggle.y, targets.agent_toggles[0].1.y);
    assert!(targets.gitignore_toggle.x > targets.agent_toggles[2].1.right());

    let initial = app.project.manifest().agents.clone();
    // Modals block background clicks.
    app.modal = ModalState::Help;
    let (_, first_agent_rect) = targets.agent_toggles[0];
    handle_mouse_event(
        &mut app,
        &targets,
        click(first_agent_rect.x, first_agent_rect.y),
    );
    handle_mouse_event(
        &mut app,
        &targets,
        click(targets.gitignore_toggle.x, targets.gitignore_toggle.y),
    );
    assert_eq!(app.project.manifest().agents, initial);
    assert!(app.project.manifest().gitignore);
    app.modal = ModalState::None;

    // Clicking Managed .gitignore and agent chips applies toggles immediately.
    handle_mouse_event(
        &mut app,
        &targets,
        click(targets.gitignore_toggle.x, targets.gitignore_toggle.y),
    );
    confirm_initialization(&mut app);
    assert!(!app.project.manifest().gitignore);
    handle_mouse_event(
        &mut app,
        &targets,
        click(first_agent_rect.x, first_agent_rect.y),
    );
    let agent_key = &app.project.state().agents[0].key;
    assert_ne!(
        app.project.manifest().agents.contains(agent_key),
        initial.contains(agent_key)
    );

    // Narrow terminal wraps agents onto multiple rows and preserves exact click targets.
    let mut narrow_term = Terminal::new(TestBackend::new(34, 22)).unwrap();
    let mut narrow_targets = MouseTargets::default();
    narrow_term
        .draw(|frame| narrow_targets = draw_with_mouse_targets(frame, &app))
        .unwrap();
    assert_eq!(narrow_targets.agent_toggles.len(), 3);
    let (_, third_agent_rect) = narrow_targets.agent_toggles[2];
    assert!(
        third_agent_rect.y > narrow_targets.agent_toggles[0].1.y,
        "3rd agent chip should wrap to next line at width 34"
    );
    handle_mouse_event(
        &mut app,
        &narrow_targets,
        click(third_agent_rect.x, third_agent_rect.y),
    );
    let agent_key = &app.project.state().agents[2].key;
    assert_ne!(
        app.project.manifest().agents.contains(agent_key),
        initial.contains(agent_key)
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

fn write_core_registry(dir: &Path, count: usize) -> std::path::PathBuf {
    let skills: Vec<String> = (0..count).map(|i| format!("\"skill-{i:03}\"")).collect();
    let reg_dir = dir.join("agent-env");
    fs::create_dir_all(&reg_dir).unwrap();
    fs::write(
        agent_env::registry::presets_path(&reg_dir),
        format!(
            "version = 1\n[presets.Core]\ndescription = \"Core preset\"\nskills = [{}]\n",
            skills.join(", ")
        ),
    )
    .unwrap();
    reg_dir
}

fn build_large_catalog(lib: &Path, num_skills: usize) -> Registry {
    let skills: Vec<_> = (0..num_skills)
        .map(|i| {
            let name = format!("skill-{i:03}");
            let dir = lib.join(&name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("SKILL.md"),
                format!("---\nname: {name}\n---\n# {name}\nBody line.\n"),
            )
            .unwrap();
            Skill {
                name,
                description: Some(format!("Description for skill {i}")),
                path: dir,
                tags: vec![if i % 2 == 0 {
                    "rust".into()
                } else {
                    "docs".into()
                }],
                source_type: Some("local".into()),
                source_ref: None,
            }
        })
        .collect();

    Registry {
        skills: Registry::index_skills(skills),
        ..Registry::default()
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn tui_mcp_reviews_staged_and_registry_only_actions_and_rechecks_changed_review() {
    let tmp = TempDir::new().unwrap();
    let project = tmp.path().join("project");
    fs::create_dir(&project).unwrap();
    let registry = tmp.path().join("agent-env");
    let write_registry = |command: &str| {
        fs::create_dir_all(agent_env::registry::mcps_dir(&registry)).unwrap();
        fs::write(
            agent_env::registry::presets_path(&registry),
            r#"
version = 1
[presets.Core]
skills = ["skill-000"]
mcps = ["skill-000"]
[presets.overlap]
mcps = ["skill-000"]
"#,
        )
        .unwrap();
        fs::write(
            agent_env::registry::server_path(&registry, "skill-000"),
            format!("version = 1\ntransport = \"stdio\"\ncommand = \"{command}\"\n"),
        )
        .unwrap();
    };
    write_registry("first-command");
    let catalog = build_large_catalog(&tmp.path().join("lib"), 1);
    let mut manifest = Manifest {
        agents: ["codex".into()].into(),
        ..Manifest::default()
    };
    manifest.presets.insert(
        "Core".into(),
        agent_env::project::PresetMembership {
            skills: ["skill-000".into()].into(),
            mcps: ["skill-000".into()].into(),
        },
    );
    manifest.presets.insert(
        "overlap".into(),
        agent_env::project::PresetMembership {
            skills: [].into(),
            mcps: ["skill-000".into()].into(),
        },
    );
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
            .filter(|item| matches!(item, ListItem::McpServer { id, .. } if id == "skill-000"))
            .count(),
        2
    );
    let native = project.join(".codex/config.toml");
    let ownership = project.join(agent_env::project::mcp::journal::STATE_PATH);
    let manual_config =
        b"# User-managed configuration\n[mcp_servers.skill-000]\ncommand = 'first-command'\n";
    fs::create_dir_all(native.parent().unwrap()).unwrap();
    fs::write(&native, manual_config).unwrap();
    app.refresh_local().unwrap();

    // Adopting an identical user-managed native MCP entry succeeds without overwriting it.
    app.apply_change(Request::sync());
    assert!(ownership.exists());
    assert_eq!(fs::read(&native).unwrap(), manual_config);

    // Editing a managed native MCP entry locally requires confirmation before overwriting.
    let locally_edited =
        b"# User-managed configuration\n[mcp_servers.skill-000]\ncommand = 'local-edit'\n";
    fs::write(&native, locally_edited).unwrap();
    app.refresh_local().unwrap();
    app.apply_change(Request::sync());
    let ModalState::Confirm {
        revised: false,
        plan,
        ..
    } = &app.modal
    else {
        panic!("expected confirmation before overwriting locally edited MCP entry");
    };
    let actions: Vec<_> = plan
        .mcp
        .as_ref()
        .unwrap()
        .files
        .iter()
        .flat_map(|file| file.actions.iter().map(|action| action.kind))
        .collect();
    assert_eq!(actions, [agent_env::project::mcp::plan::ActionKind::Update]);
    app.cancel_modal();
    assert_eq!(fs::read(&native).unwrap(), locally_edited);

    // Changing the registry while the confirmation dialog is open invalidates the approval.
    app.apply_change(Request::sync());
    assert!(matches!(
        app.modal,
        ModalState::Confirm { revised: false, .. }
    ));
    write_registry("revised-command");
    app.confirm_modal();
    assert!(matches!(
        app.modal,
        ModalState::Confirm { revised: true, .. }
    ));
    assert_eq!(fs::read(&native).unwrap(), locally_edited);
    app.confirm_modal();
    assert!(
        fs::read_to_string(&native)
            .unwrap()
            .contains("revised-command")
    );

    // Malformed native MCP config blocks combined skill+MCP apply with HardError and zero writes.
    let valid = fs::read(&native).unwrap();
    fs::write(&native, "malformed native MCP config").unwrap();
    app.refresh_local().unwrap();
    app.apply_change(Request::enable_skills(["skill-000"]));
    assert!(matches!(app.modal, ModalState::HardError { .. }));
    assert!(!project.join(".agents/skills/skill-000").exists());
    fs::write(&native, valid).unwrap();
    app.cancel_modal();
    app.refresh_local().unwrap();

    // Registry update + enabling a skill applies cleanly once native config is valid.
    write_registry("registry-only-change");
    app.refresh_local().unwrap();
    app.apply_change(Request::enable_skills(["skill-000"]));
    assert!(
        fs::read_to_string(&native)
            .unwrap()
            .contains("registry-only-change")
    );

    app.selected_idx = app
        .filtered_items
        .iter()
        .position(|item| matches!(item, ListItem::McpServer { .. }))
        .unwrap();
    handle_key_event(&mut app, key(KeyCode::Char(' ')));
    assert!(app.project.manifest().mcps.is_disabled("skill-000"));
    assert!(!app.mcp_selection().enabled_servers.contains("tool"));
    assert!(
        !fs::read_to_string(&native)
            .unwrap()
            .contains("registry-only-change")
    );
    assert!(
        Manifest::load(&project)
            .unwrap()
            .unwrap()
            .mcps
            .is_disabled("skill-000")
    );
    let codex_digit = char::from(
        b'1' + app
            .project
            .state()
            .agents
            .iter()
            .position(|agent| agent.key == "codex")
            .unwrap() as u8,
    );
    handle_key_event(&mut app, ctrl_key(codex_digit));
    assert!(!app.project.manifest().agents.contains("codex"));
    assert!(
        !Manifest::load(&project)
            .unwrap()
            .unwrap()
            .agents
            .contains("codex")
    );
    assert!(project.join(".agents/skills/skill-000/SKILL.md").is_file());
}

#[test]
fn gitignore_shortcut_applies_management_and_preserves_user_rules() {
    let project = TempDir::new().unwrap();
    let root = project.path();
    let gitignore = root.join(".gitignore");
    let initial = format!(
        "target/\n{}\n/.agent-env.lock\n{}\n",
        agent_env::project::git::GITIGNORE_START_MARKER,
        agent_env::project::git::GITIGNORE_END_MARKER,
    );
    fs::write(&gitignore, &initial).unwrap();
    let mut app = AppState::new_with_protected(root, Registry::default(), None, vec![]).unwrap();

    handle_key_event(&mut app, key(KeyCode::Char('i')));
    assert!(Manifest::load(root).unwrap().is_none());
    assert!(app.project.manifest().gitignore);
    handle_key_event(&mut app, ctrl_key('g'));
    confirm_initialization(&mut app);
    assert!(!Manifest::load(root).unwrap().unwrap().gitignore);
    assert_eq!(fs::read_to_string(&gitignore).unwrap(), "target/\n");

    handle_key_event(&mut app, ctrl_key('g'));
    assert!(Manifest::load(root).unwrap().unwrap().gitignore);
    let saved = fs::read_to_string(&gitignore).unwrap();
    assert!(saved.starts_with("target/\n"));
    assert!(saved.contains(agent_env::project::git::GITIGNORE_START_MARKER));
}

#[test]
fn tui_with_bad_registry_still_saves_skills_in_legacy_projects() {
    let tmp = TempDir::new().unwrap();
    let project = tmp.path().join("project");
    fs::create_dir(&project).unwrap();
    let registry = tmp.path().join("agent-env");
    fs::create_dir_all(&registry).unwrap();
    fs::write(
        agent_env::registry::presets_path(&registry),
        "invalid private registry",
    )
    .unwrap();
    let catalog = build_large_catalog(&tmp.path().join("lib"), 1);
    let mut app = AppState::new_with_protected(&project, catalog, None, Vec::new()).unwrap();
    app.set_mcp_registry_path(registry);
    assert!(
        app.toast
            .as_deref()
            .unwrap()
            .contains("invalid MCP registry")
    );
    app.apply_change(Request::enable_skills(["skill-000"]));
    confirm_initialization(&mut app);
    assert!(project.join(".agents/skills/skill-000/SKILL.md").exists());
    assert_eq!(Manifest::load(&project).unwrap().unwrap().version, 1);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn tui_partial_result_loads_saved_selection_and_keeps_pending_deployment() {
    let tmp = TempDir::new().unwrap();
    let project = tmp.path().join("project");
    fs::create_dir(&project).unwrap();
    let registry = tmp.path().join("agent-env");
    fs::create_dir_all(agent_env::registry::mcps_dir(&registry)).unwrap();
    fs::write(
        agent_env::registry::server_path(&registry, "tool"),
        "version = 1\ntransport = 'stdio'\ncommand = 'fixture-tool'\n",
    )
    .unwrap();
    let catalog = build_large_catalog(&tmp.path().join("library"), 1);
    let mut manifest = Manifest {
        agents: ["codex".into()].into(),
        ..Manifest::default()
    };
    manifest.mcps.enable("tool");
    manifest.save(&project, &[]).unwrap();
    let mut app = AppState::new_with_protected(&project, catalog, None, Vec::new()).unwrap();
    app.set_mcp_registry_path(registry);
    app.apply_change_with_hook(
        Request::enable_skills(["skill-000"]),
        &mut FaultHook::FailAfterNthSkill(1),
    );
    assert!(
        matches!(&app.modal, ModalState::Partial { summary, pending, .. }
            if summary.manifest_written && pending.iter().any(|action| action.contains("Codex")))
    );
    assert_eq!(
        Manifest::load(&project)
            .unwrap()
            .unwrap()
            .skills
            .enabled_keys()
            .collect::<Vec<_>>(),
        ["skill-000"]
    );
    assert!(!project.join(".codex/config.toml").exists());
    handle_key_event(&mut app, key(KeyCode::Esc));
    app.apply_change(Request::sync());
    assert!(project.join(".codex/config.toml").is_file());
}

#[test]
fn empty_sync_reads_registry_again_and_detects_manifest_edit() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("project");
    fs::create_dir(&root).unwrap();
    let registry = tmp.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    fs::write(
        agent_env::registry::presets_path(&registry),
        "version = 1\n",
    )
    .unwrap();
    let catalog = build_large_catalog(&tmp.path().join("library"), 1);
    let mut manifest = Manifest {
        agents: ["codex".into()].into(),
        ..Manifest::default()
    };
    manifest.mcps.enable("new");
    manifest.save(&root, &[]).unwrap();
    let mut app = AppState::new_with_protected(&root, catalog, None, vec![]).unwrap();
    app.set_mcp_registry_path(registry.clone());
    fs::create_dir_all(agent_env::registry::mcps_dir(&registry)).unwrap();
    fs::write(
        agent_env::registry::server_path(&registry, "new"),
        "version = 1\ntransport = 'stdio'\ncommand = 'fixture'\n",
    )
    .unwrap();
    app.refresh_local().unwrap();
    app.apply_change(Request::sync());
    if agent_env::agent::find("codex").unwrap().supports_mcp() {
        assert!(root.join(".codex/config.toml").is_file());
    } else {
        assert!(matches!(app.modal, ModalState::HardError { .. }));
        app.cancel_modal();
    }
    manifest.mcps.clear();
    manifest.save(&root, &[]).unwrap();
    // An existing managed block would keep sync active regardless of the flag.
    if root.join(".gitignore").exists() {
        fs::remove_file(root.join(".gitignore")).unwrap();
    }
    app.refresh_local().unwrap();
    manifest.gitignore = !manifest.gitignore;
    manifest.save(&root, &[]).unwrap();
    app.apply_change(Request::enable_skills(["skill-000"]));
    assert!(
        app.toast
            .as_deref()
            .is_some_and(|msg| msg.contains("changed on disk"))
    );
    assert!(!root.join(".agents/skills/skill-000").exists());
    app.cancel_modal();
    app.apply_change(Request::enable_skills(["skill-000"]));
    assert!(root.join(".agents/skills/skill-000").exists());
    assert_eq!(
        Manifest::load(&root).unwrap().unwrap().gitignore,
        manifest.gitignore
    );
}

#[test]
fn partial_apply_replays_targeted_updates_after_selections_reach_disk() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("project");
    fs::create_dir(&root).unwrap();
    let catalog = build_large_catalog(&tmp.path().join("library"), 2);
    let central = catalog
        .find_skill("skill-001")
        .unwrap()
        .path
        .join("SKILL.md");
    let mut app = AppState::new_with_protected(&root, catalog, None, vec![]).unwrap();
    app.set_mcp_registry_path(tmp.path().join("registry"));
    app.apply_change(Request::enable_skills(["skill-001"]));
    confirm_initialization(&mut app);
    fs::write(&central, "version two").unwrap();
    app.refresh_local().unwrap();
    app.apply_change_with_hook(
        Request::batch([
            Request::enable_skills(["skill-000"]),
            Request::update_skills(["skill-001"]),
        ]),
        &mut FaultHook::FailAfterNthSkill(1),
    );
    assert!(
        matches!(&app.modal, ModalState::Partial {summary, pending,..} if summary.manifest_written && pending.iter().any(|line|line.contains("skill-001")))
    );
    let deployed = root.join(".agents/skills/skill-001/SKILL.md");
    assert_ne!(fs::read_to_string(&deployed).unwrap(), "version two");
    app.cancel_modal();
    app.apply_change(Request::update_skills(["skill-001"]));
    assert_eq!(fs::read_to_string(&deployed).unwrap(), "version two");
    app.apply_change(Request::sync());
    assert_eq!(app.toast.as_deref(), Some("Already in sync"));
}

#[test]
fn app_state_key_handling_search_filters_and_revised_confirmation() {
    let tmp = TempDir::new().unwrap();
    let proj = tmp.path().join("proj");
    let lib = tmp.path().join("lib");
    fs::create_dir_all(&proj).unwrap();

    let catalog = build_large_catalog(&lib, 12);
    Manifest {
        agents: ["codex".into(), "claude_code".into(), "antigravity".into()].into(),
        ..Manifest::default()
    }
    .save(&proj, &[])
    .unwrap();
    let mut app = AppState::new_with_protected(&proj, catalog, None, vec![]).unwrap();
    app.set_mcp_registry_path(write_core_registry(tmp.path(), 10));

    // Preset member skills appear nested under their preset and never standalone;
    // skills not covered by any preset appear under the virtual "Other" group.
    assert_eq!(
        app.filtered_items[0],
        ListItem::Preset {
            name: "Core".into(),
            missing: false,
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

    // Clear search and cycle status filters.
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

    // Single-view layout: List by default, Enter switches to Preview, Esc returns to List.
    assert_eq!(app.view_mode, ViewMode::List);
    let list_buf = render_to_test_buffer(&app, 120, 30);
    let list_text: String = list_buf.content().iter().map(|c| c.symbol()).collect();
    assert!(list_text.contains("Presets, Skills & MCP"));
    assert!(list_text.contains("Status: All"));
    assert!(!list_text.contains("[f: "));
    assert!(!list_text.contains("2 Settings"));
    let agents_row: String = (0..list_buf.area.width)
        .map(|x| list_buf[(x, list_buf.area.height - 4)].symbol())
        .collect();
    assert!(list_text.contains("Agents (Ctrl+)"));
    assert!(agents_row.contains("● 1 Codex"));
    assert!(agents_row.contains("● 2 Claude Code"));
    assert!(agents_row.contains("● 3 Antigravity"));
    assert!(agents_row.contains("● g No Git repo"));
    assert!(!agents_row.contains(".gitignore"));
    assert!(
        agents_row.find("● g No Git repo").unwrap() > agents_row.find("● 3 Antigravity").unwrap()
    );
    assert!(!agents_row.contains("Ctrl+"));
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
        agent_env::ResourceKind::Skill,
        "skill-000".into(),
        Some(true),
    );
    assert!(app.project.state().effective_enabled.contains("skill-000"));
    let local_md = proj.join(".agents/skills/skill-000/SKILL.md");
    fs::write(&local_md, "# Modified v1\n").unwrap();
    app.refresh_local().unwrap();
    app.apply_item(agent_env::ResourceKind::Skill, "skill-000".into(), None);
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
        ModalState::Confirm { revised: true, .. }
    ));
    assert!(!app.should_quit);

    handle_key_event(&mut app, key(KeyCode::Esc));
    assert!(matches!(app.modal, ModalState::None));
    assert_eq!(
        fs::read_to_string(&local_md).unwrap(),
        "# Modified v2 during dialog\n"
    );

    app.apply_item(agent_env::ResourceKind::Skill, "skill-000".into(), None);
    handle_key_event(&mut app, key(KeyCode::Char('y')));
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
    let catalog = build_large_catalog(&tmp.path().join("lib"), 12);
    let mut app = AppState::new_with_protected(&proj, catalog, None, vec![]).unwrap();
    app.set_mcp_registry_path(write_core_registry(tmp.path(), 10));

    handle_key_event(&mut app, key(KeyCode::Char(' ')));
    assert!(matches!(app.modal, ModalState::Confirm { .. }));
    handle_key_event(&mut app, key(KeyCode::Enter));
    handle_key_event(&mut app, key(KeyCode::Char(' ')));
    assert!(matches!(app.modal, ModalState::Confirm { .. }));
    handle_key_event(&mut app, key(KeyCode::Esc));
    assert_eq!(fs::read_dir(&proj).unwrap().count(), 0);
    handle_key_event(&mut app, key(KeyCode::Char(' '))); // enable Core
    confirm_initialization(&mut app);
    app.apply_change(Request::batch([
        Request::enable_agents(["codex", "claude_code"]),
        Request::disable_agents(["antigravity"]),
    ]));
    assert_eq!(
        Manifest::load(&proj)
            .unwrap()
            .unwrap()
            .presets
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["Core"]
    );
    handle_key_event(&mut app, key(KeyCode::Char('j')));
    handle_key_event(&mut app, key(KeyCode::Char(' '))); // exclude skill-000
    assert_eq!(
        Manifest::load(&proj)
            .unwrap()
            .unwrap()
            .skills
            .disabled_keys()
            .collect::<Vec<_>>(),
        ["skill-000"]
    );
    handle_key_event(&mut app, ctrl_key('1')); // disable codex
    handle_key_event(&mut app, ctrl_key('9')); // out-of-range agent index is a no-op
    assert_eq!(
        Manifest::load(&proj).unwrap().unwrap().agents,
        ["claude_code".into()].into()
    );
    assert!(proj.join(".claude/skills/skill-001").is_symlink());
    assert!(!proj.join(".codex/skills/skill-001").is_symlink());
    assert!(!proj.join(".agents/skills/skill-000").exists());

    // Re-enable codex via Ctrl+1 even while in Preview mode.
    handle_key_event(&mut app, key(KeyCode::Enter));
    assert_eq!(app.view_mode, ViewMode::Preview);
    handle_key_event(&mut app, ctrl_key('1'));
    assert_eq!(
        Manifest::load(&proj).unwrap().unwrap().agents,
        ["claude_code".into(), "codex".into()].into()
    );
    assert!(proj.join(".codex/skills/skill-001").is_symlink());

    handle_key_event(&mut app, key(KeyCode::Char('q')));
    assert!(app.should_quit);
}

#[test]
fn repair_key_also_repairs_unrelated_missing_links() {
    let tmp = TempDir::new().unwrap();
    let proj = tmp.path().join("proj");
    fs::create_dir(&proj).unwrap();
    let catalog = build_large_catalog(&tmp.path().join("lib"), 12);
    Manifest {
        agents: ["codex".into(), "claude_code".into()].into(),
        ..Manifest::default()
    }
    .save(&proj, &[])
    .unwrap();
    let mut app = AppState::new_with_protected(&proj, catalog, None, vec![]).unwrap();
    app.set_mcp_registry_path(write_core_registry(tmp.path(), 10));

    handle_key_event(&mut app, key(KeyCode::Char(' '))); // enable Core
    let first = proj.join(".claude/skills/skill-000");
    let second = proj.join(".claude/skills/skill-001");
    fs::remove_file(&first).unwrap();
    fs::remove_file(&second).unwrap();
    app.refresh_local().unwrap();
    assert!(app.skill_is_drifted("skill-000") && app.skill_is_drifted("skill-001"));
    handle_key_event(&mut app, key(KeyCode::Char('j')));
    handle_key_event(&mut app, key(KeyCode::Char('r')));
    assert!(first.is_symlink());
    assert!(second.is_symlink());
    assert!(!app.skill_is_drifted("skill-001"));
}

#[test]
fn terminal_restore_resets_active_flag_and_cold_start_under_150ms() {
    TERMINAL_ACTIVE.store(false, std::sync::atomic::Ordering::SeqCst);
    KEYBOARD_ENHANCED.store(false, std::sync::atomic::Ordering::SeqCst);
    restore_terminal_state();
    assert!(!TERMINAL_ACTIVE.load(std::sync::atomic::Ordering::SeqCst));
    assert!(!KEYBOARD_ENHANCED.load(std::sync::atomic::Ordering::SeqCst));

    // Representative built-in agents / 120 skills catalog cold start to first rendered frame
    let tmp = TempDir::new().unwrap();
    let proj = tmp.path().join("proj");
    let lib = tmp.path().join("lib");
    fs::create_dir_all(&proj).unwrap();
    let catalog = build_large_catalog(&lib, 120);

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
    let catalog = build_large_catalog(&lib, 12);
    let mut app = AppState::new_with_protected(&proj, catalog, None, vec![]).unwrap();
    app.set_mcp_registry_path(write_core_registry(tmp.path(), 10));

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

    let catalog = build_large_catalog(&lib, 12);

    Manifest {
        agents: ["codex".into(), "claude_code".into()].into(),
        ..Manifest::default()
    }
    .save(&proj, &[])
    .unwrap();
    let mut app = AppState::new_with_protected(&proj, catalog, None, vec![]).unwrap();
    app.set_mcp_registry_path(write_core_registry(tmp.path(), 10));

    let row_text = |buf: &ratatui::buffer::Buffer, y: u16| -> String {
        (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect()
    };
    let status_row = |app: &AppState| -> String {
        let buf = render_to_test_buffer(app, 200, 30);
        let agents_bottom = buf.area.height - 3;
        let agents_top = agents_bottom - 2;
        assert_eq!(buf[(0, agents_bottom)].symbol(), "└");
        assert!(
            row_text(&buf, agents_top).contains("Agents"),
            "expected Agents pane directly above footer"
        );
        let status_bottom = agents_top - 1;
        assert_eq!(buf[(0, status_bottom)].symbol(), "└");
        let y = status_bottom - 1;
        assert_eq!(buf[(0, y)].symbol(), "│");
        assert!(
            row_text(&buf, status_bottom - 2).contains("Status"),
            "expected Status pane directly above Agents pane"
        );
        row_text(&buf, y)
    };

    // 1. Preset selected (disabled initially)
    assert_eq!(app.selected_idx, 0);
    assert_preset_status_count(&app, "Core", "0/10");
    let row = status_row(&app);
    assert!(row.contains("Preset Core"), "got: {row}");
    assert!(row.contains("Disabled"), "got: {row}");
    assert!(row.contains("10 member skill(s) available"), "got: {row}");

    // An unselected library skill has no project deployment.
    handle_key_event(&mut app, key(KeyCode::Char('j')));
    let row = status_row(&app);
    assert!(row.contains("skill-000"), "got: {row}");
    assert!(row.contains("Library Only"), "got: {row}");
    assert!(row.contains("available in central library"), "got: {row}");

    // 4. Enable Core preset -> Preset status shows Enabled, skill-000 shows Enabled (In Sync) + preset
    app.apply_change(Request::enable_presets(["Core"]));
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
    fs::remove_file(proj.join(".claude/skills/skill-001")).unwrap();
    app.refresh_local().unwrap();
    app.selected_idx = 2; // skill-001
    let row = status_row(&app);
    assert!(row.contains("Enabled (NeedRepair)"), "got: {row}");
    assert!(
        row.contains("missing link: .claude/skills/skill-001"),
        "got: {row}"
    );

    // 7. Disable skill-002 (override off) -> Disabled (Override) and Preset shows Partial
    app.apply_change(Request::disable_skills(["skill-002"]));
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

    // 8. Dedicated Agents pane sits below Status and reflects Ctrl+n toggle state;
    //    long Status lines wrap on narrow terminals and clip with '…' on short ones.
    app.selected_idx = 2; // skill-001 (NeedRepair with missing link -> wraps on 48 cols)
    let narrow = render_to_test_buffer(&app, 48, 24);
    let agents_bottom = narrow.area.height - 3;
    let agents_top = (0..agents_bottom)
        .rev()
        .find(|&y| narrow[(0, y)].symbol() == "┌")
        .expect("agents frame should have a top border");
    assert!(
        row_text(&narrow, agents_top).contains("Agents (Ctrl+)"),
        "got: {}",
        row_text(&narrow, agents_top)
    );
    assert_eq!(narrow[(0, agents_bottom)].symbol(), "└");
    let agents_content = row_text(&narrow, agents_top + 1);
    assert!(
        agents_content.contains("● 1 Codex"),
        "got: {agents_content}"
    );
    assert!(
        agents_content.contains("● 2 Claude Code"),
        "got: {agents_content}"
    );
    let gitignore_row = row_text(&narrow, agents_bottom - 1);
    assert!(
        gitignore_row.contains("● g No Git repo"),
        "got: {gitignore_row}"
    );

    let status_bottom = agents_top - 1;
    let status_top = (0..status_bottom)
        .rev()
        .find(|&y| narrow[(0, y)].symbol() == "┌")
        .expect("status frame should have a top border");
    let title = row_text(&narrow, status_top);
    assert!(title.contains("Status"), "got: {title}");
    assert!(status_bottom - status_top > 2, "long status should wrap");
    let status: String = (status_top + 1..status_bottom)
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
    assert!(status.contains("skill-001"), "got: {status}");
    assert!(status.contains("via preset Core"), "got: {status}");
    assert_eq!(narrow[(0, status_bottom)].symbol(), "└");

    let short = render_to_test_buffer(&app, 48, 14);
    let short_agents_bottom = short.area.height - 3;
    let short_agents_top = short_agents_bottom - 2;
    assert!(row_text(&short, short_agents_top).contains("Agents"));
    let short_status_bottom = short_agents_top - 1;
    let border = row_text(&short, short_status_bottom);
    assert!(border.contains('…'), "got: {border}");
    assert_eq!(short[(0, short_status_bottom - 2)].symbol(), "┌");

    // Disabling Codex via Ctrl+1 updates its indicator from ● to ○ in the Agents pane.
    handle_key_event(&mut app, ctrl_key('1'));
    let toggled = render_to_test_buffer(&app, 120, 24);
    let toggled_agents = row_text(&toggled, toggled.area.height - 4);
    assert!(
        toggled_agents.contains("○ 1 Codex"),
        "got: {toggled_agents}"
    );
    assert!(
        toggled_agents.contains("● 2 Claude Code"),
        "got: {toggled_agents}"
    );

    // An empty catalog still shows every supported agent.
    let empty_app = AppState::new_with_protected(&proj, Registry::default(), None, vec![]).unwrap();
    let empty_buf = render_to_test_buffer(&empty_app, 100, 24);
    let empty_agents = row_text(&empty_buf, empty_buf.area.height - 4);
    for label in ["○ 1 Codex", "● 2 Claude Code", "○ 3 Antigravity"] {
        assert!(empty_agents.contains(label), "got: {empty_agents}");
    }

    // 9. Empty search results -> No selection message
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

    let registry = tmp.path().join("agent-env");
    fs::create_dir_all(agent_env::registry::mcps_dir(&registry)).unwrap();
    fs::write(
        agent_env::registry::presets_path(&registry),
        r#"version = 1
[presets.Core]
description = "Core preset"
skills = ["skill-000"]
mcps = ["docs-api"]

[presets."Search Kit"]
description = "Curated search servers"
mcps = ["docs-api"]
"#,
    )
    .unwrap();
    fs::write(
        agent_env::registry::server_path(&registry, "docs-api"),
        r#"version = 1
description = "Query online docs"
transport = "http"
url = "https://docs.example.test/mcp"
bearer_token_env_var = "DOCS_TOKEN"
"#,
    )
    .unwrap();
    fs::write(
        agent_env::registry::server_path(&registry, "local-cli"),
        r#"version = 1
transport = "stdio"
command = "mcp-cli"
args = ["--stdio"]
env = { CLI_KEY = "HOST_CLI_KEY" }
"#,
    )
    .unwrap();

    let catalog = build_large_catalog(&lib, 2);

    let mut manifest = Manifest {
        agents: ["codex".into()].into(),
        ..Manifest::default()
    };
    manifest.presets.insert(
        "Search Kit".into(),
        agent_env::project::PresetMembership {
            skills: [].into(),
            mcps: ["docs-api".into()].into(),
        },
    );
    manifest.save(&proj, &[]).unwrap();

    let mut app = AppState::new_with_protected(&proj, catalog, None, vec![]).unwrap();
    app.set_mcp_registry_path(registry);

    // Unified presets combine skills and MCP servers cleanly under a single Preset row.
    assert_eq!(
        app.filtered_items,
        vec![
            ListItem::Preset {
                name: "Core".into(),
                missing: false,
            },
            ListItem::Skill {
                name: "skill-000".into(),
                preset: Some("Core".into()),
            },
            ListItem::McpServer {
                id: "docs-api".into(),
                preset: Some("Core".into()),
            },
            ListItem::Preset {
                name: "Search Kit".into(),
                missing: false,
            },
            ListItem::McpServer {
                id: "docs-api".into(),
                preset: Some("Search Kit".into()),
            },
            ListItem::VirtualGroup {
                name: "Other".into(),
            },
            ListItem::Skill {
                name: "skill-001".into(),
                preset: None,
            },
            ListItem::McpServer {
                id: "local-cli".into(),
                preset: None,
            },
        ]
    );

    let buf = render_to_test_buffer(&app, 140, 28);
    let text: String = buf.content().iter().map(|c| c.symbol()).collect();
    assert!(text.contains("● g No Git repo"));
    assert!(text.contains("Agents (Ctrl+)"));
    assert!(text.contains("Curated search servers"));
    assert!(text.contains("Query online docs"));
    assert!(text.contains("  |- S skill-000"));
    assert!(text.contains("  |- M docs-api"));
    assert!(text.contains("  |- M local-cli"));
    assert!(text.contains("stdio: mcp-cli --stdio"));

    // Verify preset enabled dot is Green.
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
    assert!(found_green_dot, "Preset ● should be styled Green");

    // Select unified Core preset and inspect Preview
    app.selected_idx = 0;
    handle_key_event(&mut app, key(KeyCode::Enter));
    let core_preview = render_to_test_buffer(&app, 120, 26);
    let core_text: String = core_preview.content().iter().map(|c| c.symbol()).collect();
    assert!(core_text.contains("Preset: Core"));
    assert!(core_text.contains("Member skills (S):"));
    assert!(core_text.contains("  - S skill-000:"));
    assert!(core_text.contains("Member servers (M):"));
    assert!(core_text.contains("  - M docs-api:"));
    handle_key_event(&mut app, key(KeyCode::Esc));

    // Toggling Core preset enables both its skills and MCP servers under one name!
    handle_key_event(&mut app, key(KeyCode::Char(' ')));
    let saved_manifest = Manifest::load(&proj).unwrap().unwrap();
    assert_eq!(
        saved_manifest
            .presets
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["Core", "Search Kit"]
    );

    // Select MCP-only Search Kit preset and inspect Preview
    app.selected_idx = 3;
    handle_key_event(&mut app, key(KeyCode::Enter));
    let preview_buf = render_to_test_buffer(&app, 120, 26);
    let preview_text: String = preview_buf.content().iter().map(|c| c.symbol()).collect();
    assert!(preview_text.contains("Preset: Search Kit"));
    assert!(preview_text.contains("Description: Curated search servers"));
    assert!(preview_text.contains("Enabled in project: true"));
    assert!(preview_text.contains("Member servers (M):"));
    assert!(preview_text.contains("  - M docs-api:"));
    handle_key_event(&mut app, key(KeyCode::Esc));

    // Select standalone MCP server under Other and inspect Preview + Status
    app.selected_idx = 7;
    handle_key_event(&mut app, key(KeyCode::Enter));
    let server_buf = render_to_test_buffer(&app, 120, 26);
    let server_text: String = server_buf.content().iter().map(|c| c.symbol()).collect();
    assert!(server_text.contains("M local-cli"));
    assert!(server_text.contains("Status: Available in Registry"));
    assert!(server_text.contains("Transport: stdio"));
    assert!(server_text.contains("Command: stdio: mcp-cli --stdio"));
    assert!(server_text.contains("Environment mappings: CLI_KEY <- $HOST_CLI_KEY"));
    handle_key_event(&mut app, key(KeyCode::Esc));

    // Fuzzy search matches MCP description
    app.search_query = "online docs".into();
    app.rebuild_filtered_items();
    assert!(
        app.filtered_items
            .iter()
            .any(|item| matches!(item, ListItem::McpServer { id, .. } if id == "docs-api"))
    );
}

#[test]
fn tui_background_mcp_health_checks_enabled_servers_and_supports_manual_c_recheck() {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use agent_env::mcp::Connection;
    use agent_env::mcp::health::{Availability, HealthMonitor, MonitorConfig, ProberFn};
    use agent_env::mcp::probe::ProbeOutcome;

    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("repo");
    fs::create_dir_all(&project).unwrap();
    let registry_path = tmp.path().join("agent-env");
    fs::create_dir_all(agent_env::registry::mcps_dir(&registry_path)).unwrap();
    fs::write(
        agent_env::registry::server_path(&registry_path, "live_srv"),
        r#"version = 1
description = "Healthy MCP"
transport = "stdio"
command = "ok-bin"
"#,
    )
    .unwrap();
    fs::write(
        agent_env::registry::server_path(&registry_path, "down_srv"),
        r#"version = 1
description = "Broken MCP"
transport = "stdio"
command = "broken-bin"
"#,
    )
    .unwrap();
    fs::write(
        project.join(".agent-env.toml"),
        "version = 1\n[mcps]\nlive_srv = true\n[agents]\ncodex = true\n",
    )
    .unwrap();

    let catalog = Registry::default();
    let mut app = AppState::new_with_protected(&project, catalog, None, vec![]).unwrap();
    app.set_mcp_registry_path(registry_path);

    let prober: ProberFn = Arc::new(|server, _| match &server.connection {
        Connection::Stdio { command, .. } if command == "ok-bin" => ProbeOutcome::connected(
            Some("ok-mcp".into()),
            Some("1.0".into()),
            Some(3),
            Duration::from_millis(4),
        ),
        _ => ProbeOutcome::failed("missing binary", Duration::from_millis(2)),
    });
    app.set_health_monitor(HealthMonitor::with_prober(
        MonitorConfig {
            timeout: Duration::from_secs(2),
            concurrency: 2,
            ttl: Duration::from_secs(60),
        },
        prober,
    ));

    // Only enabled server (`live_srv`) is queued automatically; disabled (`down_srv`) is untouched.
    app.enable_background_mcp_health();
    assert!(app.mcp_server_health("live_srv").is_some());
    assert!(app.mcp_server_health("down_srv").is_none());

    let deadline = Instant::now() + Duration::from_secs(2);
    while app
        .mcp_server_health("live_srv")
        .is_some_and(|e| e.checking)
    {
        app.poll_mcp_health();
        assert!(Instant::now() < deadline, "live_srv health check timed out");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        app.mcp_server_health("live_srv").map(|e| e.availability()),
        Some(Availability::Available)
    );
    assert!(app.mcp_server_health("down_srv").is_none());

    // Select `live_srv` and verify Preview shows live availability alongside Status.
    let live_idx = app
        .filtered_items
        .iter()
        .position(|item| matches!(item, ListItem::McpServer { id, .. } if id == "live_srv"))
        .expect("live_srv row");
    app.select_index(live_idx);
    let list_buf = render_to_test_buffer(&app, 120, 26);
    let list_text: String = list_buf.content().iter().map(|c| c.symbol()).collect();
    assert!(list_text.contains("live: Connected"), "{list_text}");

    handle_key_event(&mut app, key(KeyCode::Enter));
    let preview_buf = render_to_test_buffer(&app, 120, 26);
    let preview_text: String = preview_buf.content().iter().map(|c| c.symbol()).collect();
    assert!(
        preview_text.contains("Availability: Available"),
        "{preview_text}"
    );
    handle_key_event(&mut app, key(KeyCode::Esc));

    // Select disabled `down_srv` and press `c` to force-check it on demand.
    let down_idx = app
        .filtered_items
        .iter()
        .position(|item| matches!(item, ListItem::McpServer { id, .. } if id == "down_srv"))
        .expect("down_srv row");
    app.select_index(down_idx);
    handle_key_event(&mut app, key(KeyCode::Char('c')));
    assert!(app.mcp_server_health("down_srv").is_some());

    let deadline = Instant::now() + Duration::from_secs(2);
    while app
        .mcp_server_health("down_srv")
        .is_some_and(|e| e.checking)
    {
        app.poll_mcp_health();
        assert!(Instant::now() < deadline, "down_srv health check timed out");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        app.mcp_server_health("down_srv").map(|e| e.availability()),
        Some(Availability::Unavailable)
    );

    let list_buf = render_to_test_buffer(&app, 120, 26);
    let list_text: String = list_buf.content().iter().map(|c| c.symbol()).collect();
    assert!(list_text.contains("Unavailable"), "{list_text}");
    assert!(list_text.contains("missing binary"), "{list_text}");

    handle_key_event(&mut app, key(KeyCode::Enter));
    let preview_buf = render_to_test_buffer(&app, 120, 26);
    let preview_text: String = preview_buf.content().iter().map(|c| c.symbol()).collect();
    assert!(
        preview_text.contains("Availability: Unavailable"),
        "{preview_text}"
    );
    assert!(preview_text.contains("missing binary"), "{preview_text}");
}
