use agent_env::mcp::commands;
use agent_env::project::manifest::Manifest;
use agent_env::project::{ApplyOutcome, MutationIntent, Project, exec::FaultHook};
use agent_env::registry::{self, Registry};
use commands::SelectionChange::{DisableServer, EnablePreset, EnableServer};

fn reload_fixture(project: &mut Project) -> Result<(), String> {
    project.refresh()
}

trait Fixture {
    fn mcp_edit(&self, change: commands::SelectionChange) -> MutationIntent;
}

impl Fixture for Project {
    fn mcp_edit(&self, change: commands::SelectionChange) -> MutationIntent {
        MutationIntent::McpSelection {
            change,
            registry_path: self.registry_path().unwrap().to_owned(),
        }
    }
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
    use agent_env::project::items::ItemKind;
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
    let catalog: Registry = serde_json::from_value(serde_json::json!({
        "installed_agents": ["codex"],
        "skills": [{"name":"fixture-skill","path":source}],
    }))
    .unwrap();
    let native = root.join(".codex/config.toml");
    fs::write(&native, "[mcp_servers.lookup]\ncommand = 'unmanaged'\n").unwrap();
    let mut project = Project::with_registry(&root, catalog, registry.clone()).unwrap();
    let intent = |p: &Project, enabled| p.item_intent(ItemKind::Preset, "Research".into(), enabled);

    assert!(project.apply(intent(&project, true)).is_err());
    assert!(!Manifest::path_in(&root).exists());
    assert!(!root.join(".agents/skills/fixture-skill").exists());

    fs::remove_file(&native).unwrap();
    reload_fixture(&mut project).unwrap();

    assert!(matches!(
        project.apply(intent(&project, true)).unwrap(),
        ApplyOutcome::Applied
    ));
    let selected = Manifest::load(&root).unwrap();
    assert_eq!(
        selected.presets.enabled_keys().collect::<Vec<_>>(),
        ["Research"]
    );
    assert!(root.join(".agents/skills/fixture-skill/SKILL.md").is_file());
    assert!(
        fs::read_to_string(&native)
            .unwrap()
            .contains("mcp_servers.lookup")
    );

    write_presets(&registry, &presets_toml.replace("Research", "Renamed"));
    assert!(project.apply(intent(&project, false)).is_err());
    assert_eq!(Manifest::load(&root).unwrap(), selected);

    write_presets(&registry, presets_toml);
    reload_fixture(&mut project).unwrap();

    assert!(matches!(
        project.apply(intent(&project, false)).unwrap(),
        ApplyOutcome::Applied
    ));
    let disabled = Manifest::load(&root).unwrap();
    assert!(disabled.presets.is_empty());
    assert!(!root.join(".agents/skills/fixture-skill").exists());
    assert!(
        !fs::read_to_string(&native)
            .unwrap_or_default()
            .contains("mcp_servers.lookup")
    );
}

#[test]
fn refresh_reloads_current_state_and_revalidates_confirmations() {
    use agent_env::project::items::ItemKind;
    use agent_env_cli::tui::app::AppState;
    use std::fs;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    let source = temp.path().join("source");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&source).unwrap();
    fs::write(source.join("SKILL.md"), "initial").unwrap();
    let catalog: Registry = serde_json::from_value(serde_json::json!({
        "installed_agents":["claude_code"],
        "skills":[{"name":"sample","path":source}]
    }))
    .unwrap();
    let registry = temp.path().join("agent-env");
    let definition = "version = 1\ntransport = 'stdio'\ncommand = 'noop'\n";
    write_server(&registry, "lookup", definition);
    let mut desktop = Project::with_registry(&root, catalog.clone(), registry.clone()).unwrap();
    let mut terminal = AppState::new_with_protected(&root, catalog.clone(), None, vec![]).unwrap();
    terminal.set_mcp_registry_path(registry.clone());
    assert_eq!(desktop.items(), terminal.items);
    let enable_server = desktop.mcp_edit(EnableServer("lookup".into()));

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

    let mut changed = catalog.clone();
    changed.installed_agents.remove("claude_code");
    desktop.refresh_with_registry(changed).unwrap();
    let disable = MutationIntent::DisableAgents(vec!["claude_code".into()]);
    assert!(desktop.apply(disable).unwrap_err().contains("claude_code"));
    desktop.refresh_with_registry(catalog).unwrap();
    assert!(
        !desktop.items()[&ItemKind::Skill]["sample"]
            .selection
            .enabled
    );
    desktop
        .apply(MutationIntent::EnableSkills(vec!["sample".into()]))
        .unwrap();

    let deployed = root.join(".agents/skills/sample/SKILL.md");
    assert_eq!(fs::read_to_string(&deployed).unwrap(), "initial");
    fs::write(source.join("SKILL.md"), "updated").unwrap();
    reload_fixture(&mut desktop).unwrap();
    let update = MutationIntent::UpdateSkills(vec!["sample".into()]);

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
    assert!(
        desktop
            .apply(MutationIntent::Sync { update: false })
            .is_err()
    );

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
    use agent_env::{project::StateLedger, project::items::ItemKind};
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
    let catalog: Registry = serde_json::from_value(serde_json::json!({
        "skills": [
            {"name": "first", "path": source.join("first")},
            {"name": "last", "path": source.join("last")}
        ],
        "installed_agents": []
    }))
    .unwrap();
    let mut p = Project::with_registry(&root, catalog, dir.path().join("registry")).unwrap();
    p.apply(p.item_intent(ItemKind::Skill, "last".into(), true))
        .unwrap();

    let manifest = Manifest::path_in(&root);
    let original = fs::read(&manifest).unwrap();
    let deployed = |id: &str| root.join(".agents/skills").join(id).join("SKILL.md");
    fs::write(source.join("last/SKILL.md"), "two").unwrap();
    reload_fixture(&mut p).unwrap();
    let change = MutationIntent::Batch(vec![
        MutationIntent::EnableSkills(vec!["first".into()]),
        MutationIntent::UpdateSkills(vec!["last".into()]),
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
    assert!(
        p.apply(change.clone())
            .unwrap_err()
            .contains(".agent-env.toml")
    );
    let mut ledger = StateLedger::load(&root).unwrap();
    ledger.deployed.get_mut("last").unwrap().deployed_at = "2026-01-01T00:00:00Z".into();
    ledger.save(&acquire_lock(&root), &[]).unwrap();
    assert!(
        p.apply(change.clone())
            .unwrap_err()
            .contains(".agent-env.lock")
    );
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
    assert!(p.items()[&ItemKind::Skill]["first"].selection.enabled);
    p.apply(MutationIntent::Sync { update: false }).unwrap();
    assert_eq!(fs::read_to_string(deployed("last")).unwrap(), "one");
    p.apply(MutationIntent::UpdateSkills(vec!["last".into()]))
        .unwrap();

    assert_eq!(fs::read_to_string(deployed("last")).unwrap(), "two");

    for id in ["first", "last"] {
        fs::write(source.join(id).join("SKILL.md"), "three").unwrap();
    }
    reload_fixture(&mut p).unwrap();
    let sync = MutationIntent::Sync { update: true };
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
    p.apply(MutationIntent::SetGitignore { enabled: false })
        .unwrap();

    assert!(
        !p.plan(MutationIntent::Sync { update: false })
            .unwrap()
            .has_changes()
    );
    let mut external = fs::read(&manifest).unwrap();
    external.extend_from_slice(b"# edited after Sync\n");
    fs::write(&manifest, &external).unwrap();
    assert!(
        p.apply(MutationIntent::Sync { update: false })
            .unwrap_err()
            .contains(".agent-env.toml")
    );

    assert_eq!(fs::read(&manifest).unwrap(), external);
}

#[test]
fn managed_native_file_and_skill_link_stay_at_open_snapshot_until_reload() {
    use agent_env::{
        fs_ops::ProjectLock,
        mcp::journal::{Fingerprint, State},
        project::items::ItemKind,
    };
    use agent_env_cli::tui::app::AppState;
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    let source = tmp.path().join("source");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&source).unwrap();
    fs::write(source.join("SKILL.md"), "fixture").unwrap();
    let catalog: Registry = serde_json::from_value(serde_json::json!({
        "installed_agents": ["claude_code", "codex"],
        "skills":[{"name":"sample","path":source},{"name":"new","path":source}]
    }))
    .unwrap();
    let registry = tmp.path().join("agent-env");
    write_presets(&registry, "invalid = [");
    let mut desktop = Project::with_registry(&root, catalog.clone(), registry.clone()).unwrap();
    assert!(!desktop.status().warnings.is_empty());
    desktop
        .apply(MutationIntent::EnableSkills(vec!["sample".into()]))
        .unwrap();

    let mut manifest = Manifest::load(&root).unwrap();
    manifest.mcps.enable("retired");
    manifest.save(&root, &[]).unwrap();
    let mut journal = State::default();
    journal
        .owned
        .entry("codex".into())
        .or_default()
        .insert("retired".into(), Fingerprint::from_bytes(b"seed"));
    journal.save(&acquire_lock(&root), &[]).unwrap();
    fs::create_dir_all(root.join(".codex")).unwrap();
    let native = root.join(".codex/config.toml");
    fs::write(&native, "[mcp_servers.retired]\ncommand='old'").unwrap();
    let mut desktop = Project::with_registry(&root, catalog.clone(), registry.clone()).unwrap();
    assert!(
        desktop
            .apply(MutationIntent::EnableSkills(vec!["new".into()]))
            .is_err()
    );
    assert!(!desktop.items()[&ItemKind::Skill]["new"].selection.enabled);

    write_presets(&registry, "version = 1\n");
    reload_fixture(&mut desktop).unwrap();
    let mut terminal = AppState::new_with_protected(&root, catalog, None, vec![]).unwrap();
    terminal.set_mcp_registry_path(registry);
    let snapshot = desktop.status().mcp.as_ref().unwrap().files[0]
        .snapshot
        .unwrap();
    let saved = fs::read(Manifest::path_in(&root)).unwrap();
    let ledger = fs::read(root.join(ProjectLock::REL_PATH)).unwrap();
    let link = root.join(".claude/skills/sample");
    fs::remove_file(&link).unwrap();
    fs::write(&native, "[mcp_servers.retired]\ncommand='changed'").unwrap();
    assert_eq!(desktop.items(), terminal.items);
    let edit = MutationIntent::EnableSkills(vec!["new".into()]);
    assert!(!desktop.items()[&ItemKind::Skill]["sample"].repair);

    assert_eq!(
        desktop.status().mcp.as_ref().unwrap().files[0].snapshot,
        Some(snapshot)
    );
    let err = desktop.apply(edit).unwrap_err();
    assert!(err.contains("changed on disk"), "{err}");
    terminal.refresh_local().unwrap();
    assert!(terminal.items[&ItemKind::Skill]["sample"].repair);
    assert!(desktop.items()[&ItemKind::Skill]["sample"].repair);
    assert!(!desktop.items()[&ItemKind::Skill]["new"].selection.enabled);
    assert_ne!(
        desktop.status().mcp.as_ref().unwrap().files[0].snapshot,
        Some(snapshot)
    );
    assert_eq!(fs::read(Manifest::path_in(&root)).unwrap(), saved);
    assert_eq!(fs::read(root.join(ProjectLock::REL_PATH)).unwrap(), ledger);
    assert!(!link.exists() && !root.join(".agents/skills/new").exists());
    assert_eq!(
        fs::read_to_string(native).unwrap(),
        "[mcp_servers.retired]\ncommand='changed'"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn native_mcp_collision_and_revised_edit_loss_require_a_fresh_action() {
    use agent_env::{mcp::plan::DeploymentStatus, project::items::ItemKind};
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
    let catalog: Registry = serde_json::from_value(serde_json::json!({
        "installed_agents": ["codex"],
        "skills": [],
    }))
    .unwrap();
    let write_native = |command: &str| {
        fs::write(
            &native,
            format!("model = 'fixture-model'\n[mcp_servers.tool]\ncommand='{command}'\n"),
        )
        .unwrap();
    };
    write_native("unmanaged");
    let mut project = Project::with_registry(&root, catalog, registry).unwrap();
    let enable = project.item_intent(ItemKind::McpServer, "tool".into(), true);
    let plan = project.plan(enable.clone()).unwrap();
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
    assert!(matches!(
        project.apply(enable).unwrap(),
        ApplyOutcome::Applied
    ));

    write_native("local-edit");
    reload_fixture(&mut project).unwrap();
    let sync = MutationIntent::Sync { update: false };
    let ApplyOutcome::Confirm(confirmation) = project.apply(sync.clone()).unwrap() else {
        panic!("restoring an edited native command should request approval");
    };
    write_native("fixture");
    let original = fs::read(&native).unwrap();
    let message = project.confirm(confirmation).unwrap_err();
    assert!(message.contains("retry the action"), "{message}");

    assert_eq!(fs::read(&native).unwrap(), original);
    assert!(matches!(
        project.apply(sync).unwrap(),
        ApplyOutcome::Applied
    ));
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
    p.apply(p.mcp_edit(EnablePreset("research".into())))
        .unwrap();
    assert!(
        Manifest::load(dir.path())
            .unwrap()
            .presets
            .is_enabled("research")
    );
    assert!(
        p.items()[&agent_env::project::items::ItemKind::McpServer]["lookup"]
            .selection
            .enabled
    );
    p.apply(p.mcp_edit(DisableServer("lookup".into()))).unwrap();

    let saved = Manifest::load(dir.path()).unwrap();
    assert_eq!(
        saved.presets.enabled_keys().collect::<Vec<_>>(),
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
        !other.items()[&agent_env::project::items::ItemKind::McpServer]["lookup"]
            .selection
            .enabled
    );
    assert!(!Manifest::path_in(second.path()).exists());
    p.apply(p.mcp_edit(EnableServer("lookup".into()))).unwrap();

    assert_eq!(
        Manifest::load(dir.path())
            .unwrap()
            .mcps
            .enabled_keys()
            .collect::<Vec<_>>(),
        ["lookup"]
    );
    p.apply(MutationIntent::Sync { update: false }).unwrap();
}
#[test]
fn desktop_and_terminal_share_library_contract() {
    use agent_env::project::items::ItemKind::*;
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
    let catalog: Registry = serde_json::from_value(serde_json::json!({
        "installed_agents": [],
        "skills":[{"name":"lookup","path":source,"deployed_to":["global"]}]
    }))
    .unwrap();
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
    manifest.presets.enable("retired");
    manifest.presets.enable("work");
    manifest.save(&root, &[]).unwrap();
    let mut desktop = Project::with_registry(&root, catalog.clone(), registry.clone()).unwrap();
    let mut terminal = AppState::new_with_protected(&root, catalog, None, vec![]).unwrap();
    terminal.set_mcp_registry_path(registry);
    let rows = desktop.items();
    assert_eq!(rows, terminal.items);
    // Expected filter membership is independent of either frontend.
    for (kind, id, enabled, available, repair, global) in [
        (Skill, "lookup", false, true, false, true),
        (Skill, "local", false, false, false, false),
        (Preset, "first", false, true, false, false),
        (McpServer, "missing", false, false, true, false),
        (McpServer, "lookup-service", false, false, false, false),
        (Preset, "retired", true, false, true, false),
        (Preset, "work", true, false, false, false),
    ] {
        let row = &rows[&kind][id];

        for (filter, expected) in [
            (All, true),
            (ProjectEnabled, enabled),
            (Available, available),
            (DriftedOrNeedRepair, repair),
            (Global, global),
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
        .apply(desktop.item_intent(Preset, "first".into(), true))
        .unwrap();
    let rows = desktop.items();
    assert!(rows[&Skill]["lookup"].selection.enabled);
    assert!(!rows[&Skill]["lookup"].selection.direct);
    for change in [
        DisableServer("inherited".into()),
        EnableServer("inherited".into()),
    ] {
        desktop.apply(desktop.mcp_edit(change)).unwrap();
    }
    let pinned = desktop.items()[&McpServer]["inherited"].selection;
    assert!(pinned.enabled && pinned.direct);
    terminal.refresh_local().unwrap();
    assert_eq!(desktop.items(), terminal.items);
}
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn missing_preset_cleanup_is_mcp_only_and_rechecks_registry() {
    use agent_env::project::items::ItemKind;
    use agent_env::registry::{
        Connection, McpServer,
        editor::{Edit, PresetMember, Snapshot},
    };
    use std::fs;

    let home = tempfile::tempdir().unwrap();
    let project_dir = tempfile::tempdir().unwrap();
    let path = home.path().join("agent-env");
    let source = home.path().join("skill-source");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("SKILL.md"), "fixture").unwrap();
    let catalog: Registry = serde_json::from_value(serde_json::json!({
        "installed_agents": ["codex"],
        "skills": [{"name":"pending","path":source}],
    }))
    .unwrap();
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
    let presets_file = registry::presets_path(&path);
    let original = fs::read(&presets_file).unwrap();
    let mut project = Project::with_registry(project_dir.path(), catalog, path).unwrap();

    assert!(matches!(
        project
            .apply(project.item_intent(ItemKind::Preset, preset.clone(), true))
            .unwrap(),
        ApplyOutcome::Applied
    ));

    assert!(matches!(
        project
            .apply(project.item_intent(ItemKind::McpServer, other.clone(), true))
            .unwrap(),
        ApplyOutcome::Applied
    ));
    let mut manifest = Manifest::load(project_dir.path()).unwrap();
    manifest.skills.enable("pending");
    manifest.save(project_dir.path(), &[]).unwrap();
    registry.save(Edit::DeletePreset(&preset)).unwrap();
    let removed = fs::read(&presets_file).unwrap();
    reload_fixture(&mut project).unwrap();
    let ids = project.missing_enabled(ItemKind::Preset);
    assert_eq!(ids, ["New preset".to_owned()].into());

    fs::write(&presets_file, original).unwrap();
    assert!(
        project
            .apply(
                project
                    .disable_missing(ItemKind::Preset, ids.clone())
                    .unwrap()
            )
            .is_err()
    );
    assert!(
        Manifest::load(project_dir.path())
            .unwrap()
            .presets
            .is_enabled("New preset")
    );

    fs::write(&presets_file, removed).unwrap();
    reload_fixture(&mut project).unwrap();

    assert!(matches!(
        project
            .apply(project.disable_missing(ItemKind::Preset, ids).unwrap())
            .unwrap(),
        ApplyOutcome::Applied
    ));
    let native = fs::read_to_string(project_dir.path().join(".codex/config.toml")).unwrap();
    assert!(!native.contains("Research"));
    assert!(native.contains("[mcp_servers.Keep]"));
    assert!(!project_dir.path().join(".agents/skills/pending").exists());
    let after = Manifest::load(project_dir.path()).unwrap();
    assert_eq!(after.skills, manifest.skills);
    assert!(after.presets.is_empty());
    assert_eq!(
        project.display_message(&format!("{other}: deployment unchanged")),
        "Keep: deployment unchanged"
    );
}

#[test]
fn server_status_counts_uninspected_targets_and_pending_recovery() {
    use agent_env::mcp::journal::{EntryState, Ownership, Transition};
    use agent_env::mcp::plan::{Action, ActionKind, DeploymentStatus, FilePlan, Plan};
    use agent_env::project::items::{ItemKind, StatusFilter};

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
        snapshot: None,
        pending: false,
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
        let row = &rows[&ItemKind::McpServer]["lookup"];
        assert_eq!(row.status(ItemKind::McpServer, &rows), label);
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
        transition: Transition {
            before: EntryState::Absent,
            after: EntryState::Absent,
            ownership: Ownership::Removed,
            approved: false,
        },
        confirm: false,
        discarded_fields: vec![],
    });
    check(&plan, "Needs repair", true, true);
    plan.files = vec![file("claude_code", DeploymentStatus::UnresolvedPreset)];
    check(&plan, "Needs repair", true, false);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn repair_item_reconciles_drifted_skills_modified_copies_and_mcp_servers() {
    use agent_env::project::items::ItemKind;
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

    let catalog: Registry = serde_json::from_value(serde_json::json!({
        "installed_agents": ["codex"],
        "skills": [{"name": "sample", "path": source}],
    }))
    .unwrap();

    let mut project = Project::with_registry(&root, catalog, registry.clone()).unwrap();
    project
        .apply(project.item_intent(ItemKind::Skill, "sample".into(), true))
        .unwrap();

    assert!(matches!(
        project
            .apply(project.item_intent(ItemKind::McpServer, "lookup".into(), true))
            .unwrap(),
        ApplyOutcome::Applied
    ));
    let rows = project.items();
    assert!(!rows[&ItemKind::Skill]["sample"].repair);
    assert!(!rows[&ItemKind::McpServer]["lookup"].repair);

    // 1. Delete skill symlink -> repair restores it without confirmation.
    let link = root.join(".codex/skills/sample");
    fs::remove_file(&link).unwrap();
    reload_fixture(&mut project).unwrap();
    let rows = project.items();
    assert!(rows[&ItemKind::Skill]["sample"].repair);
    assert!(rows[&ItemKind::Skill]["sample"].can_sync());
    assert!(
        project
            .repair_detail(ItemKind::Skill, "sample", &rows)
            .unwrap()
            .contains("Missing link: .codex/skills/sample")
    );

    let intent = project.repair_item_intent(ItemKind::Skill, "sample".into());

    assert!(matches!(
        project.apply(intent).unwrap(),
        ApplyOutcome::Applied
    ));
    assert!(link.is_symlink());
    assert!(!project.items()[&ItemKind::Skill]["sample"].repair);

    // 2. Edit skill locally -> repair prompts confirmation, then overwrites on confirm.
    let local_md = root.join(".agents/skills/sample/SKILL.md");
    fs::write(&local_md, "# Locally edited\n").unwrap();
    reload_fixture(&mut project).unwrap();
    let rows = project.items();
    assert!(rows[&ItemKind::Skill]["sample"].repair);
    assert!(
        project
            .repair_detail(ItemKind::Skill, "sample", &rows)
            .unwrap()
            .contains("Locally edited")
    );

    let intent = project.repair_item_intent(ItemKind::Skill, "sample".into());

    let ApplyOutcome::Confirm(confirmation) = project.apply(intent).unwrap() else {
        panic!("expected confirmation before overwriting locally edited skill");
    };
    assert!(matches!(
        project.confirm(confirmation).unwrap(),
        ApplyOutcome::Applied
    ));
    assert_eq!(fs::read_to_string(&local_md).unwrap(), "# Central\n");
    assert!(!project.items()[&ItemKind::Skill]["sample"].repair);

    // 3. Update MCP server command in registry -> repair reconciles native config.
    write_server(
        &registry,
        "lookup",
        "version = 1\ntransport = \"stdio\"\ncommand = \"lookup-v2\"\n",
    );
    reload_fixture(&mut project).unwrap();
    let rows = project.items();
    assert!(rows[&ItemKind::McpServer]["lookup"].repair);
    assert!(rows[&ItemKind::McpServer]["lookup"].can_sync());
    assert!(
        project
            .repair_detail(ItemKind::McpServer, "lookup", &rows)
            .unwrap()
            .contains("Codex: Update native entry")
    );

    let intent = project.repair_item_intent(ItemKind::McpServer, "lookup".into());

    assert!(matches!(
        project.apply(intent).unwrap(),
        ApplyOutcome::Applied
    ));
    assert!(
        fs::read_to_string(root.join(".codex/config.toml"))
            .unwrap()
            .contains("lookup-v2")
    );
    assert!(!project.items()[&ItemKind::McpServer]["lookup"].repair);
}
