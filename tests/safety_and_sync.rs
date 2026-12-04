//! Acceptance Tests #2, #3, #7, #8, #9, #10, #11, #12.

mod common;

use std::fs;
use std::os::unix::fs::symlink;

use tempfile::TempDir;

use agent_companion::config::Manifest;
use agent_companion::engine::{MutationIntent, SkillStatus, evaluate_project};
use agent_companion::fs_ops::relative_symlink_target;
use agent_companion::ledger::StateLedger;
use agent_companion::skills_manager::{AgentInfo, Catalog};
use agent_companion::tui::app::{AppState, ModalState};

#[test]
fn sync_dry_run_previews_changes_without_writing() {
    let ws = common::TestWorkspace::new();
    let catalog = Catalog {
        agents: ws.default_agents(),
        skills: vec![ws.add_central_skill("review", "# Central\n", &[])],
        presets: vec![],
    };
    ws.write_catalog_cli(&catalog);

    let empty = ws.run_cli(&["sync", "--dry-run"]);
    assert!(empty.status.success());
    assert!(String::from_utf8_lossy(&empty.stdout).contains("No changes planned."));
    assert_eq!(fs::read_dir(&ws.project).unwrap().count(), 0);

    let manifest = b"[skills]\nenabled = [\"review\"]\n";
    let manifest_path = Manifest::path_in(&ws.project);
    fs::write(&manifest_path, manifest).unwrap();
    let preview = ws.run_cli(&["sync", "--dry-run"]);
    assert!(preview.status.success());
    let stdout = String::from_utf8_lossy(&preview.stdout);
    assert!(stdout.contains("Deploy: review"));
    assert!(stdout.contains("Create symlink: .codex/skills/review"));
    assert!(stdout.contains("Refresh managed .gitignore"));
    assert_eq!(fs::read_dir(&ws.project).unwrap().count(), 1);
    assert_eq!(fs::read(&manifest_path).unwrap(), manifest);

    assert!(ws.run_cli(&["sync"]).status.success());
    let local = ws.project.join(".agents/skills/review/SKILL.md");
    let link = ws.project.join(".codex/skills/review");
    let lock = ws.project.join(".agents/.agent-companion.lock");
    let ledger = StateLedger::path_in(&ws.project);
    let gitignore = ws.project.join(".gitignore");
    let before_ledger = fs::read(&ledger).unwrap();
    let before_gitignore = fs::read(&gitignore).unwrap();
    fs::write(&local, "# Edited locally\n").unwrap();
    fs::remove_file(&link).unwrap();
    fs::remove_file(&lock).unwrap();

    let repair = ws.run_cli(&["sync", "--dry-run"]);
    assert!(repair.status.success());
    let stdout = String::from_utf8_lossy(&repair.stdout);
    assert!(stdout.contains("Reconcile symlinks: review"));
    assert!(stdout.contains("Create symlink: .codex/skills/review"));

    let update = ws.run_cli(&["sync", "--dry-run", "--update"]);
    assert!(!update.status.success());
    assert!(String::from_utf8_lossy(&update.stdout).contains("Update: review"));
    assert!(String::from_utf8_lossy(&update.stderr).contains("requires --force"));

    let forced = ws.run_cli(&["sync", "--dry-run", "--update", "--force"]);
    assert!(forced.status.success());
    assert!(String::from_utf8_lossy(&forced.stdout).contains("Destructive changes"));
    assert_eq!(fs::read(&local).unwrap(), b"# Edited locally\n");
    assert_eq!(fs::read(&ledger).unwrap(), before_ledger);
    assert_eq!(fs::read(&gitignore).unwrap(), before_gitignore);
    assert_eq!(fs::read(&manifest_path).unwrap(), manifest);
    assert!(!link.is_symlink());
    assert!(!lock.exists());

    // Simulate removing a skill from the manifest in Git, then preview cleanup.
    fs::write(&local, "# Central\n").unwrap();
    fs::write(&manifest_path, "[skills]\nenabled = []\n").unwrap();
    let stale = ws.run_cli(&["sync", "--dry-run"]);
    assert!(stale.status.success());
    let stdout = String::from_utf8_lossy(&stale.stdout);
    assert!(stdout.contains("Remove stale copy: review"));
    assert!(stdout.contains("Remove symlink if managed: .claude/skills/review"));
    assert!(local.is_file());
    assert!(ws.project.join(".claude/skills/review").is_symlink());
    assert_eq!(fs::read(&ledger).unwrap(), before_ledger);
    assert_eq!(fs::read(&gitignore).unwrap(), before_gitignore);
    assert!(!lock.exists());
}

#[test]
fn sync_dry_run_reports_hard_blockers_even_with_force() {
    let ws = common::TestWorkspace::new();
    let catalog = Catalog {
        agents: ws.default_agents(),
        skills: vec![ws.add_central_skill("review", "# Central\n", &[])],
        presets: vec![],
    };
    ws.write_catalog_cli(&catalog);
    let external = TempDir::new().unwrap();
    symlink(external.path(), ws.project.join(".codex")).unwrap();
    fs::write(
        Manifest::path_in(&ws.project),
        "[skills]\nenabled = [\"review\"]\n",
    )
    .unwrap();

    let preview = ws.run_cli(&["sync", "--dry-run", "--force"]);
    assert!(!preview.status.success());
    let stderr = String::from_utf8_lossy(&preview.stderr);
    assert!(stderr.contains("hard blocker"), "{stderr}");
    assert!(!stderr.contains("--force"), "{stderr}");
    assert!(!ws.project.join(".agents").exists());
    assert!(!ws.project.join(".gitignore").exists());
    assert_eq!(fs::read_dir(external.path()).unwrap().count(), 0);
}

#[test]
fn acceptance_2_missing_preset_safeguards() {
    let ws = common::TestWorkspace::new();
    common::init_git_repo(&ws.project);

    let mut s_best = ws.add_central_skill("rust-best-practices", "# Best\n", &["Rust"]);
    let s_review = ws.add_central_skill("rust-review", "# Review\n", &["Rust"]);
    let s_jeffrey = ws.add_central_skill("jeff-skill", "# Jeff\n", &["Jeffrey"]);

    let catalog = Catalog {
        agents: ws.default_agents(),
        skills: vec![s_best.clone(), s_review.clone(), s_jeffrey.clone()],
        presets: vec![common::preset("Rust", 2), common::preset("Jeffrey", 1)],
    };
    ws.write_catalog_cli(&catalog);

    // Enable gitignore = true, Rust, Jeffrey, and disable rust-review; plus an Unmanaged local skill.
    let m = Manifest {
        gitignore: true,
        ..Manifest::default()
    };
    m.save(&ws.project, &[]).unwrap();

    assert!(ws.run_cli(&["preset", "enable", "Rust", "Jeffrey"]).status.success());
    assert!(ws.run_cli(&["disable", "rust-review"]).status.success());

    let local_skill = ws.project.join(".agents/skills/my-local-skill");
    fs::create_dir_all(&local_skill).unwrap();
    fs::write(local_skill.join("SKILL.md"), "# Local\n").unwrap();

    // Remove Rust from local catalog
    let catalog_missing_rust = Catalog {
        agents: ws.default_agents(),
        skills: vec![s_jeffrey.clone()],
        presets: vec![common::preset("Jeffrey", 1)],
    };
    ws.write_catalog_cli(&catalog_missing_rust);

    // Run sync + preset disable Jeffrey
    let sync_out = ws.run_cli(&["sync"]);
    assert!(sync_out.status.success());
    assert!(ws.run_cli(&["preset", "disable", "Jeffrey"]).status.success());

    // (a) Missing Preset reported & deployed Rust skills (plus deferred jeff-skill while Rust is missing) preserved
    let st_out = ws.run_cli(&["status"]);
    assert!(String::from_utf8_lossy(&st_out.stdout).contains("Missing Preset(s): Rust"));
    assert!(ws.project.join(".agents/skills/rust-best-practices").is_dir());
    assert!(ws.project.join(".codex/skills/rust-best-practices").is_symlink());
    assert!(ws.project.join(".agents/skills/jeff-skill").is_dir());

    // (b) rust-review remains preserved in [skills] disabled
    let manifest = Manifest::load(&ws.project).unwrap();
    assert!(manifest.skills.disabled.contains(&"rust-review".to_string()));

    // (c) .gitignore retains entries for preserved copies, symlinks, state ledger, and lock file;
    // git status reports zero newly untracked managed files (ignore .gitignore & .agent-companion.toml check separately).
    let gi = fs::read_to_string(ws.project.join(".gitignore")).unwrap();
    assert!(gi.contains("/.agents/skills/rust-best-practices/"));
    assert!(gi.contains("/.codex/skills/rust-best-practices"));
    assert!(gi.contains("/.agents/.agent-companion-state.json"));
    assert!(gi.contains("/.agents/.agent-companion.lock"));

    let porcelain = common::git_status_porcelain(&ws.project);
    assert!(!porcelain.contains("rust-best-practices"), "porcelain: {porcelain}");
    assert!(
        !porcelain.contains(".agent-companion-state.json"),
        "porcelain: {porcelain}"
    );
    assert!(
        !porcelain.contains(".agent-companion.lock"),
        "porcelain: {porcelain}"
    );

    // While Rust is still missing, explicit `disable rust-best-practices` removes it and records override
    assert!(ws.run_cli(&["disable", "rust-best-practices"]).status.success());
    assert!(!ws.project.join(".agents/skills/rust-best-practices").exists());
    assert!(
        Manifest::load(&ws.project)
            .unwrap()
            .skills
            .disabled
            .contains(&"rust-best-practices".to_string())
    );

    // Restore Rust WITHOUT rust-review (upstream dropped rust-review) + add a clean dropped member
    s_best.presets = vec!["Rust".into()];
    let s_extra = ws.add_central_skill("rust-extra", "# Extra\n", &["Rust"]);
    let restored = Catalog {
        agents: ws.default_agents(),
        skills: vec![s_best, s_review, s_extra],
        presets: vec![common::preset("Rust", 3)],
    };
    ws.write_catalog_cli(&restored);
    assert!(ws.run_cli(&["sync"]).status.success());

    let state = evaluate_project(
        &ws.project,
        &restored,
        &Manifest::load(&ws.project).unwrap(),
        &StateLedger::load(&ws.project).unwrap(),
    )
    .unwrap();
    assert_eq!(state.skills["rust-review"].status, SkillStatus::DisabledOverride);
    assert_eq!(
        state.skills["rust-best-practices"].status,
        SkillStatus::DisabledOverride
    );
    assert_eq!(state.skills["my-local-skill"].status, SkillStatus::Unmanaged);
    assert_eq!(state.skills["rust-extra"].status, SkillStatus::EnabledInSync);
    assert!(!ws.project.join(".agents/skills/jeff-skill").exists());

    // Upstream drops rust-extra -> clean member cleaned up on sync
    let dropped = Catalog {
        agents: ws.default_agents(),
        skills: vec![ws.add_central_skill("rust-best-practices", "# Best\n", &["Rust"])],
        presets: vec![common::preset("Rust", 1)],
    };
    ws.write_catalog_cli(&dropped);
    assert!(ws.run_cli(&["sync"]).status.success());
    assert!(!ws.project.join(".agents/skills/rust-extra").exists());
}

#[test]
fn acceptance_3_embedded_git_protection() {
    let ws = common::TestWorkspace::new();
    let s = ws.add_central_skill("git-skill", "# V1\n", &[]);
    let catalog = Catalog {
        agents: ws.default_agents(),
        skills: vec![s],
        presets: vec![],
    };
    ws.write_catalog_cli(&catalog);

    assert!(ws.run_cli(&["enable", "git-skill"]).status.success());

    // git init and commit existing files inside .agents/skills/git-skill
    let skill_dir = ws.project.join(".agents/skills/git-skill");
    common::init_git_repo(&skill_dir);
    common::git_exec(&skill_dir, &["add", "SKILL.md"]);
    common::git_exec(&skill_dir, &["commit", "-q", "-m", "local repo"]);

    // (a) disable refuses with Class B Embedded Git Repository unless --force
    let dis = ws.run_cli(&["disable", "git-skill"]);
    assert!(!dis.status.success());
    let err = String::from_utf8_lossy(&dis.stderr);
    assert!(err.contains("embedded git repository"));
    assert!(err.contains("--force"));
    assert!(skill_dir.join(".git").exists());

    // (b) sync --update is a clean no-op while in sync
    let noop = ws.run_cli(&["sync", "--update"]);
    assert!(noop.status.success());
    assert!(skill_dir.join(".git").exists());

    // (c) change central library copy -> Outdated -> sync --update refuses with embedded .git unless --force
    fs::write(ws.central_lib.join("git-skill/SKILL.md"), "# V2\n").unwrap();
    let blocked_upd = ws.run_cli(&["sync", "--update"]);
    assert!(!blocked_upd.status.success());
    assert!(String::from_utf8_lossy(&blocked_upd.stderr).contains("embedded git repository"));
    assert!(skill_dir.join(".git").exists());

    let forced_upd = ws.run_cli(&["--force", "sync", "--update"]);
    assert!(forced_upd.status.success());
    assert_eq!(fs::read_to_string(skill_dir.join("SKILL.md")).unwrap(), "# V2\n");
    assert!(!skill_dir.join(".git").exists());
}

#[test]
fn acceptance_7_unmanaged_collision_vs_fresh_clone_adoption() {
    let ws = common::TestWorkspace::new();
    let review = ws.add_central_skill("review", "# Central\n", &[]);
    let catalog = Catalog {
        agents: ws.default_agents(),
        skills: vec![review],
        presets: vec![],
    };
    ws.write_catalog_cli(&catalog);

    // Pre-populate manifest with `review` enabled
    let mut m = Manifest::default();
    m.skills.enabled = vec!["review".into()];
    m.save(&ws.project, &[]).unwrap();

    // (a) Differing unrecorded copy -> Conflict (Unmanaged) refuses until --force
    let local_dir = ws.project.join(".agents/skills/review");
    fs::create_dir_all(&local_dir).unwrap();
    fs::write(local_dir.join("SKILL.md"), "# Unmanaged differing\n").unwrap();

    let blocked = ws.run_cli(&["sync"]);
    assert!(!blocked.status.success());
    assert!(!ws.project.join(".codex/skills/review").exists());

    // (b) Byte-identical unrecorded copy (fresh clone) -> adopts cleanly without --force
    fs::write(local_dir.join("SKILL.md"), "# Central\n").unwrap();
    let adopted = ws.run_cli(&["sync"]);
    assert!(adopted.status.success(), "{}", String::from_utf8_lossy(&adopted.stderr));
    assert!(ws.project.join(".codex/skills/review").is_symlink());
    assert!(StateLedger::load(&ws.project).unwrap().deployed.contains_key("review"));
}

#[test]
fn acceptance_8_resolved_path_containment_even_with_force() {
    let ws = common::TestWorkspace::new();
    let foo = ws.add_central_skill("foo", "# Foo\n", &[]);
    let catalog = Catalog {
        agents: ws.default_agents(),
        skills: vec![foo],
        presets: vec![],
    };
    ws.write_catalog_cli(&catalog);

    let outside_dir = TempDir::new().unwrap();
    fs::create_dir_all(ws.project.join(".codex")).unwrap();
    symlink(outside_dir.path(), ws.project.join(".codex/skills")).unwrap();

    for args in [&["enable", "foo"][..], &["--force", "enable", "foo"][..]] {
        let out = ws.run_cli(args);
        assert!(!out.status.success());
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            !err.contains("--force"),
            "Class A containment error must not mention --force: {err}"
        );
    }

    assert!(!outside_dir.path().join("foo").exists());
    assert!(!Manifest::path_in(&ws.project).exists());
    assert!(!ws.project.join(".agents").exists());
}

#[test]
fn acceptance_9_unconditional_missing_source_blocker() {
    let ws = common::TestWorkspace::new();
    let a = ws.add_central_skill("skill-a", "# A\n", &[]);
    let catalog = Catalog {
        agents: ws.default_agents(),
        skills: vec![a],
        presets: vec![],
    };
    ws.write_catalog_cli(&catalog);

    for args in [
        &["enable", "skill-a", "missing-b"][..],
        &["--force", "enable", "skill-a", "missing-b"][..],
    ] {
        let out = ws.run_cli(args);
        assert!(!out.status.success());
        assert!(!Manifest::path_in(&ws.project).exists());
        assert!(!ws.project.join(".agents").exists());
    }

    // TUI path also blocks unconditionally with HardError (no confirm modal)
    let mut app = AppState::new_with_protected(&ws.project, catalog, None, vec![]).unwrap();
    app.begin_mutation(MutationIntent::EnableSkills(vec![
        "skill-a".into(),
        "missing-b".into(),
    ]));
    app.save_pending();
    assert!(matches!(app.modal, ModalState::HardError { .. }));
    assert!(!Manifest::path_in(&ws.project).exists());
}

#[test]
fn acceptance_10_effective_set_enable_idempotency_and_stale_override_recovery() {
    let ws = common::TestWorkspace::new();
    let s = ws.add_central_skill("s", "# S\n", &["P"]);
    let catalog = Catalog {
        agents: ws.default_agents(),
        skills: vec![s],
        presets: vec![common::preset("P", 1)],
    };
    ws.write_catalog_cli(&catalog);

    // (a) Enable P, then `enable s` leaves manifest without s in [skills] enabled
    assert!(ws.run_cli(&["preset", "enable", "P"]).status.success());
    assert!(ws.run_cli(&["enable", "s"]).status.success());
    let m1 = Manifest::load(&ws.project).unwrap();
    assert!(m1.skills.enabled.is_empty());

    assert!(ws.run_cli(&["preset", "disable", "P"]).status.success());
    assert!(!ws.project.join(".agents/skills/s").exists());

    // (b) User disabled s under P, then upstream removes s from P -> stale override
    assert!(ws.run_cli(&["preset", "enable", "P"]).status.success());
    assert!(ws.run_cli(&["disable", "s"]).status.success());
    assert!(Manifest::load(&ws.project).unwrap().skills.disabled.contains(&"s".to_string()));

    let catalog_without_p_member = Catalog {
        agents: ws.default_agents(),
        skills: vec![ws.add_central_skill("s", "# S\n", &[])],
        presets: vec![common::preset("P", 0)],
    };
    ws.write_catalog_cli(&catalog_without_p_member);

    assert!(ws.run_cli(&["enable", "s"]).status.success());
    let m2 = Manifest::load(&ws.project).unwrap();
    assert!(!m2.skills.disabled.contains(&"s".to_string()));
    assert!(m2.skills.enabled.contains(&"s".to_string()));
    assert!(ws.project.join(".agents/skills/s").is_dir());
}

#[test]
fn acceptance_11_all_or_nothing_preflight_and_tui_cancel() {
    let ws = common::TestWorkspace::new();
    let s1 = ws.add_central_skill("s1", "# S1\n", &["P"]);
    let s2 = ws.add_central_skill("s2", "# S2\n", &["P"]);
    let catalog = Catalog {
        agents: ws.default_agents(),
        skills: vec![s1, s2],
        presets: vec![common::preset("P", 2)],
    };
    ws.write_catalog_cli(&catalog);

    // Conflict on 2nd skill s2
    let conflict = ws.project.join(".agents/skills/s2");
    fs::create_dir_all(&conflict).unwrap();
    fs::write(conflict.join("SKILL.md"), "# Conflicting local\n").unwrap();

    // CLI without --force aborts before touching 1st skill s1 or manifest
    let blocked = ws.run_cli(&["preset", "enable", "P"]);
    assert!(!blocked.status.success());
    assert!(!Manifest::path_in(&ws.project).exists());
    assert!(!ws.project.join(".agents/skills/s1").exists());
    assert!(!StateLedger::path_in(&ws.project).exists());

    // TUI dialog cancel leaves zero writes
    let mut app = AppState::new_with_protected(&ws.project, catalog, None, vec![]).unwrap();
    app.begin_mutation(MutationIntent::EnablePresets(vec!["P".into()]));
    app.save_pending();
    assert!(matches!(app.modal, ModalState::Confirm { .. }));
    app.cancel_modal();
    assert!(!Manifest::path_in(&ws.project).exists());
    assert!(!ws.project.join(".agents/skills/s1").exists());

    // With --force, converges cleanly
    let forced = ws.run_cli(&["--force", "preset", "enable", "P"]);
    assert!(forced.status.success());
    assert!(ws.project.join(".agents/skills/s1").is_dir());
    assert_eq!(fs::read_to_string(conflict.join("SKILL.md")).unwrap(), "# S2\n");
}

#[test]
fn acceptance_12_obsolete_links_shared_dirs_and_final_skill_gitignore_cleanliness() {
    let ws = common::TestWorkspace::new();
    common::init_git_repo(&ws.project);

    let s = ws.add_central_skill("alpha", "# Alpha\n", &[]);
    let custom_old = AgentInfo {
        key: "foo".into(),
        display_name: "Foo".into(),
        installed: true,
        enabled: true,
        skills_dir: Some(ws.home.join(".foo/skills")),
        project_relative_skills_dir: Some(".foo-old/skills".into()),
        is_custom: true,
        category: None,
    };
    let trae = AgentInfo {
        key: "trae".into(),
        display_name: "Trae".into(),
        installed: true,
        enabled: true,
        skills_dir: Some(ws.home.join(".trae/skills")),
        project_relative_skills_dir: Some(".trae/skills".into()),
        is_custom: false,
        category: None,
    };
    let trae_cn = AgentInfo {
        key: "trae_cn".into(),
        display_name: "Trae CN".into(),
        installed: true,
        enabled: true,
        skills_dir: Some(ws.home.join(".trae/skills")),
        project_relative_skills_dir: Some(".trae/skills".into()),
        is_custom: false,
        category: None,
    };

    let catalog1 = Catalog {
        agents: vec![custom_old, trae.clone(), trae_cn.clone()],
        skills: vec![s.clone()],
        presets: vec![],
    };
    ws.write_catalog_cli(&catalog1);

    let m = Manifest {
        gitignore: true,
        ..Manifest::default()
    };
    m.save(&ws.project, &[]).unwrap();

    assert!(ws.run_cli(&["enable", "alpha"]).status.success());
    assert!(ws.project.join(".foo-old/skills/alpha").is_symlink());
    assert!(ws.project.join(".trae/skills/alpha").is_symlink());

    // Add a non-managed directory in .foo-old/skills that must be preserved untouched
    let non_managed = ws.project.join(".foo-old/skills/keep-me");
    fs::create_dir_all(&non_managed).unwrap();
    fs::write(non_managed.join("notes.txt"), "keep").unwrap();

    // (a) Change foo's project_relative_skills_dir to .foo-new/skills and run sync
    let custom_new = AgentInfo {
        key: "foo".into(),
        display_name: "Foo".into(),
        installed: true,
        enabled: true,
        skills_dir: Some(ws.home.join(".foo/skills")),
        project_relative_skills_dir: Some(".foo-new/skills".into()),
        is_custom: true,
        category: None,
    };
    let catalog2 = Catalog {
        agents: vec![custom_new, trae, trae_cn],
        skills: vec![s],
        presets: vec![],
    };
    ws.write_catalog_cli(&catalog2);

    assert!(ws.run_cli(&["sync"]).status.success());
    assert!(ws.project.join(".foo-new/skills/alpha").is_symlink());
    assert!(!ws.project.join(".foo-old/skills/alpha").exists());
    assert!(non_managed.join("notes.txt").is_file());

    // (b) Disabling one of two shared .trae/skills agents preserves symlink and reports it
    let dis1 = ws.run_cli(&["agents", "disable", "trae"]);
    assert!(dis1.status.success());
    assert!(
        String::from_utf8_lossy(&dis1.stdout).contains("shared dir .trae/skills still linked via trae_cn")
    );
    assert!(ws.project.join(".trae/skills/alpha").is_symlink());

    // Add unmanaged file in .trae/skills to confirm it remains intact when both are disabled
    fs::write(ws.project.join(".trae/skills/local.txt"), "user").unwrap();
    assert!(ws.run_cli(&["agents", "disable", "trae_cn"]).status.success());
    assert!(!ws.project.join(".trae/skills/alpha").exists());
    assert!(ws.project.join(".trae/skills/local.txt").is_file());
    assert!(ws.project.join(".trae/skills").is_dir());

    // (c) Disable final skill -> zero untracked .agents/.agent-companion-* files in git status
    assert!(ws.run_cli(&["disable", "alpha"]).status.success());
    let porcelain = common::git_status_porcelain(&ws.project);
    assert!(
        !porcelain.contains(".agent-companion-state.json")
            && !porcelain.contains(".agent-companion.lock"),
        "expected lock & ledger ignored in git status, got:\n{porcelain}"
    );

    // Unused import check helper usage
    let _ = relative_symlink_target(
        &ws.project.join(".foo-new/skills/alpha"),
        &ws.project.join(".agents/skills/alpha"),
    );
}

#[test]
fn gitignore_stays_synced_with_subsequent_changes_until_removed() {
    let ws = common::TestWorkspace::new();
    let s1 = ws.add_central_skill("alpha", "alpha-v1", &[]);
    let s2 = ws.add_central_skill("beta", "beta-v1", &[]);
    let catalog = Catalog {
        agents: ws.default_agents(),
        skills: vec![s1, s2],
        presets: vec![],
    };
    ws.write_catalog_cli(&catalog);

    // Default `gitignore = true` automatically creates and populates `.gitignore` on first enable.
    assert!(ws.run_cli(&["enable", "alpha"]).status.success());
    assert!(Manifest::load(&ws.project).unwrap().gitignore);
    let gi1 = fs::read_to_string(ws.project.join(".gitignore")).unwrap();
    assert!(gi1.contains("/.agents/skills/alpha/"));
    assert!(!gi1.contains("/.agents/skills/beta/"));

    // Subsequent enable automatically updates `.gitignore`.
    assert!(ws.run_cli(&["enable", "beta"]).status.success());
    let gi2 = fs::read_to_string(ws.project.join(".gitignore")).unwrap();
    assert!(gi2.contains("/.agents/skills/alpha/"));
    assert!(gi2.contains("/.agents/skills/beta/"));
    assert!(gi2.contains("/.codex/skills/beta"));

    // Even if `gitignore = false` in `.agent-companion.toml` while a managed block exists,
    // subsequent mutations keep the managed block in sync.
    let mut m = Manifest::load(&ws.project).unwrap();
    m.gitignore = false;
    m.save(&ws.project, &[]).unwrap();

    assert!(ws.run_cli(&["disable", "beta"]).status.success());
    let gi3 = fs::read_to_string(ws.project.join(".gitignore")).unwrap();
    assert!(gi3.contains("/.agents/skills/alpha/"));
    assert!(!gi3.contains("/.agents/skills/beta/"));

    // `agc gitignore --remove` strips the block and sets `gitignore = false`;
    // subsequent mutations no longer touch `.gitignore`.
    assert!(ws.run_cli(&["gitignore", "--remove"]).status.success());
    assert!(!Manifest::load(&ws.project).unwrap().gitignore);
    let gi4 = fs::read_to_string(ws.project.join(".gitignore")).unwrap();
    assert!(!gi4.contains("agent-companion managed"));

    assert!(ws.run_cli(&["enable", "beta"]).status.success());
    let gi5 = fs::read_to_string(ws.project.join(".gitignore")).unwrap();
    assert!(!gi5.contains("agent-companion managed"));
    assert!(!gi5.contains("/.agents/skills/beta/"));

    // Running `agc gitignore` re-enables `gitignore = true` and repopulates `.gitignore`.
    assert!(ws.run_cli(&["gitignore"]).status.success());
    assert!(Manifest::load(&ws.project).unwrap().gitignore);
    let gi6 = fs::read_to_string(ws.project.join(".gitignore")).unwrap();
    assert!(gi6.contains("/.agents/skills/alpha/"));
    assert!(gi6.contains("/.agents/skills/beta/"));
}
