//! Acceptance Tests #4, #5, #6: concurrency, commit-time re-preflight, crash recovery, manifest-first.

mod common;

use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::symlink;

use skills_companion::config::Manifest;
use skills_companion::engine::exec::{CommitOutcome, FaultHook, commit_mutation_with_hook};
use skills_companion::engine::plan::{MutationIntent, plan_mutation_with_protected};
use skills_companion::engine::{SkillStatus, evaluate_project};
use skills_companion::error::{AppError, HardBlocker};
use skills_companion::fs_ops::{CleanupOp, PendingCleanup, ProjectLock};
use skills_companion::ledger::StateLedger;
use skills_companion::skills_manager::Catalog;
use skills_companion::tui::app::{AppState, ModalState};

#[test]
fn acceptance_4_concurrency_stale_snapshot_and_tui_re_preflight() {
    let ws = common::TestWorkspace::new();
    let s_a = ws.add_central_skill("skill-a", "# A\n", &["P"]);
    let s_b = ws.add_central_skill("skill-b", "# B\n", &["P"]);
    let catalog = Catalog {
        agents: ws.default_agents(),
        skills: vec![s_a, s_b],
        presets: vec![common::preset("P", 2)],
    };
    ws.write_catalog_cli(&catalog);

    // (a-1) Parallel CLI enable skill-a & enable skill-b: either both survive or one gets clean
    // lock/stale-snapshot Class A error with zero lost updates.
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
        assert!(final_manifest.skills.enabled.contains(&"skill-a".to_string()));
    }
    if o2.status.success() {
        assert!(final_manifest.skills.enabled.contains(&"skill-b".to_string()));
    }

    // (a-2) Stale-snapshot TUI commit after CLI modifies manifest
    let ws2 = common::TestWorkspace::new();
    let sa = ws2.add_central_skill("skill-a", "# A\n", &["P"]);
    let sb = ws2.add_central_skill("skill-b", "# B\n", &["P"]);
    let cat2 = Catalog {
        agents: ws2.default_agents(),
        skills: vec![sa, sb],
        presets: vec![common::preset("P", 2)],
    };
    ws2.write_catalog_cli(&cat2);

    let plan_b = plan_mutation_with_protected(
        &ws2.project,
        &cat2,
        &MutationIntent::EnableSkills(vec!["skill-b".into()]),
        &[],
    )
    .unwrap();
    // CLI enables skill-a concurrently
    assert!(ws2.run_cli(&["enable", "skill-a"]).status.success());

    // Committing stale plan_b must return StaleSnapshot without clobbering skill-a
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
    assert!(matches!(
        stale_out,
        CommitOutcome::HardBlocked(ref v) if matches!(v.as_slice(), [HardBlocker::StaleSnapshot { .. }])
    ));
    assert!(
        Manifest::load(&ws2.project)
            .unwrap()
            .skills
            .enabled
            .contains(&"skill-a".to_string())
    );

    // (b) TUI preset disable {skill-a, skill-b} where skill-a is modified & skill-b is clean;
    // modify skill-b on disk while dialog is open -> Phase 3a aborts with zero writes and
    // returns revised confirmation listing BOTH {skill-a, skill-b}.
    let ws3 = common::TestWorkspace::new();
    let sa3 = ws3.add_central_skill("skill-a", "# A\n", &["P"]);
    let sb3 = ws3.add_central_skill("skill-b", "# B\n", &["P"]);
    let cat3 = Catalog {
        agents: ws3.default_agents(),
        skills: vec![sa3, sb3],
        presets: vec![common::preset("P", 2)],
    };
    ws3.write_catalog_cli(&cat3);
    assert!(ws3.run_cli(&["preset", "enable", "P"]).status.success());
    fs::write(ws3.project.join(".agents/skills/skill-a/SKILL.md"), "# Mod A\n").unwrap();

    let mut app3 = AppState::new_with_protected(&ws3.project, cat3, None, vec![]).unwrap();
    app3.begin_mutation(MutationIntent::DisablePresets(vec!["P".into()]));
    app3.save_pending();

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
            .enabled
            .contains(&"P".to_string())
    );

    // Lock contention test via ProjectLock (even with --force, Phase 3a aborts on LockHeld)
    let _lock = ProjectLock::try_acquire(&ws3.project, &[]).unwrap();
    let blocked_cli = ws3.run_cli(&["--force", "disable", "skill-a"]);
    assert!(!blocked_cli.status.success());
    let locked_err = String::from_utf8_lossy(&blocked_cli.stderr);
    assert!(locked_err.contains("lock"));
    assert!(!locked_err.contains("--force"));
    assert!(ws3.project.join(".agents/skills/skill-a").is_dir());
}

#[test]
fn acceptance_5_and_6_crash_recovery_mid_swap_pending_cleanup_and_manifest_first() {
    let ws = common::TestWorkspace::new();
    let s1 = ws.add_central_skill("s1", "# S1 v1\n", &["P"]);
    let s2 = ws.add_central_skill("s2", "# S2 v1\n", &["P"]);
    let catalog = Catalog {
        agents: ws.default_agents(),
        skills: vec![s1, s2],
        presets: vec![common::preset("P", 2)],
    };
    ws.write_catalog_cli(&catalog);

    // #6(a): FailManifestWrite during preset enable leaves zero copies, symlinks, or ledger
    let p_enable = plan_mutation_with_protected(
        &ws.project,
        &catalog,
        &MutationIntent::EnablePresets(vec!["P".into()]),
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
    assert!(matches!(err, AppError::FaultInjected(_)));
    assert!(!Manifest::path_in(&ws.project).exists());
    assert!(!ws.project.join(".agents/skills/s1").exists());
    assert!(!StateLedger::path_in(&ws.project).exists());

    // #6(b): FailAfterNthSkill(1) -> manifest written, s1 deployed, s2 missing -> sync converges
    let err = commit_mutation_with_hook(
        &ws.project,
        &catalog,
        &p_enable,
        None,
        false,
        &[],
        &mut FaultHook::FailAfterNthSkill(1),
    )
    .unwrap_err();
    assert!(matches!(err, AppError::FaultInjected(_)));
    assert!(Manifest::path_in(&ws.project).is_file());
    assert!(ws.project.join(".agents/skills/s1").is_dir());
    assert!(!ws.project.join(".agents/skills/s2").exists());

    assert!(ws.run_cli(&["sync"]).status.success());
    assert!(ws.project.join(".agents/skills/s2").is_dir());

    // Upgrade both skills to v2 in library
    fs::write(ws.central_lib.join("s1/SKILL.md"), "# S1 v2\n").unwrap();
    fs::write(ws.central_lib.join("s2/SKILL.md"), "# S2 v2\n").unwrap();

    // User-authored .old-review-notes/SKILL.md must survive pending_cleanup recovery!
    let notes = ws.project.join(".agents/skills/.old-review-notes");
    fs::create_dir_all(&notes).unwrap();
    fs::write(notes.join("SKILL.md"), "# Important review notes\n").unwrap();

    // #5 mid-swap: AbortBetweenSwapRenames("s1")
    let p_upd = plan_mutation_with_protected(
        &ws.project,
        &catalog,
        &MutationIntent::Sync { update: true },
        &[],
    )
    .unwrap();
    let err = commit_mutation_with_hook(
        &ws.project,
        &catalog,
        &p_upd,
        None,
        false,
        &[],
        &mut FaultHook::AbortBetweenSwapRenames("s1".into()),
    )
    .unwrap_err();
    assert!(matches!(err, AppError::FaultInjected(_)));
    assert!(!ws.project.join(".agents/skills/s1").exists());

    // Also test malformed pending_cleanup aborts recovery with zero deletions
    let mut bad_ledger = StateLedger::load(&ws.project).unwrap();
    let backup_recs = bad_ledger.pending_cleanup.clone();
    assert!(!backup_recs.is_empty());
    bad_ledger.pending_cleanup.push(PendingCleanup {
        op: CleanupOp::Del,
        skill: "../docs".into(),
        nonce: "0123456789abcdef".into(),
    });
    bad_ledger.save(&ws.project, &[]).unwrap();

    let abort_sync = ws.run_cli(&["sync"]);
    assert!(!abort_sync.status.success());
    assert!(notes.join("SKILL.md").exists());
    for rec in &backup_recs {
        assert!(rec.resolve_path(&ws.project, &[]).unwrap().exists());
    }

    // Restore valid pending_cleanup and run plain sync -> recovers s1, cleans recorded backups,
    // preserves .old-review-notes/ and leaves Outdated s2 untouched!
    bad_ledger.pending_cleanup = backup_recs;
    bad_ledger.save(&ws.project, &[]).unwrap();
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
    assert!(StateLedger::load(&ws.project).unwrap().pending_cleanup.is_empty());

    // #5(a): AbortAfterCopySwap on s2 -> classified as NeedRepair, repaired by plain sync without --force
    let p_upd_s2 = plan_mutation_with_protected(
        &ws.project,
        &catalog,
        &MutationIntent::UpdateSkills(vec!["s2".into()]),
        &[],
    )
    .unwrap();
    let err = commit_mutation_with_hook(
        &ws.project,
        &catalog,
        &p_upd_s2,
        None,
        false,
        &[],
        &mut FaultHook::AbortAfterCopySwap("s2".into()),
    )
    .unwrap_err();
    assert!(matches!(err, AppError::FaultInjected(_)));
    let st = evaluate_project(
        &ws.project,
        &catalog,
        &Manifest::load(&ws.project).unwrap(),
        &StateLedger::load(&ws.project).unwrap(),
    )
    .unwrap();
    assert!(matches!(st.skills["s2"].status, SkillStatus::EnabledNeedRepair(_)));
    assert!(ws.run_cli(&["sync"]).status.success());

    // #5(c): v3 update interrupted after s1, plus missing symlink on untouched s2 ->
    // plain sync repairs symlink while preserving s2's deployed_hash & Outdated status.
    fs::write(ws.central_lib.join("s1/SKILL.md"), "# S1 v3\n").unwrap();
    fs::write(ws.central_lib.join("s2/SKILL.md"), "# S2 v3\n").unwrap();
    let p_upd3 = plan_mutation_with_protected(
        &ws.project,
        &catalog,
        &MutationIntent::Sync { update: true },
        &[],
    )
    .unwrap();
    let err = commit_mutation_with_hook(
        &ws.project,
        &catalog,
        &p_upd3,
        None,
        false,
        &[],
        &mut FaultHook::FailAfterNthSkill(1),
    )
    .unwrap_err();
    assert!(matches!(err, AppError::FaultInjected(_)));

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
    let p_dis1 = plan_mutation_with_protected(
        &ws.project,
        &catalog,
        &MutationIntent::DisableSkills(vec!["s1".into()]),
        &[],
    )
    .unwrap();
    let err = commit_mutation_with_hook(
        &ws.project,
        &catalog,
        &p_dis1,
        None,
        false,
        &[],
        &mut FaultHook::AbortBeforeDirDelete("s1".into()),
    )
    .unwrap_err();
    assert!(matches!(err, AppError::FaultInjected(_)));
    assert!(ws.project.join(".agents/skills/s1").is_dir());
    assert!(ws.run_cli(&["disable", "s1"]).status.success());
    assert!(!ws.project.join(".agents/skills/s1").exists());
    assert!(!StateLedger::load(&ws.project).unwrap().deployed.contains_key("s1"));

    // AbortAfterDirDelete on s2 while leaving a dangling symlink -> sync cleans up cleanly
    let p_dis2 = plan_mutation_with_protected(
        &ws.project,
        &catalog,
        &MutationIntent::DisableSkills(vec!["s2".into()]),
        &[],
    )
    .unwrap();
    let err = commit_mutation_with_hook(
        &ws.project,
        &catalog,
        &p_dis2,
        None,
        false,
        &[],
        &mut FaultHook::AbortAfterDirDelete("s2".into()),
    )
    .unwrap_err();
    assert!(matches!(err, AppError::FaultInjected(_)));
    assert!(!ws.project.join(".agents/skills/s2").exists());
    assert!(StateLedger::load(&ws.project).unwrap().deployed.contains_key("s2"));

    // Simulate a dangling managed symlink left behind from an interrupted unlink
    symlink("../../.agents/skills/s2", ws.project.join(".codex/skills/s2")).unwrap();

    assert!(ws.run_cli(&["sync"]).status.success());
    assert!(!ws.project.join(".codex/skills/s2").exists());
    assert!(!StateLedger::load(&ws.project).unwrap().deployed.contains_key("s2"));
}
