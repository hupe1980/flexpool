//! Schema-driven, layered configuration.
//!
//! Layers, later wins: defaults → TOML file → the conventional variables of [`ENV_ALIASES`]
//! (`LOG_FORMAT`, `RUST_LOG`) → environment (`FLEXPOOL_` + the key upper-cased with `.` replaced
//! by `_`); a secret also from `FLEXPOOL_<NAME>_FILE`. Every value remembers its [`Source`]. Unknown
//! file keys, unknown `FLEXPOOL_*` variables and invalid values are all collected into one list of
//! [`ConfigProblem`]s — an operator fixes a file once, not once per error.
//!
//! Settings marked secret are printed as [`REDACTED`] everywhere: in `check-config`, in `Debug`
//! and in logs.

use std::collections::BTreeMap;
use std::fmt;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use serde::Serialize;

/// The placeholder printed instead of a secret value.
pub const REDACTED: &str = "‹redacted›";

/// The environment variable naming the configuration file.
pub const CONFIG_ENV: &str = "FLEXPOOL_CONFIG";

const ENV_PREFIX: &str = "FLEXPOOL_";

/// A secret setting's variable with this suffix names a file to read the secret from
/// (`FLEXPOOL_AUTH_TOKEN_HASHES_FILE`); trailing line breaks are dropped.
pub const FILE_SUFFIX: &str = "_FILE";

/// The conventional variables read for a setting when its `FLEXPOOL_*` variable is not set
/// (all-platforms §7): they override the file, and `FLEXPOOL_*` overrides them.
pub const ENV_ALIASES: &[(&str, &str)] = &[("LOG_FORMAT", "log.format"), ("RUST_LOG", "log.level")];

/// What a setting's value must look like.
#[derive(Debug, Clone, Copy)]
pub enum Kind {
    /// Any text.
    Text,
    /// A socket address such as `127.0.0.1:8380`.
    SocketAddr,
    /// An unsigned integer in an inclusive range.
    UInt {
        /// Minimum.
        min: u64,
        /// Maximum.
        max: u64,
    },
    /// One of a fixed set of words.
    OneOf(&'static [&'static str]),
    /// An absolute `https://` URL without a trailing slash.
    HttpsUrl,
    /// A `tracing` filter directive such as `info` or `flexpoold=debug`.
    LogFilter,
    /// A comma-separated list of IP networks (`10.0.0.0/8,::1/128`).
    Networks,
    /// A comma-separated list of SHA-256 hashes in hex (may be empty).
    Sha256List,
    /// An HTTP header name, or empty.
    HeaderName,
}

/// One configuration setting.
#[derive(Debug, Clone, Copy)]
pub struct Setting {
    /// Dotted key, e.g. `http.listen`.
    pub key: &'static str,
    /// One-line help shown by `check-config`.
    pub help: &'static str,
    /// Default value, or `None` if the setting is required.
    pub default: Option<&'static str>,
    /// Whether the value must never be printed.
    pub secret: bool,
    /// Validation.
    pub kind: Kind,
}

impl Setting {
    /// The environment variable for this setting.
    #[must_use]
    pub fn env_name(&self) -> String {
        format!(
            "{ENV_PREFIX}{}",
            self.key.replace('.', "_").to_ascii_uppercase()
        )
    }
}

/// Where a value came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "at", rename_all = "kebab-case")]
pub enum Source {
    /// The built-in default.
    Default,
    /// The configuration file.
    File(PathBuf),
    /// An environment variable.
    Env(String),
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Default => f.write_str("default"),
            Self::File(path) => write!(f, "file {}", path.display()),
            Self::Env(var) => write!(f, "env {var}"),
        }
    }
}

/// One problem with the configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConfigProblem {
    /// The key (or variable) concerned.
    pub key: String,
    /// Where the offending value came from, if any.
    pub source: Option<Source>,
    /// What is wrong.
    pub message: String,
}

impl fmt::Display for ConfigProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.source {
            Some(source) => write!(f, "{} ({source}): {}", self.key, self.message),
            None => write!(f, "{}: {}", self.key, self.message),
        }
    }
}

/// A value wrapper that never prints its content.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret<T>(T);

impl<T> Secret<T> {
    /// Wraps a secret.
    pub const fn new(value: T) -> Self {
        Self(value)
    }

    /// The secret itself — call only where it is used, never to print it.
    pub const fn expose(&self) -> &T {
        &self.0
    }
}

impl<T> fmt::Debug for Secret<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED)
    }
}

impl<T> fmt::Display for Secret<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED)
    }
}

/// One resolved setting.
#[derive(Clone, Serialize)]
pub struct Entry {
    /// Dotted key.
    pub key: &'static str,
    /// The value as text (redacted on print when secret).
    #[serde(serialize_with = "serialize_value")]
    value: (String, bool),
    /// Where it came from.
    pub source: Source,
    /// Help text.
    pub help: &'static str,
}

fn serialize_value<S: serde::Serializer>(v: &(String, bool), s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(if v.1 { REDACTED } else { &v.0 })
}

impl Entry {
    /// The value as it may be printed.
    #[must_use]
    pub fn display_value(&self) -> &str {
        if self.value.1 {
            REDACTED
        } else {
            &self.value.0
        }
    }
}

impl fmt::Debug for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} = {:?} ({})",
            self.key,
            self.display_value(),
            self.source
        )
    }
}

/// The resolved configuration: every setting with its value and source.
#[derive(Debug, Clone, Serialize)]
pub struct Resolved {
    entries: BTreeMap<&'static str, Entry>,
}

impl Resolved {
    /// All entries in key order.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.values()
    }

    fn raw(&self, key: &str) -> &str {
        // Keys come from the schema the caller resolved; a miss is a programming error caught by tests.
        self.entries.get(key).map_or("", |e| e.value.0.as_str())
    }

    /// A text value.
    #[must_use]
    pub fn text(&self, key: &str) -> String {
        self.raw(key).to_owned()
    }

    /// A secret text value.
    #[must_use]
    pub fn secret(&self, key: &str) -> Secret<String> {
        Secret::new(self.raw(key).to_owned())
    }

    /// An integer value (validated during resolution).
    #[must_use]
    pub fn uint(&self, key: &str) -> u64 {
        self.raw(key).parse().unwrap_or_default()
    }

    /// A socket address (validated during resolution).
    #[must_use]
    pub fn socket_addr(&self, key: &str) -> SocketAddr {
        self.raw(key)
            .parse()
            .unwrap_or_else(|_| SocketAddr::from(([127, 0, 0, 1], 0)))
    }
}

fn validate(kind: Kind, value: &str) -> Result<(), String> {
    match kind {
        Kind::Text => Ok(()),
        Kind::SocketAddr => value
            .parse::<SocketAddr>()
            .map(drop)
            .map_err(|_| format!("{value:?} is not a socket address like 127.0.0.1:8380")),
        Kind::UInt { min, max } => match value.parse::<u64>() {
            Ok(n) if (min..=max).contains(&n) => Ok(()),
            _ => Err(format!("{value:?} must be an integer from {min} to {max}")),
        },
        Kind::OneOf(words) => {
            if words.contains(&value) {
                Ok(())
            } else {
                Err(format!("{value:?} must be one of {}", words.join(", ")))
            }
        }
        Kind::HttpsUrl => {
            if value.starts_with("https://") && value.len() > 8 && !value.ends_with('/') {
                Ok(())
            } else {
                Err(format!(
                    "{value:?} must be an absolute https:// URL without a trailing slash"
                ))
            }
        }
        Kind::Networks => crate::auth::parse_networks(value).map(drop),
        Kind::Sha256List => crate::auth::parse_hashes(value).map(drop),
        Kind::HeaderName => {
            if value.is_empty() || http::HeaderName::from_bytes(value.as_bytes()).is_ok() {
                Ok(())
            } else {
                Err(format!("{value:?} is not an HTTP header name"))
            }
        }
        Kind::LogFilter => tracing_subscriber::EnvFilter::try_new(value)
            .map(drop)
            .map_err(|e| format!("{value:?} is not a log filter: {e}")),
    }
}

fn flatten(prefix: &str, table: &toml::Table, out: &mut Vec<(String, toml::Value)>) {
    for (key, value) in table {
        let full = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        match value {
            toml::Value::Table(inner) => flatten(&full, inner, out),
            other => out.push((full, other.clone())),
        }
    }
}

fn toml_text(value: &toml::Value) -> String {
    match value {
        toml::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Resolves `schema` from defaults, the optional `file` and `env`, collecting every problem.
///
/// `env` is passed in (not read here) so tests control it; daemons pass `std::env::vars()`.
///
/// # Errors
/// Every [`ConfigProblem`] found, in a stable order.
pub fn resolve(
    schema: &[Setting],
    file: Option<&Path>,
    env: impl IntoIterator<Item = (String, String)>,
) -> Result<Resolved, Vec<ConfigProblem>> {
    let mut problems = Vec::new();
    let mut values: BTreeMap<&'static str, (String, Source)> = schema
        .iter()
        .filter_map(|s| s.default.map(|d| (s.key, (d.to_owned(), Source::Default))))
        .collect();
    let by_key: BTreeMap<&str, &Setting> = schema.iter().map(|s| (s.key, s)).collect();

    if let Some(path) = file {
        match std::fs::read_to_string(path) {
            Err(e) => problems.push(ConfigProblem {
                key: CONFIG_ENV.to_owned(),
                source: Some(Source::File(path.to_owned())),
                message: format!("cannot read the configuration file: {e}"),
            }),
            Ok(text) => match text.parse::<toml::Table>() {
                Err(e) => problems.push(ConfigProblem {
                    key: "(file)".to_owned(),
                    source: Some(Source::File(path.to_owned())),
                    message: format!("not valid TOML: {}", e.message()),
                }),
                Ok(table) => {
                    let mut flat = Vec::new();
                    flatten("", &table, &mut flat);
                    for (key, value) in flat {
                        match by_key.get(key.as_str()) {
                            Some(setting) => {
                                values.insert(
                                    setting.key,
                                    (toml_text(&value), Source::File(path.to_owned())),
                                );
                            }
                            None => problems.push(ConfigProblem {
                                message: "unknown setting".to_owned(),
                                key,
                                source: Some(Source::File(path.to_owned())),
                            }),
                        }
                    }
                }
            },
        }
    }

    let by_env: BTreeMap<String, &Setting> = schema.iter().map(|s| (s.env_name(), s)).collect();
    let env: Vec<(String, String)> = env.into_iter().collect();
    for (alias, key) in ENV_ALIASES {
        if let (Some(setting), Some((_, value))) =
            (by_key.get(key), env.iter().find(|(k, _)| k == alias))
        {
            values.insert(
                setting.key,
                (value.clone(), Source::Env((*alias).to_owned())),
            );
        }
    }
    let mut env: Vec<(String, String)> = env
        .into_iter()
        .filter(|(k, _)| k.starts_with(ENV_PREFIX) && k != CONFIG_ENV)
        .collect();
    env.sort();
    for (var, value) in env.iter().cloned() {
        // all-platforms §6: a secret also comes from a file (Docker and Kubernetes secrets).
        let from_file = var
            .strip_suffix(FILE_SUFFIX)
            .and_then(|name| by_env.get(name).map(|s| (name.to_owned(), *s)))
            .filter(|(_, s)| s.secret);
        if let Some((name, setting)) = from_file {
            if env.iter().any(|(k, _)| *k == name) {
                problems.push(ConfigProblem {
                    key: setting.key.to_owned(),
                    source: Some(Source::Env(var)),
                    message: format!("set {name} or {name}{FILE_SUFFIX}, not both"),
                });
                continue;
            }
            match std::fs::read_to_string(&value) {
                Ok(secret) => {
                    let secret = secret.trim_end_matches(['\n', '\r']).to_owned();
                    values.insert(setting.key, (secret, Source::Env(var)));
                }
                Err(e) => problems.push(ConfigProblem {
                    key: setting.key.to_owned(),
                    source: Some(Source::Env(var)),
                    message: format!("cannot read {value}: {}", e.kind()),
                }),
            }
            continue;
        }
        match by_env.get(&var) {
            Some(setting) => {
                values.insert(setting.key, (value, Source::Env(var)));
            }
            None => problems.push(ConfigProblem {
                key: var.clone(),
                message: "unknown setting".to_owned(),
                source: Some(Source::Env(var)),
            }),
        }
    }

    let mut entries = BTreeMap::new();
    for setting in schema {
        match values.remove(setting.key) {
            None => problems.push(ConfigProblem {
                key: setting.key.to_owned(),
                source: None,
                message: format!("required; set it in the file or {}", setting.env_name()),
            }),
            Some((value, source)) => {
                if let Err(message) = validate(setting.kind, &value) {
                    let message = if setting.secret {
                        "invalid value".to_owned()
                    } else {
                        message
                    };
                    problems.push(ConfigProblem {
                        key: setting.key.to_owned(),
                        source: Some(source.clone()),
                        message,
                    });
                }
                entries.insert(
                    setting.key,
                    Entry {
                        key: setting.key,
                        value: (value, setting.secret),
                        source,
                        help: setting.help,
                    },
                );
            }
        }
    }

    if problems.is_empty() {
        Ok(Resolved { entries })
    } else {
        Err(problems)
    }
}

/// The settings every flexpool daemon has.
pub const SERVICE_SCHEMA: &[Setting] = &[
    Setting {
        key: "http.listen",
        help: "Listen address",
        default: Some("127.0.0.1:8380"),
        secret: false,
        kind: Kind::SocketAddr,
    },
    Setting {
        key: "http.body_limit_bytes",
        help: "Maximum request body",
        default: Some("1048576"),
        secret: false,
        kind: Kind::UInt {
            min: 1024,
            max: 67_108_864,
        },
    },
    Setting {
        key: "http.request_timeout_secs",
        help: "Maximum request duration",
        default: Some("30"),
        secret: false,
        kind: Kind::UInt { min: 1, max: 300 },
    },
    Setting {
        key: "http.header_read_timeout_secs",
        help: "Maximum time to read request headers",
        default: Some("10"),
        secret: false,
        kind: Kind::UInt { min: 1, max: 60 },
    },
    Setting {
        key: "http.max_in_flight",
        help: "Concurrent requests before answering 503",
        default: Some("256"),
        secret: false,
        kind: Kind::UInt {
            min: 1,
            max: 65_535,
        },
    },
    Setting {
        key: "shutdown.grace_secs",
        help: "Graceful shutdown window",
        default: Some("10"),
        secret: false,
        kind: Kind::UInt { min: 1, max: 120 },
    },
    Setting {
        key: "log.format",
        help: "Log format: text for people, json for log shipping (LOG_FORMAT applies unless FLEXPOOL_LOG_FORMAT is set)",
        default: Some("text"),
        secret: false,
        kind: Kind::OneOf(&["text", "json"]),
    },
    Setting {
        key: "log.level",
        help: "Log filter (RUST_LOG applies unless FLEXPOOL_LOG_LEVEL is set)",
        default: Some("info"),
        secret: false,
        kind: Kind::LogFilter,
    },
    Setting {
        key: "docs.base_url",
        help: "Base URL of problem pages",
        default: Some("https://hupe1980.github.io/flexpool"),
        secret: false,
        kind: Kind::HttpsUrl,
    },
    Setting {
        key: "auth.token_hashes",
        help: "SHA-256 hashes of API tokens for remote clients (`flexpool token new`)",
        default: Some(""),
        secret: true,
        kind: Kind::Sha256List,
    },
    Setting {
        key: "auth.trusted_networks",
        help: "Peers trusted without a token unless the request was forwarded",
        default: Some(crate::auth::LOOPBACK),
        secret: false,
        kind: Kind::Networks,
    },
    Setting {
        key: "auth.proxy_user_header",
        help: "Identity header of an authenticating proxy on a trusted peer (empty: none)",
        default: Some(""),
        secret: false,
        kind: Kind::HeaderName,
    },
    Setting {
        key: "http.allowed_hosts",
        help: "Host names the daemon answers to (comma-separated); any other Host is refused — guards against DNS rebinding. Add the public name behind a proxy",
        default: Some(crate::auth::LOCAL_HOSTS),
        secret: false,
        kind: Kind::Text,
    },
];

/// The typed service settings, built from a [`Resolved`] of [`SERVICE_SCHEMA`].
#[derive(Debug, Clone)]
pub struct ServiceConfig {
    /// Listen address.
    pub listen: SocketAddr,
    /// HTTP limits.
    pub limits: crate::http::Limits,
    /// Log format (`text` or `json`).
    pub log_format: String,
    /// Log filter.
    pub log_level: String,
    /// Base URL of problem pages.
    pub docs_base_url: String,
    /// Authentication.
    pub auth: std::sync::Arc<crate::auth::AuthConfig>,
}

impl ServiceConfig {
    /// Reads the service settings from a resolution of a schema that includes [`SERVICE_SCHEMA`].
    #[must_use]
    pub fn from_resolved(r: &Resolved) -> Self {
        use std::time::Duration;
        Self {
            listen: r.socket_addr("http.listen"),
            limits: crate::http::Limits {
                body_limit_bytes: usize::try_from(r.uint("http.body_limit_bytes"))
                    .unwrap_or(1 << 20),
                request_timeout: Duration::from_secs(r.uint("http.request_timeout_secs")),
                header_read_timeout: Duration::from_secs(r.uint("http.header_read_timeout_secs")),
                max_in_flight: usize::try_from(r.uint("http.max_in_flight")).unwrap_or(256),
                shutdown_grace: Duration::from_secs(r.uint("shutdown.grace_secs")),
            },
            log_format: r.text("log.format"),
            log_level: r.text("log.level"),
            docs_base_url: r.text("docs.base_url"),
            auth: std::sync::Arc::new(crate::auth::AuthConfig {
                token_hashes: crate::auth::parse_hashes(r.secret("auth.token_hashes").expose())
                    .unwrap_or_default(),
                trusted: crate::auth::parse_networks(&r.text("auth.trusted_networks"))
                    .unwrap_or_default(),
                proxy_user_header: Some(r.text("auth.proxy_user_header"))
                    .filter(|h| !h.is_empty())
                    .and_then(|h| http::HeaderName::from_bytes(h.as_bytes()).ok()),
                allowed_hosts: Some(crate::auth::parse_hosts(&r.text("http.allowed_hosts"))),
            }),
        }
    }
}

/// Checks across service settings (portfolio/SR-001): listening beyond loopback needs either token
/// hashes or explicitly configured trusted networks — never silent trust of the whole network.
#[must_use]
pub fn service_problems(r: &Resolved) -> Vec<ConfigProblem> {
    let listen = r.socket_addr("http.listen");
    let hashes = r.secret("auth.token_hashes");
    let trusted = r.entries().find(|e| e.key == "auth.trusted_networks");
    let explicit_trust = trusted.is_some_and(|e| e.source != Source::Default);
    if !listen.ip().is_loopback() && hashes.expose().trim().is_empty() && !explicit_trust {
        vec![ConfigProblem {
            key: "auth.token_hashes".to_owned(),
            source: None,
            message: format!(
                "listening on {listen} needs API tokens (auth.token_hashes, see `flexpool token new`) or explicitly configured auth.trusted_networks"
            ),
        }]
    } else {
        Vec::new()
    }
}
