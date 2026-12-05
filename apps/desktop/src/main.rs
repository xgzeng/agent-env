//! Native Shell entry point for the macOS prototype.

#[cfg(target_os = "macos")]
fn main() -> impl std::process::Termination {
    use nsh_platform_macos::{AppOptions, AppSource, Root, run_app};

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

#[cfg(not(target_os = "macos"))]
fn main() -> std::process::ExitCode {
    eprintln!("The desktop prototype requires macOS.");
    std::process::ExitCode::FAILURE
}
