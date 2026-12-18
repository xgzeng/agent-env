use agent_env::ResourceKind;
use agent_env::project::manifest::Manifest;
use agent_env::project::{ApplyOutcome, Project, Request, exec::FaultHook};
use agent_env::registry::{self, Registry};
use agent_env::skill::Skill;

// Keep MCP targets independent of executables on the test host.
fn with_codex(request: Request) -> Request {
    Request::batch([
        Request::enable_agents(["codex"]),
        Request::disable_agents(["claude_code", "antigravity"]),
        request,
    ])
}

fn initialize(project: &mut Project, request: Request) {
    let ApplyOutcome::Confirm(prompt) = project.apply(request).unwrap() else {
        panic!("expected initialization confirmation");
    };
    assert!(prompt.creates_manifest());
    assert_eq!(prompt.blockers.len(), 1);
    assert!(!Manifest::path_in(project.root()).exists());
    assert!(matches!(
        project.confirm(prompt).unwrap(),
        ApplyOutcome::Applied
    ));
}

fn fixture_skill(name: &str, path: &std::path::Path) -> Skill {
    Skill {
        name: name.to_owned(),
        path: path.to_owned(),
        description: None,
        tags: vec![],
        source_type: None,
        source_ref: None,
    }
}

fn fixture_registry(skills: impl IntoIterator<Item = Skill>) -> Registry {
    Registry {
        skills: Registry::index_skills(skills),
        ..Registry::default()
    }
}

fn reload_fixture(project: &mut Project) -> Result<(), String> {
    project.refresh()
}

fn acquire_lock(root: &std::path::Path) -> agent_env::fs_ops::ProjectLock {
    match agent_env::fs_ops::ProjectLock::try_acquire(root, &[]).unwrap() {
        agent_env::fs_ops::LockOutcome::Acquired(lock) => lock,
        agent_env::fs_ops::LockOutcome::Blocked(blocker) => {
            panic!("unexpected lock blocker: {blocker}")
        }
    }
}

fn save_registry(
    snapshot: &agent_env::registry::editor::Snapshot,
    edit: agent_env::registry::editor::Edit<'_>,
) -> (agent_env::registry::editor::Snapshot, Option<String>) {
    match snapshot.save(edit).unwrap() {
        agent_env::registry::editor::SaveOutcome::Saved { snapshot, created } => {
            (snapshot, created)
        }
        agent_env::registry::editor::SaveOutcome::Stale => panic!("unexpected stale save"),
        agent_env::registry::editor::SaveOutcome::Rejected(msg) => {
            panic!("unexpected rejected save: {msg}")
        }
    }
}

fn write_presets(reg_dir: &std::path::Path, toml: &str) {
    std::fs::create_dir_all(reg_dir).unwrap();
    std::fs::write(registry::presets_path(reg_dir), toml).unwrap();
}

fn write_server(reg_dir: &std::path::Path, name: &str, toml: &str) {
    std::fs::create_dir_all(registry::mcps_dir(reg_dir)).unwrap();
    std::fs::write(registry::server_path(reg_dir, name), toml).unwrap();
}

#[test]
fn unified_preset_toggles_skills_and_mcps_together_and_preflights_both() {
    use std::fs;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    let source = temp.path().join("fixture-skill");
    let registry = temp.path().join("agent-env");
    fs::create_dir_all(root.join(".codex")).unwrap();
    fs::create_dir(&source).unwrap();
    fs::write(source.join("SKILL.md"), "Fixture").unwrap();
    let presets_toml =
        "version = 1\n[presets.Research]\nskills = [\"fixture-skill\"]\nmcps = [\"lookup\"]\n";
    write_presets(&registry, presets_toml);
    write_server(
        &registry,
        "lookup",
        "version = 1\ntransport = \"stdio\"\ncommand = \"lookup\"\n",
    );
    let catalog = fixture_registry([fixture_skill("fixture-skill", &source)]);
    let native = root.join(".codex/config.toml");
    fs::write(&native, "[mcp_servers.lookup]\ncommand = 'unmanaged'\n").unwrap();
    let mut project = Project::with_registry(&root, catalog, registry.clone()).unwrap();
    let intent = |p: &Project, enabled| {
        let request = p.item_request(ResourceKind::Preset, "Research".into(), enabled);
        if enabled {
            with_codex(request)
        } else {
            request
        }
    };

    assert!(project.apply(intent(&project, true)).is_err());
    assert!(!Manifest::path_in(&root).exists());
    assert!(!root.join(".agents/skills/fixture-skill").exists());

    fs::remove_file(&native).unwrap();
    reload_fixture(&mut project).unwrap();

    let request = intent(&project, true);
    initialize(&mut project, request);
    let selected = Manifest::load(&root).unwrap().unwrap();
    assert_eq!(
        selected
            .presets
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["Research"]
    );
    assert!(root.join(".agents/skills/fixture-skill/SKILL.md").is_file());
    assert!(
        fs::read_to_string(&native)
            .unwrap()
            .contains("mcp_servers.lookup")
    );

    write_presets(&registry, &presets_toml.replace("Research", "Renamed"));
    reload_fixture(&mut project).unwrap();
    let rows = project.items();
    let missing = &rows[&ResourceKind::Preset]["Research"];
    assert!(!missing.defined);
    let saved = missing.preset.as_ref().unwrap();
    assert_eq!(saved.skills, selected.presets["Research"].skills);
    assert_eq!(saved.mcps, selected.presets["Research"].mcps);
    assert_eq!(saved.member_counts(&rows), (2, 2));
    // Disabling the missing preset still removes exactly the reviewed deployments.
    assert!(matches!(
        project.apply(intent(&project, false)).unwrap(),
        ApplyOutcome::Applied
    ));
    let disabled = Manifest::load(&root).unwrap().unwrap();
    assert!(disabled.presets.is_empty());
    assert!(!root.join(".agents/skills/fixture-skill").exists());
    assert!(
        !fs::read_to_string(&native)
            .unwrap_or_default()
            .contains("mcp_servers.lookup")
    );
}

#[test]
fn preset_repair_accepts_membership_changes_and_keeps_overrides() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    std::fs::create_dir(&root).unwrap();
    let registry = temp.path().join("registry");
    write_presets(
        &registry,
        "version = 1\n[presets.Core]\nmcps = ['old', 'shared']",
    );
    for id in ["old", "new", "shared"] {
        write_server(
            &registry,
            id,
            "version = 1\ntransport = 'stdio'\ncommand = 'test'",
        );
    }
    let mut project = Project::with_registry(&root, Registry::default(), registry.clone()).unwrap();
    initialize(&mut project, with_codex(Request::enable_presets(["Core"])));
    project.apply(Request::disable_mcps(["shared"])).unwrap();
    let before = Manifest::load(&root).unwrap().unwrap();
    write_presets(
        &registry,
        "version = 1\n[presets.Core]\nmcps = ['new', 'shared']",
    );
    reload_fixture(&mut project).unwrap();
    let rows = project.items();
    let preset = &rows[&ResourceKind::Preset]["Core"];
    assert!(preset.can_sync() && preset.repair);
    let data = preset.preset.as_ref().unwrap();
    assert!(data.added.mcps.contains("new"));
    assert!(data.removed.mcps.contains("old"));
    assert!(!rows[&ResourceKind::McpServer]["new"].selection.enabled);
    assert!(rows[&ResourceKind::McpServer]["old"].selection.enabled);
    assert_eq!(Manifest::load(&root).unwrap().unwrap(), before);

    let request = project.repair_item_request(ResourceKind::Preset, "Core".into());
    assert!(matches!(
        project.apply(request).unwrap(),
        ApplyOutcome::Applied
    ));
    let after = Manifest::load(&root).unwrap().unwrap();
    assert_eq!(
        after.presets["Core"].mcps,
        ["new".into(), "shared".into()].into()
    );
    assert_eq!(after.mcps, before.mcps);
    let rows = project.items();
    assert!(!rows[&ResourceKind::Preset]["Core"].repair);
    assert!(rows[&ResourceKind::McpServer]["new"].selection.enabled);
    assert!(!rows[&ResourceKind::McpServer]["old"].selection.enabled);
    assert!(!rows[&ResourceKind::McpServer]["shared"].selection.enabled);
}

#[test]
fn refresh_reloads_current_state_and_revalidates_confirmations() {
    use agent_env_cli::tui::app::AppState;
    use std::fs;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    let source = temp.path().join("source");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&source).unwrap();
    fs::write(source.join("SKILL.md"), "initial").unwrap();
    let catalog = fixture_registry([fixture_skill("sample", &source)]);
    let registry = temp.path().join("agent-env");
    let definition = "version = 1\ntransport = 'stdio'\ncommand = 'noop'\n";
    write_server(&registry, "lookup", definition);
    let mut desktop = Project::with_registry(&root, catalog.clone(), registry.clone()).unwrap();
    let mut terminal = AppState::new_with_protected(&root, catalog.clone(), None, vec![]).unwrap();
    terminal.set_mcp_registry_path(registry.clone());
    assert_eq!(desktop.items(), terminal.items);
    let enable_server = Request::enable_mcps(["lookup"]);

    for (malformed, contents) in [
        (true, "credential=PRIVATE_TEST_VALUE"),
        (false, "version = 1\n"),
    ] {
        if malformed {
            write_server(&registry, "lookup", contents);
        } else {
            fs::remove_file(registry::server_path(&registry, "lookup")).unwrap();
            write_presets(&registry, contents);
        }
        reload_fixture(&mut desktop).unwrap();
        terminal.refresh_local().unwrap();
        assert_eq!(desktop.items(), terminal.items);

        if malformed {
            assert!(terminal.toast.is_some());
        }
        let error = desktop.apply(enable_server.clone()).unwrap_err();
        assert!(!error.contains("PRIVATE_TEST_VALUE"));
        assert!(!Manifest::path_in(&root).exists());
    }
    write_server(&registry, "lookup", definition);
    reload_fixture(&mut desktop).unwrap();
    terminal.refresh_local().unwrap();
    assert!(desktop.status().hard_blockers.is_empty());

    let enable = Request::enable_agents(["unknown-agent"]);
    assert!(desktop.apply(enable).unwrap_err().contains("unknown-agent"));
    desktop.refresh_with_registry(catalog).unwrap();
    assert!(
        !desktop.items()[&ResourceKind::Skill]["sample"]
            .selection
            .enabled
    );
    initialize(&mut desktop, Request::enable_skills(["sample"]));

    let deployed = root.join(".agents/skills/sample/SKILL.md");
    assert_eq!(fs::read_to_string(&deployed).unwrap(), "initial");
    fs::write(source.join("SKILL.md"), "updated").unwrap();
    reload_fixture(&mut desktop).unwrap();
    let update = Request::update_skills(["sample"]);

    fs::write(Manifest::path_in(&root), "malformed = [").unwrap();
    let rows = desktop.items();
    assert!(reload_fixture(&mut desktop).is_err());
    assert_eq!(desktop.items(), rows);
    desktop.manifest().save(&root, &[]).unwrap();
    reload_fixture(&mut desktop).unwrap();
    desktop
        .apply_with_hook(update.clone(), &mut FaultHook::None, |_| {
            Err("fixture reload failed".into())
        })
        .unwrap_err();
    assert_eq!(fs::read_to_string(&deployed).unwrap(), "updated");
    assert!(desktop.reload_required());
    assert!(desktop.apply(Request::sync()).is_err());

    reload_fixture(&mut desktop).unwrap();
    assert!(!desktop.reload_required());
    fs::write(&deployed, "personal edits").unwrap();
    reload_fixture(&mut desktop).unwrap();
    let before = desktop.items();
    let ApplyOutcome::Confirm(cancelled) = desktop.apply(update.clone()).unwrap() else {
        panic!("expected edit loss confirmation")
    };
    drop(cancelled);
    assert_eq!(desktop.items(), before);
    assert_eq!(fs::read_to_string(&deployed).unwrap(), "personal edits");
    let ApplyOutcome::Confirm(first) = desktop.apply(update).unwrap() else {
        panic!("expected edit loss confirmation")
    };
    fs::write(&deployed, "second local edit").unwrap();
    let ApplyOutcome::Confirm(second) = desktop.confirm(first).unwrap() else {
        panic!("expected changed fingerprint")
    };
    assert_eq!(fs::read_to_string(&deployed).unwrap(), "second local edit");
    assert!(matches!(
        desktop.confirm(second).unwrap(),
        ApplyOutcome::Applied
    ));
    assert_eq!(fs::read_to_string(&deployed).unwrap(), "updated");
}

#[test]
fn partial_and_stale_actions_reload_and_require_an_explicit_retry() {
    use agent_env::project::StateLedger;
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    let source = dir.path().join("library");
    fs::create_dir(&root).unwrap();
    for id in ["first", "last"] {
        let path = source.join(id);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("SKILL.md"), "one").unwrap();
    }
    let catalog = fixture_registry([
        fixture_skill("first", &source.join("first")),
        fixture_skill("last", &source.join("last")),
    ]);
    let mut p = Project::with_registry(&root, catalog, dir.path().join("registry")).unwrap();
    let request = p.item_request(ResourceKind::Skill, "last".into(), true);
    initialize(&mut p, request);

    let manifest = Manifest::path_in(&root);
    let original = fs::read(&manifest).unwrap();
    let deployed = |id: &str| root.join(".agents/skills").join(id).join("SKILL.md");
    fs::write(source.join("last/SKILL.md"), "two").unwrap();
    reload_fixture(&mut p).unwrap();
    let change = Request::batch([
        Request::enable_skills(["first"]),
        Request::update_skills(["last"]),
    ]);

    let error = p
        .apply_with_hook(
            change.clone(),
            &mut FaultHook::FailManifestWrite,
            reload_fixture,
        )
        .unwrap_err();
    assert!(error.contains("FailManifestWrite"));
    assert_eq!(fs::read(&manifest).unwrap(), original);
    assert!(!deployed("first").exists());
    fs::write(&manifest, [original.as_slice(), b"\n# external\n"].concat()).unwrap();
    let mut ledger = StateLedger::load(&root).unwrap();
    ledger.deployed.get_mut("last").unwrap().deployed_at = "2026-01-01T00:00:00Z".into();
    ledger.save(&acquire_lock(&root), &[]).unwrap();
    assert!(!deployed("first").exists());
    let partial = p
        .apply_with_hook(change, &mut FaultHook::FailAfterNthSkill(1), reload_fixture)
        .unwrap_err();
    assert!(
        partial.contains("FailAfterNthSkill")
            && partial.contains("first")
            && partial.contains("last")
    );
    assert_eq!(fs::read_to_string(deployed("first")).unwrap(), "one");
    assert!(p.items()[&ResourceKind::Skill]["first"].selection.enabled);
    p.apply(Request::sync()).unwrap();
    assert_eq!(fs::read_to_string(deployed("last")).unwrap(), "one");
    p.apply(Request::update_skills(["last"])).unwrap();

    assert_eq!(fs::read_to_string(deployed("last")).unwrap(), "two");

    for id in ["first", "last"] {
        fs::write(source.join(id).join("SKILL.md"), "three").unwrap();
    }
    reload_fixture(&mut p).unwrap();
    let sync = Request::sync_update();
    let manifest_before = fs::read(&manifest).unwrap();
    assert!(
        p.apply_with_hook(
            sync.clone(),
            &mut FaultHook::FailAfterNthSkill(1),
            reload_fixture
        )
        .is_err()
    );
    assert_eq!(fs::read(&manifest).unwrap(), manifest_before);
    assert_eq!(fs::read_to_string(deployed("first")).unwrap(), "three");
    assert_eq!(fs::read_to_string(deployed("last")).unwrap(), "two");
    p.apply(sync).unwrap();

    assert_eq!(fs::read_to_string(deployed("last")).unwrap(), "three");
    p.apply(Request::set_gitignore(false)).unwrap();

    assert!(!p.plan(&Request::sync()).unwrap().has_changes());
    let mut external = fs::read(&manifest).unwrap();
    external.extend_from_slice(b"# edited after Sync\n");
    fs::write(&manifest, &external).unwrap();
    p.apply(Request::sync()).unwrap();
    assert_eq!(fs::read(&manifest).unwrap(), external);
}

#[test]
fn focused_skill_edit_repairs_links_and_preserves_deferred_native_edits() {
    use agent_env::project::mcp::journal::{Fingerprint, State};
    use agent_env_cli::tui::app::AppState;
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    let source = tmp.path().join("source");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&source).unwrap();
    fs::write(source.join("SKILL.md"), "fixture").unwrap();
    let catalog = fixture_registry([
        fixture_skill("sample", &source),
        fixture_skill("new", &source),
    ]);
    let registry = tmp.path().join("agent-env");
    write_presets(&registry, "invalid = [");
    let mut desktop = Project::with_registry(&root, catalog.clone(), registry.clone()).unwrap();
    assert!(!desktop.status().warnings.is_empty());
    initialize(
        &mut desktop,
        Request::batch([
            Request::enable_agents(["claude_code", "codex"]),
            Request::enable_skills(["sample"]),
        ]),
    );

    let mut manifest = Manifest::load(&root).unwrap().unwrap();
    manifest.mcps.enable("retired");
    manifest.save(&root, &[]).unwrap();
    let mut journal = State::default();
    journal.owned.entry("codex".into()).or_default().insert(
        "retired".into(),
        agent_env::project::mcp::journal::OwnedEntry {
            deployed: Some(Fingerprint::from_bytes(b"seed")),
            pending: None,
        },
    );
    journal.save(&acquire_lock(&root), &[]).unwrap();
    fs::create_dir_all(root.join(".codex")).unwrap();
    let native = root.join(".codex/config.toml");
    fs::write(&native, "[mcp_servers.retired]\ncommand='old'").unwrap();
    let mut desktop = Project::with_registry(&root, catalog.clone(), registry.clone()).unwrap();
    assert!(desktop.apply(Request::enable_skills(["new"])).is_err());
    assert!(
        !desktop.items()[&ResourceKind::Skill]["new"]
            .selection
            .enabled
    );

    write_presets(&registry, "version = 1\n");
    write_server(
        &registry,
        "retired",
        "version = 1\ntransport = 'stdio'\ncommand = 'desired'\n",
    );
    reload_fixture(&mut desktop).unwrap();
    let mut terminal = AppState::new_with_protected(&root, catalog, None, vec![]).unwrap();
    terminal.set_mcp_registry_path(registry);
    let before = |project: &Project| {
        project.status().mcp.as_ref().unwrap().files[0].actions[0]
            .write
            .before
    };
    let observed = before(&desktop);
    let link = root.join(".claude/skills/sample");
    fs::remove_file(&link).unwrap();
    fs::write(&native, "[mcp_servers.retired]\ncommand='changed'").unwrap();
    assert_eq!(desktop.items(), terminal.items);
    let edit = Request::enable_skills(["new"]);
    assert!(!desktop.items()[&ResourceKind::Skill]["sample"].repair);

    assert_eq!(before(&desktop), observed);
    // The edited server needs approval, but is outside the focused skill edit.
    // Its new fingerprint alone must not prevent the independent skill repair.
    assert!(matches!(
        desktop.apply(edit).unwrap(),
        ApplyOutcome::Applied
    ));
    assert!(
        desktop
            .status()
            .warnings
            .iter()
            .any(|w| w.contains("retired"))
    );
    terminal.refresh_local().unwrap();
    assert_eq!(desktop.items(), terminal.items);
    assert!(!desktop.items()[&ResourceKind::Skill]["sample"].repair);
    assert!(
        desktop.items()[&ResourceKind::Skill]["new"]
            .selection
            .enabled
    );
    assert_ne!(before(&desktop), observed);
    assert!(
        Manifest::load(&root)
            .unwrap()
            .unwrap()
            .skills
            .is_enabled("new")
    );
    assert!(link.is_symlink() && root.join(".agents/skills/new").is_dir());
    assert_eq!(
        fs::read_to_string(native).unwrap(),
        "[mcp_servers.retired]\ncommand='changed'"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn native_mcp_collision_and_revised_edit_loss_require_a_fresh_action() {
    use agent_env::project::mcp::plan::DeploymentStatus;
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    let native = root.join(".codex/config.toml");
    fs::create_dir_all(native.parent().unwrap()).unwrap();
    let registry = tmp.path().join("agent-env");
    write_server(
        &registry,
        "tool",
        "version = 1\ntransport = 'stdio'\ncommand = 'fixture'\n",
    );
    let catalog = fixture_registry([]);
    let write_native = |command: &str| {
        fs::write(
            &native,
            format!("model = 'fixture-model'\n[mcp_servers.tool]\ncommand='{command}'\n"),
        )
        .unwrap();
    };
    write_native("unmanaged");
    let mut project = Project::with_registry(&root, catalog, registry).unwrap();
    let enable = with_codex(project.item_request(ResourceKind::McpServer, "tool".into(), true));
    let plan = project.plan(&enable).unwrap();
    let deployment = &plan.mcp.as_ref().unwrap().files[0].statuses;
    assert_eq!(deployment["tool"], DeploymentStatus::UnmanagedConflict);
    let message = project.apply(enable.clone()).unwrap_err();
    assert!(
        message.contains("unmanaged entry does not match"),
        "{message}"
    );
    assert!(!Manifest::path_in(&root).exists());
    assert!(!root.join(".agent-env.lock").exists());

    write_native("fixture");
    reload_fixture(&mut project).unwrap();
    initialize(&mut project, enable);

    write_native("local-edit");
    reload_fixture(&mut project).unwrap();
    let sync = Request::sync();
    let ApplyOutcome::Confirm(confirmation) = project.apply(sync.clone()).unwrap() else {
        panic!("restoring an edited native command should request approval");
    };
    write_native("second-local-edit");
    let ApplyOutcome::Confirm(confirmation) = project.confirm(confirmation).unwrap() else {
        panic!("a changed connection requires a fresh review");
    };
    assert!(
        fs::read_to_string(&native)
            .unwrap()
            .contains("second-local-edit")
    );
    write_native("fixture");
    let original = fs::read(&native).unwrap();
    let message = project.confirm(confirmation).unwrap_err();
    assert!(message.contains("retry the action"), "{message}");

    assert_eq!(fs::read(&native).unwrap(), original);
    assert!(matches!(
        project.apply(sync.clone()).unwrap(),
        ApplyOutcome::Applied
    ));

    // Unrelated configuration changes do not invalidate the reviewed entry.
    write_native("third-local-edit");
    reload_fixture(&mut project).unwrap();
    let ApplyOutcome::Confirm(confirmation) = project.apply(sync).unwrap() else {
        panic!("expected a review of the manual connection edit");
    };
    let latest = fs::read_to_string(&native)
        .unwrap()
        .replace("fixture-model", "new-model");
    fs::write(&native, latest).unwrap();
    assert!(matches!(
        project.confirm(confirmation).unwrap(),
        ApplyOutcome::Applied
    ));
    let saved = fs::read_to_string(&native).unwrap();
    assert!(saved.contains("new-model") && !saved.contains("third-local-edit"));
}

#[test]
fn project_edits_apply_immediately_through_the_shared_engine() {
    let dir = tempfile::tempdir().unwrap();
    let registry = dir.path().join("agent-env");
    write_server(
        &registry,
        "lookup",
        "version = 1\ntransport = \"stdio\"\ncommand = \"lookup\"\n",
    );
    write_presets(
        &registry,
        "version = 1\n[presets.research]\nmcps = [\"lookup\"]\n",
    );
    let second = tempfile::tempdir().unwrap();
    let other =
        Project::with_registry(second.path(), Registry::default(), registry.clone()).unwrap();
    let mut p = Project::with_registry(dir.path(), Registry::default(), registry).unwrap();
    initialize(&mut p, with_codex(Request::enable_presets(["research"])));
    assert!(
        Manifest::load(dir.path())
            .unwrap()
            .unwrap()
            .presets
            .contains_key("research")
    );
    assert!(
        p.items()[&ResourceKind::McpServer]["lookup"]
            .selection
            .enabled
    );
    p.apply(Request::disable_mcps(["lookup"])).unwrap();

    let saved = Manifest::load(dir.path()).unwrap().unwrap();
    assert_eq!(
        saved.presets.keys().map(String::as_str).collect::<Vec<_>>(),
        ["research"]
    );
    assert_eq!(saved.mcps.disabled_keys().collect::<Vec<_>>(), ["lookup"]);
    let terminal = agent_env_cli::tui::app::AppState::new_with_protected(
        dir.path(),
        Registry::default(),
        None,
        vec![],
    )
    .unwrap();
    assert_eq!(terminal.project.manifest(), p.manifest());
    assert!(
        !other.items()[&ResourceKind::McpServer]["lookup"]
            .selection
            .enabled
    );
    assert!(!Manifest::path_in(second.path()).exists());
    // Re-enabling an inherited server removes the disable override so it inherits from the preset.
    p.apply(Request::enable_mcps(["lookup"])).unwrap();
    assert!(Manifest::load(dir.path()).unwrap().unwrap().mcps.is_empty());
    assert!(
        p.items()[&ResourceKind::McpServer]["lookup"]
            .selection
            .enabled
    );
    p.apply(Request::sync()).unwrap();
}
#[test]
fn desktop_and_terminal_share_library_contract() {
    use agent_env::ResourceKind::*;
    use agent_env::project::items::StatusFilter::*;
    use agent_env_cli::tui::app::{AppState, ListItem};
    use std::fs;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    let source = temp.path().join("source");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("SKILL.md"), "fixture").unwrap();
    let local = root.join(".agents/skills/local");
    fs::create_dir_all(&local).unwrap();
    fs::write(local.join("SKILL.md"), "personal").unwrap();
    let catalog = fixture_registry([fixture_skill("lookup", &source)]);
    let registry = temp.path().join("agent-env");
    write_server(
        &registry,
        "lookup-service",
        "version = 1\ntransport = \"stdio\"\ncommand = \"lookup\"\n",
    );
    write_server(
        &registry,
        "inherited",
        "version = 1\ntransport = \"stdio\"\ncommand = \"inherited\"\n",
    );
    write_presets(
        &registry,
        r#"version = 1
[presets.first]
skills = ["lookup"]
[presets.second]
skills = ["lookup"]
[presets.work]
mcps = ["lookup-service", "inherited"]
"#,
    );
    let mut manifest = Manifest::default();
    manifest.mcps.disable("missing");
    manifest.mcps.disable("lookup-service");
    manifest
        .presets
        .insert("retired".into(), Default::default());
    manifest.presets.insert(
        "work".into(),
        agent_env::project::PresetMembership {
            skills: [].into(),
            mcps: ["lookup-service".into(), "inherited".into()].into(),
        },
    );
    manifest.save(&root, &[]).unwrap();
    let mut desktop = Project::with_registry(&root, catalog.clone(), registry.clone()).unwrap();
    let mut terminal = AppState::new_with_protected(&root, catalog, None, vec![]).unwrap();
    terminal.set_mcp_registry_path(registry);
    let rows = desktop.items();
    assert_eq!(rows, terminal.items);
    // Expected filter membership is independent of either frontend.
    for (kind, id, enabled, available, repair) in [
        (Skill, "lookup", false, true, false),
        (Skill, "local", false, false, false),
        (Preset, "first", false, true, false),
        (McpServer, "missing", false, false, true),
        (McpServer, "lookup-service", false, false, false),
        (Preset, "retired", true, false, true),
        (Preset, "work", true, false, false),
    ] {
        let row = &rows[&kind][id];

        for (filter, expected) in [
            (All, true),
            (ProjectEnabled, enabled),
            (Available, available),
            (DriftedOrNeedRepair, repair),
        ] {
            assert_eq!(row.matches(filter), expected, "{kind:?}/{id}/{filter:?}");
        }
    }
    assert!(!rows[&Skill]["local"].editable);
    assert_eq!(rows[&McpServer]["lookup-service"].label, "lookup-service");
    for id in ["first", "second"] {
        assert!(
            rows[&Preset][id]
                .preset
                .as_ref()
                .unwrap()
                .skills
                .contains("lookup")
        );
    }
    terminal.status_filter = DriftedOrNeedRepair;
    terminal.rebuild_filtered_items();
    assert!(
        terminal
            .filtered_items
            .iter()
            .any(|i| matches!(i,ListItem::McpServer{id,..} if id == "missing"))
    );
    assert!(!rows[&McpServer]["inherited"].selection.direct);
    let remove = desktop
        .disable_missing(Preset, ["retired".to_owned()].into())
        .unwrap();
    desktop.apply(remove).unwrap();
    terminal.refresh_local().unwrap();
    assert_eq!(desktop.items(), terminal.items);
    assert!(!desktop.items()[&Preset].contains_key("retired"));
    desktop
        .apply(desktop.item_request(Preset, "first".into(), true))
        .unwrap();
    let rows = desktop.items();
    assert!(rows[&Skill]["lookup"].selection.enabled);
    assert!(!rows[&Skill]["lookup"].selection.direct);
    for req in [
        Request::disable_mcps(["inherited"]),
        Request::enable_mcps(["inherited"]),
    ] {
        desktop.apply(req).unwrap();
    }
    let inherited_sel = desktop.items()[&McpServer]["inherited"].selection;
    assert!(inherited_sel.enabled && !inherited_sel.direct);
    terminal.refresh_local().unwrap();
    assert_eq!(desktop.items(), terminal.items);
}
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn missing_preset_cleanup_reconciles_skills_and_rechecks_registry() {
    use agent_env::mcp::{Connection, McpServer};
    use agent_env::registry::editor::{Edit, PresetMember, Snapshot};
    use std::fs;

    let home = tempfile::tempdir().unwrap();
    let project_dir = tempfile::tempdir().unwrap();
    let path = home.path().join("agent-env");
    let source = home.path().join("skill-source");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("SKILL.md"), "fixture").unwrap();
    let catalog = fixture_registry([fixture_skill("pending", &source)]);
    let server_def = |name: &str| McpServer {
        name: name.into(),
        description: None,
        connection: Connection::Stdio {
            command: "fixture".into(),
            args: vec![],
            env: Default::default(),
        },
    };
    let (registry, server) = save_registry(
        &Snapshot::read(&path).unwrap(),
        Edit::Server(None, server_def("Research")),
    );
    let (registry, other) = save_registry(&registry, Edit::Server(None, server_def("Keep")));
    let (registry, preset) = save_registry(&registry, Edit::AddPreset);
    let server = server.unwrap();
    let other = other.unwrap();
    let preset = preset.unwrap();
    let (registry, _) = save_registry(
        &registry,
        Edit::PresetMember {
            preset: &preset,
            member: PresetMember::Mcp(&server),
            enabled: true,
        },
    );
    let mut project = Project::with_registry(project_dir.path(), catalog, path).unwrap();

    let request = project.item_request(ResourceKind::Preset, preset.clone(), true);
    initialize(&mut project, with_codex(request));

    assert!(matches!(
        project
            .apply(project.item_request(ResourceKind::McpServer, other.clone(), true))
            .unwrap(),
        ApplyOutcome::Applied
    ));
    let mut manifest = Manifest::load(project_dir.path()).unwrap().unwrap();
    manifest.skills.enable("pending");
    manifest.save(project_dir.path(), &[]).unwrap();
    registry.save(Edit::DeletePreset(&preset)).unwrap();
    reload_fixture(&mut project).unwrap();
    let ids = project.missing_enabled(ResourceKind::Preset);
    assert_eq!(ids, ["New preset".to_owned()].into());

    assert!(matches!(
        project
            .apply(project.disable_missing(ResourceKind::Preset, ids).unwrap())
            .unwrap(),
        ApplyOutcome::Applied
    ));
    let native = fs::read_to_string(project_dir.path().join(".codex/config.toml")).unwrap();
    assert!(!native.contains("Research"));
    assert!(native.contains("[mcp_servers.Keep]"));
    assert!(
        project_dir
            .path()
            .join(".agents/skills/pending/SKILL.md")
            .is_file()
    );
    let after = Manifest::load(project_dir.path()).unwrap().unwrap();
    assert_eq!(after.skills, manifest.skills);
    assert!(after.presets.is_empty());
    assert_eq!(
        project.display_message(&format!("{other}: deployment unchanged")),
        "Keep: deployment unchanged"
    );
}

#[test]
fn server_status_counts_uninspected_targets_and_pending_recovery() {
    use agent_env::project::items::StatusFilter;
    use agent_env::project::mcp::journal::{EntryState, PendingWrite};
    use agent_env::project::mcp::plan::{Action, ActionKind, DeploymentStatus, FilePlan, Plan};

    let tmp = tempfile::tempdir().unwrap();
    let registry = tmp.path().join("agent-env");
    write_server(
        &registry,
        "lookup",
        "version = 1\ntransport = 'stdio'\ncommand = 'lookup'\n",
    );
    let mut manifest = Manifest::default();
    manifest.mcps.enable("lookup");
    manifest.save(tmp.path(), &[]).unwrap();
    let p = Project::with_registry(tmp.path(), Registry::default(), registry).unwrap();
    let mut plan = Plan::default();
    let file = |agent, status| FilePlan {
        agent,

        actions: vec![],
        statuses: [("lookup".into(), status)].into(),
        changes: Default::default(),
    };
    let mut check = |plan: &Plan, label: &str, repair: bool, selected: bool| {
        if !selected {
            manifest.mcps.clear();
        }
        let load = registry::RegistryLoad::Loaded(p.registry().clone().into());
        let rows = agent_env::project::items::items(
            Some(&load),
            agent_env::project::items::Snapshot {
                manifest: &manifest,
                state: p.state(),
            },
            Some(plan),
        );
        let row = &rows[&ResourceKind::McpServer]["lookup"];
        assert_eq!(row.status(ResourceKind::McpServer, &rows), label);
        assert_eq!(row.matches(StatusFilter::DriftedOrNeedRepair), repair);
    };
    check(&plan, "No eligible target", false, true);
    plan.eligible_targets.insert("codex");
    check(&plan, "Status unknown", true, true);
    plan.eligible_targets.insert("claude_code");
    plan.files
        .push(file("claude_code", DeploymentStatus::InSync));
    check(&plan, "Mixed", true, true);
    plan.files
        .push(file("codex", DeploymentStatus::UnsupportedMapping));
    check(&plan, "Mixed", true, true);
    plan.files.pop();
    plan.eligible_targets.remove("codex");
    check(&plan, "Deployed", false, true);
    plan.files[0].actions.push(Action {
        server: "lookup".into(),
        kind: ActionKind::Recover,
        write: PendingWrite {
            before: EntryState::Absent,
            after: EntryState::Absent,
        },
        confirm: false,
        discarded_fields: vec![],
    });
    check(&plan, "Needs repair", true, true);
    plan.files = vec![file("claude_code", DeploymentStatus::MissingDefinition)];
    check(&plan, "Needs repair", true, false);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn repair_item_reconciles_drifted_skills_modified_copies_and_mcp_servers() {
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    let source = tmp.path().join("source");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&source).unwrap();
    fs::write(source.join("SKILL.md"), "# Central\n").unwrap();

    let registry = tmp.path().join("agent-env");
    write_server(
        &registry,
        "lookup",
        "version = 1\ntransport = \"stdio\"\ncommand = \"lookup-v1\"\n",
    );

    let catalog = fixture_registry([fixture_skill("sample", &source)]);

    let mut project = Project::with_registry(&root, catalog, registry.clone()).unwrap();
    let request = project.item_request(ResourceKind::Skill, "sample".into(), true);
    initialize(&mut project, with_codex(request));

    assert!(matches!(
        project
            .apply(project.item_request(ResourceKind::McpServer, "lookup".into(), true))
            .unwrap(),
        ApplyOutcome::Applied
    ));
    let rows = project.items();
    assert!(!rows[&ResourceKind::Skill]["sample"].repair);
    assert!(!rows[&ResourceKind::McpServer]["lookup"].repair);

    // 1. Delete skill symlink -> repair restores it without confirmation.
    let link = root.join(".codex/skills/sample");
    fs::remove_file(&link).unwrap();
    reload_fixture(&mut project).unwrap();
    let rows = project.items();
    assert!(rows[&ResourceKind::Skill]["sample"].repair);
    assert!(rows[&ResourceKind::Skill]["sample"].can_sync());
    assert!(
        project
            .repair_detail(ResourceKind::Skill, "sample", &rows)
            .unwrap()
            .contains("Missing link: .codex/skills/sample")
    );

    let intent = project.repair_item_request(ResourceKind::Skill, "sample".into());

    assert!(matches!(
        project.apply(intent).unwrap(),
        ApplyOutcome::Applied
    ));
    assert!(link.is_symlink());
    assert!(!project.items()[&ResourceKind::Skill]["sample"].repair);

    // 2. Edit skill locally -> repair prompts confirmation, then overwrites on confirm.
    let local_md = root.join(".agents/skills/sample/SKILL.md");
    fs::write(&local_md, "# Locally edited\n").unwrap();
    reload_fixture(&mut project).unwrap();
    let rows = project.items();
    assert!(rows[&ResourceKind::Skill]["sample"].repair);
    assert!(
        project
            .repair_detail(ResourceKind::Skill, "sample", &rows)
            .unwrap()
            .contains("Locally edited")
    );

    let intent = project.repair_item_request(ResourceKind::Skill, "sample".into());

    let ApplyOutcome::Confirm(confirmation) = project.apply(intent).unwrap() else {
        panic!("expected confirmation before overwriting locally edited skill");
    };
    assert!(matches!(
        project.confirm(confirmation).unwrap(),
        ApplyOutcome::Applied
    ));
    assert_eq!(fs::read_to_string(&local_md).unwrap(), "# Central\n");
    assert!(!project.items()[&ResourceKind::Skill]["sample"].repair);

    // 3. Update MCP server command in registry -> repair reconciles native config.
    write_server(
        &registry,
        "lookup",
        "version = 1\ntransport = \"stdio\"\ncommand = \"lookup-v2\"\n",
    );
    reload_fixture(&mut project).unwrap();
    let rows = project.items();
    assert!(rows[&ResourceKind::McpServer]["lookup"].repair);
    assert!(rows[&ResourceKind::McpServer]["lookup"].can_sync());
    assert!(
        project
            .repair_detail(ResourceKind::McpServer, "lookup", &rows)
            .unwrap()
            .contains("Codex: Update native entry")
    );

    let intent = project.repair_item_request(ResourceKind::McpServer, "lookup".into());

    assert!(matches!(
        project.apply(intent).unwrap(),
        ApplyOutcome::Applied
    ));
    assert!(
        fs::read_to_string(root.join(".codex/config.toml"))
            .unwrap()
            .contains("lookup-v2")
    );
    assert!(!project.items()[&ResourceKind::McpServer]["lookup"].repair);
}

#[test]
fn interactive_edits_keep_deferral_warnings_after_refresh() {
    use agent_env_cli::tui::app::AppState;
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    let source = tmp.path().join("source");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("SKILL.md"), "library").unwrap();
    let local = root.join(".agents/skills/other");
    fs::create_dir_all(&local).unwrap();
    fs::write(local.join("SKILL.md"), "local").unwrap();
    let mut manifest = Manifest::default();
    manifest.skills.enable("other");
    manifest.save(&root, &[]).unwrap();
    let catalog = fixture_registry([
        fixture_skill("other", &source),
        fixture_skill("selected", &source),
    ]);
    let mut desktop =
        Project::with_registry(&root, catalog.clone(), tmp.path().join("registry")).unwrap();
    desktop.apply(Request::enable_skills(["selected"])).unwrap();
    assert!(
        desktop
            .status()
            .warnings
            .iter()
            .any(|warning| warning.contains("Deferred skill 'other'"))
    );
    let mut terminal = AppState::new_with_protected(&root, catalog, None, vec![]).unwrap();
    terminal.apply_change(Request::disable_skills(["selected"]));
    assert!(
        terminal
            .toast
            .as_deref()
            .unwrap()
            .contains("Deferred skill 'other'")
    );
    assert_eq!(fs::read_to_string(local.join("SKILL.md")).unwrap(), "local");
}
