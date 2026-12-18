//! Acceptance Tests #4, #5, #6: concurrency, commit-time re-preflight, crash recovery, manifest-first.

mod common;

use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::symlink;

use agent_env::fs_ops::{LockOutcome, ProjectLock};
use agent_env::project::exec::{
    CommitOutcome, FaultHook, InjectedFault, commit_mutation_with_hook,
};
use agent_env::project::ledger::StateLedger;
use agent_env::project::manifest::Manifest;
use agent_env::project::plan::{
    plan_mutation_with_protected, plan_mutation_with_registry_and_protected,
};
use agent_env::project::{Request, SkillStatus, evaluate_project};
use agent_env::registry;
use agent_env::registry::Registry;
use agent_env_cli::tui::app::{AppState, ModalState};

fn assert_injected_fault(res: anyhow::Result<CommitOutcome>, name: &str) {
    match res {
        Err(err) => assert!(err.is::<InjectedFault>(), "unexpected error: {err:#}"),
        Ok(CommitOutcome::Partial { error, .. }) => {
            assert!(
                error.contains(&format!("injected fault: {name}")),
                "unexpected partial error: {error}"
            );
        }
        Ok(other) => panic!("expected injected fault '{name}', got {other:?}"),
    }
}

fn acquire_lock(root: &std::path::Path) -> ProjectLock {
    match ProjectLock::try_acquire(root, &[]).unwrap() {
        LockOutcome::Acquired(lock) => lock,
        LockOutcome::Blocked(blocker) => panic!("unexpected lock blocker: {blocker}"),
    }
}

#[test]
fn acceptance_4_concurrency_locked_replay_and_tui_re_preflight() {
    let ws = common::TestWorkspace::new();
    let s_a = ws.add_central_skill("skill-a", "# A\n");
    let s_b = ws.add_central_skill("skill-b", "# B\n");
    let catalog = Registry {
        installed_agents: ws.default_installed_agents(),
        skills: Registry::index_skills([s_a, s_b]),
        ..Registry::default()
    };
    ws.write_catalog_cli(&catalog);
    ws.write_presets("version = 1\n[presets.P]\nskills = [\"skill-a\", \"skill-b\"]\n");

    // (a-1) Parallel CLI enable skill-a & enable skill-b: either both survive or one gets clean
    // lock contention error with zero lost updates.
    let c1 = ws.spawn_cli(&["enable", "skill-a"]);
    let c2 = ws.spawn_cli(&["enable", "skill-b"]);
    let o1 = c1.wait_with_output().unwrap();
    let o2 = c2.wait_with_output().unwrap();
    assert!(
        o1.status.success() || o2.status.success(),
        "at least one concurrent caller must succeed"
    );
    let final_manifest = Manifest::load(&ws.project).unwrap();
    if o1.status.success() {
        assert!(final_manifest.skills.is_enabled("skill-a"));
    }
    if o2.status.success() {
        assert!(final_manifest.skills.is_enabled("skill-b"));
    }

    // (a-2) Replay a TUI commit after CLI modifies manifest
    let ws2 = common::TestWorkspace::new();
    let sa = ws2.add_central_skill("skill-a", "# A\n");
    let sb = ws2.add_central_skill("skill-b", "# B\n");
    let cat2 = Registry {
        installed_agents: ws2.default_installed_agents(),
        skills: Registry::index_skills([sa, sb]),
        ..Registry::default()
    };
    ws2.write_catalog_cli(&cat2);

    let plan_b = plan_mutation_with_protected(
        &ws2.project,
        &cat2,
        &Request::enable_skills(["skill-b"]),
        &[],
    )
    .unwrap();
    // CLI enables skill-a concurrently
    assert!(ws2.run_cli(&["enable", "skill-a"]).status.success());

    // Replay merges both edits.
    let stale_out = commit_mutation_with_hook(
        &ws2.project,
        &cat2,
        &plan_b,
        None,
        false,
        &[],
        &mut FaultHook::None,
    )
    .unwrap();
    assert!(matches!(stale_out, CommitOutcome::Applied(_)));
    assert!(
        Manifest::load(&ws2.project)
            .unwrap()
            .skills
            .is_enabled("skill-a")
    );

    assert!(
        Manifest::load(&ws2.project)
            .unwrap()
            .skills
            .is_enabled("skill-b")
    );
    // (b) TUI preset disable {skill-a, skill-b} where skill-a is modified & skill-b is clean;
    // modify skill-b on disk while dialog is open -> Phase 3a aborts with zero writes and
    // returns revised confirmation listing BOTH {skill-a, skill-b}.
    let ws3 = common::TestWorkspace::new();
    let sa3 = ws3.add_central_skill("skill-a", "# A\n");
    let sb3 = ws3.add_central_skill("skill-b", "# B\n");
    let cat3 = Registry {
        installed_agents: ws3.default_installed_agents(),
        skills: Registry::index_skills([sa3, sb3]),
        ..Registry::default()
    };
    ws3.write_catalog_cli(&cat3);
    let reg3 = ws3.write_presets("version = 1\n[presets.P]\nskills = [\"skill-a\", \"skill-b\"]\n");
    assert!(ws3.run_cli(&["preset", "enable", "P"]).status.success());
    fs::write(
        ws3.project.join(".agents/skills/skill-a/SKILL.md"),
        "# Mod A\n",
    )
    .unwrap();

    let mut app3 = AppState::new_with_protected(&ws3.project, cat3, None, vec![]).unwrap();
    app3.set_mcp_registry_path(reg3);
    app3.apply_change(Request::disable_presets(["P"]));

    match &app3.modal {
        ModalState::Confirm {
            blockers, revised, ..
        } => {
            assert!(!*revised);
            assert_eq!(blockers.len(), 1);
            assert_eq!(blockers[0].skill(), "skill-a");
        }
        other => panic!("expected Confirm modal, got {other:?}"),
    }

    let b_md = ws3.project.join(".agents/skills/skill-b/SKILL.md");
    let mut hook = FaultHook::BeforeLockRePreflight(Some(Box::new(move || {
        fs::write(&b_md, "# Mod B while dialog open\n").unwrap();
        Ok(())
    })));
    app3.confirm_modal_with_hook(&mut hook);

    match &app3.modal {
        ModalState::Confirm {
            blockers, revised, ..
        } => {
            assert!(*revised);
            let skills: HashSet<_> = blockers.iter().map(|b| b.skill().to_string()).collect();
            assert!(skills.contains("skill-a"));
            assert!(skills.contains("skill-b"));
        }
        other => panic!("expected revised Confirm modal, got {other:?}"),
    }
    // Zero writes occurred during revised re-preflight
    assert!(ws3.project.join(".agents/skills/skill-a").is_dir());
    assert!(ws3.project.join(".agents/skills/skill-b").is_dir());
    assert!(
        Manifest::load(&ws3.project)
            .unwrap()
            .presets
            .is_enabled("P")
    );

    // Lock contention test via ProjectLock (even with --force, Phase 3a aborts on LockHeld)
    let _lock = acquire_lock(&ws3.project);
    let blocked_cli = ws3.run_cli(&["--force", "disable", "skill-a"]);
    assert!(!blocked_cli.status.success());
    let locked_err = String::from_utf8_lossy(&blocked_cli.stderr);
    assert!(locked_err.contains("lock"));
    assert!(!locked_err.contains("--force"));
    assert!(ws3.project.join(".agents/skills/skill-a").is_dir());
}

#[test]
fn acceptance_5_and_6_crash_recovery_mid_swap_staging_and_manifest_first() {
    let ws = common::TestWorkspace::new();
    let s1 = ws.add_central_skill("s1", "# S1 v1\n");
    let s2 = ws.add_central_skill("s2", "# S2 v1\n");
    let catalog = Registry {
        installed_agents: ws.default_installed_agents(),
        skills: Registry::index_skills([s1, s2]),
        ..Registry::default()
    };
    ws.write_catalog_cli(&catalog);
    let reg_path = ws.write_presets("version = 1\n[presets.P]\nskills = [\"s1\", \"s2\"]\n");
    let loaded_reg = registry::load(&reg_path).unwrap();

    // #6(a): FailManifestWrite during preset enable leaves zero copies, symlinks, or ledger
    let p_enable = plan_mutation_with_registry_and_protected(
        &ws.project,
        &catalog,
        &Request::enable_presets(["P"]),
        Some(&reg_path),
        &[],
    )
    .unwrap();
    let err = commit_mutation_with_hook(
        &ws.project,
        &catalog,
        &p_enable,
        None,
        false,
        &[],
        &mut FaultHook::FailManifestWrite,
    )
    .unwrap_err();
    assert!(err.is::<InjectedFault>());
    assert!(!Manifest::path_in(&ws.project).exists());
    assert!(!ws.project.join(".agents/skills/s1").exists());
    assert_eq!(
        StateLedger::load(&ws.project).unwrap(),
        StateLedger::default()
    );

    // #6(b): FailAfterNthSkill(1) -> manifest written, s1 deployed, s2 missing -> sync converges
    assert_injected_fault(
        commit_mutation_with_hook(
            &ws.project,
            &catalog,
            &p_enable,
            None,
            false,
            &[],
            &mut FaultHook::FailAfterNthSkill(1),
        ),
        "FailAfterNthSkill(1)",
    );
    assert!(Manifest::path_in(&ws.project).is_file());
    assert!(ws.project.join(".agents/skills/s1").is_dir());
    assert!(!ws.project.join(".agents/skills/s2").exists());

    assert!(ws.run_cli(&["sync"]).status.success());
    assert!(ws.project.join(".agents/skills/s2").is_dir());

    // Upgrade both skills to v2 in library
    fs::write(ws.central_lib.join("s1/SKILL.md"), "# S1 v2\n").unwrap();
    fs::write(ws.central_lib.join("s2/SKILL.md"), "# S2 v2\n").unwrap();

    // User-authored .old-review-notes/SKILL.md must survive staging recovery!
    let notes = ws.project.join(".agents/skills/.old-review-notes");
    fs::create_dir_all(&notes).unwrap();
    fs::write(notes.join("SKILL.md"), "# Important review notes\n").unwrap();

    // #5 mid-swap: AbortBetweenSwapRenames("s1")
    let p_upd = plan_mutation_with_registry_and_protected(
        &ws.project,
        &catalog,
        &Request::sync_update(),
        Some(&reg_path),
        &[],
    )
    .unwrap();
    assert_injected_fault(
        commit_mutation_with_hook(
            &ws.project,
            &catalog,
            &p_upd,
            None,
            false,
            &[],
            &mut FaultHook::AbortBetweenSwapRenames("s1".into()),
        ),
        "AbortBetweenSwapRenames(s1)",
    );
    assert!(!ws.project.join(".agents/skills/s1").exists());

    let staged = || {
        fs::read_dir(ws.project.join(".agents/skills"))
            .unwrap()
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".agent-env-")
            })
            .count()
    };
    assert_eq!(staged(), 2);
    assert!(ws.run_cli(&["sync"]).status.success());
    assert_eq!(
        fs::read_to_string(ws.project.join(".agents/skills/s1/SKILL.md")).unwrap(),
        "# S1 v2\n"
    );
    assert_eq!(
        fs::read_to_string(ws.project.join(".agents/skills/s2/SKILL.md")).unwrap(),
        "# S2 v1\n"
    );
    assert!(notes.join("SKILL.md").is_file());
    assert_eq!(staged(), 0);
    // #5(a): AbortAfterCopySwap on s2 -> classified as NeedRepair, repaired by plain sync without --force
    let p_upd_s2 = plan_mutation_with_registry_and_protected(
        &ws.project,
        &catalog,
        &Request::update_skills(["s2"]),
        Some(&reg_path),
        &[],
    )
    .unwrap();
    assert_injected_fault(
        commit_mutation_with_hook(
            &ws.project,
            &catalog,
            &p_upd_s2,
            None,
            false,
            &[],
            &mut FaultHook::AbortAfterCopySwap("s2".into()),
        ),
        "AbortAfterCopySwap(s2)",
    );
    let st = evaluate_project(
        &ws.project,
        &catalog,
        loaded_reg.as_ref(),
        &Manifest::load(&ws.project).unwrap(),
        &StateLedger::load(&ws.project).unwrap(),
    )
    .unwrap();
    assert!(matches!(
        st.skills["s2"].status,
        SkillStatus::EnabledNeedRepair(_)
    ));
    assert!(ws.run_cli(&["sync"]).status.success());

    // #5(c): v3 update interrupted after s1, plus missing symlink on untouched s2 ->
    // plain sync repairs symlink while preserving s2's deployed_hash & Outdated status.
    fs::write(ws.central_lib.join("s1/SKILL.md"), "# S1 v3\n").unwrap();
    fs::write(ws.central_lib.join("s2/SKILL.md"), "# S2 v3\n").unwrap();
    let p_upd3 = plan_mutation_with_registry_and_protected(
        &ws.project,
        &catalog,
        &Request::sync_update(),
        Some(&reg_path),
        &[],
    )
    .unwrap();
    assert_injected_fault(
        commit_mutation_with_hook(
            &ws.project,
            &catalog,
            &p_upd3,
            None,
            false,
            &[],
            &mut FaultHook::FailAfterNthSkill(1),
        ),
        "FailAfterNthSkill(1)",
    );

    let s2_hash_before = StateLedger::load(&ws.project).unwrap().deployed["s2"]
        .content_hash
        .clone();
    fs::remove_file(ws.project.join(".codex/skills/s2")).unwrap();

    assert!(ws.run_cli(&["sync"]).status.success());
    assert!(ws.project.join(".codex/skills/s2").is_symlink());
    let s2_hash_after = StateLedger::load(&ws.project).unwrap().deployed["s2"]
        .content_hash
        .clone();
    assert_eq!(s2_hash_before, s2_hash_after);
    let st_mid = evaluate_project(
        &ws.project,
        &catalog,
        loaded_reg.as_ref(),
        &Manifest::load(&ws.project).unwrap(),
        &StateLedger::load(&ws.project).unwrap(),
    )
    .unwrap();
    assert_eq!(st_mid.skills["s2"].status, SkillStatus::EnabledOutdated);

    assert!(ws.run_cli(&["sync", "--update"]).status.success());
    assert_eq!(
        fs::read_to_string(ws.project.join(".agents/skills/s2/SKILL.md")).unwrap(),
        "# S2 v3\n"
    );

    // #5(b): AbortBeforeDirDelete & AbortAfterDirDelete during disable s1 (with dangling symlink)
    let p_dis1 = plan_mutation_with_registry_and_protected(
        &ws.project,
        &catalog,
        &Request::disable_skills(["s1"]),
        Some(&reg_path),
        &[],
    )
    .unwrap();
    assert_injected_fault(
        commit_mutation_with_hook(
            &ws.project,
            &catalog,
            &p_dis1,
            None,
            false,
            &[],
            &mut FaultHook::AbortBeforeDirDelete("s1".into()),
        ),
        "AbortBeforeDirDelete(s1)",
    );
    assert!(ws.project.join(".agents/skills/s1").is_dir());
    assert!(ws.run_cli(&["disable", "s1"]).status.success());
    assert!(!ws.project.join(".agents/skills/s1").exists());
    assert!(
        !StateLedger::load(&ws.project)
            .unwrap()
            .deployed
            .contains_key("s1")
    );

    // AbortAfterDirDelete on s2 while leaving a dangling symlink -> sync cleans up cleanly
    let p_dis2 = plan_mutation_with_registry_and_protected(
        &ws.project,
        &catalog,
        &Request::disable_skills(["s2"]),
        Some(&reg_path),
        &[],
    )
    .unwrap();
    assert_injected_fault(
        commit_mutation_with_hook(
            &ws.project,
            &catalog,
            &p_dis2,
            None,
            false,
            &[],
            &mut FaultHook::AbortAfterDirDelete("s2".into()),
        ),
        "AbortAfterDirDelete(s2)",
    );
    assert!(!ws.project.join(".agents/skills/s2").exists());
    assert!(
        StateLedger::load(&ws.project)
            .unwrap()
            .deployed
            .contains_key("s2")
    );

    // Simulate a dangling managed symlink left behind from an interrupted unlink
    symlink(
        "../../.agents/skills/s2",
        ws.project.join(".codex/skills/s2"),
    )
    .unwrap();

    assert!(ws.run_cli(&["sync"]).status.success());
    assert!(!ws.project.join(".codex/skills/s2").exists());
    assert!(
        !StateLedger::load(&ws.project)
            .unwrap()
            .deployed
            .contains_key("s2")
    );
}
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn mcp_retries_before_and_after_native_rename_without_losing_ownership() {
    use std::os::unix::fs::PermissionsExt;

    use agent_env::project::exec::InjectedFault;
    use agent_env::project::manifest::Manifest;
    use agent_env::project::mcp::exec::{
        Approval, FaultPoint, apply_locked, apply_locked_with_hook,
    };
    use agent_env::project::mcp::journal::{STATE_PATH, State};
    use agent_env::project::mcp::plan::{ActionKind, plan};

    for point in [
        FaultPoint::AfterStageCreation,
        FaultPoint::BeforeRename,
        FaultPoint::AfterRename,
        FaultPoint::BeforeFinalize,
    ] {
        let ws = common::TestWorkspace::new();
        let config_home = ws.home.join(".config");
        let registry = config_home.join("agent-env");
        common::write_server_file(
            &registry,
            "example",
            "version = 1\ntransport = \"stdio\"\ncommand = \"fixture-command\"\n",
        );
        let catalog = agent_env::registry::Registry {
            installed_agents: ["codex".into()].into_iter().collect(),
            ..Default::default()
        };
        let mut manifest = Manifest::new(catalog.installed_agents.clone());
        manifest.mcps.enable("example");
        manifest.save(&ws.project, &[]).unwrap();
        ws.write_catalog_cli(&catalog);
        let native = ws.project.join(".codex/config.toml");
        let journal_path = ws.project.join(STATE_PATH);
        let preview = plan(&ws.project, &registry, &manifest, &catalog, &[]);
        assert!(preview.blockers.is_empty(), "{:?}", preview.blockers);
        assert!(!native.exists());

        {
            let lock = acquire_lock(&ws.project);
            let interrupted = apply_locked_with_hook(
                &ws.project,
                &[],
                &preview,
                Approval::None,
                &lock,
                |boundary, _| {
                    if point == boundary {
                        Err(anyhow::Error::new(InjectedFault(format!("{point:?}"))))
                    } else {
                        Ok(())
                    }
                },
            );
            assert!(
                interrupted.failure.is_some(),
                "failed to interrupt at {point:?}"
            );
        }
        let journal = State::load(&ws.project, &[]).unwrap();
        assert!(journal.owned["codex"]["example"].pending.is_some());
        let landed = matches!(point, FaultPoint::AfterRename | FaultPoint::BeforeFinalize);
        assert_eq!(native.exists(), landed);
        let stage = mcp_stage(&native);
        if !landed {
            assert_eq!(
                std::fs::metadata(stage.as_ref().unwrap())
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        let before_preview = std::fs::read(&journal_path).unwrap();
        let retry = plan(&ws.project, &registry, &manifest, &catalog, &[]);
        assert_eq!(
            retry.files[0].actions[0].kind,
            if landed {
                ActionKind::Recover
            } else {
                ActionKind::Create
            }
        );
        if landed {
            let native_before_preview = fs::read(&native).unwrap();
            for args in [&["status"][..], &["list"], &["sync", "--dry-run"]] {
                let output = std::process::Command::new(common::bin())
                    .env("HOME", &ws.home)
                    .env("PATH", &ws.bin_dir)
                    .env("SHELL", &ws.fake_shell)
                    .env("XDG_CONFIG_HOME", &config_home)
                    .arg("--project")
                    .arg(&ws.project)
                    .arg("--skills-manager-cli")
                    .arg(&ws.cli_script)
                    .args(args)
                    .output()
                    .unwrap();
                assert!(
                    output.status.success(),
                    "{args:?}: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
                assert!(
                    String::from_utf8_lossy(&output.stdout)
                        .contains("Recover ownership for MCP server 'example' for Codex")
                );
                assert_eq!(fs::read(&native).unwrap(), native_before_preview);
                assert_eq!(fs::read(&journal_path).unwrap(), before_preview);
            }
        }
        assert_eq!(std::fs::read(&journal_path).unwrap(), before_preview);
        let lock = acquire_lock(&ws.project);
        let applied = apply_locked(&ws.project, &[], &retry, Approval::None, &lock);
        assert!(applied.failure.is_none(), "{:?}", applied.failure);
        assert!(mcp_stage(&native).is_none());
        assert!(State::load(&ws.project, &[]).unwrap().owned["codex"].contains_key("example"));
        assert!(!plan(&ws.project, &registry, &manifest, &catalog, &[]).has_changes());
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn mcp_relinquishes_one_conflict_and_keeps_the_other_completed_entry() {
    use agent_env::project::exec::InjectedFault;
    use agent_env::project::manifest::Manifest;
    use agent_env::project::mcp::commands::{apply_relinquishment, review_relinquishment};
    use agent_env::project::mcp::exec::{Approval, FaultPoint, apply_locked_with_hook};
    use agent_env::project::mcp::journal::State;
    use agent_env::project::mcp::plan::{ActionKind, plan};

    let ws = common::TestWorkspace::new();
    let config_home = ws.home.join(".config");
    let registry = config_home.join("agent-env");
    common::write_server_file(
        &registry,
        "first",
        "version = 1\ntransport = \"stdio\"\ncommand = \"first-command\"\n",
    );
    common::write_server_file(
        &registry,
        "second",
        "version = 1\ntransport = \"stdio\"\ncommand = \"second-command\"\n",
    );
    let catalog = agent_env::registry::Registry {
        installed_agents: ["codex".into()].into_iter().collect(),
        ..Default::default()
    };
    let mut manifest = Manifest::new(catalog.installed_agents.clone());
    manifest.mcps.enable("first");
    manifest.mcps.enable("second");
    manifest.save(&ws.project, &[]).unwrap();
    ws.write_catalog_cli(&catalog);
    let first = plan(&ws.project, &registry, &manifest, &catalog, &[]);
    {
        let lock = acquire_lock(&ws.project);
        let interrupted = apply_locked_with_hook(
            &ws.project,
            &[],
            &first,
            Approval::None,
            &lock,
            |boundary, _| {
                if boundary == FaultPoint::AfterRename {
                    Err(anyhow::Error::new(InjectedFault("after rename".into())))
                } else {
                    Ok(())
                }
            },
        );
        assert!(interrupted.failure.is_some());
    }
    let native = ws.project.join(".codex/config.toml");
    let edited = std::fs::read_to_string(&native)
        .unwrap()
        .replace("second-command", "manual-command");
    std::fs::write(&native, &edited).unwrap();
    let retry = plan(&ws.project, &registry, &manifest, &catalog, &[]);
    assert!(
        retry
            .blockers
            .iter()
            .any(|blocker| blocker.contains("second"))
    );
    assert!(
        retry.files[0]
            .actions
            .iter()
            .any(|a| a.server == "first" && a.kind == ActionKind::Recover)
    );
    let review = review_relinquishment(&ws.project, &[], "codex", "second").unwrap();
    let edited = edited.replace("manual-command", "edited-during-review");
    fs::write(&native, &edited).unwrap();
    let stale = apply_relinquishment(review, &[], Approval::Confirmed).unwrap_err();
    assert!(stale.to_string().contains("entry changed"));
    assert!(
        State::load(&ws.project, &[]).unwrap().owned["codex"]["second"]
            .pending
            .is_some()
    );
    let run = |args: &[&str]| {
        std::process::Command::new(common::bin())
            .env("HOME", &ws.home)
            .env("PATH", &ws.bin_dir)
            .env("SHELL", &ws.fake_shell)
            .env("XDG_CONFIG_HOME", &config_home)
            .arg("--project")
            .arg(&ws.project)
            .arg("--skills-manager-cli")
            .arg(&ws.cli_script)
            .args(args)
            .output()
            .unwrap()
    };
    let without_confirmation = run(&["relinquish", "codex", "second"]);
    assert!(!without_confirmation.status.success());
    assert!(
        State::load(&ws.project, &[]).unwrap().owned["codex"]["second"]
            .pending
            .is_some()
    );
    let relinquished = run(&["relinquish", "codex", "second", "--force"]);
    assert!(
        relinquished.status.success(),
        "{}",
        String::from_utf8_lossy(&relinquished.stderr)
    );
    let reviewed = run(&["sync", "--dry-run"]);
    assert!(!reviewed.status.success());
    let output = format!(
        "{}{}",
        String::from_utf8_lossy(&reviewed.stdout),
        String::from_utf8_lossy(&reviewed.stderr)
    );
    assert!(
        output.contains("unmanaged") && output.contains("second"),
        "{output}"
    );
    for args in [&["disable", "second"][..], &["sync"]] {
        let result = run(args);
        assert!(
            result.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    assert_eq!(std::fs::read_to_string(&native).unwrap(), edited);
    let state = State::load(&ws.project, &[]).unwrap();
    assert!(state.owned["codex"].contains_key("first"));
    assert!(!state.owned["codex"].contains_key("second"));
    assert!(state.owned["codex"]["first"].pending.is_none());
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn mcp_late_second_file_conflict_keeps_first_file_and_its_ownership() {
    use agent_env::project::manifest::Manifest;
    use agent_env::project::mcp::exec::{
        Approval, FaultPoint, apply_locked, apply_locked_with_hook,
    };
    use agent_env::project::mcp::journal::State;
    use agent_env::project::mcp::plan::plan;

    let ws = common::TestWorkspace::new();
    let registry = ws.home.join("agent-env");
    common::write_server_file(
        &registry,
        "example",
        "version = 1\ntransport = 'stdio'\ncommand = 'fixture'\n",
    );
    let catalog = agent_env::registry::Registry {
        installed_agents: ws.default_installed_agents(),
        ..Default::default()
    };
    let mut manifest = Manifest::new(catalog.installed_agents.clone());
    manifest.mcps.enable("example");
    let first_plan = plan(&ws.project, &registry, &manifest, &catalog, &[]);
    assert_eq!(first_plan.files.len(), 2);
    assert!(first_plan.blockers.is_empty());
    let second_path = ws.project.join(".mcp.json");
    let unrelated = br#"{"unrelated":true}"#;
    let lock = acquire_lock(&ws.project);
    let partial = apply_locked_with_hook(
        &ws.project,
        &[],
        &first_plan,
        Approval::None,
        &lock,
        |point, target| {
            if point == FaultPoint::BeforeFile && target == "claude_code" {
                std::fs::write(&second_path, unrelated).unwrap();
            }
            Ok(())
        },
    );
    assert!(partial.failure.is_some());
    assert_eq!(partial.completed[0].0, "codex");
    assert_eq!(partial.pending[0].0, "claude_code");
    assert_eq!(std::fs::read(&second_path).unwrap(), unrelated);
    let state = State::load(&ws.project, &[]).unwrap();
    assert!(state.owned.contains_key("codex"));
    assert!(!state.owned.contains_key("claude_code"));

    let retry = plan(&ws.project, &registry, &manifest, &catalog, &[]);
    let completed = apply_locked(&ws.project, &[], &retry, Approval::None, &lock);
    assert!(completed.failure.is_none(), "{:?}", completed.failure);
    let updated: serde_json::Value =
        serde_json::from_slice(&std::fs::read(second_path).unwrap()).unwrap();
    assert_eq!(updated["unrelated"], true);
    assert_eq!(updated["mcpServers"]["example"]["command"], "fixture");
    assert!(!plan(&ws.project, &registry, &manifest, &catalog, &[]).has_changes());
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn mcp_retry_requires_fresh_approval_without_persisting_native_credentials() {
    use agent_env::project::manifest::Manifest;
    use agent_env::project::mcp::exec::{
        Approval, FaultPoint, apply_locked, apply_locked_with_hook,
    };
    use agent_env::project::mcp::journal::{STATE_PATH, State};
    use agent_env::project::mcp::plan::plan;

    let ws = common::TestWorkspace::new();
    let registry = ws.home.join("agent-env");
    common::write_server_file(
        &registry,
        "remote",
        "version = 1\ntransport = 'http'\nurl = 'https://example.test/mcp'\n",
    );
    let catalog = agent_env::registry::Registry {
        installed_agents: ["codex".into()].into_iter().collect(),
        ..Default::default()
    };
    let lock = acquire_lock(&ws.project);
    let mut manifest = Manifest::new(catalog.installed_agents.clone());
    manifest.mcps.enable("remote");
    let first = plan(&ws.project, &registry, &manifest, &catalog, &[]);
    assert!(
        apply_locked(&ws.project, &[], &first, Approval::None, &lock)
            .failure
            .is_none()
    );
    let native = ws.project.join(".codex/config.toml");
    let literal = "fixture-authorization-secret";
    let modified = format!(
        "[mcp_servers.remote]\nurl = 'https://example.test/mcp'\nhttp_headers = {{ Authorization = '{literal}' }}\n"
    );
    std::fs::write(&native, &modified).unwrap();
    manifest.mcps.disable("remote");
    let removal = plan(&ws.project, &registry, &manifest, &catalog, &[]);
    assert_eq!(removal.confirmable_blockers().len(), 1);
    assert!(!format!("{removal:?}").contains(literal));
    let interrupted = apply_locked_with_hook(
        &ws.project,
        &[],
        &removal,
        Approval::Confirmed,
        &lock,
        |boundary, _| {
            if boundary == FaultPoint::BeforeRename {
                std::fs::write(&native, format!("model = 'external-edit'\n{modified}")).unwrap();
            }
            Ok(())
        },
    );
    assert!(
        interrupted
            .failure
            .unwrap()
            .to_string()
            .contains("changed on disk")
    );
    assert!(
        std::fs::read_to_string(&native)
            .unwrap()
            .contains("external-edit")
    );
    let journal = std::fs::read_to_string(ws.project.join(STATE_PATH)).unwrap();
    assert!(!journal.contains(literal));
    assert!(
        State::load(&ws.project, &[]).unwrap().owned["codex"]["remote"]
            .pending
            .is_some()
    );
    let retry = plan(&ws.project, &registry, &manifest, &catalog, &[]);
    assert!(!journal.contains("approved"));
    assert!(!retry.confirmable_blockers().is_empty());
    assert!(
        apply_locked(&ws.project, &[], &retry, Approval::None, &lock)
            .failure
            .is_some()
    );
    assert!(
        apply_locked(&ws.project, &[], &retry, Approval::Confirmed, &lock)
            .failure
            .is_none()
    );
    assert!(native.exists());
    let updated = std::fs::read_to_string(&native).unwrap();
    assert!(!updated.contains(literal));
    assert!(updated.contains("external-edit"));
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn mcp_recovers_managed_update_and_can_relinquish_a_deleted_entry() {
    use agent_env::project::mcp::commands::relinquish;
    use agent_env::project::mcp::exec::{
        Approval, FaultPoint, apply_locked, apply_locked_with_hook,
    };
    use agent_env::project::mcp::journal::State;
    use agent_env::project::mcp::plan::{ActionKind, plan};

    let ws = common::TestWorkspace::new();
    let registry = ws.home.join("agent-env");
    let set_definition = |command| {
        common::write_server_file(
            &registry,
            "example",
            &format!("version = 1\ntransport = 'stdio'\ncommand = '{command}'\n"),
        );
    };
    let catalog = Registry {
        installed_agents: ["codex".into()].into_iter().collect(),
        ..Registry::default()
    };
    let mut manifest = Manifest::new(catalog.installed_agents.clone());
    manifest.mcps.enable("example");
    let native = ws.project.join(".codex/config.toml");
    set_definition("first");
    {
        let lock = acquire_lock(&ws.project);
        let create = plan(&ws.project, &registry, &manifest, &catalog, &[]);
        assert!(
            apply_locked(&ws.project, &[], &create, Approval::None, &lock)
                .failure
                .is_none()
        );
    }
    let interrupted_update = |command| {
        set_definition(command);
        let lock = acquire_lock(&ws.project);
        let update = plan(&ws.project, &registry, &manifest, &catalog, &[]);
        assert_eq!(update.files[0].actions[0].kind, ActionKind::Update);
        let result = apply_locked_with_hook(
            &ws.project,
            &[],
            &update,
            Approval::None,
            &lock,
            |point, _| {
                if point == FaultPoint::AfterRename {
                    Err(anyhow::Error::new(InjectedFault(
                        "after managed update".into(),
                    )))
                } else {
                    Ok(())
                }
            },
        );
        assert!(result.failure.is_some());
        assert!(fs::read_to_string(&native).unwrap().contains(command));
    };
    set_definition("second");
    {
        let lock = acquire_lock(&ws.project);
        let update = plan(&ws.project, &registry, &manifest, &catalog, &[]);
        let initial_bytes = fs::read_to_string(&native).unwrap();
        let obsolete = apply_locked_with_hook(
            &ws.project,
            &[],
            &update,
            Approval::None,
            &lock,
            |point, _| {
                if point == FaultPoint::BeforeRename {
                    fs::write(
                        &native,
                        format!("model = 'concurrent-edit'\n{initial_bytes}"),
                    )
                    .unwrap();
                }
                Ok(())
            },
        );
        assert!(
            obsolete
                .failure
                .unwrap()
                .to_string()
                .contains("changed on disk")
        );
        let live = fs::read_to_string(&native).unwrap();
        assert!(live.contains("concurrent-edit") && live.contains("first"));
    }
    interrupted_update("second");
    assert!(
        fs::read_to_string(&native)
            .unwrap()
            .contains("concurrent-edit")
    );
    {
        let retry = plan(&ws.project, &registry, &manifest, &catalog, &[]);
        assert_eq!(retry.files[0].actions[0].kind, ActionKind::Recover);
        assert!(retry.files[0].changes.is_empty());
        let lock = acquire_lock(&ws.project);
        assert!(
            apply_locked(&ws.project, &[], &retry, Approval::None, &lock)
                .failure
                .is_none()
        );
        assert!(!plan(&ws.project, &registry, &manifest, &catalog, &[]).has_changes());
    }

    interrupted_update("third");
    let edited = b"model = 'concurrent-edit'\n".to_vec();
    fs::write(&native, &edited).unwrap();
    let conflict = plan(&ws.project, &registry, &manifest, &catalog, &[]);
    assert!(
        conflict
            .blockers
            .iter()
            .any(|blocker| blocker.contains("conflicted interrupted write")
                && blocker.contains("agent-env relinquish codex example"))
    );
    relinquish(&ws.project, &[], "codex", "example", Approval::Confirmed).unwrap();
    assert_eq!(fs::read(&native).unwrap(), edited);
    manifest.mcps.disable("example");
    {
        let lock = acquire_lock(&ws.project);
        let retry = plan(&ws.project, &registry, &manifest, &catalog, &[]);
        assert!(retry.blockers.is_empty());
        assert!(
            apply_locked(&ws.project, &[], &retry, Approval::None, &lock)
                .failure
                .is_none()
        );
    }
    let state = State::load(&ws.project, &[]).unwrap();
    assert!(state.owned.is_empty());
    assert_eq!(fs::read(&native).unwrap(), edited);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn combined_workspace_and_mcp_cli_contend_and_retry_completes_both_domains() {
    use std::process::Command;

    let ws = common::TestWorkspace::new();
    let config_home = ws.home.join(".config");
    let registry = config_home.join("agent-env");
    common::write_server_file(
        &registry,
        "example",
        "version = 1\ntransport = 'stdio'\ncommand = 'fixture'\n",
    );
    let catalog = Registry {
        installed_agents: ws.default_installed_agents(),
        skills: Registry::index_skills([ws.add_central_skill("skill-a", "# Skill")]),
        ..Registry::default()
    };
    ws.write_catalog_cli(&catalog);
    let mut manifest = Manifest::new(catalog.installed_agents.clone());
    manifest.mcps.enable("example");
    manifest.save(&ws.project, &[]).unwrap();
    let request = Request::enable_skills(["skill-a"]);
    let preview = plan_mutation_with_registry_and_protected(
        &ws.project,
        &catalog,
        &request,
        Some(&registry),
        &[],
    )
    .unwrap();
    let project = ws.project.clone();
    let home = ws.home.clone();
    let bin_dir = ws.bin_dir.clone();
    let fake_shell = ws.fake_shell.clone();
    let fixture = ws.cli_script.clone();
    let invoke_sync = move || {
        Command::new(common::bin())
            .env("HOME", &home)
            .env("PATH", &bin_dir)
            .env("SHELL", &fake_shell)
            .env("XDG_CONFIG_HOME", &config_home)
            .arg("--project")
            .arg(&project)
            .arg("--skills-manager-cli")
            .arg(&fixture)
            .args(["sync"])
            .output()
            .unwrap()
    };
    let mut hook = FaultHook::AfterLockedRePreflight(Some(Box::new(move || {
        let loser = invoke_sync();
        assert!(!loser.status.success());
        assert!(String::from_utf8_lossy(&loser.stderr).contains("held by another"));
        Ok(())
    })));
    let committed =
        commit_mutation_with_hook(&ws.project, &catalog, &preview, None, false, &[], &mut hook)
            .unwrap();
    let CommitOutcome::Applied(summary) = committed else {
        panic!("unexpected result: {committed:?}");
    };
    assert!(summary.manifest_written);
    assert_eq!(summary.copied_or_updated, ["skill-a"]);
    assert_eq!(summary.mcp_actions.len(), 2);

    let retry = plan_mutation_with_registry_and_protected(
        &ws.project,
        &catalog,
        &request,
        Some(&registry),
        &[],
    )
    .unwrap();
    assert!(retry.skill_ops.is_empty());
    assert!(!retry.mcp.unwrap().has_changes());
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn combined_partial_result_preserves_committed_skills_and_reports_pending_mcp() {
    let ws = common::TestWorkspace::new();
    let registry = ws.home.join("agent-env");
    common::write_server_file(
        &registry,
        "example",
        "version = 1\ntransport = 'stdio'\ncommand = 'fixture'\n",
    );
    let catalog = Registry {
        installed_agents: ws.default_installed_agents(),
        skills: Registry::index_skills([ws.add_central_skill("skill-a", "# Skill")]),
        ..Registry::default()
    };
    let mut manifest = Manifest::new(catalog.installed_agents.clone());
    manifest.mcps.enable("example");
    manifest.save(&ws.project, &[]).unwrap();
    let request = Request::enable_skills(["skill-a"]);
    let preview = plan_mutation_with_registry_and_protected(
        &ws.project,
        &catalog,
        &request,
        Some(&registry),
        &[],
    )
    .unwrap();
    let result = commit_mutation_with_hook(
        &ws.project,
        &catalog,
        &preview,
        None,
        false,
        &[],
        &mut FaultHook::FailAfterNthSkill(1),
    )
    .unwrap();
    let CommitOutcome::Partial {
        summary, pending, ..
    } = result
    else {
        panic!("unexpected result: {result:?}");
    };
    assert!(summary.manifest_written);
    assert_eq!(summary.copied_or_updated, ["skill-a"]);
    assert!(summary.mcp_actions.is_empty());
    assert!(pending.iter().any(|action| action.contains("Codex")));
    assert!(pending.iter().any(|action| action.contains("Claude Code")));
    assert!(ws.project.join(".agents/skills/skill-a/SKILL.md").is_file());
    assert!(!ws.project.join(".codex/config.toml").exists());

    let retry = plan_mutation_with_registry_and_protected(
        &ws.project,
        &catalog,
        &request,
        Some(&registry),
        &[],
    )
    .unwrap();
    assert!(retry.skill_ops.is_empty());
    let result = commit_mutation_with_hook(
        &ws.project,
        &catalog,
        &retry,
        None,
        false,
        &[],
        &mut FaultHook::None,
    )
    .unwrap();
    assert!(matches!(result, CommitOutcome::Applied(summary) if summary.mcp_actions.len() == 2));
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn mcp_staging_keeps_unrelated_credentials_private_and_preserves_native_restrictions() {
    use std::os::unix::fs::PermissionsExt;

    use agent_env::project::mcp::exec::{
        Approval, FaultPoint, apply_locked, apply_locked_with_hook,
    };
    use agent_env::project::mcp::journal::{STATE_PATH, State};
    use agent_env::project::mcp::plan::plan;

    let ws = common::TestWorkspace::new();
    let registry = ws.home.join("agent-env");
    common::write_server_file(
        &registry,
        "example",
        "version = 1\ntransport = 'stdio'\ncommand = 'fixture'\n",
    );
    let catalog = Registry {
        installed_agents: ["codex".into()].into_iter().collect(),
        ..Registry::default()
    };
    let mut manifest = Manifest::new(catalog.installed_agents.clone());
    manifest.mcps.enable("example");
    let native = ws.project.join(".codex/config.toml");
    fs::create_dir(native.parent().unwrap()).unwrap();
    let literal = "fixture-credential-owned-by-the-user";
    let user_config = format!(
        "# Retain the user entry\n[mcp_servers.user]\nurl = 'https://user.example/mcp'\nhttp_headers = {{ Authorization = '{literal}' }}\n"
    );
    fs::write(&native, &user_config).unwrap();
    fs::set_permissions(&native, fs::Permissions::from_mode(0o400)).unwrap();

    let lock = acquire_lock(&ws.project);
    let first = plan(&ws.project, &registry, &manifest, &catalog, &[]);
    assert!(!format!("{first:?}").contains(literal));
    let result = apply_locked_with_hook(
        &ws.project,
        &[],
        &first,
        Approval::None,
        &lock,
        |point, _| {
            if point == FaultPoint::BeforeRename {
                Err(anyhow::Error::new(InjectedFault(
                    "before native rename".into(),
                )))
            } else {
                Ok(())
            }
        },
    );
    assert!(result.failure.is_some());
    let state = State::load(&ws.project, &[]).unwrap();
    assert!(state.owned["codex"].values().any(|e| e.pending.is_some()));
    let stage = mcp_stage(&native).unwrap();
    assert!(
        fs::read_to_string(&stage)
            .unwrap()
            .starts_with(&user_config)
    );
    assert_eq!(
        fs::metadata(&stage).unwrap().permissions().mode() & 0o777,
        0o400
    );
    assert_eq!(fs::read_to_string(&native).unwrap(), user_config);
    assert!(
        !fs::read_to_string(ws.project.join(STATE_PATH))
            .unwrap()
            .contains(literal)
    );

    let retry = plan(&ws.project, &registry, &manifest, &catalog, &[]);
    let result = apply_locked(&ws.project, &[], &retry, Approval::None, &lock);
    assert!(result.failure.is_none(), "{:?}", result.failure);
    assert!(!stage.exists());
    assert!(
        fs::read_to_string(&native)
            .unwrap()
            .starts_with(&user_config)
    );
    assert_eq!(
        fs::metadata(&native).unwrap().permissions().mode() & 0o777,
        0o400
    );
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn skills_only_repairs_skills_without_touching_valid_pending_mcp_recovery() {
    use std::process::Command;

    use agent_env::project::mcp::exec::{Approval, FaultPoint, apply_locked_with_hook};
    use agent_env::project::mcp::journal::State;
    use agent_env::project::mcp::plan::plan;

    let ws = common::TestWorkspace::new();
    let settings = ws.home.join(".config");
    let registry = settings.join("agent-env");
    common::write_server_file(
        &registry,
        "example",
        "version = 1\ntransport = 'stdio'\ncommand = 'fixture'\n",
    );
    let catalog = Registry {
        installed_agents: ["codex".into()].into_iter().collect(),
        skills: Registry::index_skills([ws.add_central_skill("skill-a", "# Skill")]),
        ..Registry::default()
    };
    ws.write_catalog_cli(&catalog);
    let run = |args: &[&str]| {
        let result = Command::new(common::bin())
            .env("HOME", &ws.home)
            .env("PATH", &ws.bin_dir)
            .env("SHELL", &ws.fake_shell)
            .env("XDG_CONFIG_HOME", &settings)
            .arg("--project")
            .arg(&ws.project)
            .arg("--skills-manager-cli")
            .arg(&ws.cli_script)
            .args(args)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout).unwrap()
    };
    run(&["enable", "skill-a"]);
    let mut manifest = Manifest::load(&ws.project).unwrap();
    manifest.mcps.enable("example");
    manifest.save(&ws.project, &[]).unwrap();
    let preview = plan(&ws.project, &registry, &manifest, &catalog, &[]);
    {
        let lock = acquire_lock(&ws.project);
        let interrupted = apply_locked_with_hook(
            &ws.project,
            &[],
            &preview,
            Approval::None,
            &lock,
            |point, _| {
                if point == FaultPoint::AfterRename {
                    Err(anyhow::Error::new(InjectedFault("after rename".into())))
                } else {
                    Ok(())
                }
            },
        );
        assert!(interrupted.failure.is_some());
    }
    assert!(
        State::load(&ws.project, &[]).unwrap().owned["codex"]["example"]
            .pending
            .is_some()
    );
    let mcp_before = State::load(&ws.project, &[]).unwrap();
    let preserved = [".codex/config.toml", ".agent-env.toml"].map(|path| {
        let path = ws.project.join(path);
        let bytes = fs::read(&path).unwrap();
        (path, bytes)
    });
    let link = ws.project.join(".codex/skills/skill-a");
    fs::remove_file(&link).unwrap();
    common::write_presets_file(&registry, "malformed registry");
    let skill_repair = plan_mutation_with_protected(
        &ws.project,
        &catalog,
        &Request::repair(agent_env::ResourceKind::Skill, "skill-a"),
        &[],
    )
    .unwrap();
    assert!(!skill_repair.skill_ops.is_empty());
    assert!(!link.exists());
    let committed = commit_mutation_with_hook(
        &ws.project,
        &catalog,
        &skill_repair,
        None,
        false,
        &[],
        &mut FaultHook::None,
    )
    .unwrap();
    assert!(matches!(committed, CommitOutcome::Applied(_)));
    assert!(link.is_symlink());
    assert_eq!(State::load(&ws.project, &[]).unwrap(), mcp_before);
    for (path, bytes) in preserved {
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn unverified_mcp_operations_preserve_native_ledger_and_staging() {
    use agent_env::project::mcp::journal::{
        EntryState, Fingerprint, OwnedEntry, PendingWrite, State,
    };
    for scenario in ["owned", "staging", "transition"] {
        let ws = common::TestWorkspace::new();
        let target = "antigravity";
        let native = ws.project.join(".agents/mcp_config.json");
        fs::create_dir_all(native.parent().unwrap()).unwrap();
        let native_bytes = br#"{"mcpServers":{"example":{"command":"unmanaged"}}}"#;
        fs::write(&native, native_bytes).unwrap();
        let stage = native.with_file_name(".agent-env-mcp-stage.0123456789abcdef");
        fs::write(&stage, "staging fixture").unwrap();

        let registry = ws.home.join(".config/agent-env");
        common::write_presets_file(&registry, "version = 1\n");
        let catalog = Registry {
            installed_agents: ws.default_installed_agents(),
            ..Registry::default()
        };
        ws.write_catalog_cli(&catalog);
        let mut state = State::default();
        let hash = Fingerprint::from_bytes(b"fixture");
        if scenario != "staging" {
            state.owned.entry(target.into()).or_default().insert(
                "example".into(),
                OwnedEntry {
                    deployed: Some(hash),
                    pending: (scenario == "transition").then_some(PendingWrite {
                        before: EntryState::Present(hash),
                        after: EntryState::Absent,
                    }),
                },
            );
        }
        let ledger = {
            let lock = acquire_lock(&ws.project);
            state.save(&lock, &[]).unwrap();
            StateLedger::path_in(&ws.project)
        };
        let initial = fs::read(&ledger).unwrap();
        for args in [
            &["--force", "sync"][..],
            &["--force", "relinquish", "antigravity", "example"][..],
        ] {
            let output = std::process::Command::new(common::bin())
                .env("HOME", &ws.home)
                .env("PATH", &ws.bin_dir)
                .env("SHELL", &ws.fake_shell)
                .env("XDG_CONFIG_HOME", ws.home.join(".config"))
                .arg("--project")
                .arg(&ws.project)
                .arg("--skills-manager-cli")
                .arg(&ws.cli_script)
                .args(args)
                .output()
                .unwrap();
            if scenario == "staging" && args.contains(&"sync") {
                assert!(output.status.success());
                assert!(stage.is_file());
                continue;
            }
            assert!(!output.status.success(), "{args:?}");
            let report = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            );
            let expected = if scenario == "owned" && args.contains(&"sync") {
                "MCP removal is unverified"
            } else {
                "MCP recovery for Antigravity"
            };
            assert!(report.contains(expected), "{report}");
            assert_eq!(fs::read(&ledger).unwrap(), initial);
            assert_eq!(fs::read(&native).unwrap(), native_bytes);
            assert_eq!(fs::read_to_string(&stage).unwrap(), "staging fixture");
            assert!(!ws.project.join(".agent-env.toml").exists());
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn focused_mcp_repair_defers_unrelated_conflicts() {
    use agent_env::ResourceKind;
    use agent_env::agent;
    use agent_env::project::exec::commit_mutation;

    let ws = common::TestWorkspace::new();
    let catalog = Registry {
        installed_agents: ["codex".into()].into_iter().collect(),
        ..Default::default()
    };
    let registry = ws.home.join("agent-env");
    common::write_server_file(
        &registry,
        "first",
        "version = 1\ntransport = \"stdio\"\ncommand = \"fixture-first\"\n",
    );
    common::write_server_file(
        &registry,
        "second",
        "version = 1\ntransport = \"stdio\"\ncommand = \"fixture-second\"\n",
    );
    let mut manifest = Manifest::new(catalog.installed_agents.clone());
    manifest.mcps.enable("first");
    manifest.mcps.enable("second");
    manifest.save(&ws.project, &[]).unwrap();
    let manifest_path = Manifest::path_in(&ws.project);
    let original_manifest = fs::read(&manifest_path).unwrap();
    let native = ws.project.join(".codex/config.toml");
    fs::create_dir_all(native.parent().unwrap()).unwrap();
    // The second selected server conflicts with a manual native entry.
    fs::write(&native, "[mcp_servers.second]\ncommand = 'unmanaged'\n").unwrap();
    let read_entries = || {
        agent::find("codex")
            .unwrap()
            .inspect_mcp(&ws.project, &[])
            .unwrap()
            .1
    };
    let second = read_entries()["second"].clone();

    let make_plan = |enabled: Option<bool>| {
        let req = match enabled {
            Some(enabled) => Request::set(ResourceKind::McpServer, "first", enabled),
            None => Request::repair(ResourceKind::McpServer, "first"),
        };
        plan_mutation_with_registry_and_protected(&ws.project, &catalog, &req, Some(&registry), &[])
            .unwrap()
    };
    let plan = make_plan(None);
    assert!(
        plan.warnings
            .iter()
            .any(|w| w.contains("Deferred MCP server 'second'"))
    );
    let full = plan_mutation_with_registry_and_protected(
        &ws.project,
        &catalog,
        &Request::sync(),
        Some(&registry),
        &[],
    )
    .unwrap();
    assert!(!full.hard_blockers.is_empty());
    assert!(plan.hard_blockers.is_empty(), "{:?}", plan.hard_blockers);
    assert!(matches!(
        commit_mutation(&ws.project, &catalog, &plan, None, false).unwrap(),
        CommitOutcome::Applied(_)
    ));
    assert_eq!(fs::read(&manifest_path).unwrap(), original_manifest);
    assert!(read_entries().contains_key("first"));
    assert_eq!(read_entries()["second"], second);

    let plan = make_plan(Some(false));
    assert!(matches!(
        commit_mutation(&ws.project, &catalog, &plan, None, false).unwrap(),
        CommitOutcome::Applied(_)
    ));
    assert!(!read_entries().contains_key("first"));
    assert_eq!(read_entries()["second"], second);
    assert_eq!(
        Manifest::load(&ws.project)
            .unwrap()
            .mcps
            .enabled_keys()
            .collect::<Vec<_>>(),
        ["second"]
    );
}

fn mcp_stage(native: &std::path::Path) -> Option<std::path::PathBuf> {
    fs::read_dir(native.parent().unwrap())
        .unwrap()
        .flatten()
        .find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".agent-env-mcp-stage.")
        })
        .map(|e| e.path())
}

#[test]
fn sweep_orphaned_mcp_files_without_ownership_records() {
    let ws = common::TestWorkspace::new();
    ws.write_catalog_cli(&Registry::default());
    let dir = ws.project.join(".codex");
    fs::create_dir_all(&dir).unwrap();
    let orphan = dir.join(".agent-env-mcp-stage.orphan");
    let link = dir.join(".agent-env-mcp-stage.link");
    fs::write(&orphan, "stale").unwrap();
    std::os::unix::fs::symlink(&orphan, &link).unwrap();
    drop(acquire_lock(&ws.project));
    assert!(ws.run_cli(&["sync", "--dry-run"]).status.success());
    assert!(orphan.exists());
    assert!(ws.run_cli(&["sync"]).status.success());
    assert!(!orphan.exists());
    assert!(link.is_symlink());
}
