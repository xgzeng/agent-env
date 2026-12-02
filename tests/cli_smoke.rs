use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_skills-companion")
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
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(proj.join(".skills-companion.toml").is_file());

    // enable alpha
    let out = run(&["enable", "alpha"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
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
    assert!(ad.status.success(), "{}", String::from_utf8_lossy(&ad.stderr));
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
    assert!(!missing_err.contains("--force"), "unexpected --force hint: {missing_err}");

    // Class B blocker: local edit -> disable fails mentioning --force; --force succeeds
    fs::write(proj.join(".agents/skills/alpha/SKILL.md"), "# Modified locally\n").unwrap();
    let dis_blocked = run(&["disable", "alpha"]);
    assert!(!dis_blocked.status.success());
    let dis_err = String::from_utf8_lossy(&dis_blocked.stderr);
    assert!(dis_err.contains("--force"), "expected --force hint: {dis_err}");

    let dis_forced = run(&["--force", "disable", "alpha"]);
    assert!(dis_forced.status.success(), "{}", String::from_utf8_lossy(&dis_forced.stderr));
    assert!(!proj.join(".agents/skills/alpha").exists());
}
