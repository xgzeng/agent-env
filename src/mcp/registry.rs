//! Per-user MCP registry directory (`mcps/<name>.toml` + `presets.toml`) and transport validation.

pub mod editor;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io::{ErrorKind, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow};
use rustix::fs::{Dir, Mode, OFlags, open, openat};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};
use url::Url;

pub(super) const REGISTRY_VERSION: u32 = 1;

/// Filename of the unified presets document inside the per-user registry directory.
pub const PRESETS_FILE: &str = "presets.toml";

/// Subdirectory holding one `<name>.toml` file per MCP server inside the registry directory.
pub const MCPS_DIR: &str = "mcps";

/// Server definitions and preset membership shared by the user's projects.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Registry {
    /// MCP server definitions keyed by their unique name (matching `mcps/<name>.toml`).
    pub servers: BTreeMap<String, Server>,
    /// Unified presets keyed by their unique trimmed display name (matching `[presets.<name>]`).
    pub presets: BTreeMap<String, Preset>,
}

fn looks_like_uuid(word: &str) -> bool {
    word.len() == 36
        && word.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

impl Registry {
    /// Human-readable manifest key for a preset (its required trimmed `name`, or `id` if unknown).
    #[must_use]
    pub fn preset_key<'a>(&'a self, id: &'a str) -> &'a str {
        self.presets.get(id).map_or(id, |preset| preset.name.trim())
    }

    /// Native MCP entry name and manifest key for a server (its required trimmed `name`, or `id` if unknown).
    #[must_use]
    pub fn server_key<'a>(&'a self, id: &'a str) -> &'a str {
        self.servers.get(id).map_or(id, |server| server.name.trim())
    }

    /// Human-readable manifest keys for all presets defined in this registry.
    #[must_use]
    pub fn preset_keys(&self) -> BTreeSet<String> {
        self.presets
            .values()
            .map(|preset| preset.name.trim().to_owned())
            .collect()
    }

    /// Resolves a preset reference to its registry key (its unique trimmed display name).
    #[must_use]
    pub fn resolve_preset_id<'a>(&'a self, key: &str) -> Option<&'a str> {
        self.presets
            .get_key_value(key)
            .map(|(id, _)| id.as_str())
            .or_else(|| {
                self.presets
                    .iter()
                    .find(|(_, preset)| preset.name.trim() == key)
                    .map(|(id, _)| id.as_str())
            })
    }

    /// Resolves a preset reference to `(name, &Preset)`.
    #[must_use]
    pub fn find_preset<'a>(&'a self, key: &str) -> Option<(&'a str, &'a Preset)> {
        let id = self.resolve_preset_id(key)?;
        self.presets.get(id).map(|preset| (id, preset))
    }

    /// Resolves a server reference to its registry key (matching `mcps/<name>.toml`).
    #[must_use]
    pub fn resolve_server_id<'a>(&'a self, key: &str) -> Option<&'a str> {
        self.servers
            .get_key_value(key)
            .map(|(id, _)| id.as_str())
            .or_else(|| {
                self.servers
                    .iter()
                    .find(|(_, server)| server.name.trim() == key)
                    .map(|(id, _)| id.as_str())
            })
    }

    /// Replaces any UUID-shaped tokens in `message` with matching server or preset display names.
    #[must_use]
    pub fn replace_uuid_labels(&self, message: &str) -> String {
        let mut result = String::with_capacity(message.len());
        for token in
            message.split_inclusive(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        {
            let word = token
                .trim_end_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'));
            if looks_like_uuid(word) {
                let label = self
                    .servers
                    .get(word)
                    .map(|server| server.name.as_str())
                    .or_else(|| self.presets.get(word).map(|preset| preset.name.as_str()))
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .unwrap_or("unavailable registry item");
                result.push_str(label);
                result.push_str(&token[word.len()..]);
            } else {
                result.push_str(token);
            }
        }
        result
    }

    /// Returns whether `word` has the canonical 36-character hyphenated UUID shape.
    #[must_use]
    pub fn is_uuid_like(word: &str) -> bool {
        looks_like_uuid(word)
    }

    /// Resolves project MCP server selections against the definitions currently available.
    #[must_use]
    pub fn selection(&self, manifest: &crate::config::Manifest) -> super::McpSelection {
        let mut presets: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (id, preset) in &self.presets {
            let key = preset.name.trim().to_owned();
            presets.insert(key, preset.mcps.clone());
            presets
                .entry(id.clone())
                .or_insert_with(|| preset.mcps.clone());
        }
        let servers: BTreeSet<String> = self.servers.keys().cloned().collect();
        let mut server_key_to_id = BTreeMap::new();
        for id in self.servers.keys() {
            server_key_to_id.insert(id.clone(), id.clone());
            server_key_to_id.insert(self.server_key(id).to_owned(), id.clone());
        }
        super::resolve_selection(
            &manifest.presets,
            &manifest.mcps,
            &presets,
            &servers,
            &server_key_to_id,
        )
    }

    /// Enabled selections of the requested kind with no registry definition.
    #[must_use]
    pub fn missing_enabled(
        &self,
        manifest: &crate::config::Manifest,
        kind: crate::library::Kind,
    ) -> BTreeSet<String> {
        let selection = self.selection(manifest);
        match kind {
            crate::library::Kind::McpServer => selection
                .missing_servers
                .intersection(&selection.enabled_servers)
                .cloned()
                .collect(),
            crate::library::Kind::Preset => selection.missing_presets,
            crate::library::Kind::Skill => BTreeSet::new(),
        }
    }
}

/// A named unified preset holding both central skill names and MCP server references.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preset {
    /// Required unique trimmed display name (matches its `[presets.<name>]` table key).
    pub name: String,
    /// Optional summary for display in the Library.
    pub description: Option<String>,
    /// Central skill names (from Skills Manager) included in this preset.
    pub skills: BTreeSet<String>,
    /// MCP server names (matching `mcps/<name>.toml`) included in this preset.
    pub mcps: BTreeSet<String>,
}

/// A centrally defined MCP server loaded from `mcps/<name>.toml`.
#[derive(Clone, PartialEq, Eq)]
pub struct Server {
    /// Required unique identifier (`[A-Za-z0-9_-]+`), matching the `mcps/<name>.toml` file stem
    /// and used verbatim as the native MCP entry key.
    pub name: String,
    /// Optional summary for display in the Library.
    pub description: Option<String>,
    /// Default transport configuration and credential references.
    pub connection: Connection,
}

impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server")
            .field("name", &self.name)
            .field("connection", &self.connection)
            .finish()
    }
}

/// Transport chosen when creating a server in the MCP Library.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Transport {
    /// Local subprocess.
    #[default]
    Stdio,
    /// Streamable HTTP endpoint.
    Http,
}

/// A transport definition with credential references resolved only by the target agent.
#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "transport", rename_all = "snake_case", deny_unknown_fields)]
pub enum Connection {
    /// Local subprocess with configurable environment forwarding.
    Stdio {
        /// Executable name or path.
        command: String,
        /// Literal arguments. Store credentials in environment references instead.
        #[serde(default)]
        args: Vec<String>,
        /// Child environment variable names mapped to source environment names.
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
    /// Streamable HTTP with environment-based authentication references.
    Http {
        /// HTTP or HTTPS endpoint.
        url: String,
        /// Source variable for the bearer token, when configured.
        bearer_token_env_var: Option<String>,
        /// HTTP header names mapped to source environment variables.
        #[serde(default)]
        header_env: BTreeMap<String, String>,
    },
}

impl Connection {
    /// Returns the transport family of this definition.
    #[must_use]
    pub const fn transport(&self) -> Transport {
        match self {
            Self::Stdio { .. } => Transport::Stdio,
            Self::Http { .. } => Transport::Http,
        }
    }

    /// Formats a concise transport summary (`stdio: <command> [args]` or `http: <url>`).
    #[must_use]
    pub fn summary(&self) -> String {
        match self {
            Self::Stdio { command, args, .. } => {
                if args.is_empty() {
                    format!("stdio: {command}")
                } else {
                    format!("stdio: {command} {}", args.join(" "))
                }
            }
            Self::Http { url, .. } => format!("http: {url}"),
        }
    }
}

impl std::fmt::Debug for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stdio { .. } => f.write_str("Stdio { .. }"),
            Self::Http { .. } => f.write_str("Http { .. }"),
        }
    }
}

/// On-disk `[presets.<name>]` body inside `presets.toml` (name is the table key).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PresetEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    skills: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    mcps: BTreeSet<String>,
}

/// On-disk document for `presets.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PresetsFile {
    version: u32,
    #[serde(default)]
    presets: BTreeMap<String, PresetEntry>,
}

/// On-disk flat schema for `mcps/<name>.toml` (top-level default MCP configuration).
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "transport", rename_all = "snake_case", deny_unknown_fields)]
enum ServerFile {
    Stdio {
        version: u32,
        #[serde(default)]
        description: Option<String>,
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
    Http {
        version: u32,
        #[serde(default)]
        description: Option<String>,
        url: String,
        #[serde(default)]
        bearer_token_env_var: Option<String>,
        #[serde(default)]
        header_env: BTreeMap<String, String>,
    },
}

#[derive(Serialize)]
struct StdioServerOut<'a> {
    version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<&'a str>,
    transport: &'static str,
    command: &'a str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    args: &'a Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    env: &'a BTreeMap<String, String>,
}

#[derive(Serialize)]
struct HttpServerOut<'a> {
    version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<&'a str>,
    transport: &'static str,
    url: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    bearer_token_env_var: Option<&'a str>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    header_env: &'a BTreeMap<String, String>,
}

/// Registry observation shared by interactive planning and display.
#[derive(Clone)]
pub enum RegistryLoad {
    Loaded(Registry),
    Absent,
    Failed(String),
}

impl RegistryLoad {
    #[must_use]
    pub fn read(dir: &Path) -> Self {
        match load(dir) {
            Ok(Some(registry)) => Self::Loaded(registry),
            Ok(None) => Self::Absent,
            Err(error) => Self::Failed(format!("{error:#}")),
        }
    }

    #[must_use]
    pub fn registry(&self) -> Option<&Registry> {
        match self {
            Self::Loaded(registry) => Some(registry),
            _ => None,
        }
    }
}

/// Locates the per-user registry directory (`agent-env/`) for the current home and absolute XDG config directory.
#[must_use]
pub fn registry_dir(home: &Path, xdg_config_home: Option<&Path>) -> PathBuf {
    let settings = xdg_config_home
        .filter(|path| path.is_absolute())
        .map_or_else(|| home.join(".config"), Path::to_path_buf);
    settings.join("agent-env")
}

/// Locates `presets.toml` inside a registry directory.
#[must_use]
pub fn presets_path(dir: &Path) -> PathBuf {
    dir.join(PRESETS_FILE)
}

/// Locates the `mcps/` subdirectory inside a registry directory.
#[must_use]
pub fn mcps_dir(dir: &Path) -> PathBuf {
    dir.join(MCPS_DIR)
}

/// Locates the `mcps/<name>.toml` file for a server inside a registry directory.
#[must_use]
pub fn server_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(MCPS_DIR).join(format!("{name}.toml"))
}

/// Loads the per-user registry directory (`presets.toml` and `mcps/*.toml`), preserving absence
/// separately from unreadable or malformed input.
///
/// # Errors
///
/// Reports unsafe input shapes, case-insensitive server name conflicts, malformed TOML,
/// and I/O failures with the offending path.
pub fn load(dir: &Path) -> Result<Option<Registry>> {
    let unreadable = |path: &Path, source: std::io::Error| {
        anyhow::Error::new(source).context(format!("cannot read MCP registry '{}'", path.display()))
    };

    let root_fd = match open(
        dir,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::DIRECTORY,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(Errno::NOENT) => {
            return if fs::symlink_metadata(dir).is_ok() {
                Err(unreadable(dir, std::io::Error::from(Errno::NOENT)))
            } else {
                Ok(None)
            };
        }
        Err(Errno::NOTDIR) => {
            return Err(unreadable(
                dir,
                std::io::Error::new(ErrorKind::InvalidInput, "expected a registry directory"),
            ));
        }
        Err(err) => return Err(unreadable(dir, std::io::Error::from(err))),
    };

    let mut registry = Registry::default();
    let mut presets_present = false;
    let mut mcps_present = false;

    // 1. Read optional `presets.toml`.
    let presets_file_path = presets_path(dir);
    match openat(
        &root_fd,
        PRESETS_FILE,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
    ) {
        Ok(fd) => {
            let mut file = fs::File::from(fd);
            if !file
                .metadata()
                .map_err(|err| unreadable(&presets_file_path, err))?
                .is_file()
            {
                return Err(unreadable(
                    &presets_file_path,
                    std::io::Error::new(ErrorKind::InvalidInput, "expected a regular presets file"),
                ));
            }
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)
                .map_err(|err| unreadable(&presets_file_path, err))?;
            registry.presets = parse_presets_bytes(&bytes).map_err(|reason| {
                anyhow!(
                    "invalid MCP registry '{}': {reason}",
                    presets_file_path.display()
                )
            })?;
            presets_present = true;
        }
        Err(Errno::NOENT) => {
            if fs::symlink_metadata(&presets_file_path).is_ok() {
                return Err(unreadable(
                    &presets_file_path,
                    std::io::Error::from(Errno::NOENT),
                ));
            }
        }
        Err(err) => {
            return Err(unreadable(&presets_file_path, std::io::Error::from(err)));
        }
    }

    // 2. Read optional `mcps/` directory containing `<name>.toml` files.
    let mcps_path = mcps_dir(dir);
    match openat(
        &root_fd,
        MCPS_DIR,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::DIRECTORY,
        Mode::empty(),
    ) {
        Ok(mcps_fd) => {
            mcps_present = true;
            let entries =
                list_toml_filenames(&mcps_fd).map_err(|err| unreadable(&mcps_path, err))?;
            let mut seen_lower = BTreeSet::new();
            for filename in entries {
                let entry_path = mcps_path.join(&filename);
                let Some(file_str) = filename.to_str() else {
                    return Err(anyhow!(
                        "invalid MCP registry '{}': invalid server filename",
                        entry_path.display()
                    ));
                };
                let stem = file_str.strip_suffix(".toml").unwrap_or(file_str);
                if !valid_id(stem) {
                    return Err(anyhow!(
                        "invalid MCP registry '{}': invalid server name",
                        entry_path.display()
                    ));
                }
                if !seen_lower.insert(stem.to_ascii_lowercase()) {
                    return Err(anyhow!(
                        "invalid MCP registry '{}': duplicate server name",
                        entry_path.display()
                    ));
                }
                let fd = openat(
                    &mcps_fd,
                    &filename,
                    OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
                    Mode::empty(),
                )
                .map_err(|err| unreadable(&entry_path, std::io::Error::from(err)))?;
                let mut file = fs::File::from(fd);
                if !file
                    .metadata()
                    .map_err(|err| unreadable(&entry_path, err))?
                    .is_file()
                {
                    return Err(unreadable(
                        &entry_path,
                        std::io::Error::new(
                            ErrorKind::InvalidInput,
                            "expected a regular MCP server file",
                        ),
                    ));
                }
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes)
                    .map_err(|err| unreadable(&entry_path, err))?;
                let server = parse_server_bytes(stem, &bytes).map_err(|reason| {
                    anyhow!("invalid MCP registry '{}': {reason}", entry_path.display())
                })?;
                registry.servers.insert(stem.to_owned(), server);
            }
        }
        Err(Errno::NOENT) => {
            if fs::symlink_metadata(&mcps_path).is_ok() {
                return Err(unreadable(&mcps_path, std::io::Error::from(Errno::NOENT)));
            }
        }
        Err(Errno::NOTDIR) => {
            return Err(unreadable(
                &mcps_path,
                std::io::Error::new(ErrorKind::InvalidInput, "expected a directory"),
            ));
        }
        Err(err) => {
            return Err(unreadable(&mcps_path, std::io::Error::from(err)));
        }
    }

    if !presets_present && !mcps_present {
        return Ok(None);
    }

    Ok(Some(registry))
}

/// Lists sorted non-hidden `*.toml` filenames inside an already-opened directory fd.
pub(super) fn list_toml_filenames(dir_fd: &rustix::fd::OwnedFd) -> std::io::Result<Vec<OsString>> {
    let dup = openat(
        dir_fd,
        ".",
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::DIRECTORY,
        Mode::empty(),
    )
    .map_err(std::io::Error::from)?;
    let reader = Dir::read_from(dup).map_err(std::io::Error::from)?;
    let mut names = Vec::new();
    for entry in reader {
        let entry = entry.map_err(std::io::Error::from)?;
        let raw = entry.file_name().to_bytes();
        if raw.starts_with(b".") || !raw.ends_with(b".toml") {
            continue;
        }
        names.push(std::ffi::OsStr::from_bytes(raw).to_os_string());
    }
    names.sort();
    Ok(names)
}

fn has_unsupported_version(text: &str) -> bool {
    toml::from_str::<toml::Table>(text)
        .ok()
        .and_then(|table| table.get("version").and_then(toml::Value::as_integer))
        .is_some_and(|version| version != i64::from(REGISTRY_VERSION))
}

pub(super) fn parse_presets_bytes(
    bytes: &[u8],
) -> std::result::Result<BTreeMap<String, Preset>, &'static str> {
    let text = std::str::from_utf8(bytes).map_err(|_| "registry must be UTF-8")?;
    let file: PresetsFile = match toml::from_str(text) {
        Ok(file) => file,
        Err(_) if has_unsupported_version(text) => return Err("unsupported registry version"),
        Err(_) => return Err("malformed TOML or invalid fields"),
    };
    if file.version != REGISTRY_VERSION {
        return Err("unsupported registry version");
    }
    let mut presets = BTreeMap::new();
    for (key, entry) in file.presets {
        if key.trim().is_empty() {
            return Err("preset name cannot be empty");
        }
        if !valid_preset_name(&key) {
            return Err("invalid preset name");
        }
        if entry.mcps.iter().any(|member| !valid_id(member))
            || entry
                .skills
                .iter()
                .any(|skill| crate::fs_ops::validate_skill_name(skill).is_err())
        {
            return Err("invalid server or skill name in preset");
        }
        presets.insert(
            key.clone(),
            Preset {
                name: key,
                description: entry.description,
                skills: entry.skills,
                mcps: entry.mcps,
            },
        );
    }
    Ok(presets)
}

pub(super) fn encode_presets(
    presets: &BTreeMap<String, Preset>,
) -> std::result::Result<Vec<u8>, toml::ser::Error> {
    let entries = presets
        .iter()
        .map(|(name, preset)| {
            (
                name.clone(),
                PresetEntry {
                    description: preset.description.clone(),
                    skills: preset.skills.clone(),
                    mcps: preset.mcps.clone(),
                },
            )
        })
        .collect();
    let file = PresetsFile {
        version: REGISTRY_VERSION,
        presets: entries,
    };
    toml::to_string(&file).map(String::into_bytes)
}

pub(super) fn parse_server_bytes(
    name: &str,
    bytes: &[u8],
) -> std::result::Result<Server, &'static str> {
    if !valid_id(name) {
        return Err("invalid server name");
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "registry must be UTF-8")?;
    let file: ServerFile = match toml::from_str(text) {
        Ok(file) => file,
        Err(_) if has_unsupported_version(text) => return Err("unsupported registry version"),
        Err(_) => return Err("malformed TOML or invalid fields"),
    };
    let (version, description, connection) = match file {
        ServerFile::Stdio {
            version,
            description,
            command,
            args,
            env,
        } => (
            version,
            description,
            Connection::Stdio { command, args, env },
        ),
        ServerFile::Http {
            version,
            description,
            url,
            bearer_token_env_var,
            header_env,
        } => (
            version,
            description,
            Connection::Http {
                url,
                bearer_token_env_var,
                header_env,
            },
        ),
    };
    if version != REGISTRY_VERSION {
        return Err("unsupported registry version");
    }
    if let Some(reason) = invalid_connection(&connection) {
        return Err(reason);
    }
    Ok(Server {
        name: name.to_owned(),
        description,
        connection,
    })
}

pub(super) fn encode_server(server: &Server) -> std::result::Result<Vec<u8>, toml::ser::Error> {
    let rendered = match &server.connection {
        Connection::Stdio { command, args, env } => toml::to_string(&StdioServerOut {
            version: REGISTRY_VERSION,
            description: server.description.as_deref(),
            transport: "stdio",
            command,
            args,
            env,
        })?,
        Connection::Http {
            url,
            bearer_token_env_var,
            header_env,
        } => toml::to_string(&HttpServerOut {
            version: REGISTRY_VERSION,
            description: server.description.as_deref(),
            transport: "http",
            url,
            bearer_token_env_var: bearer_token_env_var.as_deref(),
            header_env,
        })?,
    };
    Ok(rendered.into_bytes())
}

/// Tests the portable native key syntax used by MCP server filenames and project selections.
#[must_use]
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

/// Tests whether a preset table key is non-empty, already trimmed, and free of control characters.
#[must_use]
pub fn valid_preset_name(name: &str) -> bool {
    !name.is_empty() && name.trim() == name && !name.chars().any(char::is_control)
}

fn invalid_connection(connection: &Connection) -> Option<&'static str> {
    match connection {
        Connection::Stdio { command, args, env } => {
            if command.trim().is_empty()
                || command.contains('\0')
                || args.iter().any(|arg| arg.contains('\0'))
            {
                return Some("invalid stdio command or argument");
            }
            if env
                .iter()
                .any(|(target, source)| !valid_env_name(target) || !valid_env_name(source))
            {
                return Some("invalid stdio environment reference");
            }
        }
        Connection::Http {
            url,
            bearer_token_env_var,
            header_env,
        } => {
            let valid_url = Url::parse(url).is_ok_and(|parsed| {
                matches!(parsed.scheme(), "http" | "https")
                    && parsed.host().is_some()
                    && parsed.username().is_empty()
                    && parsed.password().is_none()
                    && parsed.fragment().is_none()
            });
            if !valid_url || url.chars().any(char::is_whitespace) {
                return Some("invalid HTTP endpoint or embedded credentials");
            }
            if bearer_token_env_var
                .as_deref()
                .is_some_and(|name| !valid_env_name(name))
                || header_env
                    .iter()
                    .any(|(header, source)| !valid_header_name(header) || !valid_env_name(source))
            {
                return Some("invalid HTTP credential reference");
            }
            let headers: BTreeSet<_> = header_env
                .keys()
                .map(|header| header.to_ascii_lowercase())
                .collect();
            if headers.len() != header_env.len()
                || (bearer_token_env_var.is_some() && headers.contains("authorization"))
            {
                return Some("conflicting HTTP credential references");
            }
        }
    }
    None
}

fn valid_env_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn valid_header_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use tempfile::TempDir;

    use super::{Connection, load, mcps_dir, presets_path, registry_dir, server_path};

    #[test]
    fn loads_registry_from_per_server_files_and_presets_toml() {
        let home = TempDir::new().unwrap();
        let dir = registry_dir(home.path(), None);
        assert!(load(&dir).unwrap().is_none());

        fs::create_dir_all(mcps_dir(&dir)).unwrap();
        fs::write(
            presets_path(&dir),
            r#"
version = 1

[presets.Work]
skills = ["rust-review"]
mcps = ["local", "retired"]
"#,
        )
        .unwrap();
        fs::write(
            server_path(&dir, "local"),
            r#"
version = 1
description = "Local tool"
transport = "stdio"
command = "example-server"
env = { TOKEN = "WORK_TOKEN" }
"#,
        )
        .unwrap();
        fs::write(
            server_path(&dir, "remote"),
            r#"
version = 1
transport = "http"
url = "https://example.test/mcp"
bearer_token_env_var = "REMOTE_TOKEN"
"#,
        )
        .unwrap();
        // Hidden files and non-TOML files in mcps/ are ignored.
        fs::write(mcps_dir(&dir).join(".DS_Store"), b"\x00\x01").unwrap();
        fs::write(mcps_dir(&dir).join(".hidden.toml"), "broken = [").unwrap();
        fs::write(mcps_dir(&dir).join("README.md"), "# notes\n").unwrap();

        let registry = load(&dir).unwrap().unwrap();
        assert_eq!(registry.presets["Work"].name, "Work");
        assert!(registry.presets["Work"].skills.contains("rust-review"));
        assert!(registry.presets["Work"].mcps.contains("retired"));
        assert_eq!(registry.servers["local"].name, "local");
        assert_eq!(
            registry.servers["local"].description.as_deref(),
            Some("Local tool")
        );
        assert!(matches!(
            registry.servers["remote"].connection,
            Connection::Http { .. }
        ));
        assert!(!format!("{:?}", registry.servers["remote"]).contains("REMOTE_TOKEN"));
    }

    #[test]
    fn loads_servers_only_or_presets_only_and_treats_empty_dir_as_absent() {
        let temp = TempDir::new().unwrap();
        let dir = temp.path().join("agent-env");
        fs::create_dir_all(&dir).unwrap();
        // Empty registry dir with neither presets.toml nor mcps/ is Absent.
        assert!(load(&dir).unwrap().is_none());

        // Servers-only (no presets.toml).
        fs::create_dir_all(mcps_dir(&dir)).unwrap();
        fs::write(
            server_path(&dir, "solo"),
            "version = 1\ntransport = 'stdio'\ncommand = 'solo-bin'\n",
        )
        .unwrap();
        let loaded = load(&dir).unwrap().unwrap();
        assert!(loaded.presets.is_empty());
        assert_eq!(loaded.servers.len(), 1);
        assert_eq!(loaded.servers["solo"].name, "solo");

        // Presets-only (no mcps/).
        fs::remove_dir_all(mcps_dir(&dir)).unwrap();
        fs::write(
            presets_path(&dir),
            "version = 1\n[presets.\"My Preset\"]\nskills = ['idea-wizard']\n",
        )
        .unwrap();
        let loaded = load(&dir).unwrap().unwrap();
        assert!(loaded.servers.is_empty());
        assert_eq!(loaded.presets["My Preset"].name, "My Preset");
    }

    #[test]
    fn rejects_invalid_presets_and_servers_without_echoing_credentials() {
        let temp = TempDir::new().unwrap();
        let dir = temp.path().join("agent-env");
        fs::create_dir_all(&dir).unwrap();

        for (input, expected) in [
            ("version = 2\n[presets.A]\n", "unsupported registry version"),
            (
                "version = 1\n[presets.dup]\nskills = []\n[presets.dup]\nskills = []",
                "malformed TOML",
            ),
            (
                "version = 1\n[presets.\"   \"]\nmcps = []",
                "preset name cannot be empty",
            ),
            (
                "version = 1\n[presets.\" padded \"]\nmcps = []",
                "invalid preset name",
            ),
            (
                "version = 1\n[presets.Work]\nname = 'Legacy'\n",
                "malformed TOML",
            ),
            (
                "version = 1\n[presets.Work]\nmcps = ['../outside']",
                "invalid server or skill name",
            ),
            (
                "version = 1\n[presets.Work]\nskills = ['../outside']",
                "invalid server or skill name",
            ),
        ] {
            fs::write(presets_path(&dir), input).unwrap();
            let error = load(&dir).unwrap_err();
            let msg = format!("{error:#}");
            assert!(msg.contains("invalid MCP registry"), "{msg}");
            assert!(msg.contains(expected), "{msg}");
        }
        fs::remove_file(presets_path(&dir)).unwrap();

        fs::create_dir_all(mcps_dir(&dir)).unwrap();
        for (input, expected) in [
            (
                "version = 2\ntransport = 'stdio'\ncommand = 'program'\nfuture_key = true",
                "unsupported registry version",
            ),
            (
                "version = 1\ntransport = 'stdio'\ncommand = 'program'\nurl = 'https://example.org/mcp'",
                "malformed TOML",
            ),
            (
                "version = 1\ntransport = 'stdio'\ncommand = ''",
                "invalid stdio command",
            ),
            (
                "version = 1\ntransport = 'http'\nurl = 'https://user:fixture-secret@example.org/mcp'",
                "embedded credentials",
            ),
            (
                "version = 1\ntransport = 'http'\nurl = 'https://example.org/mcp'\nheaders = { Authorization = 'fixture-secret' }",
                "malformed TOML",
            ),
            (
                "version = 1\ntransport = 'http'\nurl = 'https://example.org/mcp'\nbearer_token_env_var = 'fixture-secret'",
                "invalid HTTP credential",
            ),
            (
                "version = 1\n[connection]\ntransport = 'stdio'\ncommand = 'program'",
                "malformed TOML",
            ),
        ] {
            fs::write(server_path(&dir, "remote"), input).unwrap();
            let error = load(&dir).unwrap_err();
            let msg = format!("{error:#}");
            assert!(msg.contains("invalid MCP registry"), "{msg}");
            assert!(msg.contains(expected), "{msg}");
            assert!(!msg.contains("fixture-secret"));
        }
        fs::remove_file(server_path(&dir, "remote")).unwrap();

        // Invalid filename stem is rejected strictly.
        fs::write(
            mcps_dir(&dir).join("has space.toml"),
            "version = 1\ntransport = 'stdio'\ncommand = 'program'\n",
        )
        .unwrap();
        let msg = format!("{:#}", load(&dir).unwrap_err());
        assert!(msg.contains("invalid server name"), "{msg}");
    }

    #[test]
    fn distinguishes_absent_and_unreadable_registry() {
        let temp = TempDir::new().unwrap();
        let dir = temp.path().join("agent-env");
        assert!(load(&dir).unwrap().is_none());

        // Dangling symlink at registry root.
        symlink("missing", &dir).unwrap();
        let msg = format!("{:#}", load(&dir).unwrap_err());
        assert!(msg.contains("cannot read MCP registry"), "{msg}");
        fs::remove_file(&dir).unwrap();

        // Regular file where registry directory is expected.
        fs::write(&dir, "version = 1").unwrap();
        let msg = format!("{:#}", load(&dir).unwrap_err());
        assert!(msg.contains("expected a registry directory"), "{msg}");
        fs::remove_file(&dir).unwrap();

        // Dangling symlink at presets.toml or mcps/<name>.toml.
        fs::create_dir_all(mcps_dir(&dir)).unwrap();
        symlink("missing", presets_path(&dir)).unwrap();
        let msg = format!("{:#}", load(&dir).unwrap_err());
        assert!(msg.contains("cannot read MCP registry"), "{msg}");
        fs::remove_file(presets_path(&dir)).unwrap();

        symlink("missing", server_path(&dir, "broken")).unwrap();
        let msg = format!("{:#}", load(&dir).unwrap_err());
        assert!(msg.contains("cannot read MCP registry"), "{msg}");
    }
}
