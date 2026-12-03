//! Interactive TUI entrypoint, RAII `TerminalGuard`, and panic-safe terminal restoration.

pub mod app;
pub mod events;
pub mod ui;

use std::io::{self, Stdout};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crossterm::event::{self, Event};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

use crate::skills_manager::Catalog;

use app::AppState;

static TERMINAL_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Restores terminal raw mode and alternate screen on drop or panic.
pub fn restore_terminal_state() {
    if TERMINAL_ACTIVE.swap(false, Ordering::SeqCst) {
        let _ = disable_raw_mode();
        let mut stdout = io::stdout();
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
        let mut stdout = io::stdout();
        if let Err(err) = execute!(stdout, EnterAlternateScreen) {
            let _ = disable_raw_mode();
            return Err(err.into());
        }
        TERMINAL_ACTIVE.store(true, Ordering::SeqCst);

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
    let mut app = AppState::new(project_root, catalog, None)?;
    let mut guard = TerminalGuard::enter()?;

    while !app.should_quit {
        guard.terminal_mut().draw(|frame| ui::draw(frame, &app))?;
        if event::poll(Duration::from_millis(200))?
            && let Event::Key(key) = event::read()?
        {
            events::handle_key_event(&mut app, key);
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::time::Instant;

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use tempfile::TempDir;

    use crate::engine::MutationIntent;
    use crate::engine::exec::FaultHook;
    use crate::skills_manager::{AgentInfo, Catalog, PresetInfo, SkillInfo};

    use super::app::{AppState, Focus, ListItem, ModalState, StatusFilter, ViewMode};
    use super::events::handle_key_event;
    use super::ui::render_to_test_buffer;
    use super::{TERMINAL_ACTIVE, restore_terminal_state};

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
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
                missing: false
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
        assert!(app.search_mode);
        handle_key_event(&mut app, key(KeyCode::Char('0')));
        handle_key_event(&mut app, key(KeyCode::Char('0')));
        handle_key_event(&mut app, key(KeyCode::Char('3')));
        handle_key_event(&mut app, key(KeyCode::Enter));
        assert!(!app.search_mode);
        assert!(app.filtered_items.contains(&ListItem::Skill {
            name: "skill-003".into(),
            preset: Some("Core".into())
        }));

        // Clear search and test filters + focus toggle
        handle_key_event(&mut app, key(KeyCode::Esc));
        assert!(app.search_query.is_empty());
        handle_key_event(&mut app, key(KeyCode::Tab));
        assert_eq!(app.status_filter, StatusFilter::ProjectEnabled);
        handle_key_event(&mut app, key(KeyCode::Tab));
        handle_key_event(&mut app, key(KeyCode::Tab));
        handle_key_event(&mut app, key(KeyCode::Tab));
        handle_key_event(&mut app, key(KeyCode::Tab));
        assert_eq!(app.status_filter, StatusFilter::All);

        handle_key_event(&mut app, key(KeyCode::Char('a')));
        assert_eq!(app.focus, Focus::AgentsStrip);
        handle_key_event(&mut app, key(KeyCode::Char('l')));
        assert_eq!(app.agent_cursor, 1);
        handle_key_event(&mut app, key(KeyCode::Char('a')));
        assert_eq!(app.focus, Focus::List);

        // Single-pane layout: List by default, Enter switches to Preview, Esc returns to List.
        assert_eq!(app.view_mode, ViewMode::List);
        let list_buf = render_to_test_buffer(&app, 120, 30);
        let list_text: String = list_buf.content().iter().map(|c| c.symbol()).collect();
        assert!(list_text.contains("Presets & Skills"));
        assert!(list_text.contains("Name"));
        assert!(list_text.contains("On"));
        assert!(list_text.contains("  |- skill-000"));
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
        assert!(!preview_text.contains("Presets & Skills"));

        handle_key_event(&mut app, key(KeyCode::Esc));
        assert_eq!(app.view_mode, ViewMode::List);
        assert_eq!(app.preview_scroll, 0);

        // Enable skill-000, modify it, trigger UpdateSkills -> Confirm modal -> disk edit -> revised modal!
        app.begin_mutation(MutationIntent::EnableSkills(vec!["skill-000".into()]));
        assert!(app.state.effective_enabled.contains("skill-000"));

        let local_md = proj.join(".agents/skills/skill-000/SKILL.md");
        fs::write(&local_md, "# Modified v1\n").unwrap();
        app.refresh_local().unwrap();

        app.begin_mutation(MutationIntent::UpdateSkills(vec!["skill-000".into()]));
        assert!(matches!(
            app.modal,
            ModalState::Confirm { revised: false, .. }
        ));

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

        // Cancel leaves local edit intact
        handle_key_event(&mut app, key(KeyCode::Esc));
        assert!(matches!(app.modal, ModalState::None));
        assert_eq!(
            fs::read_to_string(&local_md).unwrap(),
            "# Modified v2 during dialog\n"
        );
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
        assert!(rendered.contains("  |- skill-010"));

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
}
