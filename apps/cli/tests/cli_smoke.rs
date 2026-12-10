use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

use agent_env::config::Manifest;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use agent_env::ledger::StateLedger;
use agent_env::mcp::journal::State as McpState;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_agent-env")
}

fn setup_fixture_cli(tmp: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let home = tmp.join("home");
    let sm_dir = home.join(".skills-manager");
    let lib = tmp.join("central-lib");
    fs::create_dir_all(sm_dir.join("bin")).unwrap();
    fs::write(sm_dir.join("skills-manager.db"), b"sqlite-fixture").unwrap();

    fs::create_dir_all(lib.join("alpha")).unwrap();
    fs::write(lib.join("alpha/SKILL.md"), "# Alpha\n").unwrap();
    fs::create_dir_all(lib.join("beta")).unwrap();
    fs::write(lib.join("beta/SKILL.md"), "# Beta\n").unwrap();

    let cli_path = tmp.join("mock-skills-manager-cli");
    let script = format!(
        r#"#!/bin/sh
case "$*" in
  "--json agents list")
    cat <<'EOF'
[{{"key":"codex","display_name":"Codex","installed":true,"enabled":true,"skills_dir":"{home}/.codex/skills","project_relative_skills_dir":".codex/skills"}},{{"key":"trae","display_name":"Trae","installed":true,"enabled":true,"skills_dir":"{home}/.trae/skills","project_relative_skills_dir":".trae/skills"}},{{"key":"trae_cn","display_name":"Trae CN","installed":true,"enabled":true,"skills_dir":"{home}/.trae/skills","project_relative_skills_dir":".trae/skills"}}]
EOF
    ;;
  "--json skills list")
    cat <<'EOF'
[{{"id":"1","name":"alpha","description":"Alpha skill","path":"{lib}/alpha","enabled":true,"tags":["rust"],"presets":["Core"],"deployed_to":["codex"]}},{{"id":"2","name":"beta","description":"Beta skill","path":"{lib}/beta","enabled":true,"tags":["docs"],"presets":[],"deployed_to":[]}}]
EOF
    ;;
  "--json presets list")
    cat <<'EOF'
[{{"id":"p1","name":"Core","description":"Core skills","sort_order":0,"skill_count":1,"active":true}}]
EOF
    ;;
  *)
    exit 1
    ;;
esac
"#,
        home = home.display(),
        lib = lib.display()
    );
    fs::write(&cli_path, script).unwrap();
    fs::set_permissions(&cli_path, fs::Permissions::from_mode(0o755)).unwrap();
    (home, cli_path, lib)
}

#[test]
fn cli_smoke_covers_subcommands_shared_dir_notes_and_class_a_vs_b_errors() {
    let tmp = TempDir::new().unwrap();
    let (home, cli_path, _lib) = setup_fixture_cli(tmp.path());
    let proj = tmp.path().join("project");
    fs::create_dir_all(&proj).unwrap();

    let run = |args: &[&str]| {
        Command::new(bin())
            .env("HOME", &home)
            .arg("--project")
            .arg(&proj)
            .arg("--skills-manager-cli")
            .arg(&cli_path)
            .args(args)
            .output()
            .unwrap()
    };

    // init
    let out = run(&["init"]);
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
    assert!(proj.join(".trae/skills/alpha").is_symlink());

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

    // agents disable trae (shared with trae_cn) -> note printed & .trae/skills preserved
    let ad = run(&["agents", "disable", "trae"]);
    assert!(
        ad.status.success(),
        "{}",
        String::from_utf8_lossy(&ad.stderr)
    );
    let ad_out = String::from_utf8_lossy(&ad.stdout);
    assert!(ad_out.contains("shared dir .trae/skills still linked via trae_cn"));
    assert!(proj.join(".trae/skills/alpha").is_symlink());

    let al = run(&["agents", "list"]);
    assert!(al.status.success());
    assert!(String::from_utf8_lossy(&al.stdout).contains("still linked via trae_cn"));

    let ae = run(&["agents", "enable", "trae"]);
    assert!(ae.status.success());
    let ar = run(&["agents", "reset"]);
    assert!(ar.status.success());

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
    let (home, cli_path, _lib) = setup_fixture_cli(tmp.path());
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
            .env("HOME", &home)
            .arg("--skills-manager-cli")
            .arg(&cli_path)
            .args(args)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    };

    run(&["enable", "alpha"]);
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
    let (home, cli_path, _lib) = setup_fixture_cli(tmp.path());
    let project = tmp.path().join("project");
    fs::create_dir(&project).unwrap();

    let mut manifest = Manifest::default();
    manifest.presets.enable("tools");
    manifest.mcps.enable("shared-server");
    manifest.mcps.disable("missing-server");
    manifest.save(&project, &[]).unwrap();

    let output = Command::new(bin())
        .env("HOME", home)
        .arg("--project")
        .arg(&project)
        .arg("--skills-manager-cli")
        .arg(cli_path)
        .args(["enable", "alpha"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let saved = Manifest::load(&project).unwrap();
    assert_eq!(saved.version, 1);
    assert_eq!(saved.skills.enabled_keys().collect::<Vec<_>>(), ["alpha"]);
    assert_eq!(saved.presets, manifest.presets);
    assert_eq!(saved.mcps, manifest.mcps);
    assert_eq!(McpState::load(&project, &[]).unwrap(), McpState::default());
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn mcp_cli_stages_previews_adopts_and_reconciles_with_independent_scopes() {
    let tmp = TempDir::new().unwrap();
    let (home, cli_path, _lib) = setup_fixture_cli(tmp.path());
    let project = tmp.path().join("project");
    let settings = tmp.path().join("settings");
    let registry = settings.join("agent-env/mcp.toml");
    fs::create_dir(&project).unwrap();
    fs::create_dir_all(registry.parent().unwrap()).unwrap();
    fs::write(
        &registry,
        r#"
version = 1
[presets.tools]
members = ["example"]
[servers.example.connection]
transport = "stdio"
command = "fixture-command"
"#,
    )
    .unwrap();

    let run = |args: &[&str]| {
        Command::new(bin())
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", &settings)
            .arg("--project")
            .arg(&project)
            .arg("--skills-manager-cli")
            .arg(&cli_path)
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
    ok(&["enable", "alpha"]);
    let manifest_path = Manifest::path_in(&project);
    let initial_manifest = fs::read(&manifest_path).unwrap();
    let rejected = run(&["enable", "--mcp", "example", "unknown-server"]);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("unknown-server"));
    assert_eq!(fs::read(&manifest_path).unwrap(), initial_manifest);

    for args in [
        &["mcp", "list"][..],
        &["list", "--mcp", "--global"],
        &["sync", "--mcp", "--skill"],
        &["sync", "--mcp", "--update"],
    ] {
        assert!(!run(args).status.success(), "{args:?}");
    }

    ok(&["preset", "enable", "--mcp", "tools"]);
    let native = project.join(".codex/config.toml");
    let ownership = StateLedger::path_in(&project);
    let initial_skills = StateLedger::load(&project).unwrap();
    assert!(!native.exists());
    assert_eq!(McpState::load(&project, &[]).unwrap(), McpState::default());

    let entry =
        b"# preserve exact native bytes\n[mcp_servers.example]\ncommand = 'fixture-command'\n";
    let unmanaged = b"[mcp_servers.example]\ncommand = 'different-unmanaged-command'\n";
    fs::write(&native, unmanaged).unwrap();
    let collision = run(&["--force", "sync", "--mcp"]);
    assert!(!collision.status.success());
    let diagnostic = String::from_utf8_lossy(&collision.stderr);
    assert!(diagnostic.contains("MCP server 'example' for codex at '.codex/config.toml'"));
    assert!(diagnostic.contains("unmanaged entry does not match"));
    assert_eq!(fs::read(&native).unwrap(), unmanaged);
    assert_eq!(McpState::load(&project, &[]).unwrap(), McpState::default());
    fs::write(&native, entry).unwrap();
    assert!(ok(&["sync", "--mcp", "--dry-run"]).contains("Adopt MCP server 'example'"));
    assert_eq!(McpState::load(&project, &[]).unwrap(), McpState::default());
    assert!(ok(&["sync", "--mcp"]).contains("Adopt MCP server 'example'"));
    assert!(!McpState::load(&project, &[]).unwrap().owned.is_empty());
    assert_eq!(StateLedger::load(&project).unwrap(), initial_skills);
    assert_eq!(fs::read(&native).unwrap(), entry);
    assert!(ok(&["sync", "--mcp"]).contains("already in sync"));
    let listing = ok(&["list", "--mcp"]);
    let preset = "MCP preset [tools] tools: Enabled (1/1 members enabled)";
    assert!(listing.contains(preset));
    assert!(listing.contains("MCP server [example]"));
    assert!(!listing.contains("alpha"));
    assert_eq!(ok(&["preset", "list", "--mcp"]).trim(), preset);

    let registry_bytes = fs::read(&registry).unwrap();
    let saved_ownership = fs::read(&ownership).unwrap();
    let saved_manifest = fs::read(Manifest::path_in(&project)).unwrap();
    let blocked_registry = |reason: &str| {
        let rejected = run(&["--force", "sync", "--mcp"]);
        assert!(!rejected.status.success());
        assert!(String::from_utf8_lossy(&rejected.stderr).contains(reason));
        assert_eq!(fs::read(&native).unwrap(), entry);
        assert_eq!(fs::read(&ownership).unwrap(), saved_ownership);
        assert_eq!(
            fs::read(Manifest::path_in(&project)).unwrap(),
            saved_manifest
        );
    };
    fs::remove_file(&registry).unwrap();
    blocked_registry("required MCP registry is missing");
    std::os::unix::fs::symlink("absent-registry.toml", &registry).unwrap();
    blocked_registry("cannot read MCP registry");
    fs::remove_file(&registry).unwrap();
    fs::write(&registry, "invalid registry TOML").unwrap();
    blocked_registry("invalid MCP registry");
    let duplicate = format!(
        "{}\n[servers.example.connection]\ntransport = 'stdio'\ncommand = 'duplicate'\n",
        String::from_utf8_lossy(&registry_bytes)
    );
    fs::write(&registry, duplicate).unwrap();
    blocked_registry("invalid MCP registry");

    fs::write(&registry, &registry_bytes).unwrap();
    ok(&["agents", "disable", "codex"]);
    assert_eq!(fs::read(&native).unwrap(), entry);
    assert!(ok(&["sync", "--dry-run"]).contains("Remove MCP server 'example'"));
    ok(&["sync"]);
    assert!(native.exists());
    assert!(
        !fs::read_to_string(&native)
            .unwrap()
            .contains("fixture-command")
    );
    ok(&["agents", "enable", "codex"]);
    ok(&["sync"]);

    let link = project.join(".codex/skills/alpha");
    fs::remove_file(&link).unwrap();
    let changed_registry =
        String::from_utf8_lossy(&registry_bytes).replace("fixture-command", "new-command");
    fs::write(&registry, changed_registry).unwrap();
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

    let expected_mcp = McpState::load(&project, &[]).unwrap();
    fs::write(&registry, "invalid registry TOML").unwrap();
    assert!(ok(&["sync", "--skill", "--dry-run"]).contains("Create symlink: .codex/skills/alpha"));
    ok(&["sync", "--skill"]);
    assert!(link.is_symlink());
    assert_eq!(McpState::load(&project, &[]).unwrap(), expected_mcp);
    assert_eq!(fs::read(&native).unwrap(), b"invalid native TOML");
    let ignores = fs::read_to_string(project.join(".gitignore")).unwrap();
    assert!(ignores.contains("/.agent-env.lock"));
    assert!(!ignores.lines().any(|line| line == "/.codex/config.toml"));
    ok(&["disable", "--skill", "alpha"]);
    let ignores = fs::read_to_string(project.join(".gitignore")).unwrap();
    assert!(ignores.contains("/.agent-env.lock"));
}

#[test]
fn selection_matches_both_catalogs_and_accepts_explicit_scopes() {
    let tmp = TempDir::new().unwrap();
    let (home, cli_path, _) = setup_fixture_cli(tmp.path());
    let project = tmp.path().join("project");
    let settings = tmp.path().join("settings");
    let registry = settings.join("agent-env/mcp.toml");
    fs::create_dir(&project).unwrap();
    fs::create_dir_all(registry.parent().unwrap()).unwrap();
    fs::write(
        &registry,
        r#"
version = 1
[presets.Core]
members = ["alpha"]
[servers.alpha.connection]
transport = "stdio"
command = "fixture-alpha"
[servers.extra.connection]
transport = "stdio"
command = "fixture-extra"
"#,
    )
    .unwrap();
    let run = |args: &[&str]| {
        Command::new(bin())
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", &settings)
            .arg("--project")
            .arg(&project)
            .arg("--skills-manager-cli")
            .arg(&cli_path)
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
    let load = || Manifest::load(&project).unwrap();

    assert!(!run(&["enable", "alpha", "missing"]).status.success());
    assert!(!Manifest::path_in(&project).exists());
    ok(&["enable", "--mcp", "alpha"]);
    assert!(load().skills.is_empty());
    assert_eq!(load().mcps.enabled_keys().collect::<Vec<_>>(), ["alpha"]);
    ok(&["disable", "--mcp", "alpha"]);
    ok(&["enable", "--skill", "alpha"]);
    assert_eq!(load().skills.enabled_keys().collect::<Vec<_>>(), ["alpha"]);
    assert_eq!(load().mcps.disabled_keys().collect::<Vec<_>>(), ["alpha"]);

    ok(&["enable", "alpha", "beta", "extra"]);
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
    assert!(!project.join(".codex/config.toml").exists());

    fs::write(&local, "# Local edits\n").unwrap();
    let before = load();
    assert!(!run(&["disable", "alpha"]).status.success());
    assert_eq!(load(), before);
    ok(&["--force", "disable", "--skill", "alpha"]);
    assert_eq!(load().skills.enabled_keys().collect::<Vec<_>>(), ["beta"]);
    assert_eq!(
        load().mcps.enabled_keys().collect::<Vec<_>>(),
        ["alpha", "extra"]
    );
    ok(&["enable", "--skill", "alpha"]);
    ok(&["disable", "--mcp", "alpha"]);
    assert!(local.is_file());
    assert_eq!(load().mcps.disabled_keys().collect::<Vec<_>>(), ["alpha"]);
    ok(&["enable", "--mcp", "alpha"]);
    ok(&["disable", "alpha"]);
    assert!(!local.is_file());
    assert_eq!(load().mcps.disabled_keys().collect::<Vec<_>>(), ["alpha"]);

    ok(&["preset", "enable", "Core"]);
    assert_eq!(load().presets.enabled_keys().collect::<Vec<_>>(), ["Core"]);
    let report = ok(&["preset", "list"]);
    assert!(report.contains("Skill presets:") && report.contains("MCP preset [Core]"));
    assert!(!ok(&["preset", "list", "--skill"]).contains("MCP preset [Core]"));
    assert!(!ok(&["list", "--skill"]).contains("MCP server"));
    assert!(
        !run(&["preset", "--mcp", "list", "--skill"])
            .status
            .success()
    );
    ok(&["preset", "disable", "Core"]);
    assert!(load().presets.is_empty());

    fs::remove_file(&registry).unwrap();
    ok(&["disable", "extra"]);
    assert!(!load().mcps.has_enabled());
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn one_registry_drives_two_repositories_without_cross_project_changes() {
    let tmp = TempDir::new().unwrap();
    let (home, cli_path, _lib) = setup_fixture_cli(tmp.path());
    let one = tmp.path().join("one");
    let two = tmp.path().join("two");
    let settings = tmp.path().join("settings");
    let registry = settings.join("agent-env/mcp.toml");
    for path in [&one, &two, registry.parent().unwrap()] {
        fs::create_dir_all(path).unwrap();
    }
    let definitions = r#"
[servers.search]
name = "Original display name"
[servers.search.connection]
transport = "http"
url = "https://example.test/one"
bearer_token_env_var = "SHARED_TOKEN"
[servers.local.connection]
transport = "stdio"
command = "local-tool"
"#;
    let original = format!(
        "version = 1\n[presets.tools]\nmembers = ['search', 'local']\n[presets.uncertain]\nmembers = ['search']\n{definitions}"
    );
    fs::write(&registry, &original).unwrap();
    let run = |root: &Path, args: &[&str]| {
        let result = Command::new(bin())
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", &settings)
            .env("SHARED_TOKEN", "local-secret-never-persisted")
            .arg("--project")
            .arg(root)
            .arg("--skills-manager-cli")
            .arg(&cli_path)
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
    run(&one, &["preset", "enable", "--mcp", "tools", "uncertain"]);
    run(&two, &["enable", "--mcp", "search"]);
    let one_manifest = Manifest::load(&one).unwrap();
    assert_eq!(
        one_manifest.presets.enabled_keys().collect::<Vec<_>>(),
        ["tools", "uncertain"]
    );
    assert!(one_manifest.mcps.is_empty());
    let two_manifest = Manifest::load(&two).unwrap();
    assert!(two_manifest.presets.is_empty());
    assert_eq!(
        two_manifest.mcps.enabled_keys().collect::<Vec<_>>(),
        ["Original display name"]
    );
    let one_preview = run(&one, &["sync", "--mcp", "--dry-run"]);
    assert!(one_preview.contains("'local'") && one_preview.contains("'search'"));
    run(&one, &["sync"]);
    run(&two, &["sync", "--mcp"]);
    let one_native = one.join(".codex/config.toml");
    let two_native = two.join(".codex/config.toml");
    let second_bytes = fs::read(&two_native).unwrap();
    assert!(String::from_utf8_lossy(&second_bytes).contains("SHARED_TOKEN"));
    assert!(!String::from_utf8_lossy(&second_bytes).contains("local-secret-never-persisted"));
    assert_eq!(fs::read_to_string(&registry).unwrap(), original);

    let changed_definition = definitions
        .replace("example.test/one", "example.test/two")
        .replace("Original display name", "Updated display name");
    fs::write(
        &registry,
        format!("version = 1\n[presets.tools]\nmembers = ['search']\n{changed_definition}"),
    )
    .unwrap();
    let preview = run(&one, &["sync", "--dry-run"]);
    assert!(preview.contains("Update MCP server 'search'"));
    assert!(preview.contains("missing MCP preset 'uncertain'"));
    assert!(!preview.contains("Remove MCP server 'local'"));
    assert!(
        fs::read_to_string(&one_native)
            .unwrap()
            .contains("local-tool")
    );
    run(&one, &["preset", "disable", "--mcp", "uncertain"]);
    let preview = run(&one, &["sync", "--dry-run"]);
    assert!(preview.contains("Remove MCP server 'local'"));
    run(&one, &["sync"]);
    let changed_native = fs::read_to_string(&one_native).unwrap();
    assert!(changed_native.contains("example.test/two"));
    assert!(changed_native.contains("[mcp_servers.search]"));
    assert!(!changed_native.contains("local-tool"));
    assert_eq!(fs::read(&two_native).unwrap(), second_bytes);

    run(&one, &["disable", "--mcp", "local"]);
    fs::write(&registry, format!("version = 1\n{changed_definition}")).unwrap();
    assert!(run(&one, &["sync", "--mcp"]).contains("missing MCP preset 'tools'"));
    assert_eq!(fs::read_to_string(&one_native).unwrap(), changed_native);
    assert!(Manifest::load(&one).unwrap().mcps.is_disabled("local"));

    // Removing a definition keeps the verified deployment until explicit disable.
    fs::write(
        &registry,
        "version = 1\n[presets.tools]\nmembers = ['search']\n",
    )
    .unwrap();
    assert!(run(&one, &["sync", "--mcp"]).contains("missing MCP server 'search'"));
    assert_eq!(fs::read_to_string(&one_native).unwrap(), changed_native);
    run(&one, &["disable", "--mcp", "search"]);
    run(&one, &["sync", "--mcp"]);
    assert!(
        !fs::read_to_string(&one_native)
            .unwrap()
            .contains("example.test/two")
    );
    assert_eq!(fs::read(&two_native).unwrap(), second_bytes);

    let first_project = fs::read(&one_native).unwrap();
    let registry_bytes = fs::read(&registry).unwrap();
    run(&two, &["disable", "--mcp", "search"]);
    run(&two, &["sync", "--mcp"]);
    assert!(
        !fs::read_to_string(&two_native)
            .unwrap()
            .contains("example.test/one")
    );
    assert_eq!(fs::read(&one_native).unwrap(), first_project);
    assert_eq!(fs::read(&registry).unwrap(), registry_bytes);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn mcp_blocks_mixed_capabilities_and_shares_the_skill_project_lock() {
    use agent_env::fs_ops::ProjectLock;

    let tmp = TempDir::new().unwrap();
    let (home, cli_path, _lib) = setup_fixture_cli(tmp.path());
    let project = tmp.path().join("project");
    let settings = tmp.path().join("settings");
    let registry = settings.join("agent-env/mcp.toml");
    fs::create_dir(&project).unwrap();
    fs::create_dir_all(registry.parent().unwrap()).unwrap();
    let initial = r#"
version = 1
[presets.pair]
members = ["normal", "renamed"]
[servers.normal.connection]
transport = "http"
url = "https://example.test/mcp"
[servers.renamed.connection]
transport = "stdio"
command = "fixture-command"
env = { CHILD_TOKEN = "SOURCE_TOKEN" }
"#;
    fs::write(&registry, initial).unwrap();
    let run = |args: &[&str]| {
        Command::new(bin())
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", &settings)
            .arg("--project")
            .arg(&project)
            .arg("--skills-manager-cli")
            .arg(&cli_path)
            .args(args)
            .output()
            .unwrap()
    };
    let mut manifest = Manifest::default();
    manifest.presets.enable("pair");
    manifest.save(&project, &[]).unwrap();
    let files_before = fs::read_dir(&project).unwrap().count();
    let manifest_before = fs::read(project.join(".agent-env.toml")).unwrap();
    let mixed = run(&["sync", "--mcp", "--dry-run"]);
    assert!(!mixed.status.success());
    let preview = String::from_utf8_lossy(&mixed.stdout);
    assert!(preview.contains("Create MCP server 'normal'"));
    assert!(preview.contains("MCP server 'renamed' for codex"));
    assert!(preview.contains("renaming a forwarded stdio environment variable"));
    assert!(!preview.contains("SOURCE_TOKEN"));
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

    fs::write(&registry, initial.replace("CHILD_TOKEN", "SOURCE_TOKEN")).unwrap();
    let lock = match ProjectLock::try_acquire(&project, &[]).unwrap() {
        agent_env::fs_ops::LockOutcome::Acquired(lock) => lock,
        agent_env::fs_ops::LockOutcome::Blocked(b) => panic!("unexpected lock blocker: {b}"),
    };
    for args in [&["sync"][..], &["sync", "--mcp"][..]] {
        let blocked = run(args);
        assert!(!blocked.status.success());
        assert!(String::from_utf8_lossy(&blocked.stderr).contains("held by another"));
        assert!(!native.exists());
    }
    drop(lock);
    assert!(run(&["sync"]).status.success());
    assert!(native.exists());
    assert!(String::from_utf8_lossy(&run(&["sync", "--mcp"]).stdout).contains("already in sync"));
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn mcp_created_and_adopted_entries_preserve_tool_settings_and_confirm_manual_connection_edits() {
    let tmp = TempDir::new().unwrap();
    let (home, cli_path, _lib) = setup_fixture_cli(tmp.path());
    let settings = tmp.path().join("settings");
    let registry = settings.join("agent-env/mcp.toml");
    fs::create_dir_all(registry.parent().unwrap()).unwrap();
    let http = |url: &str| {
        fs::write(&registry, format!("version = 1\n[servers.search.connection]\ntransport = 'http'\nurl = '{url}'\nbearer_token_env_var = 'SEARCH_TOKEN'\n")).unwrap();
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
                .env("HOME", &home)
                .env("XDG_CONFIG_HOME", &settings)
                .arg("--project")
                .arg(&project)
                .arg("--skills-manager-cli")
                .arg(&cli_path)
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
        run(&["enable", "--mcp", "search"], true);
        assert!(
            run(&["sync", "--mcp", "--dry-run"], true)
                .contains(&format!("{first_action} MCP server 'search'"))
        );
        run(&["sync", "--mcp"], true);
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
        fs::write(&registry, "version = 1\n[servers.search.connection]\ntransport = 'stdio'\ncommand = 'new-stdio-tool'\n").unwrap();
        assert!(run(&["sync", "--mcp", "--dry-run"], false).contains("confirm MCP Update"));
        run(&["sync", "--mcp"], false);
        assert_eq!(fs::read_to_string(&native).unwrap(), with_header);
        run(&["--force", "sync", "--mcp"], true);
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

        run(&["disable", "--mcp", "search"], true);
        let removal_review = run(&["sync", "--mcp", "--dry-run"], false);
        assert!(removal_review.contains("also removes fields approval"));
        assert!(!removal_review.contains("local-tool-approval"));
        run(&["--force", "sync", "--mcp"], true);
        let final_config = fs::read_to_string(&native).unwrap();
        assert!(final_config.starts_with(unrelated));
        assert!(!final_config.contains("mcp_servers.search"));
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn canonical_agents_stage_mcp_removal_and_respect_global_eligibility() {
    let tmp = TempDir::new().unwrap();
    let (home, cli, _library) = setup_fixture_cli(tmp.path());
    let project = tmp.path().join("project");
    let settings = tmp.path().join("settings");
    let registry = settings.join("agent-env/mcp.toml");
    fs::create_dir(&project).unwrap();
    fs::create_dir_all(registry.parent().unwrap()).unwrap();
    fs::write(&registry, "version = 1\n[servers.alpha]\nname = 'alpha'\n[servers.alpha.connection]\ntransport = 'stdio'\ncommand = 'fixture'\n[presets.core]\nname = 'Core'\nmembers = ['alpha']\n").unwrap();
    let canonical = fs::read_to_string(&cli).unwrap().replace(
        r#""project_relative_skills_dir":".codex/skills""#,
        r#""project_relative_skills_dir":".agents/skills""#,
    );
    fs::write(&cli, &canonical).unwrap();
    let run = |args: &[&str], expected| {
        let output = Command::new(bin())
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", &settings)
            .arg("--project")
            .arg(&project)
            .arg("--skills-manager-cli")
            .arg(&cli)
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
    run(&["enable", "alpha"], true);
    run(&["preset", "enable", "--mcp", "core"], true);
    run(&["sync"], true);
    let copy = project.join(".agents/skills/alpha/SKILL.md");
    let native = project.join(".codex/config.toml");
    let snapshot = fs::read(&native).unwrap();
    assert!(copy.is_file());
    assert!(
        run(&["agents", "list"], true)
            .contains("MCP targeting only; canonical skills stay available")
    );
    let list = run(&["list"], true);
    for label in [
        "Skills:",
        "Skill presets:",
        "MCP server [alpha] alpha",
        "MCP preset [core] Core",
    ] {
        assert!(list.contains(label), "missing {label:?} in {list}");
    }
    assert!(list.contains("MCP server 'alpha' for codex at .codex/config.toml: In sync"));

    run(&["agents", "disable", "codex"], true);
    assert_eq!(fs::read(&native).unwrap(), snapshot);
    run(&["sync"], true);
    assert!(copy.is_file());
    assert!(
        !fs::read_to_string(&native)
            .unwrap()
            .contains("mcp_servers.alpha")
    );
    run(&["agents", "enable", "codex"], true);
    run(&["sync"], true);
    assert!(
        fs::read_to_string(&native)
            .unwrap()
            .contains("mcp_servers.alpha")
    );

    fs::write(
        &cli,
        canonical.replacen(r#""enabled":true"#, r#""enabled":false"#, 1),
    )
    .unwrap();
    assert!(run(&["agents", "enable", "codex"], false).contains("disabled globally"));
    run(&["sync", "--mcp"], true);
    assert!(copy.is_file());
    assert!(
        !fs::read_to_string(&native)
            .unwrap()
            .contains("mcp_servers.alpha")
    );
    assert_eq!(
        Manifest::load(&project)
            .unwrap()
            .presets
            .enabled_keys()
            .collect::<Vec<_>>(),
        ["Core"]
    );
}

#[cfg(target_os = "linux")]
#[test]
fn antigravity_cli_respects_installation_mapping_and_ownership() {
    use agent_env::fs_ops::ProjectLock;
    use agent_env::mcp::adapters::NativeConfig;
    use agent_env::mcp::journal::State;
    use agent_env::mcp::paths::Target;

    let tmp = TempDir::new().unwrap();
    let (home, cli, _library) = setup_fixture_cli(tmp.path());
    let project = tmp.path().join("project");
    let settings = tmp.path().join("settings");
    let registry = settings.join("agent-env/mcp.toml");
    fs::create_dir_all(project.join(".agents")).unwrap();
    fs::create_dir_all(registry.parent().unwrap()).unwrap();
    let definition =
        "version = 1\n[servers.example.connection]\ntransport = 'stdio'\ncommand = 'fixture'\n";
    fs::write(&registry, definition).unwrap();
    let path = tmp.path().join("bin");
    fs::create_dir(&path).unwrap();
    let cat = ["/bin/cat", "/usr/bin/cat"]
        .into_iter()
        .find(|candidate| Path::new(candidate).is_file())
        .expect("fixture requires the system cat executable");
    std::os::unix::fs::symlink(cat, path.join("cat")).unwrap();
    let fixture_cli = fs::read_to_string(&cli).unwrap().replace(
        r#""project_relative_skills_dir":".trae/skills"}]"#,
        r#""project_relative_skills_dir":".trae/skills"},{"key":"claude_code","display_name":"Claude Code","installed":true,"enabled":true,"project_relative_skills_dir":".claude/skills"},{"key":"antigravity","display_name":"Antigravity","installed":true,"enabled":true,"project_relative_skills_dir":".agents/skills"}]"#,
    );
    fs::write(&cli, &fixture_cli).unwrap();

    let antigravity_native = project.join(Target::Antigravity.relative_path());
    let user_config = br#"{"extra":true,"mcpServers":{"example":{"command":"fixture"},"user":{"command":"unmanaged"}}}"#;
    fs::write(&antigravity_native, user_config).unwrap();
    let claude_native = project.join(Target::ClaudeCode.relative_path());
    let claude_user_config = br#"{"mcpServers":{"user":{"command":"local-claude-tool"}}}"#;
    fs::write(&claude_native, claude_user_config).unwrap();
    let codex_native = project.join(Target::Codex.relative_path());
    fs::create_dir(codex_native.parent().unwrap()).unwrap();
    let codex_user_config = b"# User settings stay in place\nmodel = 'local-choice'\n";
    fs::write(&codex_native, codex_user_config).unwrap();
    // Seed local ownership to exercise cleanup of a deployment from another installation.
    let owned = NativeConfig::parse(Target::Antigravity, Some(user_config))
        .unwrap()
        .entries()
        .unwrap()["example"]
        .connection_fingerprint(Target::Antigravity)
        .unwrap();
    let mut state = State::default();
    state
        .owned
        .entry(Target::Antigravity)
        .or_default()
        .insert("example".into(), owned);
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
    let mut manifest = Manifest::default();
    manifest.mcps.enable("example");
    manifest.save(&project, &[]).unwrap();

    let run = |args: &[&str], expected| {
        let result = Command::new(bin())
            .env("HOME", &home)
            .env("PATH", &path)
            .env("XDG_CONFIG_HOME", &settings)
            .arg("--project")
            .arg(&project)
            .arg("--skills-manager-cli")
            .arg(&cli)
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
    // An installed desktop catalog entry alone must never make the CLI eligible.
    let ide_only = run(&["sync", "--mcp", "--dry-run"], true);
    assert!(ide_only.contains("Remove MCP server 'example' for antigravity"));
    // Model a CLI-only install which Skills Manager does not mark installed.
    fs::write(
        &cli,
        fixture_cli.replace(
            r#""display_name":"Antigravity","installed":true"#,
            r#""display_name":"Antigravity","installed":false"#,
        ),
    )
    .unwrap();
    let agy = path.join("agy");
    fs::write(&agy, "#!/bin/sh\n: > \"$0.launched\"\nexit 1\n").unwrap();
    assert!(
        run(&["sync", "--mcp", "--dry-run"], true)
            .contains("Remove MCP server 'example' for antigravity")
    );
    fs::set_permissions(&agy, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(run(&["agents", "list"], true).contains("Antigravity"));
    for (unsupported, reason) in [
        (format!("{definition}env = {{ TOKEN = 'TOKEN' }}\n"), "stdio environment references"),
        ("version = 1\n[servers.example.connection]\ntransport = 'http'\nurl = 'https://example.test/mcp'\nbearer_token_env_var = 'TOKEN'\n".into(), "HTTP credential references"),
    ] {
        fs::write(&registry, unsupported).unwrap();
        let blocked = run(&["--force", "sync"], false);
        assert!(
            blocked.contains("MCP server 'example' for antigravity at '.agents/mcp_config.json'")
        );
        assert!(blocked.contains(reason));
        assert_eq!(fs::read(&codex_native).unwrap(), codex_user_config);
        assert_eq!(fs::read(&claude_native).unwrap(), claude_user_config);
    }
    fs::write(&registry, definition).unwrap();
    run(&["sync"], true);
    assert_eq!(fs::read(&antigravity_native).unwrap(), user_config);

    run(&["agents", "disable", "antigravity"], true);
    assert_eq!(fs::read(&antigravity_native).unwrap(), user_config);
    let preview = run(&["sync", "--dry-run"], true);
    assert!(preview.contains("Remove MCP server 'example' for antigravity"));
    run(&["sync"], true);
    let antigravity_after: serde_json::Value =
        serde_json::from_slice(&fs::read(&antigravity_native).unwrap()).unwrap();
    assert_eq!(
        antigravity_after,
        serde_json::json!({"extra": true, "mcpServers": {"user": {"command": "unmanaged"}}})
    );
    assert!(run(&["sync"], true).contains("no changes"));
    let codex = fs::read(project.join(Target::Codex.relative_path())).unwrap();
    let claude = fs::read(project.join(Target::ClaudeCode.relative_path())).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&claude).unwrap()["mcpServers"]["user"],
        serde_json::json!({"command": "local-claude-tool"})
    );
    run(&["agents", "enable", "antigravity"], true);
    run(&["sync"], true);
    let restored = NativeConfig::parse(
        Target::Antigravity,
        Some(&fs::read(&antigravity_native).unwrap()),
    )
    .unwrap()
    .entries()
    .unwrap();
    assert!(restored.contains_key("example") && restored.contains_key("user"));
    assert!(!path.join("agy.launched").exists());
    assert_eq!(
        fs::read(project.join(Target::Codex.relative_path())).unwrap(),
        codex
    );
    assert_eq!(
        fs::read(project.join(Target::ClaudeCode.relative_path())).unwrap(),
        claude
    );

    run(&["disable", "--mcp", "example"], true);
    run(&["sync"], true);
    assert!(
        fs::read(&codex_native)
            .unwrap()
            .starts_with(codex_user_config)
    );
    for (target, path) in [
        (Target::Codex, &codex_native),
        (Target::ClaudeCode, &claude_native),
        (Target::Antigravity, &antigravity_native),
    ] {
        let bytes = fs::read(path).unwrap();
        let entries = NativeConfig::parse(target, Some(&bytes))
            .unwrap()
            .entries()
            .unwrap();
        assert!(!entries.contains_key("example"));
        if target != Target::Codex {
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

    let registry_toml = format!(
        r#"version = 1

[servers.good]
name = "Good Server"
[servers.good.connection]
transport = "stdio"
command = "{}"

[servers.broken]
name = "Broken Server"
[servers.broken.connection]
transport = "stdio"
command = "true"
[servers.broken.connection.env]
API_KEY = "AGENT_ENV_CLI_CHECK_MISSING_ENV_999"
"#,
        mock_script.display()
    );
    fs::write(config_dir.join("mcp.toml"), registry_toml).unwrap();
    fs::write(
        proj.join(".agent-env.toml"),
        "version = 1\n[mcps]\ngood = true\n",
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

    // Default checks project's enabled MCP servers (does not require Skills Manager)
    let ok = run(&["check"]);
    assert!(
        ok.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&ok.stdout),
        String::from_utf8_lossy(&ok.stderr)
    );
    let ok_out = String::from_utf8_lossy(&ok.stdout);
    assert!(ok_out.contains("OK   [good] Good Server"), "{ok_out}");
    assert!(ok_out.contains("cli-mock 2.0.0"), "{ok_out}");
    assert!(ok_out.contains("1 tool"), "{ok_out}");

    // Explicit ID check
    let explicit = run(&["check", "good", "--timeout", "5"]);
    assert!(explicit.status.success());

    // --all includes broken server and exits nonzero
    let all = run(&["check", "--all"]);
    assert!(!all.status.success());
    let all_out = String::from_utf8_lossy(&all.stdout);
    assert!(all_out.contains("OK   [good] Good Server"), "{all_out}");
    assert!(all_out.contains("FAIL [broken] Broken Server"), "{all_out}");
    assert!(
        all_out.contains("AGENT_ENV_CLI_CHECK_MISSING_ENV_999"),
        "{all_out}"
    );

    // Unknown server ID exits nonzero
    let unknown = run(&["check", "nope"]);
    assert!(!unknown.status.success());
    assert!(
        String::from_utf8_lossy(&unknown.stdout).contains("FAIL [nope]"),
        "{}",
        String::from_utf8_lossy(&unknown.stdout)
    );
}
