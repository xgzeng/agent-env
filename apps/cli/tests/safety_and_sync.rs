//! Acceptance Tests #2, #3, #7, #8, #9, #10, #11, #12.

mod common;

use std::fs;
use std::os::unix::fs::symlink;

use tempfile::TempDir;

use agent_env::fs_ops::relative_symlink_target;
use agent_env::project::ledger::StateLedger;
use agent_env::project::manifest::Manifest;
use agent_env::project::{Request, SkillStatus, evaluate_project};
use agent_env::registry;
use agent_env::registry::Registry;
use agent_env_cli::tui::app::{AppState, ModalState};

#[test]
fn sync_dry_run_previews_changes_without_writing() {
    let ws = common::TestWorkspace::new();
    let catalog = Registry {
        installed_agents: ws.default_installed_agents(),
        skills: Registry::index_skills([ws.add_central_skill("review", "# Central\n")]),
        ..Registry::default()
    };
    ws.write_catalog_cli(&catalog);

    let empty = ws.run_cli(&["sync", "--dry-run"]);
    assert!(empty.status.success());
    assert!(String::from_utf8_lossy(&empty.stdout).contains("No changes planned."));
    assert_eq!(fs::read_dir(&ws.project).unwrap().count(), 0);

    let manifest = b"[agents]\ncodex = true\nclaude_code = true\n[skills]\nreview = true\n";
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
    let ledger = StateLedger::path_in(&ws.project);
    let gitignore = ws.project.join(".gitignore");
    let before_ledger = fs::read(&ledger).unwrap();
    let before_gitignore = fs::read(&gitignore).unwrap();
    fs::write(&local, "# Edited locally\n").unwrap();
    fs::remove_file(&link).unwrap();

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

    // Simulate removing a skill from the manifest in Git, then preview cleanup.
    fs::write(&local, "# Central\n").unwrap();
    fs::write(&manifest_path, "[skills]\n").unwrap();
    let stale = ws.run_cli(&["sync", "--dry-run"]);
    assert!(stale.status.success());
    let stdout = String::from_utf8_lossy(&stale.stdout);
    assert!(stdout.contains("Remove stale copy: review"));
    assert!(stdout.contains("Remove symlink if managed: .claude/skills/review"));
    assert!(local.is_file());
    assert!(ws.project.join(".claude/skills/review").is_symlink());
    assert_eq!(fs::read(&ledger).unwrap(), before_ledger);
    assert_eq!(fs::read(&gitignore).unwrap(), before_gitignore);
}

#[test]
fn sync_dry_run_reports_hard_blockers_even_with_force() {
    let ws = common::TestWorkspace::new();
    let catalog = Registry {
        installed_agents: ws.default_installed_agents(),
        skills: Registry::index_skills([ws.add_central_skill("review", "# Central\n")]),
        ..Registry::default()
    };
    ws.write_catalog_cli(&catalog);
    let external = TempDir::new().unwrap();
    symlink(external.path(), ws.project.join(".codex")).unwrap();
    fs::write(
        Manifest::path_in(&ws.project),
        "[agents]\ncodex = true\nclaude_code = true\n[skills]\nreview = true\n",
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

    let s_best = ws.add_central_skill("rust-best-practices", "# Best\n");
    let s_review = ws.add_central_skill("rust-review", "# Review\n");
    let s_jeffrey = ws.add_central_skill("jeff-skill", "# Jeff\n");

    let catalog = Registry {
        installed_agents: ws.default_installed_agents(),
        skills: Registry::index_skills([s_best.clone(), s_review.clone(), s_jeffrey.clone()]),
        ..Registry::default()
    };
    ws.write_catalog_cli(&catalog);
    ws.write_presets(
        r#"version = 1
[presets.Rust]
skills = ["rust-best-practices", "rust-review"]
[presets.Jeffrey]
skills = ["jeff-skill"]
"#,
    );

    // Enable gitignore = true, Rust, Jeffrey, and disable rust-review; plus an Unmanaged local skill.
    let m = Manifest::new(catalog.installed_agents);
    m.save(&ws.project, &[]).unwrap();

    assert!(
        ws.run_cli(&["preset", "enable", "Rust", "Jeffrey"])
            .status
            .success()
    );
    assert!(ws.run_cli(&["disable", "rust-review"]).status.success());

    let local_skill = ws.project.join(".agents/skills/my-local-skill");
    fs::create_dir_all(&local_skill).unwrap();
    fs::write(local_skill.join("SKILL.md"), "# Local\n").unwrap();

    // Remove Rust from local registry
    let catalog_missing_rust = Registry {
        installed_agents: ws.default_installed_agents(),
        skills: Registry::index_skills([s_jeffrey]),
        ..Registry::default()
    };
    ws.write_catalog_cli(&catalog_missing_rust);
    ws.write_presets(
        r#"version = 1
[presets.Jeffrey]
skills = ["jeff-skill"]
"#,
    );

    // Run sync + preset disable Jeffrey
    let sync_out = ws.run_cli(&["sync"]);
    assert!(sync_out.status.success());
    assert!(
        ws.run_cli(&["preset", "disable", "Jeffrey"])
            .status
            .success()
    );

    // (a) Missing Preset reported & only the saved Rust members are retained
    let st_out = ws.run_cli(&["status"]);
    assert!(String::from_utf8_lossy(&st_out.stdout).contains("Missing Preset(s): Rust"));
    assert!(
        ws.project
            .join(".agents/skills/rust-best-practices")
            .is_dir()
    );
    assert!(
        ws.project
            .join(".codex/skills/rust-best-practices")
            .is_symlink()
    );
    assert!(!ws.project.join(".agents/skills/jeff-skill").exists());

    // (b) rust-review remains preserved in [skills] disabled
    let manifest = Manifest::load(&ws.project).unwrap();
    assert!(manifest.skills.is_disabled("rust-review"));

    // (c) .gitignore retains entries for preserved copies, symlinks, state ledger, and lock file;
    // git status reports zero newly untracked managed files (ignore .gitignore & .agent-env.toml check separately).
    let gi = fs::read_to_string(ws.project.join(".gitignore")).unwrap();
    assert!(gi.contains("/.agents/skills/rust-best-practices/"));
    assert!(gi.contains("/.codex/skills/rust-best-practices"));
    for private in [
        "/.agent-env.lock",
        "/.agent-env.state.toml",
        "/.agent-env.state.toml.tmp.*",
        "/.agents/skills/.agent-env-*",
    ] {
        assert!(gi.lines().any(|line| line == private));
    }

    let porcelain = common::git_status_porcelain(&ws.project);
    assert!(
        !porcelain.contains("rust-best-practices"),
        "porcelain: {porcelain}"
    );
    assert!(
        !porcelain.contains(".agent-env.lock"),
        "porcelain: {porcelain}"
    );

    // While Rust is still missing, explicit `disable rust-best-practices` removes it and records override
    assert!(
        ws.run_cli(&["disable", "rust-best-practices"])
            .status
            .success()
    );
    assert!(
        !ws.project
            .join(".agents/skills/rust-best-practices")
            .exists()
    );
    assert!(
        Manifest::load(&ws.project)
            .unwrap()
            .skills
            .is_disabled("rust-best-practices")
    );

    // Restore Rust with rust-extra added
    let s_extra = ws.add_central_skill("rust-extra", "# Extra\n");
    let restored = Registry {
        installed_agents: ws.default_installed_agents(),
        skills: Registry::index_skills([s_best, s_review, s_extra]),
        ..Registry::default()
    };
    ws.write_catalog_cli(&restored);
    let reg_path = ws.write_presets(
        r#"version = 1
[presets.Rust]
skills = ["rust-best-practices", "rust-review", "rust-extra"]
"#,
    );
    assert!(ws.run_cli(&["sync"]).status.success());

    assert!(!ws.project.join(".agents/skills/rust-extra").exists());
    let list = ws.run_cli(&["preset", "list"]);
    assert!(String::from_utf8_lossy(&list.stdout).contains("[New] skill rust-extra"));
    assert!(ws.run_cli(&["preset", "enable", "Rust"]).status.success());
    let loaded_reg = registry::load(&reg_path).unwrap();
    let state = evaluate_project(
        &ws.project,
        &restored,
        loaded_reg.as_ref(),
        &Manifest::load(&ws.project).unwrap(),
        &StateLedger::load(&ws.project).unwrap(),
    )
    .unwrap();
    assert_eq!(
        state.skills["rust-review"].status,
        SkillStatus::DisabledOverride
    );
    assert_eq!(
        state.skills["rust-best-practices"].status,
        SkillStatus::DisabledOverride
    );
    assert_eq!(
        state.skills["my-local-skill"].status,
        SkillStatus::Unmanaged
    );
    assert_eq!(
        state.skills["rust-extra"].status,
        SkillStatus::EnabledInSync
    );
    assert!(!ws.project.join(".agents/skills/jeff-skill").exists());

    // Preset drops rust-extra. Sync preserves it until membership is refreshed.
    let dropped = Registry {
        installed_agents: ws.default_installed_agents(),
        skills: Registry::index_skills([ws.add_central_skill("rust-best-practices", "# Best\n")]),
        ..Registry::default()
    };
    ws.write_catalog_cli(&dropped);
    ws.write_presets(
        r#"version = 1
[presets.Rust]
skills = ["rust-best-practices"]
"#,
    );
    assert!(ws.run_cli(&["sync"]).status.success());
    assert!(ws.project.join(".agents/skills/rust-extra").exists());
    let list = ws.run_cli(&["preset", "list"]);
    assert!(String::from_utf8_lossy(&list.stdout).contains("[Removed] skill rust-extra"));
    assert!(ws.run_cli(&["preset", "enable", "Rust"]).status.success());
    assert!(!ws.project.join(".agents/skills/rust-extra").exists());
}

#[test]
fn acceptance_3_embedded_git_protection() {
    let ws = common::TestWorkspace::new();
    let s = ws.add_central_skill("git-skill", "# V1\n");
    let catalog = Registry {
        installed_agents: ws.default_installed_agents(),
        skills: Registry::index_skills([s]),
        ..Registry::default()
    };
    ws.write_catalog_cli(&catalog);

    assert!(
        ws.run_cli(&["--force", "enable", "git-skill"])
            .status
            .success()
    );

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
    assert_eq!(
        fs::read_to_string(skill_dir.join("SKILL.md")).unwrap(),
        "# V2\n"
    );
    assert!(!skill_dir.join(".git").exists());
}

#[test]
fn acceptance_7_unmanaged_collision_vs_fresh_clone_adoption() {
    let ws = common::TestWorkspace::new();
    let review = ws.add_central_skill("review", "# Central\n");
    let catalog = Registry {
        installed_agents: ws.default_installed_agents(),
        skills: Registry::index_skills([review]),
        ..Registry::default()
    };
    ws.write_catalog_cli(&catalog);

    // Pre-populate manifest with `review` enabled
    let mut m = Manifest::new(catalog.installed_agents);
    m.skills.enable("review");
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
    assert!(
        adopted.status.success(),
        "{}",
        String::from_utf8_lossy(&adopted.stderr)
    );
    assert!(ws.project.join(".codex/skills/review").is_symlink());
    assert!(
        StateLedger::load(&ws.project)
            .unwrap()
            .deployed
            .contains_key("review")
    );
}

#[test]
fn acceptance_8_resolved_path_containment_even_with_force() {
    let ws = common::TestWorkspace::new();
    let foo = ws.add_central_skill("foo", "# Foo\n");
    let catalog = Registry {
        installed_agents: ws.default_installed_agents(),
        skills: Registry::index_skills([foo]),
        ..Registry::default()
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
    let a = ws.add_central_skill("skill-a", "# A\n");
    let catalog = Registry {
        installed_agents: ws.default_installed_agents(),
        skills: Registry::index_skills([a]),
        ..Registry::default()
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
    app.apply_change(Request::enable_skills(["skill-a", "missing-b"]));
    assert!(matches!(app.modal, ModalState::HardError { .. }));
    assert!(!Manifest::path_in(&ws.project).exists());
}

#[test]
fn acceptance_10_effective_set_enable_idempotency_and_stale_override_recovery() {
    let ws = common::TestWorkspace::new();
    let s = ws.add_central_skill("s", "# S\n");
    let catalog = Registry {
        installed_agents: ws.default_installed_agents(),
        skills: Registry::index_skills([s]),
        ..Registry::default()
    };
    ws.write_catalog_cli(&catalog);
    ws.write_presets("version = 1\n[presets.P]\nskills = [\"s\"]\n");

    // (a) Enable P, then `enable s` leaves manifest without s in [skills] enabled
    assert!(
        ws.run_cli(&["--force", "preset", "enable", "P"])
            .status
            .success()
    );
    assert!(ws.run_cli(&["enable", "s"]).status.success());
    let m1 = Manifest::load(&ws.project).unwrap();
    assert!(m1.skills.is_empty());

    assert!(ws.run_cli(&["preset", "disable", "P"]).status.success());
    assert!(!ws.project.join(".agents/skills/s").exists());

    // (b) User disabled s under P, then preset removes s from P -> stale override
    assert!(ws.run_cli(&["preset", "enable", "P"]).status.success());
    assert!(ws.run_cli(&["disable", "s"]).status.success());
    assert!(Manifest::load(&ws.project).unwrap().skills.is_disabled("s"));

    ws.write_presets("version = 1\n[presets.P]\n");

    assert!(ws.run_cli(&["enable", "s"]).status.success());
    assert!(Manifest::load(&ws.project).unwrap().skills.is_empty());
    assert!(ws.run_cli(&["preset", "enable", "P"]).status.success());
    assert!(ws.run_cli(&["enable", "s"]).status.success());
    let m2 = Manifest::load(&ws.project).unwrap();
    assert!(!m2.skills.is_disabled("s"));
    assert!(m2.skills.is_enabled("s"));
    assert!(ws.project.join(".agents/skills/s").is_dir());
}

#[test]
fn acceptance_11_all_or_nothing_preflight_and_tui_cancel() {
    let ws = common::TestWorkspace::new();
    let s1 = ws.add_central_skill("s1", "# S1\n");
    let s2 = ws.add_central_skill("s2", "# S2\n");
    let catalog = Registry {
        installed_agents: ws.default_installed_agents(),
        skills: Registry::index_skills([s1, s2]),
        ..Registry::default()
    };
    ws.write_catalog_cli(&catalog);
    let reg_path = ws.write_presets("version = 1\n[presets.P]\nskills = [\"s1\", \"s2\"]\n");

    // Conflict on 2nd skill s2
    let conflict = ws.project.join(".agents/skills/s2");
    fs::create_dir_all(&conflict).unwrap();
    fs::write(conflict.join("SKILL.md"), "# Conflicting local\n").unwrap();

    // CLI without --force aborts before touching 1st skill s1 or manifest
    let blocked = ws.run_cli(&["preset", "enable", "P"]);
    assert!(!blocked.status.success());
    assert!(!Manifest::path_in(&ws.project).exists());
    assert!(!ws.project.join(".agents/skills/s1").exists());
    assert_eq!(
        StateLedger::load(&ws.project).unwrap(),
        StateLedger::default()
    );

    // TUI dialog cancel leaves zero writes
    let mut app = AppState::new_with_protected(&ws.project, catalog, None, vec![]).unwrap();
    app.set_mcp_registry_path(reg_path);
    app.apply_change(Request::enable_presets(["P"]));
    assert!(matches!(app.modal, ModalState::Confirm { .. }));
    app.cancel_modal();
    assert!(!Manifest::path_in(&ws.project).exists());
    assert!(!ws.project.join(".agents/skills/s1").exists());

    // With --force, converges cleanly
    let forced = ws.run_cli(&["--force", "preset", "enable", "P"]);
    assert!(forced.status.success());
    assert!(ws.project.join(".agents/skills/s1").is_dir());
    assert_eq!(
        fs::read_to_string(conflict.join("SKILL.md")).unwrap(),
        "# S2\n"
    );
}

#[test]
fn acceptance_12_obsolete_links_unmanaged_preservation_and_final_skill_gitignore_cleanliness() {
    let ws = common::TestWorkspace::new();
    common::init_git_repo(&ws.project);

    let s = ws.add_central_skill("alpha", "# Alpha\n");
    let catalog = Registry {
        installed_agents: ws.default_installed_agents(),
        skills: Registry::index_skills([s]),
        ..Registry::default()
    };
    ws.write_catalog_cli(&catalog);

    let m = Manifest::new(catalog.installed_agents);
    m.save(&ws.project, &[]).unwrap();

    assert!(ws.run_cli(&["enable", "alpha"]).status.success());
    assert!(ws.project.join(".codex/skills/alpha").is_symlink());
    assert!(ws.project.join(".claude/skills/alpha").is_symlink());

    // Add a non-managed directory in .codex/skills that must be preserved untouched
    let non_managed = ws.project.join(".codex/skills/keep-me");
    fs::create_dir_all(&non_managed).unwrap();
    fs::write(non_managed.join("notes.txt"), "keep").unwrap();

    // (a) Disabling codex removes its managed symlink while preserving unmanaged files & claude link
    let dis1 = ws.run_cli(&["agents", "disable", "codex"]);
    assert!(dis1.status.success());
    assert!(!ws.project.join(".codex/skills/alpha").exists());
    assert!(non_managed.join("notes.txt").is_file());
    assert!(ws.project.join(".claude/skills/alpha").is_symlink());

    // Add unmanaged file in .claude/skills to confirm it remains intact when claude_code is disabled
    fs::write(ws.project.join(".claude/skills/local.txt"), "user").unwrap();
    assert!(
        ws.run_cli(&["agents", "disable", "claude_code"])
            .status
            .success()
    );
    assert!(!ws.project.join(".claude/skills/alpha").exists());
    assert!(ws.project.join(".claude/skills/local.txt").is_file());
    assert!(ws.project.join(".claude/skills").is_dir());

    // (b) Disabling the final skill keeps the local lock file ignored.
    assert!(ws.run_cli(&["disable", "alpha"]).status.success());
    let porcelain = common::git_status_porcelain(&ws.project);
    assert!(
        !porcelain.contains(".agent-env.lock"),
        "expected lock & ledger ignored in git status, got:\n{porcelain}"
    );

    // Unused import check helper usage
    let _ = relative_symlink_target(
        &ws.project.join(".codex/skills/alpha"),
        &ws.project.join(".agents/skills/alpha"),
    );
}

#[test]
fn gitignore_stays_synced_with_subsequent_changes_until_removed() {
    let ws = common::TestWorkspace::new();
    let s1 = ws.add_central_skill("alpha", "alpha-v1");
    let s2 = ws.add_central_skill("beta", "beta-v1");
    let catalog = Registry {
        installed_agents: ws.default_installed_agents(),
        skills: Registry::index_skills([s1, s2]),
        ..Registry::default()
    };
    ws.write_catalog_cli(&catalog);

    // Default `gitignore = true` automatically creates and populates `.gitignore` on first enable.
    assert!(ws.run_cli(&["--force", "enable", "alpha"]).status.success());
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

    // Even if `gitignore = false` in `.agent-env.toml` while a managed block exists,
    // subsequent mutations keep the managed block in sync.
    let mut m = Manifest::load(&ws.project).unwrap();
    m.gitignore = false;
    m.save(&ws.project, &[]).unwrap();

    assert!(ws.run_cli(&["disable", "beta"]).status.success());
    let gi3 = fs::read_to_string(ws.project.join(".gitignore")).unwrap();
    assert!(gi3.contains("/.agents/skills/alpha/"));
    assert!(!gi3.contains("/.agents/skills/beta/"));

    // `agent-env gitignore --remove` strips the block and sets `gitignore = false`;
    // subsequent mutations no longer touch `.gitignore`.
    assert!(ws.run_cli(&["gitignore", "--remove"]).status.success());
    assert!(!Manifest::load(&ws.project).unwrap().gitignore);
    let gi4 = fs::read_to_string(ws.project.join(".gitignore")).unwrap();
    assert!(!gi4.contains("agent-env managed"));

    assert!(ws.run_cli(&["enable", "beta"]).status.success());
    let gi5 = fs::read_to_string(ws.project.join(".gitignore")).unwrap();
    assert!(!gi5.contains("agent-env managed"));
    assert!(!gi5.contains("/.agents/skills/beta/"));

    // Running `agent-env gitignore` re-enables `gitignore = true` and repopulates `.gitignore`.
    assert!(ws.run_cli(&["gitignore"]).status.success());
    assert!(Manifest::load(&ws.project).unwrap().gitignore);
    let gi6 = fs::read_to_string(ws.project.join(".gitignore")).unwrap();
    assert!(gi6.contains("/.agents/skills/alpha/"));
    assert!(gi6.contains("/.agents/skills/beta/"));
}

#[test]
fn focused_enable_repairs_clean_drift_but_defers_unrelated_edit_loss_even_with_force() {
    let ws = common::TestWorkspace::new();
    let catalog = Registry {
        installed_agents: ws.default_installed_agents(),
        skills: Registry::index_skills(
            ["first", "edited", "clean"].map(|name| ws.add_central_skill(name, "# Central")),
        ),
        ..Registry::default()
    };
    ws.write_catalog_cli(&catalog);
    assert!(
        ws.run_cli(&["--force", "enable", "edited", "clean"])
            .status
            .success()
    );
    let local = ws.project.join(".agents/skills/edited/SKILL.md");
    fs::write(&local, "local changes").unwrap();
    fs::write(
        Manifest::path_in(&ws.project),
        "[agents]\ncodex = true\nclaude_code = true\n[skills]\nclean = true\n",
    )
    .unwrap();
    let link = ws.project.join(".codex/skills/clean");
    fs::remove_file(&link).unwrap();
    let applied = ws.run_cli(&["--force", "enable", "first"]);
    assert!(applied.status.success());
    assert!(String::from_utf8_lossy(&applied.stdout).contains("Deferred skill 'edited'"));
    assert!(link.is_symlink());
    assert!(ws.project.join(".agents/skills/first/SKILL.md").exists());
    assert_eq!(fs::read_to_string(local).unwrap(), "local changes");
    assert!(!ws.run_cli(&["sync"]).status.success());
}

#[test]
fn new_installations_wait_for_project_opt_in_for_skills_and_mcp() {
    let ws = common::TestWorkspace::new();
    let catalog = Registry {
        installed_agents: ["codex".into()].into(),
        skills: Registry::index_skills([ws.add_central_skill("review", "# Review")]),
        ..Registry::default()
    };
    ws.write_catalog_cli(&catalog);
    ws.write_server(
        "tool",
        "version = 1\ntransport = 'stdio'\ncommand = 'fixture'\n",
    );
    let run = |args: &[&str]| {
        let output = ws.run_cli(args);
        assert!(
            output.status.success(),
            "{args:?} {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    let agents = || Manifest::load(&ws.project).unwrap().agents;
    run(&["init", "--force"]);
    assert_eq!(agents(), catalog.installed_agents);
    ws.install_agent_stubs(&ws.default_installed_agents());
    run(&["init"]);
    run(&["enable", "review", "tool"]);
    run(&["sync"]);
    assert_eq!(agents(), catalog.installed_agents);
    assert!(ws.project.join(".codex/skills/review").is_symlink());
    assert!(ws.project.join(".codex/config.toml").is_file());
    let link = ws.project.join(".claude/skills/review");
    let native = ws.project.join(".mcp.json");
    assert!(!link.is_symlink() && !native.exists());

    run(&["agents", "enable", "claude_code"]);
    assert_eq!(agents(), ws.default_installed_agents());
    assert!(link.is_symlink());
    assert!(fs::read_to_string(&native).unwrap().contains("fixture"));
    run(&["agents", "disable", "codex", "claude_code"]);
    run(&["sync"]);
    assert!(agents().is_empty());
    assert!(!link.is_symlink());
    assert!(
        !fs::read_to_string(Manifest::path_in(&ws.project))
            .unwrap()
            .contains("[agents]")
    );
    ws.install_agent_stubs(&Default::default());
    let listing = ws.run_cli(&["agents", "list"]);
    assert!(listing.status.success());
    let text = String::from_utf8(listing.stdout).unwrap();
    for key in ["codex", "claude_code", "antigravity"] {
        assert!(text.contains(key), "{text}");
    }
    assert!(
        !ws.run_cli(&["agents", "enable", "claude_code", "unknown-agent"])
            .status
            .success()
    );
    assert!(agents().is_empty());
    run(&["agents", "enable", "claude_code"]);
    assert_eq!(agents(), ["claude_code".into()].into());
    assert!(link.is_symlink());
    assert!(fs::read_to_string(&native).unwrap().contains("fixture"));
    run(&["sync"]);
    assert!(link.is_symlink());
    run(&["agents", "disable", "claude_code"]);
    assert!(!link.is_symlink());
    assert!(agents().is_empty());
}

#[test]
fn first_selection_with_no_installed_agents_keeps_future_agents_disabled() {
    let ws = common::TestWorkspace::new();
    ws.write_catalog_cli(&Registry {
        skills: Registry::index_skills([ws.add_central_skill("review", "# Review")]),
        ..Registry::default()
    });
    assert!(
        ws.run_cli(&["--force", "enable", "review"])
            .status
            .success()
    );
    assert!(Manifest::path_in(&ws.project).is_file());
    ws.install_agent_stubs(&ws.default_installed_agents());
    assert!(ws.run_cli(&["sync"]).status.success());
    assert!(Manifest::load(&ws.project).unwrap().agents.is_empty());
    assert!(ws.project.join(".agents/skills/review").is_dir());
    assert!(!ws.project.join(".codex/skills/review").is_symlink());
}
