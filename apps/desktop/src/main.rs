//! Native Shell entry point for the desktop app.

#[cfg(target_os = "linux")]
use nsh_platform_linux as platform;
#[cfg(target_os = "macos")]
use nsh_platform_macos as platform;

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn main() -> impl std::process::Termination {
    use platform::{AppOptions, AppSource, Root, run_app};

    run_app(
        AppSource::Rust(Root::of::<agent_env_desktop::App>()),
        AppOptions {
            title: "agent-env".to_owned(),
            app_id: "dev.agent-env.desktop".to_owned(),
            size: (960, 680),
            ..Default::default()
        },
    )
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn main() -> std::process::ExitCode {
    eprintln!("The desktop app requires Linux or macOS.");
    std::process::ExitCode::FAILURE
}
