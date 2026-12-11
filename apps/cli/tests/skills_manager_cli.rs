//! Acceptance Test #1: CLI pre-flight & sequential refresh safety.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

use agent_env::skills_manager::{Catalog, load_catalog_with_home};

fn snapshot_tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut map = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let rel = path.strip_prefix(root).unwrap().to_path_buf();
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                map.insert(rel, fs::read(&path).unwrap());
            }
        }
    }
    map
}

#[test]
fn acceptance_1_preflight_uninitialized_home_and_sequential_refresh_safety() {
    // Part A: Uninitialized $HOME fails preflight with zero files or directories created.
    let tmp = TempDir::new().unwrap();
    let uninit_home = tmp.path().join("uninitialized-home");
    fs::create_dir_all(&uninit_home).unwrap();

    let err = load_catalog_with_home(&uninit_home, None).unwrap_err();
    let msg = format!("{err:#}");
    assert!(msg.contains("Skills Manager pre-flight failed"), "{msg}");
    assert!(msg.contains("https://skillsmanager.dev"), "{msg}");
    assert!(!uninit_home.join(".skills-manager").exists());
    assert_eq!(fs::read_dir(&uninit_home).unwrap().count(), 0);

    // Also via binary CLI subprocess
    let proj = tmp.path().join("proj");
    fs::create_dir_all(&proj).unwrap();
    let out = Command::new(common::bin())
        .env("HOME", &uninit_home)
        .env_remove("SKILLS_MANAGER_CLI")
        .arg("--project")
        .arg(&proj)
        .arg("status")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(!uninit_home.join(".skills-manager").exists());

    // Part B: Sequential refresh against initialized skills-manager-cli fixture (and real >= 1.44.0
    // binary if installed in user's $HOME/.skills-manager/bin/skills-manager-cli).
    let ws = common::TestWorkspace::new();
    let s1 = ws.add_central_skill("rust-best", "# Rust Best\n", &["Rust"]);
    let catalog = Catalog {
        installed_agents: ws.default_installed_agents(),
        skills: vec![s1],
        presets: vec![common::preset("Rust", 1)],
    };
    ws.write_catalog_cli(&catalog);

    // Snapshot central library + .skills-manager tree before sequential load
    let before_lib = snapshot_tree(&ws.central_lib);
    let before_sm_files: Vec<_> = fs::read_dir(ws.home.join(".skills-manager"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();

    let loaded1 = load_catalog_with_home(&ws.home, Some(&ws.cli_script)).unwrap();
    let loaded2 = load_catalog_with_home(&ws.home, Some(&ws.cli_script)).unwrap();
    assert_eq!(loaded1.skills, catalog.skills);
    assert_eq!(loaded1.presets, catalog.presets);
    assert_eq!(loaded1, loaded2);

    let after_lib = snapshot_tree(&ws.central_lib);
    let after_sm_files: Vec<_> = fs::read_dir(ws.home.join(".skills-manager"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(before_lib, after_lib);
    assert_eq!(before_sm_files, after_sm_files);

    // If real skills-manager-cli >= 1.44.0 exists on this machine, also verify sequential refresh
    // against an isolated initialized temp HOME using the real binary.
    if let Some(real_home) = std::env::var_os("HOME").map(PathBuf::from) {
        let real_cli = real_home.join(".skills-manager/bin/skills-manager-cli");
        if real_cli.is_file()
            && fs::metadata(&real_cli)
                .map(|m| m.permissions().mode() & 0o111 != 0)
                .unwrap_or(false)
        {
            let iso_home = tmp.path().join("iso-real-home");
            fs::create_dir_all(&iso_home).unwrap();
            // Initialize isolated DB via real CLI once
            let init_out = Command::new(&real_cli)
                .env("HOME", &iso_home)
                .args(["--json", "presets", "list"])
                .output()
                .unwrap();
            assert!(init_out.status.success());

            let files_before = snapshot_tree(&iso_home.join(".skills-manager"))
                .keys()
                .cloned()
                .collect::<Vec<_>>();
            let cat_a = load_catalog_with_home(&iso_home, Some(&real_cli)).unwrap();
            let cat_b = load_catalog_with_home(&iso_home, Some(&real_cli)).unwrap();
            let files_after = snapshot_tree(&iso_home.join(".skills-manager"))
                .keys()
                .cloned()
                .collect::<Vec<_>>();

            assert_eq!(cat_a, cat_b);
            assert_eq!(files_before, files_after);
        }
    }
}
