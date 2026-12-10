//! Native project MCP paths and checks shared by preview and apply.

use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use rustix::fd::OwnedFd;
use rustix::fs::{Mode, OFlags, open, openat};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};

use crate::fs_ops::{canonicalize_project_root, check_containment, validate_relative_path};

/// Project-native MCP configuration destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    /// Codex CLI and other Codex clients that load project TOML.
    Codex,
    /// Claude Code project JSON.
    ClaudeCode,
    /// Antigravity CLI workspace JSON.
    Antigravity,
}

impl Target {
    /// Known client destinations, including candidates awaiting live verification.
    pub const ALL: [Self; 3] = [Self::Codex, Self::ClaudeCode, Self::Antigravity];

    /// Indicates whether this build has verified rendering mappings for the target.
    #[must_use]
    pub const fn has_verified_mappings(self) -> bool {
        !super::capabilities::Capabilities::for_target(self)
            .mappings
            .is_empty()
    }

    /// Returns the Skills Manager agent key for this target.
    #[must_use]
    pub const fn agent_key(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::ClaudeCode => "claude_code",
            Self::Antigravity => "antigravity",
        }
    }

    /// Returns the project-relative native configuration path.
    #[must_use]
    pub const fn relative_path(self) -> &'static str {
        match self {
            Self::Codex => ".codex/config.toml",
            Self::ClaudeCode => ".mcp.json",
            Self::Antigravity => ".agents/mcp_config.json",
        }
    }
}

/// Resolves a safe project file destination that may be absent.
///
/// # Errors
///
/// Rejects protected paths, symlinks below the project root, and unexpected file types.
pub fn checked_file_path(root: &Path, relative: &Path, protected: &[PathBuf]) -> Result<PathBuf> {
    validate_relative_path(relative).map_err(|b| anyhow!("{b}"))?;
    let root = canonicalize_project_root(root)?;
    let path = root.join(relative);
    let mut component_path = root.clone();
    for component in relative.components() {
        component_path.push(component);
        match fs::symlink_metadata(&component_path) {
            Ok(metadata) if component_path == path && metadata.is_file() => continue,
            Ok(metadata) if component_path != path && metadata.is_dir() => continue,
            Ok(_) => {
                bail!(
                    "unsafe MCP path '{}': expected a real directory or a regular destination file",
                    component_path.display()
                );
            }
            Err(err) if err.kind() == ErrorKind::NotFound => break,
            Err(err) => {
                return Err(err).with_context(|| format!("inspecting '{}'", path.display()));
            }
        }
    }
    check_containment(&path, &root, protected).map_err(|b| anyhow!("{b}"))?;
    Ok(path)
}

/// Reads a regular file without following a symlink swapped in after path validation.
pub(crate) fn read_project_file(
    root: &Path,
    relative: &Path,
    protected: &[PathBuf],
) -> Result<Option<Vec<u8>>> {
    let path = checked_file_path(root, relative, protected)?;
    let error = |err: Errno| {
        anyhow::Error::new(std::io::Error::from(err))
            .context(format!("opening MCP file '{}'", path.display()))
    };
    let mut dir = open(
        canonicalize_project_root(root)?,
        directory_flags(),
        Mode::empty(),
    )
    .map_err(error)?;
    let mut components = relative.components().peekable();
    while let Some(component) = components.next() {
        if components.peek().is_none() {
            let fd = match openat(
                &dir,
                component.as_os_str(),
                OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
                Mode::empty(),
            ) {
                Ok(fd) => fd,
                Err(Errno::NOENT) => return Ok(None),
                Err(err) => return Err(error(err)),
            };
            let io_error = |err: std::io::Error| {
                anyhow::Error::new(err).context(format!("reading MCP file '{}'", path.display()))
            };
            let mut file = File::from(fd);
            if !file.metadata().map_err(io_error)?.is_file() {
                bail!(
                    "unsafe MCP path '{}': expected a regular destination file",
                    path.display()
                );
            }
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).map_err(io_error)?;
            return Ok(Some(bytes));
        }
        dir = match openat(
            &dir,
            component.as_os_str(),
            directory_flags(),
            Mode::empty(),
        ) {
            Ok(dir) => dir,
            Err(Errno::NOENT) => return Ok(None),
            Err(err) => return Err(error(err)),
        };
    }
    bail!("unsafe MCP path '{}': expected a file path", path.display())
}

fn directory_flags() -> OFlags {
    OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::DIRECTORY
}

/// Opens a verified file's parent with no symlink traversal at any level.
pub(crate) fn open_parent(root: &Path, relative: &Path, protected: &[PathBuf]) -> Result<OwnedFd> {
    let path = checked_file_path(root, relative, protected)?;
    let error = |err: Errno| {
        anyhow::Error::new(std::io::Error::from(err))
            .context(format!("opening parent directory for '{}'", path.display()))
    };
    let root = canonicalize_project_root(root)?;
    let mut dir = open(root, directory_flags(), Mode::empty()).map_err(error)?;
    let parent = relative
        .parent()
        .ok_or_else(|| anyhow!("unsafe MCP path '{}': expected a file path", path.display()))?;
    for component in parent.components() {
        dir = openat(
            &dir,
            component.as_os_str(),
            directory_flags(),
            Mode::empty(),
        )
        .map_err(error)?;
    }
    Ok(dir)
}

/// Opens a verified file's parent if every ancestor directory currently exists.
pub(crate) fn open_parent_if_exists(
    root: &Path,
    relative: &Path,
    protected: &[PathBuf],
) -> Result<Option<OwnedFd>> {
    let path = checked_file_path(root, relative, protected)?;
    let error = |err: Errno| {
        anyhow::Error::new(std::io::Error::from(err))
            .context(format!("opening parent directory for '{}'", path.display()))
    };
    let root = canonicalize_project_root(root)?;
    let mut dir = open(root, directory_flags(), Mode::empty()).map_err(error)?;
    let parent = relative
        .parent()
        .ok_or_else(|| anyhow!("unsafe MCP path '{}': expected a file path", path.display()))?;
    for component in parent.components() {
        dir = match openat(
            &dir,
            component.as_os_str(),
            directory_flags(),
            Mode::empty(),
        ) {
            Ok(dir) => dir,
            Err(Errno::NOENT) => return Ok(None),
            Err(err) => return Err(error(err)),
        };
    }
    Ok(Some(dir))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::Path;

    use tempfile::TempDir;

    use super::checked_file_path;

    #[test]
    fn checks_missing_files_and_rejects_symlinks_and_wrong_types() {
        let root = TempDir::new().unwrap();
        let relative = Path::new(".codex/config.toml");
        assert_eq!(
            checked_file_path(root.path(), relative, &[]).unwrap(),
            root.path().canonicalize().unwrap().join(relative)
        );

        fs::create_dir(root.path().join("actual")).unwrap();
        symlink("actual", root.path().join(".codex")).unwrap();
        assert!(
            format!(
                "{:#}",
                checked_file_path(root.path(), relative, &[]).unwrap_err()
            )
            .contains("unsafe MCP path")
        );

        fs::remove_file(root.path().join(".codex")).unwrap();
        fs::create_dir(root.path().join(".codex")).unwrap();
        symlink("missing", root.path().join(relative)).unwrap();
        assert!(
            format!(
                "{:#}",
                checked_file_path(root.path(), relative, &[]).unwrap_err()
            )
            .contains("unsafe MCP path")
        );

        fs::remove_file(root.path().join(relative)).unwrap();
        fs::create_dir(root.path().join(relative)).unwrap();
        assert!(
            format!(
                "{:#}",
                checked_file_path(root.path(), relative, &[]).unwrap_err()
            )
            .contains("unsafe MCP path")
        );
    }
}
