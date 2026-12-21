use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

#[cfg(any(target_os = "linux", target_os = "macos"))]
use agent_env::project::ledger::StateLedger;
use agent_env::project::manifest::Manifest;
use agent_env::project::mcp::journal::State as McpState;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_agent-env")
}

struct FixtureEnv {
    home: PathBuf,
    cli_path: PathBuf,
    bin_dir: PathBuf,
    fake_shell: PathBuf,
}

impl FixtureEnv {
    fn install_agents(&self, keys: &[&str]) {
        for (key, binary) in [
            ("codex", "codex"),
            ("claude_code", "claude"),
            ("antigravity", "agy"),
        ] {
            let path = self.bin_dir.join(binary);
            if keys.contains(&key) {
                fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
                fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            } else {
                let _ = fs::remove_file(&path);
            }
        }
    }
}

fn setup_fixture_cli(tmp: &Path) -> FixtureEnv {
    let home = tmp.join("home");
    let sm_dir = home.join(".skills-manager");
    let lib = tmp.join("central-lib");
    let bin_dir = tmp.join("bin");
    let fake_shell = tmp.join("fake-shell");
    fs::create_dir_all(sm_dir.join("bin")).unwrap();
    fs::write(sm_dir.join("skills-manager.db"), b"sqlite-fixture").unwrap();
    fs::create_dir_all(&bin_dir).unwrap();
    if let Some(cat) = ["/bin/cat", "/usr/bin/cat"]
        .into_iter()
        .find(|candidate| Path::new(candidate).is_file())
    {
        std::os::unix::fs::symlink(cat, bin_dir.join("cat")).unwrap();
    }
    fs::write(&fake_shell, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&fake_shell, fs::Permissions::from_mode(0o755)).unwrap();

    fs::create_dir_all(lib.join("alpha")).unwrap();
    fs::write(lib.join("alpha/SKILL.md"), "# Alpha\n").unwrap();
    fs::create_dir_all(lib.join("beta")).unwrap();
    fs::write(lib.join("beta/SKILL.md"), "# Beta\n").unwrap();

    let cli_path = tmp.join("mock-skills-manager-cli");
    let script = format!(
        r#"#!/bin/sh
case "$*" in
  "--json skills list")
    cat <<'EOF'
[{{"id":"1","name":"alpha","description":"Alpha skill","path":"{lib}/alpha","enabled":true,"tags":["rust"],"deployed_to":["codex"]}},{{"id":"2","name":"beta","description":"Beta skill","path":"{lib}/beta","enabled":true,"tags":["docs"],"deployed_to":[]}}]
EOF
    ;;
  *)
    exit 1
    ;;
esac
"#,
        lib = lib.display()
    );
    fs::write(&cli_path, script).unwrap();
    fs::set_permissions(&cli_path, fs::Permissions::from_mode(0o755)).unwrap();
    let default_registry = home.join(".config/agent-env");
    fs::create_dir_all(&default_registry).unwrap();
    fs::write(
        agent_env::registry::presets_path(&default_registry),
        "version = 1\n[presets.Core]\ndescription = \"Core skills\"\nskills = [\"alpha\"]\n",
    )
    .unwrap();
    let env = FixtureEnv {
        home,
        cli_path,
        bin_dir,
        fake_shell,
    };
    env.install_agents(&["codex", "claude_code"]);
    env
}

#[test]
fn cli_smoke_covers_subcommands_and_class_a_vs_b_errors() {
    let tmp = TempDir::new().unwrap();
    let env = setup_fixture_cli(tmp.path());
    let proj = tmp.path().join("project");
    fs::create_dir_all(&proj).unwrap();

    let run = |args: &[&str]| {
        Command::new(bin())
            .env("HOME", &env.home)
            .env_remove("XDG_CONFIG_HOME")
            .env("PATH", &env.bin_dir)
            .env("SHELL", &env.fake_shell)
            .arg("--project")
            .arg(&proj)
            .arg("--skills-manager-cli")
            .arg(&env.cli_path)
            .args(args)
            .output()
            .unwrap()
    };

    // A noninteractive first write needs explicit approval, including implicit initialization.
    for args in [&[][..], &["init"], &["enable", "alpha"]] {
        let denied = run(args);
        assert!(!denied.status.success());
        let error = String::from_utf8_lossy(&denied.stderr);
        assert!(error.contains(".agent-env.toml") && error.contains("--force"));
        assert_eq!(fs::read_dir(&proj).unwrap().count(), 0);
    }
    let out = run(&["init", "--force"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(proj.join(".agent-env.toml").is_file());

    // enable alpha
    let out = run(&["enable", "alpha"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(proj.join(".agents/skills/alpha/SKILL.md").is_file());
    assert!(proj.join(".codex/skills/alpha").is_symlink());
    assert!(proj.join(".claude/skills/alpha").is_symlink());

    // status & list filters
    let st = run(&["status"]);
    assert!(st.status.success());
    let st_out = String::from_utf8_lossy(&st.stdout);
    assert!(st_out.contains("alpha: Enabled (In Sync)"));

    let lst = run(&["list", "--enabled", "--tag", "rust"]);
    assert!(lst.status.success());
    let lst_out = String::from_utf8_lossy(&lst.stdout);
    assert!(lst_out.contains("alpha"));
    assert!(!lst_out.contains("beta"));

    // preset list & enable
    let pl = run(&["preset", "list"]);
    assert!(pl.status.success());
    assert!(String::from_utf8_lossy(&pl.stdout).contains("Core (1/1 active)"));

    let pe = run(&["preset", "enable", "Core"]);
    assert!(pe.status.success());
    let pd = run(&["preset", "disable", "Core"]);
    assert!(pd.status.success());

    // agents disable claude_code -> removes .claude/skills/alpha while keeping .codex/skills/alpha
    let ad = run(&["agents", "disable", "claude_code"]);
    assert!(
        ad.status.success(),
        "{}",
        String::from_utf8_lossy(&ad.stderr)
    );
    assert!(!proj.join(".claude/skills/alpha").exists());
    assert!(proj.join(".codex/skills/alpha").is_symlink());

    let al = run(&["agents", "list"]);
    assert!(al.status.success());
    assert!(String::from_utf8_lossy(&al.stdout).contains("Claude Code"));

    let ae = run(&["agents", "enable", "claude_code"]);
    assert!(ae.status.success());
    let removed = run(&["agents", "reset"]);
    assert!(!removed.status.success());
    assert!(String::from_utf8_lossy(&removed.stderr).contains("unrecognized subcommand"));

    // gitignore & gitignore --remove
    let gi = run(&["gitignore"]);
    assert!(gi.status.success());
    assert!(proj.join(".gitignore").is_file());
    let gir = run(&["gitignore", "--remove"]);
    assert!(gir.status.success());

    // sync
    let sy = run(&["sync"]);
    assert!(sy.status.success());

    // Class A blocker: missing skill -> exits non-zero and NEVER mentions --force
    let missing = run(&["enable", "does-not-exist"]);
    assert!(!missing.status.success());
    let missing_err = String::from_utf8_lossy(&missing.stderr);
    assert!(
        !missing_err.contains("--force"),
        "unexpected --force hint: {missing_err}"
    );

    // Class B blocker: local edit -> disable fails mentioning --force; --force succeeds
    fs::write(
        proj.join(".agents/skills/alpha/SKILL.md"),
        "# Modified locally\n",
    )
    .unwrap();
    let dis_blocked = run(&["disable", "alpha"]);
    assert!(!dis_blocked.status.success());
    let dis_err = String::from_utf8_lossy(&dis_blocked.stderr);
    assert!(
        dis_err.contains("--force"),
        "expected --force hint: {dis_err}"
    );

    let dis_forced = run(&["--force", "disable", "alpha"]);
    assert!(
        dis_forced.status.success(),
        "{}",
        String::from_utf8_lossy(&dis_forced.stderr)
    );
    assert!(!proj.join(".agents/skills/alpha").exists());
}

#[test]
fn cli_uses_working_directory_inside_a_repository() {
    let tmp = TempDir::new().unwrap();
    let env = setup_fixture_cli(tmp.path());
    let repo = tmp.path().join("repo");
    let nested = repo.join("nested");
    fs::create_dir_all(&nested).unwrap();
    let git = Command::new("git")
        .args(["init", "--quiet"])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert!(
        git.status.success(),
        "{}",
        String::from_utf8_lossy(&git.stderr)
    );
    let parent_manifest = Manifest::path_in(&repo);
    let original = "# Keep the parent manifest\nversion = 1\n";
    fs::write(&parent_manifest, original).unwrap();

    let run = |args: &[&str]| {
        let result = Command::new(bin())
            .current_dir(&nested)
            .env("HOME", &env.home)
            .env("PATH", &env.bin_dir)
            .env("SHELL", &env.fake_shell)
            .arg("--skills-manager-cli")
            .arg(&env.cli_path)
            .args(args)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    };

    run(&["--force", "enable", "alpha"]);
    assert_eq!(fs::read_to_string(&parent_manifest).unwrap(), original);
    assert!(nested.join(".agents/skills/alpha/SKILL.md").is_file());
    assert!(!repo.join(".agents").exists());

    run(&["enable", "-p", "..", "beta"]);
    assert!(repo.join(".agents/skills/beta/SKILL.md").is_file());
    assert!(!nested.join(".agents/skills/beta/SKILL.md").exists());

    run(&["-p", "..", "disable", "beta"]);
    assert!(!repo.join(".agents/skills/beta/SKILL.md").exists());
}

#[test]
fn skill_command_preserves_v2_mcp_selections() {
    let tmp = TempDir::new().unwrap();
    let env = setup_fixture_cli(tmp.path());
    let project = tmp.path().join("project");
    fs::create_dir(&project).unwrap();

    let mut manifest = Manifest::default();
    manifest.presets.insert("tools".into(), Default::default());
    manifest.mcps.enable("shared-server");
    manifest.mcps.disable("missing-server");
    manifest.save(&project, &[]).unwrap();

    let output = Command::new(bin())
        .env("HOME", &env.home)
        .env("PATH", &env.bin_dir)
        .env("SHELL", &env.fake_shell)
        .arg("--project")
        .arg(&project)
        .arg("--skills-manager-cli")
        .arg(&env.cli_path)
        .args(["enable", "alpha"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let saved = Manifest::load(&project).unwrap().unwrap();
    assert_eq!(saved.version, 1);
    assert_eq!(saved.skills.enabled_keys().collect::<Vec<_>>(), ["alpha"]);
    assert_eq!(saved.presets, manifest.presets);
    assert_eq!(saved.mcps, manifest.mcps);
    assert_eq!(McpState::load(&project, &[]).unwrap(), McpState::default());
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn mcp_cli_previews_adopts_and_reconciles_unified_workflows() {
    let tmp = TempDir::new().unwrap();
    let env = setup_fixture_cli(tmp.path());
    env.install_agents(&["codex"]);
    let project = tmp.path().join("project");
    let settings = tmp.path().join("settings");
    let registry = settings.join("agent-env");
    fs::create_dir(&project).unwrap();
    fs::create_dir_all(agent_env::registry::mcps_dir(&registry)).unwrap();
    let presets_file = agent_env::registry::presets_path(&registry);
    let example_file = agent_env::registry::server_path(&registry, "example");
    fs::write(
        &presets_file,
        "version = 1\n[presets.tools]\nmcps = [\"example\"]\n",
    )
    .unwrap();
    fs::write(
        &example_file,
        "version = 1\ntransport = \"stdio\"\ncommand = \"fixture-command\"\n",
    )
    .unwrap();

    let run = |args: &[&str]| {
        Command::new(bin())
            .env("HOME", &env.home)
            .env("PATH", &env.bin_dir)
            .env("SHELL", &env.fake_shell)
            .env("XDG_CONFIG_HOME", &settings)
            .arg("--project")
            .arg(&project)
            .arg("--skills-manager-cli")
            .arg(&env.cli_path)
            .args(args)
            .output()
            .unwrap()
    };
    let ok = |args: &[&str]| {
        let output = run(args);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    ok(&["init", "--force"]);
    ok(&["enable", "alpha"]);
    let manifest_path = Manifest::path_in(&project);
    let initial_manifest = fs::read(&manifest_path).unwrap();
    let rejected = run(&["enable", "example", "unknown-server"]);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("unknown-server"));
    assert_eq!(fs::read(&manifest_path).unwrap(), initial_manifest);

    // Legacy scope flags --mcp / --skill and subcommand `mcp` are rejected.
    for args in [
        &["mcp", "list"][..],
        &["list", "--mcp"],
        &["list", "--skill"],
        &["sync", "--mcp"],
        &["sync", "--skill"],
        &["enable", "--mcp", "example"],
        &["preset", "list", "--mcp"],
    ] {
        assert!(!run(args).status.success(), "{args:?}");
    }

    fs::write(
        Manifest::path_in(&project),
        format!(
            "{}\n[presets.tools]\nmcps = ['example']\n",
            String::from_utf8(initial_manifest).unwrap()
        ),
    )
    .unwrap();
    let native = project.join(".codex/config.toml");
    let ownership = StateLedger::path_in(&project);
    assert!(!native.exists());
    assert_eq!(McpState::load(&project, &[]).unwrap(), McpState::default());

    let entry =
        b"# preserve exact native bytes\n[mcp_servers.example]\ncommand = 'fixture-command'\n";
    let unmanaged = b"[mcp_servers.example]\ncommand = 'different-unmanaged-command'\n";
    fs::write(&native, unmanaged).unwrap();
    let collision = run(&["--force", "sync"]);
    assert!(!collision.status.success());
    let diagnostic = String::from_utf8_lossy(&collision.stderr);
    assert!(diagnostic.contains("MCP server 'example' for codex"));
    assert!(diagnostic.contains("unmanaged entry does not match"));
    assert_eq!(fs::read(&native).unwrap(), unmanaged);
    assert_eq!(McpState::load(&project, &[]).unwrap(), McpState::default());
    fs::write(&native, entry).unwrap();
    assert!(ok(&["sync", "--dry-run"]).contains("Adopt MCP server 'example'"));
    assert_eq!(McpState::load(&project, &[]).unwrap(), McpState::default());
    assert!(ok(&["sync"]).contains("Adopt MCP server 'example'"));
    assert!(!McpState::load(&project, &[]).unwrap().owned.is_empty());
    assert_eq!(fs::read(&native).unwrap(), entry);
    assert!(ok(&["sync"]).contains("Already in sync"));
    let listing = ok(&["list"]);
    let preset = "[x] tools (1/1 active)";
    assert!(listing.contains(preset), "{listing}");
    assert!(listing.contains("MCP server [example]"));
    assert!(listing.contains("alpha"));
    assert_eq!(ok(&["preset", "list"]).trim(), preset);

    let presets_bytes = fs::read(&presets_file).unwrap();
    let example_bytes = fs::read(&example_file).unwrap();
    let saved_ownership = fs::read(&ownership).unwrap();
    let saved_manifest = fs::read(Manifest::path_in(&project)).unwrap();
    let blocked_registry = |reason: &str| {
        let rejected = run(&["--force", "sync"]);
        assert!(!rejected.status.success());
        assert!(String::from_utf8_lossy(&rejected.stderr).contains(reason));
        assert_eq!(fs::read(&native).unwrap(), entry);
        assert_eq!(fs::read(&ownership).unwrap(), saved_ownership);
        assert_eq!(
            fs::read(Manifest::path_in(&project)).unwrap(),
            saved_manifest
        );
    };
    fs::remove_dir_all(&registry).unwrap();
    blocked_registry("required MCP registry is missing");
    std::os::unix::fs::symlink("absent-registry", &registry).unwrap();
    blocked_registry("cannot read MCP registry");
    fs::remove_file(&registry).unwrap();
    fs::create_dir_all(agent_env::registry::mcps_dir(&registry)).unwrap();
    fs::write(&presets_file, "invalid registry TOML").unwrap();
    blocked_registry("invalid MCP registry");
    fs::write(&presets_file, &presets_bytes).unwrap();
    fs::write(
        &example_file,
        "version = 1\ntransport = 'stdio'\ncommand = 'fixture-command'\nurl = 'https://bad.test'\n",
    )
    .unwrap();
    blocked_registry("invalid MCP registry");

    fs::write(&example_file, &example_bytes).unwrap();
    assert!(ok(&["agents", "disable", "codex"]).contains("Remove MCP server 'example'"));
    assert!(native.exists());
    assert!(
        !fs::read_to_string(&native)
            .unwrap()
            .contains("fixture-command")
    );
    ok(&["agents", "enable", "codex"]);

    let link = project.join(".codex/skills/alpha");
    fs::remove_file(&link).unwrap();
    let changed_server =
        String::from_utf8_lossy(&example_bytes).replace("fixture-command", "new-command");
    fs::write(&example_file, changed_server).unwrap();
    let preview = ok(&["sync", "--dry-run"]);
    assert!(preview.contains("Create symlink: .codex/skills/alpha"));
    assert!(preview.contains("Update MCP server 'example'"));
    ok(&["sync"]);
    assert!(link.is_symlink());
    assert!(fs::read_to_string(&native).unwrap().contains("new-command"));

    fs::write(&native, "invalid native TOML").unwrap();
    fs::remove_file(&link).unwrap();
    let preview = run(&["sync", "--dry-run"]);
    assert!(!preview.status.success());
    assert!(
        String::from_utf8_lossy(&preview.stdout).contains("Create symlink: .codex/skills/alpha")
    );
    assert!(String::from_utf8_lossy(&preview.stderr).contains("invalid TOML"));
    assert!(!run(&["--force", "sync"]).status.success());
    assert!(!link.is_symlink());
}

#[test]
fn selection_matches_both_catalogs_and_unifies_presets() {
    let tmp = TempDir::new().unwrap();
    let env = setup_fixture_cli(tmp.path());
    env.install_agents(&["codex"]);
    let project = tmp.path().join("project");
    let settings = tmp.path().join("settings");
    let registry = settings.join("agent-env");
    fs::create_dir(&project).unwrap();
    fs::create_dir_all(agent_env::registry::mcps_dir(&registry)).unwrap();
    fs::write(
        agent_env::registry::presets_path(&registry),
        "version = 1\n[presets.Core]\nskills = [\"alpha\"]\nmcps = [\"alpha\"]\n",
    )
    .unwrap();
    fs::write(
        agent_env::registry::server_path(&registry, "alpha"),
        "version = 1\ntransport = \"stdio\"\ncommand = \"fixture-alpha\"\n",
    )
    .unwrap();
    fs::write(
        agent_env::registry::server_path(&registry, "extra"),
        "version = 1\ntransport = \"stdio\"\ncommand = \"fixture-extra\"\n",
    )
    .unwrap();
    let run = |args: &[&str]| {
        Command::new(bin())
            .env("HOME", &env.home)
            .env("PATH", &env.bin_dir)
            .env("SHELL", &env.fake_shell)
            .env("XDG_CONFIG_HOME", &settings)
            .arg("--project")
            .arg(&project)
            .arg("--skills-manager-cli")
            .arg(&env.cli_path)
            .args(args)
            .output()
            .unwrap()
    };
    let ok = |args: &[&str]| {
        let output = run(args);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let load = || Manifest::load(&project).unwrap().unwrap();

    assert!(!run(&["enable", "alpha", "missing"]).status.success());
    assert!(!Manifest::path_in(&project).exists());

    ok(&["--force", "enable", "alpha", "beta", "extra"]);
    assert_eq!(
        load().skills.enabled_keys().collect::<Vec<_>>(),
        ["alpha", "beta"]
    );
    assert_eq!(
        load().mcps.enabled_keys().collect::<Vec<_>>(),
        ["alpha", "extra"]
    );
    assert!(load().mcps.disabled_keys().next().is_none());
    let local = project.join(".agents/skills/alpha/SKILL.md");
    assert!(local.is_file());
    assert!(project.join(".codex/config.toml").exists());

    fs::write(&local, "# Local edits\n").unwrap();
    let before = load();
    assert!(!run(&["disable", "alpha"]).status.success());
    assert_eq!(load(), before);
    ok(&["--force", "disable", "alpha"]);
    assert!(!local.is_file());
    assert_eq!(load().skills.enabled_keys().collect::<Vec<_>>(), ["beta"]);
    assert_eq!(load().mcps.enabled_keys().collect::<Vec<_>>(), ["extra"]);
    assert!(load().mcps.disabled_keys().next().is_none());

    ok(&["preset", "enable", "Core"]);
    assert_eq!(
        load()
            .presets
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["Core"]
    );
    let report = ok(&["preset", "list"]);
    assert!(report.contains("[x] Core (2/2 active)"), "{report}");
    ok(&["disable", "alpha"]);
    assert_eq!(load().skills.disabled_keys().collect::<Vec<_>>(), ["alpha"]);
    assert_eq!(load().mcps.disabled_keys().collect::<Vec<_>>(), ["alpha"]);
    let report = ok(&["preset", "list"]);
    assert!(
        report.contains("[x] Core (0/2 active · 2 overridden)"),
        "{report}"
    );
    ok(&["preset", "disable", "Core"]);
    assert!(load().presets.is_empty());

    fs::remove_dir_all(&registry).unwrap();
    assert!(!run(&["disable", "extra"]).status.success());
    assert!(load().mcps.has_enabled());
    fs::create_dir_all(&registry).unwrap();
    fs::write(agent_env::registry::presets_path(&registry), "version = 1").unwrap();
    ok(&["disable", "extra"]);
    assert!(!load().mcps.has_enabled());
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn one_registry_drives_two_repositories_without_cross_project_changes() {
    let tmp = TempDir::new().unwrap();
    let env = setup_fixture_cli(tmp.path());
    env.install_agents(&["codex"]);
    let one = tmp.path().join("one");
    let two = tmp.path().join("two");
    let settings = tmp.path().join("settings");
    let registry = settings.join("agent-env");
    let mcps = agent_env::registry::mcps_dir(&registry);
    let presets_file = agent_env::registry::presets_path(&registry);
    for path in [&one, &two, &mcps] {
        fs::create_dir_all(path).unwrap();
    }
    let original_presets = "version = 1\n[presets.tools]\nmcps = ['original-name', 'local']\n[presets.uncertain]\nmcps = ['original-name']\n";
    let original_search = "version = 1\ntransport = 'http'\nurl = 'https://example.test/one'\nbearer_token_env_var = 'SHARED_TOKEN'\n";
    let local_def = "version = 1\ntransport = 'stdio'\ncommand = 'local-tool'\n";
    fs::write(&presets_file, original_presets).unwrap();
    fs::write(
        agent_env::registry::server_path(&registry, "original-name"),
        original_search,
    )
    .unwrap();
    fs::write(
        agent_env::registry::server_path(&registry, "local"),
        local_def,
    )
    .unwrap();
    let run = |root: &Path, args: &[&str]| {
        let result = Command::new(bin())
            .env("HOME", &env.home)
            .env("PATH", &env.bin_dir)
            .env("SHELL", &env.fake_shell)
            .env("XDG_CONFIG_HOME", &settings)
            .env("SHARED_TOKEN", "local-secret-never-persisted")
            .arg("--project")
            .arg(root)
            .arg("--skills-manager-cli")
            .arg(&env.cli_path)
            .args(args)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let stdout = String::from_utf8(result.stdout).unwrap();
        assert!(!stdout.contains("local-secret-never-persisted"));
        stdout
    };
    run(&one, &["init", "--force"]);
    run(&two, &["init", "--force"]);
    let one_preview = run(&one, &["preset", "enable", "tools", "uncertain"]);
    run(&two, &["enable", "original-name"]);
    let one_manifest = Manifest::load(&one).unwrap().unwrap();
    assert_eq!(
        one_manifest
            .presets
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["tools", "uncertain"]
    );
    assert!(one_manifest.mcps.is_empty());
    let two_manifest = Manifest::load(&two).unwrap().unwrap();
    assert!(two_manifest.presets.is_empty());
    assert_eq!(
        two_manifest.mcps.enabled_keys().collect::<Vec<_>>(),
        ["original-name"]
    );
    assert!(one_preview.contains("'local'") && one_preview.contains("'original-name'"));
    let one_native = one.join(".codex/config.toml");
    let two_native = two.join(".codex/config.toml");
    let second_bytes = fs::read(&two_native).unwrap();
    assert!(String::from_utf8_lossy(&second_bytes).contains("SHARED_TOKEN"));
    assert!(!String::from_utf8_lossy(&second_bytes).contains("local-secret-never-persisted"));
    assert_eq!(fs::read_to_string(&presets_file).unwrap(), original_presets);

    // Rename server original-name -> updated-name (and update url) and drop preset uncertain & local from tools.
    fs::remove_file(agent_env::registry::server_path(&registry, "original-name")).unwrap();
    fs::write(
        agent_env::registry::server_path(&registry, "updated-name"),
        original_search.replace("example.test/one", "example.test/two"),
    )
    .unwrap();
    fs::write(
        &presets_file,
        "version = 1\n[presets.tools]\nmcps = ['updated-name']\n",
    )
    .unwrap();
    let preview = run(&one, &["sync", "--dry-run"]);
    assert!(!preview.contains("Create MCP server 'updated-name'"));
    assert!(preview.contains("missing preset 'uncertain'"));
    assert!(!preview.contains("Remove MCP server 'local'"));
    assert!(!preview.contains("Remove MCP server 'original-name'"));
    assert!(
        fs::read_to_string(&one_native)
            .unwrap()
            .contains("local-tool")
    );
    let preview = run(&one, &["preset", "disable", "uncertain"]);
    assert!(!preview.contains("Remove MCP server 'original-name'"));
    let preview = run(&one, &["preset", "enable", "tools"]);
    assert!(preview.contains("Remove MCP server 'local'"));
    assert!(preview.contains("Remove MCP server 'original-name'"));
    assert!(preview.contains("Create MCP server 'updated-name'"));
    let changed_native = fs::read_to_string(&one_native).unwrap();
    assert!(changed_native.contains("example.test/two"));
    assert!(changed_native.contains("[mcp_servers.updated-name]"));
    assert!(!changed_native.contains("[mcp_servers.original-name]"));
    assert!(!changed_native.contains("local-tool"));
    assert_eq!(fs::read(&two_native).unwrap(), second_bytes);

    fs::write(&presets_file, "version = 1\n").unwrap();
    assert!(run(&one, &["sync"]).contains("missing preset 'tools'"));
    assert_eq!(fs::read_to_string(&one_native).unwrap(), changed_native);

    // Removing a definition keeps the verified deployment until explicit disable.
    fs::remove_file(agent_env::registry::server_path(&registry, "updated-name")).unwrap();
    fs::write(
        &presets_file,
        "version = 1\n[presets.tools]\nmcps = ['updated-name']\n",
    )
    .unwrap();
    assert!(run(&one, &["sync"]).contains("missing MCP server 'updated-name'"));
    assert_eq!(fs::read_to_string(&one_native).unwrap(), changed_native);
    run(&one, &["disable", "updated-name"]);
    assert!(
        !fs::read_to_string(&one_native)
            .unwrap()
            .contains("example.test/two")
    );
    assert_eq!(fs::read(&two_native).unwrap(), second_bytes);

    let first_project = fs::read(&one_native).unwrap();
    let presets_snapshot = fs::read(&presets_file).unwrap();
    run(&two, &["disable", "original-name"]);
    assert!(
        !fs::read_to_string(&two_native)
            .unwrap()
            .contains("example.test/one")
    );
    assert_eq!(fs::read(&one_native).unwrap(), first_project);
    assert_eq!(fs::read(&presets_file).unwrap(), presets_snapshot);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn mcp_blocks_mixed_capabilities_and_shares_the_skill_project_lock() {
    use agent_env::fs_ops::ProjectLock;

    let tmp = TempDir::new().unwrap();
    let env = setup_fixture_cli(tmp.path());
    env.install_agents(&["codex"]);
    let project = tmp.path().join("project");
    let settings = tmp.path().join("settings");
    let registry = settings.join("agent-env");
    fs::create_dir(&project).unwrap();
    fs::create_dir_all(agent_env::registry::mcps_dir(&registry)).unwrap();
    fs::write(
        agent_env::registry::presets_path(&registry),
        "version = 1\n[presets.pair]\nmcps = [\"normal\", \"renamed\"]\n",
    )
    .unwrap();
    fs::write(
        agent_env::registry::server_path(&registry, "normal"),
        "version = 1\ntransport = \"http\"\nurl = \"https://example.test/mcp\"\n",
    )
    .unwrap();
    let renamed_file = agent_env::registry::server_path(&registry, "renamed");
    let renamed_def = "version = 1\ntransport = \"stdio\"\ncommand = \"fixture-command\"\nenv = { CHILD_TOKEN = \"SOURCE_TOKEN\" }\n";
    fs::write(&renamed_file, renamed_def).unwrap();
    let run = |args: &[&str]| {
        Command::new(bin())
            .env("HOME", &env.home)
            .env("PATH", &env.bin_dir)
            .env("SHELL", &env.fake_shell)
            .env("XDG_CONFIG_HOME", &settings)
            .arg("--project")
            .arg(&project)
            .arg("--skills-manager-cli")
            .arg(&env.cli_path)
            .args(args)
            .output()
            .unwrap()
    };
    let mut manifest = Manifest::default();
    manifest.agents.insert("codex".into());
    manifest.presets.insert(
        "pair".into(),
        agent_env::project::PresetMembership {
            skills: [].into(),
            mcps: ["normal".into(), "renamed".into()].into(),
        },
    );
    manifest.save(&project, &[]).unwrap();
    let files_before = fs::read_dir(&project).unwrap().count();
    let manifest_before = fs::read(project.join(".agent-env.toml")).unwrap();
    let mixed = run(&["sync", "--dry-run"]);
    assert!(!mixed.status.success());
    let preview = String::from_utf8_lossy(&mixed.stdout);
    let err = String::from_utf8_lossy(&mixed.stderr);
    assert!(preview.contains("Create MCP server 'normal'"));
    assert!(err.contains("MCP server 'renamed' for codex"));
    assert!(err.contains("renaming a forwarded stdio environment variable"));
    assert!(!preview.contains("SOURCE_TOKEN") && !err.contains("SOURCE_TOKEN"));
    assert_eq!(fs::read_dir(&project).unwrap().count(), files_before);
    assert!(!project.join(".agents").exists());
    assert!(!run(&["--force", "sync"]).status.success());
    let native = project.join(".codex/config.toml");
    assert!(!native.exists());
    assert!(!project.join(".agent-env.lock").exists());
    assert_eq!(
        fs::read(project.join(".agent-env.toml")).unwrap(),
        manifest_before
    );

    fs::write(
        &renamed_file,
        renamed_def.replace("CHILD_TOKEN", "SOURCE_TOKEN"),
    )
    .unwrap();
    let lock = match ProjectLock::try_acquire(&project, &[]).unwrap() {
        agent_env::fs_ops::LockOutcome::Acquired(lock) => lock,
        agent_env::fs_ops::LockOutcome::Blocked(b) => panic!("unexpected lock blocker: {b}"),
    };
    let blocked = run(&["sync"]);
    assert!(!blocked.status.success());
    assert!(String::from_utf8_lossy(&blocked.stderr).contains("held by another"));
    assert!(!native.exists());
    drop(lock);
    assert!(run(&["sync"]).status.success());
    assert!(native.exists());
    assert!(String::from_utf8_lossy(&run(&["sync"]).stdout).contains("Already in sync"));
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn mcp_created_and_adopted_entries_preserve_tool_settings_and_confirm_manual_connection_edits() {
    let tmp = TempDir::new().unwrap();
    let env = setup_fixture_cli(tmp.path());
    env.install_agents(&["codex"]);
    let settings = tmp.path().join("settings");
    let registry = settings.join("agent-env");
    fs::create_dir_all(agent_env::registry::mcps_dir(&registry)).unwrap();
    let search_file = agent_env::registry::server_path(&registry, "search");
    let http = |url: &str| {
        fs::write(
            &search_file,
            format!("version = 1\ntransport = 'http'\nurl = '{url}'\nbearer_token_env_var = 'SEARCH_TOKEN'\n"),
        )
        .unwrap();
    };
    let literal = "fixture-secret-in-manually-added-header";
    for (directory, first_action) in [("new", "Create"), ("adopt", "Adopt")] {
        let project = tmp.path().join(directory);
        fs::create_dir_all(project.join(".codex")).unwrap();
        let native = project.join(".codex/config.toml");
        let unrelated =
            "# user comment\nmodel = 'user-choice'\n\n[mcp_servers.user]\ncommand = 'user-tool'\n";
        let unmanaged = if first_action == "Adopt" {
            format!(
                "{unrelated}\n[mcp_servers.search]\nurl = 'https://example.test/v1'\nbearer_token_env_var = 'SEARCH_TOKEN'\n"
            )
        } else {
            unrelated.to_string()
        };
        fs::write(&native, unmanaged).unwrap();
        let run = |args: &[&str], success| {
            let output = Command::new(bin())
                .env("HOME", &env.home)
                .env("PATH", &env.bin_dir)
                .env("SHELL", &env.fake_shell)
                .env("XDG_CONFIG_HOME", &settings)
                .arg("--project")
                .arg(&project)
                .arg("--skills-manager-cli")
                .arg(&env.cli_path)
                .args(args)
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(!stdout.contains(literal) && !stderr.contains(literal));
            assert_eq!(
                output.status.success(),
                success,
                "{args:?}: {stdout}{stderr}"
            );
            format!("{stdout}{stderr}")
        };
        http("https://example.test/v1");
        assert!(
            run(&["--force", "enable", "search"], true)
                .contains(&format!("{first_action} MCP server 'search'"))
        );
        let baseline = fs::read_to_string(&native).unwrap();
        fs::write(
            &native,
            format!("{baseline}approval = 'local-tool-approval'\n"),
        )
        .unwrap();

        http("https://example.test/v2");
        run(&["sync"], true);
        let updated = fs::read_to_string(&native).unwrap();
        assert!(updated.contains("https://example.test/v2"));
        assert!(updated.contains("local-tool-approval") && updated.starts_with(unrelated));

        let with_header =
            format!("{updated}\n[mcp_servers.search.http_headers]\nAuthorization = '{literal}'\n");
        fs::write(&native, &with_header).unwrap();
        fs::write(
            &search_file,
            "version = 1\ntransport = 'stdio'\ncommand = 'new-stdio-tool'\n",
        )
        .unwrap();
        assert!(run(&["sync", "--dry-run"], false).contains("confirm MCP Update"));
        run(&["sync"], false);
        assert_eq!(fs::read_to_string(&native).unwrap(), with_header);
        run(&["--force", "sync"], true);
        let switched = fs::read_to_string(&native).unwrap();
        assert!(switched.contains("new-stdio-tool") && switched.contains("local-tool-approval"));
        for obsolete in [
            "https://example.test/v2",
            "bearer_token_env_var",
            "http_headers",
            literal,
        ] {
            assert!(!switched.contains(obsolete));
        }

        let removal_review = run(&["disable", "search"], false);
        assert!(removal_review.contains("also removes fields approval"));
        assert!(!removal_review.contains("local-tool-approval"));
        run(&["--force", "disable", "search"], true);
        let final_config = fs::read_to_string(&native).unwrap();
        assert!(final_config.starts_with(unrelated));
        assert!(!final_config.contains("mcp_servers.search"));
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn canonical_agents_keep_mcp_deployments_after_uninstall() {
    let tmp = TempDir::new().unwrap();
    let env = setup_fixture_cli(tmp.path());
    env.install_agents(&["antigravity"]);
    let project = tmp.path().join("project");
    let settings = tmp.path().join("settings");
    let registry = settings.join("agent-env");
    fs::create_dir(&project).unwrap();
    fs::create_dir_all(agent_env::registry::mcps_dir(&registry)).unwrap();
    fs::write(
        agent_env::registry::presets_path(&registry),
        "version = 1\n[presets.Core]\nskills = ['alpha']\nmcps = ['alpha']\n",
    )
    .unwrap();
    fs::write(
        agent_env::registry::server_path(&registry, "alpha"),
        "version = 1\ntransport = 'stdio'\ncommand = 'fixture'\n",
    )
    .unwrap();
    let run = |args: &[&str], expected| {
        let output = Command::new(bin())
            .env("HOME", &env.home)
            .env("PATH", &env.bin_dir)
            .env("SHELL", &env.fake_shell)
            .env("XDG_CONFIG_HOME", &settings)
            .arg("--project")
            .arg(&project)
            .arg("--skills-manager-cli")
            .arg(&env.cli_path)
            .args(args)
            .output()
            .unwrap();
        let diagnostic = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.status.success(), expected, "{args:?}: {diagnostic}");
        diagnostic
    };
    run(&["--force", "preset", "enable", "Core"], true);
    let copy = project.join(".agents/skills/alpha/SKILL.md");
    let native = project.join(".agents/mcp_config.json");
    assert!(copy.is_file());
    assert!(
        run(&["agents", "list"], true)
            .contains("MCP targeting only; canonical skills stay available")
    );
    let list = run(&["list"], true);
    for label in [
        "Skills:",
        "Presets:",
        "MCP server [alpha] alpha",
        "[x] Core",
    ] {
        assert!(list.contains(label), "missing {label:?} in {list}");
    }
    assert!(list.contains("MCP server 'alpha' for antigravity: In sync"));

    run(&["agents", "disable", "antigravity"], true);
    assert!(copy.is_file());
    assert!(!fs::read_to_string(&native).unwrap().contains("fixture"));
    run(&["agents", "enable", "antigravity"], true);
    assert!(fs::read_to_string(&native).unwrap().contains("fixture"));

    env.install_agents(&[]);
    run(&["sync"], true);
    assert!(copy.is_file());
    assert!(fs::read_to_string(&native).unwrap().contains("fixture"));
    run(&["agents", "disable", "antigravity"], true);
    run(&["agents", "enable", "antigravity"], true);
    assert!(fs::read_to_string(&native).unwrap().contains("fixture"));
    assert_eq!(
        Manifest::load(&project)
            .unwrap()
            .unwrap()
            .presets
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["Core"]
    );
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn antigravity_cli_respects_installation_mapping_and_ownership() {
    use agent_env::agent;
    use agent_env::fs_ops::ProjectLock;
    use agent_env::project::mcp::journal::State;

    let tmp = TempDir::new().unwrap();
    let env = setup_fixture_cli(tmp.path());
    env.install_agents(&["codex", "claude_code"]);
    let project = tmp.path().join("project");
    let settings = tmp.path().join("settings");
    let registry = settings.join("agent-env");
    fs::create_dir_all(project.join(".agents")).unwrap();
    fs::create_dir_all(agent_env::registry::mcps_dir(&registry)).unwrap();
    let example_file = agent_env::registry::server_path(&registry, "example");
    let definition = "version = 1\ntransport = 'stdio'\ncommand = 'fixture'\n";
    fs::write(&example_file, definition).unwrap();

    let antigravity_native = project.join(".agents/mcp_config.json");
    let user_config = br#"{"extra":true,"mcpServers":{"example":{"command":"fixture"},"user":{"command":"unmanaged"}}}"#;
    fs::write(&antigravity_native, user_config).unwrap();
    let claude_native = project.join(".mcp.json");
    let claude_user_config = br#"{"mcpServers":{"user":{"command":"local-claude-tool"}}}"#;
    fs::write(&claude_native, claude_user_config).unwrap();
    let codex_native = project.join(".codex/config.toml");
    fs::create_dir(codex_native.parent().unwrap()).unwrap();
    let codex_user_config = b"# User settings stay in place\nmodel = 'local-choice'\n";
    fs::write(&codex_native, codex_user_config).unwrap();
    // Seed local ownership to exercise cleanup of a deployment from another installation.
    let owned = agent::find("antigravity")
        .unwrap()
        .inspect_mcp(&project, &[])
        .unwrap()["example"]
        .connection;
    let mut state = State::default();
    state.owned.entry("antigravity".into()).or_default().insert(
        "example".into(),
        agent_env::project::mcp::journal::OwnedEntry {
            deployed: Some(owned),
            pending: None,
        },
    );
    state
        .save(
            &match ProjectLock::try_acquire(&project, &[]).unwrap() {
                agent_env::fs_ops::LockOutcome::Acquired(lock) => lock,
                agent_env::fs_ops::LockOutcome::Blocked(b) => {
                    panic!("unexpected lock blocker: {b}")
                }
            },
            &[],
        )
        .unwrap();
    let mut manifest = Manifest {
        agents: ["codex".into(), "claude_code".into(), "antigravity".into()].into(),
        ..Manifest::default()
    };
    manifest.mcps.enable("example");
    manifest.save(&project, &[]).unwrap();

    let run = |args: &[&str], expected| {
        let result = Command::new(bin())
            .env("HOME", &env.home)
            .env("PATH", &env.bin_dir)
            .env("SHELL", &env.fake_shell)
            .env("XDG_CONFIG_HOME", &settings)
            .arg("--project")
            .arg(&project)
            .arg("--skills-manager-cli")
            .arg(&env.cli_path)
            .args(args)
            .output()
            .unwrap();
        let diagnostic = format!(
            "{}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(result.status.success(), expected, "{args:?}: {diagnostic}");
        diagnostic
    };
    // Removing the executable leaves the enabled target intact.
    let no_binary = run(&["sync", "--dry-run"], true);
    assert!(!no_binary.contains("Remove MCP server 'example' for Antigravity"));
    // Non-executable `agy` must not count as installed.
    let agy = env.bin_dir.join("agy");
    fs::write(&agy, "#!/bin/sh\n: > \"$0.launched\"\nexit 1\n").unwrap();
    assert!(
        !run(&["sync", "--dry-run"], true).contains("Remove MCP server 'example' for Antigravity")
    );
    fs::set_permissions(&agy, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(run(&["agents", "list"], true).contains("Antigravity"));
    for (unsupported, reason) in [
        (
            format!("{definition}env = {{ TOKEN = 'TOKEN' }}\n"),
            "stdio environment references",
        ),
        (
            "version = 1\ntransport = 'http'\nurl = 'https://example.test/mcp'\nbearer_token_env_var = 'TOKEN'\n"
                .into(),
            "HTTP credential references",
        ),
    ] {
        fs::write(&example_file, unsupported).unwrap();
        let blocked = run(&["--force", "sync"], false);
        assert!(blocked.contains("MCP server 'example' for antigravity"));
        assert!(blocked.contains(reason));
        assert_eq!(fs::read(&codex_native).unwrap(), codex_user_config);
        assert_eq!(fs::read(&claude_native).unwrap(), claude_user_config);
    }
    fs::write(&example_file, definition).unwrap();
    run(&["sync"], true);
    assert_eq!(fs::read(&antigravity_native).unwrap(), user_config);

    let preview = run(&["agents", "disable", "antigravity"], true);
    assert!(preview.contains("Remove MCP server 'example' for Antigravity"));
    let antigravity_after: serde_json::Value =
        serde_json::from_slice(&fs::read(&antigravity_native).unwrap()).unwrap();
    assert_eq!(
        antigravity_after,
        serde_json::json!({"extra": true, "mcpServers": {"user": {"command": "unmanaged"}}})
    );
    assert!(run(&["sync"], true).contains("no changes"));
    let codex = fs::read(&codex_native).unwrap();
    let claude = fs::read(&claude_native).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&claude).unwrap()["mcpServers"]["user"],
        serde_json::json!({"command": "local-claude-tool"})
    );
    run(&["agents", "enable", "antigravity"], true);
    let restored = agent::find("antigravity")
        .unwrap()
        .inspect_mcp(&project, &[])
        .unwrap();
    assert!(restored.contains_key("example") && restored.contains_key("user"));
    assert!(!env.bin_dir.join("agy.launched").exists());
    assert_eq!(fs::read(&codex_native).unwrap(), codex);
    assert_eq!(fs::read(&claude_native).unwrap(), claude);

    run(&["disable", "example"], true);
    assert!(
        fs::read(&codex_native)
            .unwrap()
            .starts_with(codex_user_config)
    );
    for key in ["codex", "claude_code", "antigravity"] {
        let entries = agent::find(key)
            .unwrap()
            .inspect_mcp(&project, &[])
            .unwrap();
        assert!(!entries.contains_key("example"));
        if key != "codex" {
            assert!(entries.contains_key("user"));
        }
    }
    assert!(run(&["sync"], true).contains("no changes"));
}

#[test]
fn cli_check_probes_mcp_servers() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path().join("home");
    let config_dir = home.join(".config/agent-env");
    let proj = tmp.path().join("project");
    fs::create_dir_all(&config_dir).unwrap();
    fs::create_dir_all(&proj).unwrap();

    let mock_script = tmp.path().join("mock-mcp-server.sh");
    fs::write(
        &mock_script,
        concat!(
            "#!/bin/sh\n",
            "read line\n",
            r#"printf '{"jsonrpc":"2.0","id":0,"result":{"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"cli-mock","version":"2.0.0"}}}\n'"#,
            "\n",
            "read notif\n",
            "read req\n",
            r#"printf '{"jsonrpc":"2.0","id":1,"result":{"tools":[{"name":"ping","description":"Ping","inputSchema":{"type":"object"}}]}}\n'"#,
            "\n",
            "read done\n",
        ),
    )
    .unwrap();
    fs::set_permissions(&mock_script, fs::Permissions::from_mode(0o755)).unwrap();

    fs::create_dir_all(agent_env::registry::mcps_dir(&config_dir)).unwrap();
    fs::write(
        agent_env::registry::server_path(&config_dir, "good"),
        format!(
            "version = 1\ntransport = \"stdio\"\ncommand = \"{}\"\n",
            mock_script.display()
        ),
    )
    .unwrap();
    fs::write(
        agent_env::registry::server_path(&config_dir, "broken"),
        "version = 1\ntransport = \"stdio\"\ncommand = \"true\"\n[env]\nAPI_KEY = \"AGENT_ENV_CLI_CHECK_MISSING_ENV_999\"\n",
    )
    .unwrap();
    let run = |args: &[&str]| {
        Command::new(bin())
            .env("HOME", &home)
            .env_remove("XDG_CONFIG_HOME")
            .arg("--project")
            .arg(&proj)
            .args(args)
            .output()
            .unwrap()
    };

    let missing = run(&["check"]);
    assert!(!missing.status.success());
    let error = String::from_utf8_lossy(&missing.stderr);
    assert!(error.contains("Project manifest is missing"), "{error}");
    assert!(error.contains(".agent-env.toml"), "{error}");
    assert!(error.contains("agent-env init"), "{error}");
    assert!(missing.stdout.is_empty());
    assert_eq!(fs::read_dir(&proj).unwrap().count(), 0);

    // Explicit ID check
    let explicit = run(&["check", "good", "--timeout", "5"]);
    assert!(explicit.status.success());

    // --all includes broken server and exits nonzero
    let all = run(&["check", "--all"]);
    assert!(!all.status.success());
    let all_out = String::from_utf8_lossy(&all.stdout);
    assert!(all_out.contains("OK   [good]:"), "{all_out}");
    assert!(all_out.contains("FAIL [broken]:"), "{all_out}");
    assert!(
        all_out.contains("AGENT_ENV_CLI_CHECK_MISSING_ENV_999"),
        "{all_out}"
    );

    assert!(!Manifest::path_in(&proj).exists());
    Manifest::default().save(&proj, &[]).unwrap();
    let empty = run(&["check"]);
    assert!(empty.status.success());
    assert!(String::from_utf8_lossy(&empty.stdout).contains("No MCP servers enabled"));

    fs::write(
        proj.join(".agent-env.toml"),
        "version = 1\n[mcps]\ngood = true\n",
    )
    .unwrap();

    // Default checks project's enabled MCP servers (does not require Skills Manager)
    let ok = run(&["check"]);
    assert!(
        ok.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&ok.stdout),
        String::from_utf8_lossy(&ok.stderr)
    );
    let ok_out = String::from_utf8_lossy(&ok.stdout);
    assert!(ok_out.contains("OK   [good]:"), "{ok_out}");
    assert!(ok_out.contains("cli-mock 2.0.0"), "{ok_out}");
    assert!(ok_out.contains("1 tool"), "{ok_out}");

    // Unknown server ID exits nonzero
    let unknown = run(&["check", "nope"]);
    assert!(!unknown.status.success());
    assert!(
        String::from_utf8_lossy(&unknown.stdout).contains("FAIL [nope]"),
        "{}",
        String::from_utf8_lossy(&unknown.stdout)
    );
}
