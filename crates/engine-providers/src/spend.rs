//! The spend cap and the spend ledger.
//!
//! - The cap is set by a person, never by an operation: the environment variable
//!   `SPROUTYARD_SPEND_CAP_USD`, else `spend_cap_usd` in the user config file
//!   (`sproutyard/config.json` in the user's config folder, the same file that names the owned
//!   library), else zero. With a zero cap every paid call is refused.
//! - A person may also give one provider its own cap (decision 0045):
//!   `SPROUTYARD_SPEND_CAP_<PROVIDER>_USD` (for example `SPROUTYARD_SPEND_CAP_TRIPO_USD=10`), else
//!   `provider_caps_usd: {"tripo": 10, "qwen": "unlimited"}` in the user config file. A
//!   provider with its own cap is checked against that cap and its own spending only;
//!   `unlimited` means its calls are not capped. Other providers share the total cap, counted
//!   over their own spending.
//! - The ledger is `<project>/.sproutyard/spend.jsonl`: JSON lines, the last one with a `call`
//!   name counting for that call (decision 0771): its estimate while it is open, its cost
//!   after. An unreadable ledger refuses paid calls rather than guessing. Reading it for a
//!   decision and writing it happen under `spend.jsonl.lock`, one process at a time.

use crate::{Kind, codes};
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const CAP_ENV: &str = "SPROUTYARD_SPEND_CAP_USD";
pub const LEDGER_PATH: &str = ".sproutyard/spend.jsonl";

/// The ledger of the project at `root`: [`LEDGER_PATH`] under the current name, or under the
/// name before the last rename when only that file exists (so the spend total survives it).
pub fn ledger_file(root: &Path) -> PathBuf {
    engine_core::brand::project_file(root, "spend.jsonl")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CapSource {
    /// `SPROUTYARD_SPEND_CAP_USD`.
    Environment,
    /// `spend_cap_usd` in the user config file.
    UserConfig,
    /// Nothing set: zero.
    Default,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, JsonSchema)]
pub struct SpendCap {
    pub usd: f64,
    pub source: CapSource,
}

impl SpendCap {
    pub const ZERO: SpendCap = SpendCap {
        usd: 0.0,
        source: CapSource::Default,
    };
}

/// The per-user configuration file: `%APPDATA%\sproutyard\config.json` on Windows,
/// `$XDG_CONFIG_HOME/sproutyard/config.json` or `~/.config/sproutyard/config.json` elsewhere.
/// (Same rule as `engine_import::library::user_config_file`.)
pub fn user_config_file(var: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let base = if cfg!(windows) {
        var("APPDATA").map(PathBuf::from)
    } else {
        var("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| var("HOME").map(|h| PathBuf::from(h).join(".config")))
    }?;
    Some(engine_core::brand::user_dir(&base).join("config.json"))
}

#[derive(Deserialize)]
struct UserConfig {
    spend_cap_usd: Option<f64>,
}

/// A provider's own limit.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Limit {
    Usd(f64),
    Unlimited,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, JsonSchema)]
pub struct ProviderCap {
    pub limit: Limit,
    pub source: CapSource,
}

/// Caps set for single providers, by provider name.
#[derive(Debug, Clone, Default, PartialEq, Serialize, JsonSchema)]
#[serde(transparent)]
pub struct ProviderCaps(pub std::collections::BTreeMap<String, ProviderCap>);

/// Environment variable for one provider's cap.
pub fn provider_cap_env(provider: &str) -> String {
    format!("SPROUTYARD_SPEND_CAP_{}_USD", provider.to_ascii_uppercase())
}

fn parse_limit(v: &serde_json::Value, what: &str) -> Result<Limit, Errors> {
    let bad = || -> Errors {
        Diagnostic::error(
            codes::SPEND_CAP,
            format!("{what} is not a number of US dollars or `unlimited`"),
        )
        .fix("use a number, zero or more, or the word unlimited")
        .into()
    };
    match v {
        serde_json::Value::String(s) if s.trim().eq_ignore_ascii_case("unlimited") => Ok(Limit::Unlimited),
        serde_json::Value::String(s) => s
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|u| u.is_finite() && *u >= 0.0)
            .map(Limit::Usd)
            .ok_or_else(bad),
        serde_json::Value::Number(n) => n
            .as_f64()
            .filter(|u| u.is_finite() && *u >= 0.0)
            .map(Limit::Usd)
            .ok_or_else(bad),
        _ => Err(bad()),
    }
}

/// Resolves per-provider caps for every paid provider: environment first, then the user
/// config file. Providers without one are absent (they share the total cap).
pub fn resolve_provider_caps(var: &dyn Fn(&str) -> Option<String>) -> Result<ProviderCaps, Errors> {
    let file: Option<serde_json::Value> = user_config_file(var)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok());
    let mut out = ProviderCaps::default();
    for p in crate::all() {
        let info = p.info();
        if info.key_env.is_none() {
            continue;
        }
        let env_name = provider_cap_env(info.name);
        if let Some(v) = var(&env_name).filter(|v| !v.trim().is_empty()) {
            let limit = parse_limit(&serde_json::Value::String(v), &env_name)?;
            out.0.insert(
                info.name.into(),
                ProviderCap {
                    limit,
                    source: CapSource::Environment,
                },
            );
        } else if let Some(v) = file
            .as_ref()
            .and_then(|f| f.pointer(&format!("/provider_caps_usd/{}", info.name)))
        {
            let limit = parse_limit(v, &format!("provider_caps_usd.{}", info.name))?;
            out.0.insert(
                info.name.into(),
                ProviderCap {
                    limit,
                    source: CapSource::UserConfig,
                },
            );
        }
    }
    Ok(out)
}

/// Which spending a provider's call is checked against: its own cap, or the shared total.
pub fn scope<'a>(caps: &'a ProviderCaps, provider: &str) -> Option<&'a ProviderCap> {
    caps.0.get(provider)
}

/// Spending that counts toward `provider`'s cap: its own entries when it has its own cap,
/// else the entries of every provider without one.
pub fn spent_in_scope(entries: &[Entry], caps: &ProviderCaps, provider: &str) -> f64 {
    let own = caps.0.contains_key(provider);
    entries
        .iter()
        .filter(|e| {
            if own {
                e.provider == provider
            } else {
                !caps.0.contains_key(&e.provider)
            }
        })
        .fold(0.0, |acc, e| acc + e.cost_usd)
}

/// Checks one call (plus `pending` estimates already planned in the same scope) against the
/// cap that applies to `provider`.
pub fn check_for(
    total: &SpendCap,
    caps: &ProviderCaps,
    provider: &str,
    entries: &[Entry],
    pending_usd: f64,
    estimate_usd: f64,
) -> Result<(), Errors> {
    let spent = spent_in_scope(entries, caps, provider) + pending_usd;
    match scope(caps, provider) {
        Some(ProviderCap {
            limit: Limit::Unlimited,
            ..
        }) => Ok(()),
        Some(ProviderCap {
            limit: Limit::Usd(cap),
            ..
        }) => {
            if spent + estimate_usd <= *cap {
                return Ok(());
            }
            Err(Diagnostic::error(
                codes::SPEND_CAP,
                format!(
                    "this `{provider}` call may cost up to ${estimate_usd:.4}; `{provider}` spent so far ${spent:.4}; its cap ${cap:.4}"
                ),
            )
            .fix("only the project owner may raise this provider's cap; ask them, or use `mock`")
            .into())
        }
        None => check(total, spent, estimate_usd),
    }
}

/// Resolves the cap. A malformed value is an error, not zero, so a typo is noticed.
pub fn resolve_cap(var: &dyn Fn(&str) -> Option<String>) -> Result<SpendCap, Errors> {
    let bad = |msg: String| -> Errors {
        Diagnostic::error(codes::SPEND_CAP, msg)
            .fix("set the cap to a number of US dollars, zero or more")
            .into()
    };
    if let Some(v) = var(CAP_ENV).filter(|v| !v.trim().is_empty()) {
        let usd: f64 = v
            .trim()
            .parse()
            .map_err(|_| bad(format!("{CAP_ENV} is not a number")))?;
        if !usd.is_finite() || usd < 0.0 {
            return Err(bad(format!("{CAP_ENV} must be zero or more")));
        }
        return Ok(SpendCap {
            usd,
            source: CapSource::Environment,
        });
    }
    if let Some(path) = user_config_file(var)
        && let Ok(text) = std::fs::read_to_string(&path)
        && let Ok(cfg) = serde_json::from_str::<UserConfig>(&text)
        && let Some(usd) = cfg.spend_cap_usd
    {
        if !usd.is_finite() || usd < 0.0 {
            return Err(bad(
                "spend_cap_usd in the user config file must be zero or more".into()
            ));
        }
        return Ok(SpendCap {
            usd,
            source: CapSource::UserConfig,
        });
    }
    Ok(SpendCap::ZERO)
}

/// One job a service was asked for within a call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Job {
    /// Which of the provider's steps: `model`, `rig`, `image`.
    pub step: String,
    /// The service's name for it; empty when there is nothing to collect later.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub usd: f64,
}

/// One ledger line.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub provider: String,
    pub model: String,
    pub kind: Kind,
    /// What counts toward the cap: the estimate while `open`, then the cost.
    pub cost_usd: f64,
    pub estimate_usd: f64,
    /// Names the call: a later line with the same name replaces this one. Empty in lines
    /// written before decision 0771.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub call: String,
    /// Hash of the request, to find an unfinished job for it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub request: String,
    /// Not finished, or cut off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open: bool,
    /// When the call began, in Unix seconds.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub at: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jobs: Vec<Job>,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

fn ledger_error(path: &Path, msg: String) -> Errors {
    Diagnostic::error(codes::LEDGER, msg)
        .file(path.to_string_lossy())
        .fix("repair or move the ledger file; paid calls stay refused until it can be read")
        .into()
}

/// Sum of every ledger entry; zero when the ledger does not exist.
pub fn total(ledger: &Path) -> Result<f64, Errors> {
    Ok(entries(ledger)?.iter().fold(0.0, |acc, e| acc + e.cost_usd))
}

/// The calls in the ledger, each once with its newest line. Calls that ended at no cost are
/// left out.
pub fn entries(ledger: &Path) -> Result<Vec<Entry>, Errors> {
    let text = match std::fs::read_to_string(ledger) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(ledger_error(ledger, format!("cannot read the spend ledger: {e}"))),
    };
    let mut out: Vec<Entry> = Vec::new();
    // Where each named call stands in `out`.
    let mut at = std::collections::HashMap::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let entry: Entry = serde_json::from_str(line)
            .map_err(|e| ledger_error(ledger, format!("spend ledger line {} is invalid: {e}", i + 1)))?;
        if !entry.cost_usd.is_finite() || entry.cost_usd < 0.0 {
            return Err(ledger_error(
                ledger,
                format!("spend ledger line {} has a bad cost", i + 1),
            ));
        }
        if entry.call.is_empty() {
            out.push(entry);
        } else if let Some(&n) = at.get(&entry.call) {
            out[n] = entry;
        } else {
            at.insert(entry.call.clone(), out.len()); // the entry itself moves into `out`
            out.push(entry);
        }
    }
    out.retain(|e| e.call.is_empty() || e.open || e.cost_usd > 0.0);
    Ok(out)
}

/// Refuses a call whose estimate would take the total past the cap.
pub fn check(cap: &SpendCap, spent_usd: f64, estimate_usd: f64) -> Result<(), Errors> {
    if spent_usd + estimate_usd <= cap.usd {
        return Ok(());
    }
    let how = match cap.source {
        CapSource::Default => format!(
            "no spend cap is set, so paid calls are refused; the project owner sets one with {CAP_ENV} or spend_cap_usd in the user config file"
        ),
        _ => "only the project owner may raise the cap; ask them, or use `mock`".to_string(),
    };
    Err(Diagnostic::error(
        codes::SPEND_CAP,
        format!(
            "this call may cost up to ${estimate_usd:.4}; spent so far ${spent_usd:.4}; cap ${:.4}",
            cap.usd
        ),
    )
    .fix(how)
    .into())
}

/// Holds the ledger for one process until the returned file is dropped (the system lets go of
/// it when a process dies, so a crash blocks nobody).
pub(crate) fn lock(ledger: &Path) -> Result<std::fs::File, Errors> {
    let mut name = ledger.as_os_str().to_os_string();
    name.push(".lock");
    let file = open_lock_file(ledger, Path::new(&name))?;
    file.lock().map_err(|e| lock_error(ledger, &e))?;
    Ok(file)
}

pub(crate) fn open_lock_file(ledger: &Path, path: &Path) -> Result<std::fs::File, Errors> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| lock_error(ledger, &e))?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .map_err(|e| lock_error(ledger, &e))
}

pub(crate) fn lock_error(ledger: &Path, e: &std::io::Error) -> Errors {
    ledger_error(ledger, format!("cannot lock the spend ledger: {e}"))
}

/// Appends one line; the caller holds [`lock`].
pub(crate) fn append(ledger: &Path, entry: &Entry) -> Result<(), Errors> {
    let err = |e: std::io::Error| ledger_error(ledger, format!("cannot write the spend ledger: {e}"));
    let mut line = serde_json::to_string(entry).map_err(|e| err(e.into()))?;
    line.push('\n');
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(ledger)
        .map_err(err)?;
    file.write_all(line.as_bytes()).map_err(err)?;
    // On the disk before the money is spent.
    file.sync_data().map_err(err)
}
