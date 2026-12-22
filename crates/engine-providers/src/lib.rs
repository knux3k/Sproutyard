//! AI providers for Sproutyard: language (text and code), image and 3D model generation
//! behind one small interface, so a backend is swapped by changing one line of the project's
//! `providers.json` (operation `provider_use`, or `sproutyard provider use <kind> <name>`).
//!
//! - [`Provider`] is the plug-in interface. Built in: [`mock`] (offline, free, deterministic;
//!   the default for every kind), [`claude`] (language), [`qwen`] (image), [`tripo`] (3D).
//! - Network plug-ins build [`http::HttpRequest`] values and parse [`http::HttpResponse`]
//!   values; the bytes move through a [`http::Transport`]. This build ships no network
//!   transport ([`http::NoNetwork`]), so nothing here can spend money yet (decision 0019).
//! - Keys come from environment variables ([`ProviderInfo::key_env`]) or a person's keys file
//!   outside the project ([`keys`]); `providers.json` refuses any field it does not know, so a
//!   key cannot be stored in it.
//! - Every paid call is checked against a spend cap that only a person sets ([`spend`]).
//!
//! Providers run outside the simulation; nothing here is called during a tick.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

pub mod call;
pub mod claude;
pub mod config;
pub mod endpoints;
pub mod glb;
pub mod http;
pub mod keys;
pub mod mock;
pub mod qwen;
pub mod rigged;
pub mod spend;
pub mod tripo;

use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub use call::Call;
pub use config::{Choice, ProvidersConfig};
pub use http::{HttpRequest, HttpResponse, NoNetwork, SendError, Transport};
pub use spend::{CapSource, Limit, ProviderCap, ProviderCaps, SpendCap};

/// Stable error codes added by this crate.
pub mod codes {
    /// No provider with that name exists.
    pub const UNKNOWN_PROVIDER: &str = "provider.unknown";
    /// The provider does not offer that kind (for example Tripo for language).
    pub const KIND_UNSUPPORTED: &str = "provider.kind_unsupported";
    /// The provider's key environment variable is not set.
    pub const KEY_MISSING: &str = "provider.key_missing";
    /// The provider needs the network and this build has no network transport.
    pub const NETWORK_DISABLED: &str = "provider.network_disabled";
    /// The call's estimated cost would take spending past the cap.
    pub const SPEND_CAP: &str = "provider.spend_cap";
    /// `providers.json` is malformed or holds an unknown field.
    pub const BAD_CONFIG: &str = "provider.bad_config";
    /// The request is invalid (empty prompt, size out of range, missing input).
    pub const BAD_REQUEST: &str = "provider.bad_request";
    /// The service answered with an HTTP error status, or the transport failed.
    pub const HTTP: &str = "provider.http";
    /// The service's answer could not be understood.
    pub const BAD_RESPONSE: &str = "provider.bad_response";
    /// The service reported that the generation job failed.
    pub const JOB_FAILED: &str = "provider.job_failed";
    /// The generation job did not finish within the poll limit.
    pub const JOB_TIMEOUT: &str = "provider.job_timeout";
    /// The model declined the request.
    pub const REFUSED: &str = "provider.refused";
    /// The spend ledger cannot be read or written; no paid call is made.
    pub const LEDGER: &str = "provider.ledger";
    /// Another run is waiting for the same image or model right now (decision 0771).
    pub const BUSY: &str = "provider.busy";
    /// The keys file is inside the project folder; it is not read.
    pub const KEYS_FILE_IN_PROJECT: &str = "provider.keys_file_in_project";
}

/// What a provider generates.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Text and code.
    #[default]
    Language,
    /// Images (PNG).
    Image,
    /// 3D models (GLB).
    Model3d,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Language, Kind::Image, Kind::Model3d];

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Language => "language",
            Kind::Image => "image",
            Kind::Model3d => "model3d",
        }
    }
}

/// A text or code request.
#[derive(Debug, Clone, PartialEq)]
pub struct TextRequest {
    pub system: Option<String>,
    pub prompt: String,
    /// Upper bound on the reply length, in tokens.
    pub max_tokens: u32,
    /// The reply must be one JSON object that fits this JSON Schema (decision 0665): an
    /// object whose properties are strings (`maxLength`), strings from an `enum`, integers
    /// (`minimum`, `maximum`) or booleans. Providers say so to the model; the mock answers
    /// with such an object. `None`: free text.
    pub answer: Option<serde_json::Value>,
}

impl TextRequest {
    /// The system text a network provider sends: `system`, then, with an `answer` schema, the
    /// line that asks for one JSON object fitting it (decision 0665). Owned, as it is joined.
    pub fn system_text(&self) -> Option<String> {
        let Some(schema) = &self.answer else {
            return self.system.clone();
        };
        let rule =
            format!("Answer with one JSON object and nothing else. It must fit this JSON Schema: {schema}");
        Some(match &self.system {
            Some(s) if !s.trim().is_empty() => format!("{s}\n\n{rule}"),
            _ => rule,
        })
    }
}

/// An image request. The result is always PNG.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageRequest {
    pub prompt: String,
    pub width: u32,
    pub height: u32,
}

/// A 3D model request: from a text prompt, a reference image URL or local reference image
/// bytes (PNG). The result is always GLB.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ModelRequest {
    pub prompt: Option<String>,
    pub image_url: Option<String>,
    /// A local reference image (PNG bytes). Network providers upload it first; it wins over
    /// `image_url` when both are given.
    pub image_png: Option<Vec<u8>>,
    /// Ask for a rigged model (a skeleton and skin weights); only for a provider whose
    /// `rigging` is true.
    pub rig: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Text(TextRequest),
    Image(ImageRequest),
    Model(ModelRequest),
}

/// Size limits for image requests, in pixels per side.
/// The key `generate` checked for, or `KEY_MISSING` if a caller skipped that check.
pub(crate) fn key_of<'a>(ctx: &Ctx<'a>, provider: &str) -> Result<&'a str, Errors> {
    ctx.key.ok_or_else(|| {
        Diagnostic::error(
            codes::KEY_MISSING,
            format!("no API key was given to `{provider}`"),
        )
        .into()
    })
}

/// `KIND_UNSUPPORTED` for a request of a kind `provider` does not make (`generate` checks
/// the kind first, so only a caller that skipped that check sees this).
pub(crate) fn wrong_kind(provider: &str) -> Errors {
    Diagnostic::error(
        codes::KIND_UNSUPPORTED,
        format!("provider `{provider}` was given a request of a kind it does not make"),
    )
    .into()
}

pub const MIN_IMAGE_SIDE: u32 = 16;
pub const MAX_IMAGE_SIDE: u32 = 4096;
/// Upper bound on `max_tokens`.
pub const MAX_TOKENS_LIMIT: u32 = 128_000;

impl Request {
    pub fn kind(&self) -> Kind {
        match self {
            Request::Text(_) => Kind::Language,
            Request::Image(_) => Kind::Image,
            Request::Model(_) => Kind::Model3d,
        }
    }

    /// Checks the request before any provider sees it.
    pub fn validate(&self) -> Result<(), Errors> {
        let bad = |msg: String, fix: &str| Err(Diagnostic::error(codes::BAD_REQUEST, msg).fix(fix).into());
        match self {
            Request::Text(t) => {
                if t.prompt.trim().is_empty() {
                    return bad("the prompt is empty".into(), "give a prompt");
                }
                if t.answer.as_ref().is_some_and(|a| {
                    a.get("properties")
                        .and_then(serde_json::Value::as_object)
                        .is_none()
                }) {
                    return bad(
                        "the answer schema has no `properties` object".into(),
                        "give the answer as a JSON Schema object with `properties`",
                    );
                }
                if t.max_tokens == 0 || t.max_tokens > MAX_TOKENS_LIMIT {
                    return bad(
                        format!("max_tokens {} is outside 1..={MAX_TOKENS_LIMIT}", t.max_tokens),
                        "use a max_tokens value in range",
                    );
                }
            }
            Request::Image(i) => {
                if i.prompt.trim().is_empty() {
                    return bad("the prompt is empty".into(), "give a prompt");
                }
                for (name, v) in [("width", i.width), ("height", i.height)] {
                    if !(MIN_IMAGE_SIDE..=MAX_IMAGE_SIDE).contains(&v) {
                        return bad(
                            format!("{name} {v} is outside {MIN_IMAGE_SIDE}..={MAX_IMAGE_SIDE}"),
                            "use a size in range",
                        );
                    }
                }
            }
            Request::Model(m) => {
                let empty = |s: &Option<String>| s.as_deref().is_none_or(|s| s.trim().is_empty());
                if empty(&m.prompt) && empty(&m.image_url) && m.image_png.is_none() {
                    return bad(
                        "a 3D request needs a prompt, an image_url or a reference image".into(),
                        "give a prompt, an image_url, or both",
                    );
                }
                if let Some(png) = &m.image_png
                    && !png.starts_with(b"\x89PNG\r\n\x1a\n")
                {
                    return bad(
                        "the reference image is not a PNG".into(),
                        "pass PNG bytes as the reference image",
                    );
                }
            }
        }
        Ok(())
    }
}

/// Token counts reported by a language provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Output {
    Text(String),
    /// PNG bytes.
    Image(Vec<u8>),
    /// GLB bytes.
    Model(Vec<u8>),
}

/// What a provider returns for one request.
#[derive(Debug, Clone, PartialEq)]
pub struct Generated {
    pub output: Output,
    /// Cost in US dollars as far as the provider knows it (token-priced calls use the
    /// reported usage; job-priced calls use the price table).
    pub cost_usd: f64,
    pub usage: Option<Usage>,
}

/// Static description of a provider.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ProviderInfo {
    /// Name used in `providers.json` and operations.
    pub name: &'static str,
    pub title: &'static str,
    pub kinds: &'static [Kind],
    /// Environment variable holding the API key; `None` for providers that need none.
    pub key_env: Option<&'static str>,
    /// Needs the network.
    pub network: bool,
    /// Model used when `providers.json` names none, per kind.
    pub default_models: &'static [(Kind, &'static str)],
    /// The request and response formats have been checked against the live service. False
    /// means they were written from documentation and tested only against recorded shapes.
    pub verified: bool,
    /// Can rig a generated model (add a skeleton and skin weights) so it can be animated.
    /// The mock and Tripo can (decisions 0459, 0555); a recipe that asks another for a rig is refused.
    pub rigging: bool,
    pub notes: &'static str,
}

impl ProviderInfo {
    pub fn supports(&self, kind: Kind) -> bool {
        self.kinds.contains(&kind)
    }

    pub fn default_model(&self, kind: Kind) -> Option<&'static str> {
        self.default_models
            .iter()
            .find(|(k, _)| *k == kind)
            .map(|(_, m)| *m)
    }
}

/// Everything a provider needs for one call.
pub struct Ctx<'a> {
    pub model: &'a str,
    /// The API key, if the provider needs one. Never logged or returned.
    pub key: Option<&'a str>,
    /// The person's own address for this provider, if they set one (decision 0046).
    pub endpoint: Option<&'a str>,
    pub transport: &'a dyn Transport,
    /// Most status checks a job-based provider makes before giving up.
    pub max_polls: u32,
    /// Called before each status check after the first (production: sleeps; tests: nothing).
    pub wait: &'a dyn Fn(u32),
    /// What this call started and what it costs (decision 0771).
    pub call: &'a Call<'a>,
}

/// The plug-in interface. Implementations hold no state between calls.
pub trait Provider: Send + Sync {
    fn info(&self) -> &'static ProviderInfo;
    /// Upper estimate of what `request` costs with `model`, in US dollars. Zero for free
    /// providers. Unknown models are priced at the provider's most expensive known model.
    fn estimate_usd(&self, model: &str, request: &Request) -> f64;
    fn run(&self, ctx: &Ctx, request: &Request) -> Result<Generated, Errors>;
}

/// Every built-in provider, in a stable order.
pub fn all() -> Vec<Box<dyn Provider>> {
    vec![
        Box::new(mock::Mock),
        Box::new(claude::Claude),
        Box::new(qwen::Qwen),
        Box::new(tripo::Tripo),
    ]
}

pub fn find(name: &str) -> Result<Box<dyn Provider>, Errors> {
    all().into_iter().find(|p| p.info().name == name).ok_or_else(|| {
        let names: Vec<&str> = all().iter().map(|p| p.info().name).collect();
        Diagnostic::error(codes::UNKNOWN_PROVIDER, format!("no provider named `{name}`"))
            .fix(format!("providers: {}", names.join(", ")))
            .into()
    })
}

/// The provider and model a kind resolves to under `config`.
pub fn resolve(config: &ProvidersConfig, kind: Kind) -> Result<(Box<dyn Provider>, String), Errors> {
    let choice = config.choice(kind);
    let provider = find(&choice.provider)?;
    let info = provider.info();
    if !info.supports(kind) {
        let names: Vec<&str> = all()
            .iter()
            .filter(|p| p.info().supports(kind))
            .map(|p| p.info().name)
            .collect();
        return Err(Diagnostic::error(
            codes::KIND_UNSUPPORTED,
            format!("provider `{}` does not offer {}", info.name, kind.as_str()),
        )
        .fix(format!("{} providers: {}", kind.as_str(), names.join(", ")))
        .into());
    }
    let model = match (&choice.model, info.default_model(kind)) {
        (Some(m), _) => m.clone(),
        (None, Some(m)) => m.to_string(),
        (None, None) => {
            return Err(Diagnostic::error(
                codes::KIND_UNSUPPORTED,
                format!(
                    "provider `{}` has no default model for {}",
                    info.name,
                    kind.as_str()
                ),
            )
            .fix("name a model in the recipe")
            .into());
        }
    };
    Ok((provider, model))
}

/// Why a kind cannot run right now, if it cannot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Readiness {
    Ready,
    KeyMissing,
    NetworkDisabled,
}

/// Checks key and network for a provider without calling it.
pub fn readiness(
    info: &ProviderInfo,
    env: &dyn Fn(&str) -> Option<String>,
    transport: &dyn Transport,
) -> Readiness {
    if let Some(var) = info.key_env
        && env(var).is_none_or(|v| v.trim().is_empty())
    {
        return Readiness::KeyMissing;
    }
    if info.network && !transport.available() {
        return Readiness::NetworkDisabled;
    }
    Readiness::Ready
}

/// Outside-world access for [`generate`]: injected so tests never touch the real
/// environment or network.
pub struct Env<'a> {
    /// Reads an environment variable.
    pub var: &'a dyn Fn(&str) -> Option<String>,
    pub transport: &'a dyn Transport,
    /// The spend ledger (`<project>/.sproutyard/spend.jsonl`).
    pub ledger: &'a Path,
    /// The total cap (for providers without their own).
    pub cap: SpendCap,
    /// Caps a person set for single providers.
    pub provider_caps: &'a ProviderCaps,
    pub max_polls: u32,
    pub wait: &'a dyn Fn(u32),
}

/// Result of [`generate`].
#[derive(Debug, Clone)]
pub struct Generation {
    pub provider: &'static str,
    pub model: String,
    pub generated: Generated,
    /// Ledger total after this call.
    pub spent_usd: f64,
}

/// Runs one request through the provider configured for its kind. Order of checks: request,
/// provider and kind, key, network, spend cap (reserved in the ledger); then the call; then the
/// ledger line is settled, whether the call worked or not.
pub fn generate(config: &ProvidersConfig, env: &Env, request: &Request) -> Result<Generation, Errors> {
    request.validate()?;
    let kind = request.kind();
    let (provider, model) = resolve(config, kind)?;
    let info = provider.info();
    let key = match info.key_env {
        Some(var) => match (env.var)(var).filter(|v| !v.trim().is_empty()) {
            Some(k) => Some(k),
            None => {
                return Err(Diagnostic::error(
                    codes::KEY_MISSING,
                    format!(
                        "provider `{}` needs its key in the environment variable {var}",
                        info.name
                    ),
                )
                .fix(format!(
                    "set {var} in the environment (keys never go in files), or switch {} back to `mock`",
                    kind.as_str()
                ))
                .into());
            }
        },
        None => None,
    };
    if info.network && !env.transport.available() {
        return Err(Diagnostic::error(
            codes::NETWORK_DISABLED,
            format!("provider `{}` needs the network and this build has no network transport", info.name),
        )
        .fix(format!(
            "use `mock` for {} for now; network calls need a build with `--features net`, made only after the project owner approves live calls (decisions 0019 and 0045)",
            kind.as_str()
        ))
        .into());
    }
    let estimate = provider.estimate_usd(&model, request);
    let call = if estimate > 0.0 {
        Call::reserve(
            env.ledger,
            &env.cap,
            env.provider_caps,
            info.name,
            &model,
            request,
            estimate,
        )?
    } else {
        Call::free()
    };
    let endpoint = endpoints::personal(env.var, info.name).url;
    let ctx = Ctx {
        model: &model,
        key: key.as_deref(),
        endpoint: endpoint.as_deref(),
        transport: env.transport,
        max_polls: env.max_polls,
        wait: env.wait,
        call: &call,
    };
    let generated = match provider.run(&ctx, request) {
        Ok(g) => {
            // The file is paid for: hand it over even if the ledger cannot be written now. The
            // reservation, which is at least the cost, then keeps counting.
            let _ = call.settle(g.cost_usd);
            g
        }
        Err(mut e) => {
            if matches!(call.fail(&e), Ok(true))
                && let Some(d) = e.0.first_mut()
            {
                d.fix = Some(
                    "make the same request again within a day: it goes on with the job already paid for"
                        .into(),
                );
            }
            return Err(e);
        }
    };
    // Reported only: a free call does not need a readable ledger.
    let spent_usd = spend::total(env.ledger).unwrap_or(generated.cost_usd);
    Ok(Generation {
        provider: info.name,
        model,
        generated,
        spent_usd,
    })
}

/// Lowercase hex SHA-256.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn sha256(bytes: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).into()
}

/// Shared helpers for network plug-ins.
pub(crate) mod net {
    use super::codes;
    use crate::http::{HttpRequest, HttpResponse, SendError, Transport};
    use engine_core::{Diagnostic, Errors};
    use serde_json::Value;

    /// Sends a request that starts paid work: `step` costs `usd` once the service has, or may
    /// have, taken it.
    pub fn submit(
        ctx: &crate::Ctx,
        req: &HttpRequest,
        provider: &str,
        step: &str,
        usd: f64,
    ) -> Result<HttpResponse, Errors> {
        submitted(ctx, ctx.transport.send(req), req, provider, step, usd)
    }

    /// The second half of [`submit`], for a caller that looks at the answer first.
    pub fn submitted(
        ctx: &crate::Ctx,
        result: Result<HttpResponse, SendError>,
        req: &HttpRequest,
        provider: &str,
        step: &str,
        usd: f64,
    ) -> Result<HttpResponse, Errors> {
        let taken = match &result {
            // A service that broke or timed out may have done the work first.
            Ok(r) => (200..300).contains(&r.status) || r.status == 408 || r.status >= 500,
            Err(e) => e.sent,
        };
        if taken {
            ctx.call.billed(step, usd);
        }
        send_result(result, req, provider)
    }

    /// Asks how a job stands. A garbled answer is an [`codes::HTTP`] error, which polling tries
    /// again; a service that does not know the job ends the call.
    pub fn status(ctx: &crate::Ctx, req: &HttpRequest, provider: &str) -> Result<Value, Errors> {
        let resp = ctx.transport.send(req);
        if let Ok(r) = &resp
            && matches!(r.status, 403 | 404 | 410)
        {
            return Err(job_failed(provider, "gone", Some("the service has no such job")));
        }
        let resp = send_result(resp, req, provider)?;
        serde_json::from_slice(&resp.body).map_err(|e| {
            Diagnostic::error(
                codes::HTTP,
                format!("{provider}: the job status is not JSON: {e}"),
            )
            .fix("try again")
            .into()
        })
    }

    /// Downloads a finished file. It is paid for, so a broken connection is tried again.
    pub fn download(ctx: &crate::Ctx, url: String, provider: &str) -> Result<Vec<u8>, Errors> {
        let req = HttpRequest::get(url);
        poll(1, ctx.wait, provider, || {
            Ok(Some(send(ctx.transport, &req, provider)?.body))
        })
    }

    pub fn send(
        transport: &dyn Transport,
        req: &HttpRequest,
        provider: &str,
    ) -> Result<HttpResponse, Errors> {
        send_result(transport.send(req), req, provider)
    }

    /// Turns a transport result into a response or an error, as [`send`] does.
    pub fn send_result(
        result: Result<HttpResponse, SendError>,
        req: &HttpRequest,
        provider: &str,
    ) -> Result<HttpResponse, Errors> {
        let resp = result.map_err(|e| {
            Errors::from(
                Diagnostic::error(
                    codes::HTTP,
                    format!("{provider}: request to {} failed: {e}", req.url),
                )
                .fix("check the network connection and try again"),
            )
        })?;
        if !(200..300).contains(&resp.status) {
            let detail = serde_json::from_slice::<Value>(&resp.body)
                .ok()
                .and_then(|v| error_message(&v))
                .unwrap_or_default();
            let fix = match resp.status {
                401 | 403 => {
                    "check the provider's key (environment variable or key file) and, for Qwen, the region it was made in"
                }
                429 => "the service is rate limiting; wait and try again",
                s if s >= 500 => "the service had an error; try again later",
                _ => "check the request against the provider's documentation",
            };
            return Err(Diagnostic::error(
                codes::HTTP,
                format!(
                    "{provider}: HTTP {} from {}{}",
                    resp.status,
                    req.url,
                    prefixed(&detail)
                ),
            )
            .fix(fix)
            .into());
        }
        Ok(resp)
    }

    fn prefixed(detail: &str) -> String {
        if detail.is_empty() {
            String::new()
        } else {
            format!(": {detail}")
        }
    }

    /// Finds an error message in common API error shapes.
    fn error_message(v: &Value) -> Option<String> {
        for ptr in ["/error/message", "/message", "/msg"] {
            if let Some(s) = v.pointer(ptr).and_then(Value::as_str) {
                return Some(s.chars().take(300).collect());
            }
        }
        None
    }

    pub fn json(resp: &HttpResponse, provider: &str) -> Result<Value, Errors> {
        serde_json::from_slice(&resp.body)
            .map_err(|e| bad_response(provider, format!("answer is not JSON: {e}")))
    }

    pub fn bad_response(provider: &str, msg: impl std::fmt::Display) -> Errors {
        Diagnostic::error(codes::BAD_RESPONSE, format!("{provider}: {msg}"))
            .fix("the service's answer format may have changed; report it so the plug-in can be updated")
            .into()
    }

    pub fn str_at<'a>(v: &'a Value, ptr: &str, provider: &str) -> Result<&'a str, Errors> {
        v.pointer(ptr)
            .and_then(Value::as_str)
            .ok_or_else(|| bad_response(provider, format!("answer has no string at {ptr}")))
    }

    /// Failed requests in a row before a started job is given up for this run.
    const MAX_FAILED: u32 = 3;

    /// Polls `check` until it returns `Some`, calling `wait` between checks. The job is paid
    /// for, so up to [`MAX_FAILED`] requests in a row may fail before the error is returned.
    pub fn poll<T>(
        max_polls: u32,
        wait: &dyn Fn(u32),
        provider: &str,
        mut check: impl FnMut() -> Result<Option<T>, Errors>,
    ) -> Result<T, Errors> {
        let (mut polls, mut failed, mut tries) = (0, 0, 0);
        while polls < max_polls.max(1) {
            if tries > 0 {
                wait(tries);
            }
            tries += 1;
            match check() {
                Ok(Some(done)) => return Ok(done),
                Ok(None) => (polls, failed) = (polls + 1, 0),
                Err(e) => {
                    failed += 1;
                    if failed >= MAX_FAILED || e.0.iter().any(|d| d.code != codes::HTTP) {
                        return Err(e);
                    }
                }
            }
        }
        Err(Diagnostic::error(
            codes::JOB_TIMEOUT,
            format!(
                "{provider}: the job did not finish after {} status checks",
                max_polls.max(1)
            ),
        )
        .fix("try again later, or raise the poll limit")
        .into())
    }

    pub fn job_failed(provider: &str, status: &str, detail: Option<&str>) -> Errors {
        Diagnostic::error(
            codes::JOB_FAILED,
            format!(
                "{provider}: the job ended with status `{status}`{}",
                detail.map(|d| format!(": {d}")).unwrap_or_default()
            ),
        )
        .fix("change the prompt or input and try again")
        .into()
    }

    pub fn check_png(bytes: &[u8], provider: &str) -> Result<(), Errors> {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            Ok(())
        } else {
            Err(bad_response(provider, "the downloaded image is not PNG"))
        }
    }

    pub fn check_glb(bytes: &[u8], provider: &str) -> Result<(), Errors> {
        if bytes.starts_with(b"glTF") {
            Ok(())
        } else {
            Err(bad_response(provider, "the downloaded model is not GLB"))
        }
    }
}
