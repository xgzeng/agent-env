use super::*;
use agent_env::config::Manifest;
use commands::SelectionChange::{DisableServer, EnablePreset, EnableServer};

fn reload_fixture(project: &mut Project) -> Result<(), String> {
    project.refresh_with_catalog(project.catalog.clone())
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
    snapshot: &agent_env::mcp::registry::editor::Snapshot,
    edit: agent_env::mcp::registry::editor::Edit<'_>,
) -> (agent_env::mcp::registry::editor::Snapshot, Option<String>) {
    match snapshot.save(edit).unwrap() {
        agent_env::mcp::registry::editor::SaveOutcome::Saved { snapshot, created } => {
            (snapshot, created)
        }
        agent_env::mcp::registry::editor::SaveOutcome::Stale => panic!("unexpected stale save"),
        agent_env::mcp::registry::editor::SaveOutcome::Rejected(msg) => {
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
    use agent_env::library::Kind;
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
    let catalog: Catalog = serde_json::from_value(serde_json::json!({
        "installed_agents": ["codex"],
        "skills": [{"name":"fixture-skill","path":source}],
    }))
    .unwrap();
    let native = root.join(".codex/config.toml");
    fs::write(&native, "[mcp_servers.lookup]\ncommand = 'unmanaged'\n").unwrap();
    let mut project = Project::with_catalog(&root, catalog, registry.clone()).unwrap();
    let intent = |p: &Project, enabled| p.item_intent(Kind::Preset, "Research".into(), enabled);
    project.stage(intent(&project, true)).unwrap();
    assert!(project.save_with_reload(reload_fixture).is_err());
    assert!(!Manifest::path_in(&root).exists());
    assert!(!root.join(".agents/skills/fixture-skill").exists());
    project.discard();

    fs::remove_file(&native).unwrap();
    reload_fixture(&mut project).unwrap();
    project.stage(intent(&project, true)).unwrap();
    assert!(matches!(
        project.save_with_reload(reload_fixture).unwrap(),
        SaveOutcome::Saved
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

    project.stage(intent(&project, false)).unwrap();
    write_presets(&registry, &presets_toml.replace("Research", "Renamed"));
    assert!(project.save_with_reload(reload_fixture).is_err());
    assert_eq!(Manifest::load(&root).unwrap(), selected);
    project.discard();

    write_presets(&registry, presets_toml);
    reload_fixture(&mut project).unwrap();
    project.stage(intent(&project, false)).unwrap();
    assert!(matches!(
        project.save_with_reload(reload_fixture).unwrap(),
        SaveOutcome::Saved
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
fn refresh_preserves_edits_through_registry_and_agent_changes() {
    use agent_env::library::Kind;
    use agent_env_cli::tui::app::AppState;
    use std::fs;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    let source = temp.path().join("source");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&source).unwrap();
    fs::write(source.join("SKILL.md"), "initial").unwrap();
    let catalog: Catalog = serde_json::from_value(serde_json::json!({
        "installed_agents":["claude_code"],
        "skills":[{"name":"sample","path":source}]
    }))
    .unwrap();
    let registry = temp.path().join("agent-env");
    let definition = "version = 1\ntransport = 'stdio'\ncommand = 'noop'\n";
    write_server(&registry, "lookup", definition);
    let mut desktop = Project::with_catalog(&root, catalog.clone(), registry.clone()).unwrap();
    let mut terminal = AppState::new_with_protected(&root, catalog.clone(), None, vec![]).unwrap();
    terminal.set_mcp_registry_path(registry.clone());
    assert_eq!(desktop.library(), terminal.library);
    for edit in [
        desktop.mcp_edit(EnableServer("lookup".into())),
        MutationIntent::EnableSkills(vec!["sample".into()]),
    ] {
        desktop.stage(edit).unwrap();
    }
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
        assert!(desktop.dirty());
        assert!(desktop.library()[&Kind::Skill]["sample"].pending);
        assert!(!desktop.plan.hard_blockers.is_empty());
        if malformed {
            assert!(terminal.toast.is_some());
        }
        let error = desktop.save_with_reload(reload_fixture).unwrap_err();
        assert!(!error.contains("PRIVATE_TEST_VALUE"));
        assert!(!Manifest::path_in(&root).exists());
    }
    write_server(&registry, "lookup", definition);
    reload_fixture(&mut desktop).unwrap();
    terminal.refresh_local().unwrap();
    assert!(desktop.plan.hard_blockers.is_empty());
    desktop
        .stage(MutationIntent::DisableAgents(vec!["claude_code".into()]))
        .unwrap();
    let mut changed = catalog.clone();
    changed.installed_agents.remove("claude_code");
    desktop.refresh_with_catalog(changed).unwrap();
    assert!(
        desktop
            .plan
            .hard_blockers
            .iter()
            .any(|b| b.to_string().contains("claude_code"))
    );
    desktop.refresh_with_catalog(catalog).unwrap();
    desktop.save_with_reload(reload_fixture).unwrap();
    let deployed = root.join(".agents/skills/sample/SKILL.md");
    assert_eq!(fs::read_to_string(&deployed).unwrap(), "initial");
    fs::write(source.join("SKILL.md"), "updated").unwrap();
    reload_fixture(&mut desktop).unwrap();
    desktop
        .stage(MutationIntent::UpdateSkills(vec!["sample".into()]))
        .unwrap();
    assert!(!desktop.plan.manifest_changed);
    desktop
        .stage(MutationIntent::EnableAgents(vec!["claude_code".into()]))
        .unwrap();
    reload_fixture(&mut desktop).unwrap();
    assert!(desktop.library()[&Kind::Skill]["sample"].pending);
    fs::write(Manifest::path_in(&root), "malformed = [").unwrap();
    let rows = desktop.library();
    assert!(reload_fixture(&mut desktop).is_err());
    assert_eq!(desktop.library(), rows);
    desktop
        .saved_plan
        .initial_manifest
        .save(&root, &[])
        .unwrap();
    reload_fixture(&mut desktop).unwrap();
    desktop
        .save_with_reload(|_| Err("fixture reload failed".into()))
        .unwrap_err();
    assert_eq!(fs::read_to_string(&deployed).unwrap(), "updated");
    assert!(desktop.reload_required && !desktop.dirty());
    assert!(desktop.save_with_reload(reload_fixture).is_err());
    assert!(
        desktop
            .stage(MutationIntent::Sync { update: false })
            .is_err()
    );
    reload_fixture(&mut desktop).unwrap();
    assert!(!desktop.reload_required);
    fs::write(&deployed, "personal edits").unwrap();
    reload_fixture(&mut desktop).unwrap();
    desktop
        .stage(MutationIntent::UpdateSkills(vec!["sample".into()]))
        .unwrap();
    assert!(!desktop.plan.confirmable_blockers.is_empty());
    let SaveOutcome::Confirm(first) = desktop.save_with_reload(reload_fixture).unwrap() else {
        panic!("expected edit loss confirmation")
    };
    fs::write(&deployed, "second local edit").unwrap();
    let SaveOutcome::Confirm(second) = desktop
        .commit(Some(first), &mut FaultHook::None, reload_fixture)
        .unwrap()
    else {
        panic!("expected changed fingerprint")
    };
    assert_eq!(fs::read_to_string(&deployed).unwrap(), "second local edit");
    assert!(matches!(
        desktop
            .commit(Some(second), &mut FaultHook::None, reload_fixture)
            .unwrap(),
        SaveOutcome::Saved
    ));
    assert_eq!(fs::read_to_string(&deployed).unwrap(), "updated");
}

#[test]
fn retry_keeps_partial_updates_and_replans_after_stale_or_failed_save() {
    use agent_env::{ledger::StateLedger, library::Kind};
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
    let catalog: Catalog = serde_json::from_value(serde_json::json!({
        "skills": [
            {"name": "first", "path": source.join("first")},
            {"name": "last", "path": source.join("last")}
        ],
        "installed_agents": []
    }))
    .unwrap();
    let mut p = Project::with_catalog(&root, catalog, dir.path().join("registry")).unwrap();
    p.select_item(Kind::Skill, "last", true).unwrap();
    p.save_with_reload(reload_fixture).unwrap();
    let manifest = Manifest::path_in(&root);
    let original = fs::read(&manifest).unwrap();
    let deployed = |id: &str| root.join(".agents/skills").join(id).join("SKILL.md");
    fs::write(source.join("last/SKILL.md"), "two").unwrap();
    reload_fixture(&mut p).unwrap();
    p.select_item(Kind::Skill, "first", true).unwrap();
    p.stage(MutationIntent::UpdateSkills(vec!["last".into()]))
        .unwrap();
    let error = p
        .commit(None, &mut FaultHook::FailManifestWrite, reload_fixture)
        .unwrap_err();
    assert!(error.contains("FailManifestWrite"));
    assert_eq!(fs::read(&manifest).unwrap(), original);
    assert!(!deployed("first").exists());
    fs::write(&manifest, [original.as_slice(), b"\n# external\n"].concat()).unwrap();
    assert!(
        p.save_with_reload(reload_fixture)
            .unwrap_err()
            .contains(".agent-env.toml")
    );
    let mut ledger = StateLedger::load(&root).unwrap();
    ledger.deployed.get_mut("last").unwrap().deployed_at = "2026-01-01T00:00:00Z".into();
    ledger.save(&acquire_lock(&root), &[]).unwrap();
    assert!(
        p.save_with_reload(reload_fixture)
            .unwrap_err()
            .contains(".agent-env.lock")
    );
    assert!(p.dirty() && !deployed("first").exists());
    let partial = p
        .commit(None, &mut FaultHook::FailAfterNthSkill(1), reload_fixture)
        .unwrap_err();
    assert!(
        partial.contains("FailAfterNthSkill")
            && partial.contains("first")
            && partial.contains("last")
    );
    assert_eq!(fs::read_to_string(deployed("first")).unwrap(), "one");
    assert_eq!(fs::read_to_string(deployed("last")).unwrap(), "one");
    assert!(
        p.edits
            .iter()
            .any(|edit| matches!(edit, MutationIntent::UpdateSkills(ids) if ids == &["last"]))
    );
    assert!(!p.plan.manifest_changed);
    p.save_with_reload(reload_fixture).unwrap();
    assert_eq!(fs::read_to_string(deployed("last")).unwrap(), "two");
    p.stage(MutationIntent::Sync { update: false }).unwrap();
    assert!(p.plan.skill_ops.is_empty());
    p.discard();
    for id in ["first", "last"] {
        fs::write(source.join(id).join("SKILL.md"), "three").unwrap();
    }
    reload_fixture(&mut p).unwrap();
    p.stage(MutationIntent::Sync { update: true }).unwrap();
    let manifest_before = fs::read(&manifest).unwrap();
    assert!(
        p.commit(None, &mut FaultHook::FailAfterNthSkill(1), reload_fixture)
            .is_err()
    );
    assert_eq!(fs::read(&manifest).unwrap(), manifest_before);
    assert_eq!(p.plan.skill_ops.len(), 1);
    assert_eq!(p.plan.skill_ops[0].skill, "last");
    p.save_with_reload(reload_fixture).unwrap();
    assert_eq!(fs::read_to_string(deployed("last")).unwrap(), "three");
    p.stage(MutationIntent::SetGitignore { enabled: false })
        .unwrap();
    p.save_with_reload(reload_fixture).unwrap();
    p.stage(MutationIntent::Sync { update: false }).unwrap();
    assert!(!p.plan.has_changes());
    let mut external = fs::read(&manifest).unwrap();
    external.extend_from_slice(b"# edited after Sync\n");
    fs::write(&manifest, &external).unwrap();
    assert!(
        p.save_with_reload(reload_fixture)
            .unwrap_err()
            .contains(".agent-env.toml")
    );
    assert!(p.dirty());
    assert_eq!(fs::read(&manifest).unwrap(), external);
}

#[test]
fn managed_native_file_and_skill_link_stay_at_open_snapshot_until_reload() {
    use agent_env::{
        fs_ops::ProjectLock,
        library::Kind,
        mcp::journal::{Fingerprint, State},
    };
    use agent_env_cli::tui::app::AppState;
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    let source = tmp.path().join("source");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&source).unwrap();
    fs::write(source.join("SKILL.md"), "fixture").unwrap();
    let catalog: Catalog = serde_json::from_value(serde_json::json!({
        "installed_agents": ["claude_code", "codex"],
        "skills":[{"name":"sample","path":source},{"name":"new","path":source}]
    }))
    .unwrap();
    let registry = tmp.path().join("agent-env");
    write_presets(&registry, "invalid = [");
    let mut desktop = Project::with_catalog(&root, catalog.clone(), registry.clone()).unwrap();
    assert!(!desktop.plan.warnings.is_empty());
    desktop.select_item(Kind::Skill, "sample", true).unwrap();
    desktop.save_with_reload(reload_fixture).unwrap();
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
    let mut desktop = Project::with_catalog(&root, catalog.clone(), registry.clone()).unwrap();
    desktop.select_item(Kind::Skill, "new", true).unwrap();
    assert!(desktop.save_with_reload(reload_fixture).is_err());
    desktop.select_item(Kind::Skill, "new", false).unwrap();
    assert!(!desktop.dirty());
    write_presets(&registry, "version = 1\n");
    reload_fixture(&mut desktop).unwrap();
    let mut terminal = AppState::new_with_protected(&root, catalog, None, vec![]).unwrap();
    terminal.set_mcp_registry_path(registry);
    let snapshot = desktop.plan.mcp.as_ref().unwrap().files[0]
        .snapshot
        .unwrap();
    let saved = fs::read(Manifest::path_in(&root)).unwrap();
    let ledger = fs::read(root.join(ProjectLock::REL_PATH)).unwrap();
    let link = root.join(".claude/skills/sample");
    fs::remove_file(&link).unwrap();
    fs::write(&native, "[mcp_servers.retired]\ncommand='changed'").unwrap();
    assert_eq!(desktop.library(), terminal.library);
    let edit = MutationIntent::EnableSkills(vec!["new".into()]);
    desktop.stage(edit.clone()).unwrap();
    assert!(!desktop.library()[&Kind::Skill]["sample"].repair);
    desktop.discard();
    assert!(!desktop.library()[&Kind::Skill]["sample"].repair);
    desktop.stage(edit).unwrap();
    assert_eq!(
        desktop.plan.mcp.as_ref().unwrap().files[0].snapshot,
        Some(snapshot)
    );
    let err = desktop.save_with_reload(reload_fixture).unwrap_err();
    assert!(err.contains("changed on disk"), "{err}");
    terminal.refresh_local().unwrap();
    assert!(terminal.library[&Kind::Skill]["sample"].repair);
    assert!(desktop.library()[&Kind::Skill]["sample"].repair);
    assert!(desktop.library()[&Kind::Skill]["new"].pending);
    assert_ne!(
        desktop.plan.mcp.as_ref().unwrap().files[0].snapshot,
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
fn native_mcp_collision_and_revised_edit_loss_require_a_fresh_save() {
    use agent_env::{library::Kind, mcp::plan::DeploymentStatus};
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
    let catalog: Catalog = serde_json::from_value(serde_json::json!({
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
    let mut project = Project::with_catalog(&root, catalog, registry).unwrap();
    project.select_item(Kind::McpServer, "tool", true).unwrap();
    let deployment = &project.plan.mcp.as_ref().unwrap().files[0].statuses;
    assert_eq!(deployment["tool"], DeploymentStatus::UnmanagedConflict);
    let message = project.save_with_reload(reload_fixture).unwrap_err();
    assert!(
        message.contains("unmanaged entry does not match"),
        "{message}"
    );
    assert!(!Manifest::path_in(&root).exists());
    assert!(!root.join(".agent-env.lock").exists());

    write_native("fixture");
    reload_fixture(&mut project).unwrap();
    assert!(matches!(
        project.save_with_reload(reload_fixture).unwrap(),
        SaveOutcome::Saved
    ));

    write_native("local-edit");
    reload_fixture(&mut project).unwrap();
    project
        .stage(MutationIntent::Sync { update: false })
        .unwrap();
    let SaveOutcome::Confirm(confirmation) = project.save_with_reload(reload_fixture).unwrap()
    else {
        panic!("restoring an edited native command should request approval");
    };
    write_native("fixture");
    let original = fs::read(&native).unwrap();
    let message = project
        .commit(Some(confirmation), &mut FaultHook::None, reload_fixture)
        .unwrap_err();
    assert!(message.contains("retry the action"), "{message}");
    assert!(project.dirty());
    assert_eq!(fs::read(&native).unwrap(), original);
    assert!(matches!(
        project.save_with_reload(reload_fixture).unwrap(),
        SaveOutcome::Saved
    ));
}

#[test]
fn project_edits_are_staged_and_saved_through_the_shared_engine() {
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
    let other = Project::with_catalog(second.path(), Catalog::default(), registry.clone()).unwrap();
    let mut p = Project::with_catalog(dir.path(), Catalog::default(), registry).unwrap();
    p.stage(p.mcp_edit(EnablePreset("research".into())))
        .unwrap();
    assert!(
        p.library()[&agent_env::library::Kind::McpServer]["lookup"]
            .draft
            .enabled
    );
    p.stage(p.mcp_edit(DisableServer("lookup".into()))).unwrap();
    assert!(!Manifest::path_in(dir.path()).exists());
    p.save_with_reload(reload_fixture).unwrap();
    let saved = Manifest::load(dir.path()).unwrap();
    assert_eq!(
        saved.presets.enabled_keys().collect::<Vec<_>>(),
        ["research"]
    );
    assert_eq!(saved.mcps.disabled_keys().collect::<Vec<_>>(), ["lookup"]);
    let terminal = agent_env_cli::tui::app::AppState::new_with_protected(
        dir.path(),
        Catalog::default(),
        None,
        vec![],
    )
    .unwrap();
    assert_eq!(terminal.manifest, p.plan.target_manifest);
    assert!(
        !other.library()[&agent_env::library::Kind::McpServer]["lookup"]
            .draft
            .enabled
    );
    assert!(!Manifest::path_in(second.path()).exists());
    p.stage(p.mcp_edit(EnableServer("lookup".into()))).unwrap();
    p.save_with_reload(reload_fixture).unwrap();
    assert_eq!(
        Manifest::load(dir.path())
            .unwrap()
            .mcps
            .enabled_keys()
            .collect::<Vec<_>>(),
        ["lookup"]
    );
    p.stage(MutationIntent::Sync { update: false }).unwrap();
    assert!(p.dirty());
    p.save_with_reload(reload_fixture).unwrap();
    assert!(!p.dirty());
}
#[test]
fn desktop_and_terminal_share_library_contract() {
    use agent_env::library::Kind::*;
    use agent_env::library::StatusFilter::*;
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
    let catalog: Catalog = serde_json::from_value(serde_json::json!({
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
    let mut desktop = Project::with_catalog(&root, catalog.clone(), registry.clone()).unwrap();
    let mut terminal = AppState::new_with_protected(&root, catalog, None, vec![]).unwrap();
    terminal.set_mcp_registry_path(registry);
    let rows = desktop.library();
    assert_eq!(rows, terminal.library);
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
        assert!(!row.pending);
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
    for edit in [
        MutationIntent::UpdateSkills(vec!["lookup".into()]),
        MutationIntent::EnablePresets(vec!["first".into()]),
    ] {
        desktop.stage(edit).unwrap();
        let rows = desktop.library();
        assert!(rows[&Skill]["lookup"].pending);
        assert!(!rows[&Skill]["lookup"].repair);
        assert!(!rows[&McpServer]["lookup-service"].pending);
    }
    assert!(desktop.library()[&Skill]["lookup"].draft.enabled);
    assert!(!desktop.library()[&Skill]["lookup"].draft.direct);
    for change in [
        DisableServer("inherited".into()),
        EnableServer("inherited".into()),
    ] {
        let edit = desktop.mcp_edit(change);
        desktop.stage(edit).unwrap();
    }
    let rows = desktop.library();
    let pinned = &rows[&McpServer]["inherited"];
    assert!(pinned.saved.enabled && pinned.draft.enabled && pinned.draft.direct);
    assert!(!pinned.saved.direct);
    assert!(pinned.pending);
    let remove = desktop.mcp_edit(commands::SelectionChange::DisablePreset("retired".into()));
    desktop.stage(remove).unwrap();
    let rows = desktop.library();
    let retired = &rows[&Preset]["retired"];
    assert!(retired.pending && retired.repair && !retired.draft.enabled);
}
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn missing_preset_cleanup_is_mcp_only_and_rechecks_registry() {
    use agent_env::library::Kind;
    use agent_env::mcp::registry::{
        Connection, Server,
        editor::{Edit, PresetMember, Snapshot},
    };
    use std::fs;

    let home = tempfile::tempdir().unwrap();
    let project_dir = tempfile::tempdir().unwrap();
    let path = home.path().join("agent-env");
    let source = home.path().join("skill-source");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("SKILL.md"), "fixture").unwrap();
    let catalog: Catalog = serde_json::from_value(serde_json::json!({
        "installed_agents": ["codex"],
        "skills": [{"name":"pending","path":source}],
    }))
    .unwrap();
    let server_def = |name: &str| Server {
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
    let mut project = Project::with_catalog(project_dir.path(), catalog, path).unwrap();
    project
        .stage(project.item_intent(Kind::Preset, preset.clone(), true))
        .unwrap();
    assert!(matches!(
        project.save_with_reload(reload_fixture).unwrap(),
        SaveOutcome::Saved
    ));
    project
        .stage(project.item_intent(Kind::McpServer, other.clone(), true))
        .unwrap();
    assert!(matches!(
        project.save_with_reload(reload_fixture).unwrap(),
        SaveOutcome::Saved
    ));
    let mut manifest = Manifest::load(project_dir.path()).unwrap();
    manifest.skills.enable("pending");
    manifest.save(project_dir.path(), &[]).unwrap();
    registry.save(Edit::DeletePreset(&preset)).unwrap();
    let removed = fs::read(&presets_file).unwrap();
    reload_fixture(&mut project).unwrap();
    let ids = project.missing_enabled(Kind::Preset);
    assert_eq!(ids, ["New preset".to_owned()].into());
    project
        .stage(project.disable_missing(Kind::Preset, ids.clone()))
        .unwrap();
    fs::write(&presets_file, original).unwrap();
    assert!(project.save_with_reload(reload_fixture).is_err());
    assert!(
        Manifest::load(project_dir.path())
            .unwrap()
            .presets
            .is_enabled("New preset")
    );
    project.discard();
    fs::write(&presets_file, removed).unwrap();
    reload_fixture(&mut project).unwrap();
    project
        .stage(project.disable_missing(Kind::Preset, ids))
        .unwrap();
    assert!(matches!(
        project.save_with_reload(reload_fixture).unwrap(),
        SaveOutcome::Saved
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
    use agent_env::library::{Kind, StatusFilter};
    use agent_env::mcp::journal::{EntryState, Ownership, Transition};
    use agent_env::mcp::plan::{Action, ActionKind, DeploymentStatus, FilePlan, Plan};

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
    let mut p = Project::with_catalog(tmp.path(), Catalog::default(), registry).unwrap();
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
            p.saved_plan.initial_manifest.mcps.clear();
            p.plan.target_manifest.mcps.clear();
        }
        p.saved_plan.mcp = Some(plan.clone());
        let rows = p.library();
        let row = &rows[&Kind::McpServer]["lookup"];
        assert_eq!(row.status(Kind::McpServer, &rows), label);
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
    use agent_env::library::Kind;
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

    let catalog: Catalog = serde_json::from_value(serde_json::json!({
        "installed_agents": ["codex"],
        "skills": [{"name": "sample", "path": source}],
    }))
    .unwrap();

    let mut project = Project::with_catalog(&root, catalog, registry.clone()).unwrap();
    project.select_item(Kind::Skill, "sample", true).unwrap();
    project
        .select_item(Kind::McpServer, "lookup", true)
        .unwrap();
    assert!(matches!(
        project.save_with_reload(reload_fixture).unwrap(),
        SaveOutcome::Saved
    ));
    let rows = project.library();
    assert!(!rows[&Kind::Skill]["sample"].repair);
    assert!(!rows[&Kind::McpServer]["lookup"].repair);

    // 1. Delete skill symlink -> repair restores it without confirmation.
    let link = root.join(".codex/skills/sample");
    fs::remove_file(&link).unwrap();
    reload_fixture(&mut project).unwrap();
    let rows = project.library();
    assert!(rows[&Kind::Skill]["sample"].repair);
    assert!(rows[&Kind::Skill]["sample"].can_sync());
    assert!(
        project
            .repair_detail(Kind::Skill, "sample", &rows)
            .unwrap()
            .contains("Missing link: .codex/skills/sample")
    );

    let intent = project.repair_item_intent(Kind::Skill, "sample".into());
    project.stage(intent).unwrap();
    assert!(matches!(
        project.save_with_reload(reload_fixture).unwrap(),
        SaveOutcome::Saved
    ));
    assert!(link.is_symlink());
    assert!(!project.library()[&Kind::Skill]["sample"].repair);

    // 2. Edit skill locally -> repair prompts confirmation, then overwrites on confirm.
    let local_md = root.join(".agents/skills/sample/SKILL.md");
    fs::write(&local_md, "# Locally edited\n").unwrap();
    reload_fixture(&mut project).unwrap();
    let rows = project.library();
    assert!(rows[&Kind::Skill]["sample"].repair);
    assert!(
        project
            .repair_detail(Kind::Skill, "sample", &rows)
            .unwrap()
            .contains("Locally edited")
    );

    let intent = project.repair_item_intent(Kind::Skill, "sample".into());
    project.stage(intent).unwrap();
    let SaveOutcome::Confirm(confirmation) = project.save_with_reload(reload_fixture).unwrap()
    else {
        panic!("expected confirmation before overwriting locally edited skill");
    };
    assert!(matches!(
        project
            .commit(Some(confirmation), &mut FaultHook::None, reload_fixture)
            .unwrap(),
        SaveOutcome::Saved
    ));
    assert_eq!(fs::read_to_string(&local_md).unwrap(), "# Central\n");
    assert!(!project.library()[&Kind::Skill]["sample"].repair);

    // 3. Update MCP server command in registry -> repair reconciles native config.
    write_server(
        &registry,
        "lookup",
        "version = 1\ntransport = \"stdio\"\ncommand = \"lookup-v2\"\n",
    );
    reload_fixture(&mut project).unwrap();
    let rows = project.library();
    assert!(rows[&Kind::McpServer]["lookup"].repair);
    assert!(rows[&Kind::McpServer]["lookup"].can_sync());
    assert!(
        project
            .repair_detail(Kind::McpServer, "lookup", &rows)
            .unwrap()
            .contains("Codex: Update native entry")
    );

    let intent = project.repair_item_intent(Kind::McpServer, "lookup".into());
    project.stage(intent).unwrap();
    assert!(matches!(
        project.save_with_reload(reload_fixture).unwrap(),
        SaveOutcome::Saved
    ));
    assert!(
        fs::read_to_string(root.join(".codex/config.toml"))
            .unwrap()
            .contains("lookup-v2")
    );
    assert!(!project.library()[&Kind::McpServer]["lookup"].repair);
}
