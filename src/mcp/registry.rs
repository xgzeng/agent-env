//! Per-user MCP registry and transport validation.

pub mod editor;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};
use url::Url;

const REGISTRY_VERSION: u32 = 1;

/// Server definitions and preset membership shared by the user's projects.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Registry {
    version: u32,
    /// Definitions by stable server ID.
    #[serde(default)]
    pub servers: BTreeMap<String, Server>,
    /// Preset member IDs by stable preset ID.
    #[serde(default)]
    pub presets: BTreeMap<String, Preset>,
}

fn resolve_id<'a, T>(
    map: &'a BTreeMap<String, T>,
    key: &str,
    name: fn(&T) -> &str,
) -> Option<&'a str> {
    map.iter()
        .find(|(_, item)| name(item).trim() == key)
        .map(|(id, _)| id.as_str())
        .or_else(|| map.get_key_value(key).map(|(id, _)| id.as_str()))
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

    /// Resolves a preset reference (either its unique display name or registry ID) to its registry ID.
    #[must_use]
    pub fn resolve_preset_id<'a>(&'a self, key: &str) -> Option<&'a str> {
        resolve_id(&self.presets, key, |preset| preset.name.as_str())
    }

    /// Resolves a preset reference (name or registry ID) to `(id, &Preset)`.
    #[must_use]
    pub fn find_preset<'a>(&'a self, key: &str) -> Option<(&'a str, &'a Preset)> {
        let id = self.resolve_preset_id(key)?;
        self.presets.get(id).map(|preset| (id, preset))
    }

    /// Resolves a server reference (either its unique `name` or registry ID) to its registry ID.
    #[must_use]
    pub fn resolve_server_id<'a>(&'a self, key: &str) -> Option<&'a str> {
        resolve_id(&self.servers, key, |server| server.name.as_str())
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
            // Also recognize legacy manifest keys written with the internal registry ID.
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

impl Default for Registry {
    fn default() -> Self {
        Self {
            version: REGISTRY_VERSION,
            servers: BTreeMap::new(),
            presets: BTreeMap::new(),
        }
    }
}

/// A named unified preset holding both central skill names and MCP server references.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Preset {
    /// Required unique display name.
    pub name: String,
    /// Optional summary for display in the Library.
    #[serde(default)]
    pub description: Option<String>,
    /// Central skill names (from Skills Manager) included in this preset.
    #[serde(default)]
    pub skills: BTreeSet<String>,
    /// MCP server IDs (from `[servers]`) included in this preset.
    #[serde(default)]
    pub mcps: BTreeSet<String>,
}

/// A centrally defined MCP server.
#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Server {
    /// Required unique identifier (`[A-Za-z0-9_-]+`) used verbatim as the native MCP entry key.
    pub name: String,
    /// Optional summary for display in the Library.
    pub description: Option<String>,
    /// Process or endpoint and its credential references.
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

/// Registry observation shared by interactive planning and display.
#[derive(Clone)]
pub enum RegistryLoad {
    Loaded(Registry),
    Absent,
    Failed(String),
}

impl RegistryLoad {
    pub fn read(path: &Path) -> Self {
        match load(path) {
            Ok(Some(registry)) => Self::Loaded(registry),
            Ok(None) => Self::Absent,
            Err(error) => Self::Failed(format!("{error:#}")),
        }
    }

    pub fn registry(&self) -> Option<&Registry> {
        match self {
            Self::Loaded(registry) => Some(registry),
            _ => None,
        }
    }
}

/// Locates the per-user registry (`registry.toml`) for the current home and absolute XDG config directory.
#[must_use]
pub fn registry_path(home: &Path, xdg_config_home: Option<&Path>) -> PathBuf {
    let settings = xdg_config_home
        .filter(|path| path.is_absolute())
        .map_or_else(|| home.join(".config"), Path::to_path_buf);
    settings.join("agent-env/registry.toml")
}

/// Loads the registry, preserving absence separately from unreadable or malformed input.
///
/// # Errors
///
/// Reports unsafe input shapes and I/O failures with the registry path.
pub fn load(path: &Path) -> Result<Option<Registry>> {
    use rustix::fs::{Mode, OFlags, open};

    let unreadable = |source: std::io::Error| {
        anyhow::Error::new(source).context(format!("cannot read MCP registry '{}'", path.display()))
    };
    let mut file = match open(
        path,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
    )
    .map(fs::File::from)
    .map_err(std::io::Error::from)
    {
        Ok(file) => file,
        Err(source) if source.kind() == ErrorKind::NotFound => {
            // A dangling registry symlink names an unavailable file, not an empty catalog.
            return if fs::symlink_metadata(path).is_ok() {
                Err(unreadable(source))
            } else {
                Ok(None)
            };
        }
        Err(source) => return Err(unreadable(source)),
    };
    if !file.metadata().map_err(unreadable)?.is_file() {
        return Err(unreadable(std::io::Error::new(
            ErrorKind::InvalidInput,
            "expected a regular registry file",
        )));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(unreadable)?;
    parse_bytes(&bytes)
        .map(Some)
        .map_err(|reason| anyhow!("invalid MCP registry '{}': {reason}", path.display()))
}

pub(super) fn parse_bytes(bytes: &[u8]) -> std::result::Result<Registry, &'static str> {
    let text = std::str::from_utf8(bytes).map_err(|_| "registry must be UTF-8")?;
    let registry: Registry =
        toml::from_str(text).map_err(|_| "malformed TOML or invalid fields")?;
    if registry.version != REGISTRY_VERSION {
        return Err("unsupported registry version");
    }
    if registry.servers.keys().any(|id| !valid_id(id))
        || registry.presets.iter().any(|(id, preset)| {
            !valid_id(id)
                || preset.mcps.iter().any(|member| !valid_id(member))
                || preset
                    .skills
                    .iter()
                    .any(|skill| crate::fs_ops::validate_skill_name(skill).is_err())
        })
    {
        return Err("invalid server, skill, or preset ID");
    }
    let mut seen_preset_names = BTreeSet::new();
    for preset in registry.presets.values() {
        let trimmed = preset.name.trim();
        if trimmed.is_empty() {
            return Err("preset name cannot be empty");
        }
        if !seen_preset_names.insert(trimmed) {
            return Err("duplicate preset name");
        }
    }
    let mut seen_server_names = BTreeSet::new();
    for server in registry.servers.values() {
        let trimmed = server.name.trim();
        if !valid_id(trimmed) {
            return Err("invalid server name");
        }
        if !seen_server_names.insert(trimmed) {
            return Err("duplicate server name");
        }
        if let Some(reason) = invalid_connection(&server.connection) {
            return Err(reason);
        }
    }
    Ok(registry)
}

/// Tests the portable native key syntax used by registry and project selections.
#[must_use]
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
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

    use super::{Connection, load, registry_path};

    #[test]
    fn loads_registry_without_resolving_credentials_or_missing_preset_members() {
        let home = TempDir::new().unwrap();
        let path = registry_path(home.path(), None);
        assert!(load(&path).unwrap().is_none());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"
version = 1
[presets.work]
name = "Work"
skills = ["rust-review"]
mcps = ["local", "retired"]
[servers.local]
name = "local"
[servers.local.connection]
transport = "stdio"
command = "example-server"
env = { TOKEN = "WORK_TOKEN" }
[servers.remote]
name = "remote"
[servers.remote.connection]
transport = "http"
url = "https://example.test/mcp"
bearer_token_env_var = "REMOTE_TOKEN"
"#,
        )
        .unwrap();
        let registry = load(&path).unwrap().unwrap();
        assert_eq!(registry.presets["work"].name, "Work");
        assert!(registry.presets["work"].skills.contains("rust-review"));
        assert!(registry.presets["work"].mcps.contains("retired"));
        assert!(matches!(
            registry.servers["remote"].connection,
            Connection::Http { .. }
        ));
        assert!(!format!("{:?}", registry.servers["remote"]).contains("REMOTE_TOKEN"));
    }

    #[test]
    fn rejects_duplicate_definitions_and_credential_values_without_echoing_them() {
        let home = TempDir::new().unwrap();
        let path = home.path().join("registry.toml");
        for (input, expected) in [
            (
                "version = 1\n[presets.dup]\nname = 'A'\n[presets.dup]\nname = 'B'",
                "malformed TOML",
            ),
            (
                "version = 1\n[presets.unnamed]\nmcps = []",
                "malformed TOML",
            ),
            (
                "version = 1\n[presets.blank]\nname = '   '",
                "preset name cannot be empty",
            ),
            (
                "version = 1\n[presets.p1]\nname = 'Same'\n[presets.p2]\nname = ' Same '",
                "duplicate preset name",
            ),
            (
                "version = 1\n[presets.work]\nname = 'Work'\nmcps = ['../outside']",
                "invalid server, skill, or preset ID",
            ),
            (
                "version = 1\n[presets.work]\nname = 'Work'\nskills = ['../outside']",
                "invalid server, skill, or preset ID",
            ),
            (
                "version = 1\n[servers.unnamed.connection]\ntransport = 'stdio'\ncommand = 'program'",
                "malformed TOML",
            ),
            (
                "version = 1\n[servers.bad]\nname = 'Has Space'\n[servers.bad.connection]\ntransport = 'stdio'\ncommand = 'program'",
                "invalid server name",
            ),
            (
                "version = 1\n[servers.s1]\nname = 'dup'\n[servers.s1.connection]\ntransport = 'stdio'\ncommand = 'a'\n[servers.s2]\nname = ' dup '\n[servers.s2.connection]\ntransport = 'stdio'\ncommand = 'b'",
                "duplicate server name",
            ),
            (
                "version = 1\n[servers.remote]\nname = 'remote'\n[servers.remote.connection]\ntransport = 'stdio'\ncommand = 'program'\nurl = 'https://example.org/mcp'",
                "malformed TOML",
            ),
            (
                "version = 1\n[servers.remote]\nname = 'remote'\n[servers.remote.connection]\ntransport = 'stdio'\ncommand = ''",
                "invalid stdio command",
            ),
            (
                "version = 1\n[servers.remote]\nname = 'remote'\n[servers.remote.connection]\ntransport = 'http'\nurl = 'https://user:fixture-secret@example.org/mcp'",
                "embedded credentials",
            ),
            (
                "version = 1\n[servers.remote]\nname = 'remote'\n[servers.remote.connection]\ntransport = 'http'\nurl = 'https://example.org/mcp'\nheaders = { Authorization = 'fixture-secret' }",
                "malformed TOML",
            ),
            (
                "version = 1\n[servers.remote]\nname = 'remote'\n[servers.remote.connection]\ntransport = 'http'\nurl = 'https://example.org/mcp'\nbearer_token_env_var = 'fixture-secret'",
                "invalid HTTP credential",
            ),
        ] {
            fs::write(&path, input).unwrap();
            let error = load(&path).unwrap_err();
            let msg = format!("{error:#}");
            assert!(msg.contains("invalid MCP registry"), "{msg}");
            assert!(msg.contains(expected), "{msg}");
            assert!(!msg.contains("fixture-secret"));
        }
    }

    #[test]
    fn distinguishes_absent_and_unreadable_registry() {
        let home = TempDir::new().unwrap();
        let path = home.path().join("registry.toml");
        assert!(load(&path).unwrap().is_none());
        symlink("missing", &path).unwrap();
        let msg = format!("{:#}", load(&path).unwrap_err());
        assert!(msg.contains("cannot read MCP registry"), "{msg}");
    }
}
