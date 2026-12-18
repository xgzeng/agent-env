//! Interactive TUI entrypoint, RAII `TerminalGuard`, and panic-safe terminal restoration.

pub mod app;
pub mod events;
#[cfg(test)]
mod tests;
pub mod ui;

use std::io::{self, Stdout};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind, KeyboardEnhancementFlags,
    PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
    supports_keyboard_enhancement,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

use agent_env::project::{Manifest, Project};
use agent_env::registry::Registry;

use app::AppState;

static TERMINAL_ACTIVE: AtomicBool = AtomicBool::new(false);
static KEYBOARD_ENHANCED: AtomicBool = AtomicBool::new(false);

/// Restores terminal raw mode, mouse capture, keyboard enhancement, and alternate screen on drop or panic.
pub fn restore_terminal_state() {
    if TERMINAL_ACTIVE.swap(false, Ordering::SeqCst) {
        let mut stdout = io::stdout();
        if KEYBOARD_ENHANCED.swap(false, Ordering::SeqCst) {
            let _ = execute!(stdout, PopKeyboardEnhancementFlags);
        }
        let _ = disable_raw_mode();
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
        if supports_keyboard_enhancement().unwrap_or(false)
            && execute!(
                stdout,
                PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
            )
            .is_ok()
        {
            KEYBOARD_ENHANCED.store(true, Ordering::SeqCst);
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
pub fn run(project_root: &Path, catalog: Registry) -> anyhow::Result<()> {
    run_with_catalog_path(project_root, catalog, None)
}

pub(crate) fn run_with_catalog_path(
    project_root: &Path,
    catalog: Registry,
    cli_override: Option<PathBuf>,
) -> anyhow::Result<()> {
    let root = project_root.canonicalize()?;
    let approved = if Manifest::exists_in(&root)? {
        None
    } else {
        let path = Manifest::path_in(&root);
        if !crate::cli::confirm_initialization(&path)? {
            return Ok(());
        }
        Some(path)
    };
    let mut project = Project::with_registry(&root, catalog, agent_env::registry::default_dir()?)
        .map_err(anyhow::Error::msg)?;
    project.finish_open(approved).map_err(anyhow::Error::msg)?;
    let mut app = AppState::from_project(project, cli_override);
    app.enable_background_mcp_health();
    let mut guard = TerminalGuard::enter()?;

    let mut targets = ui::MouseTargets::default();
    let mut redraw = true;
    while !app.should_quit {
        if app.poll_mcp_health() {
            redraw = true;
        }
        if redraw {
            guard.terminal_mut().draw(|frame| {
                targets = ui::draw_with_mouse_targets(frame, &app);
            })?;
        }
        redraw = if event::poll(Duration::from_millis(200))? {
            match event::read()? {
                Event::Key(key) if key.kind != KeyEventKind::Release => {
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
