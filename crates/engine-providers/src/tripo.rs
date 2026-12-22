//! Tripo for 3D models (GLB), from a text prompt or a reference image URL.
//!
//! Flow: `POST {BASE}/v2/openapi/task` with `Authorization: Bearer <TRIPO_API_KEY>`, body
//! `{type: "text_to_model", prompt}` or `{type: "image_to_model", file: {type, url}}` (an image job
//! sends no prompt), plus
//! `model_version` unless the model is `default`; answer `data.task_id`. Then
//! `GET {BASE}/v2/openapi/task/<id>` until `data.status` is `success` (failures: `failed`,
//! `cancelled`, `banned`, `expired`, `unknown`), and download `data.output.pbr_model` (or
//! `data.output.model`). The file must be GLB. A local reference image (PNG bytes) is first
//! uploaded with `POST {BASE}/v2/openapi/upload` (multipart, field `file`; answer
//! `data.image_token`) and then sent as `file: {type: "png", file_token}`.
//!
//! A rigged model (`ModelRequest::rig`, decision 0555) takes two more jobs on the finished
//! model's task id, polled the same way: `{type: "animate_prerigcheck",
//! original_model_task_id}`, whose `data.output.riggable` must be true, then `{type:
//! "animate_rig", original_model_task_id, out_format: "glb", spec: "mixamo"}`, whose
//! `data.output.model` is the rigged GLB. The Mixamo bone names are the ones the humanoid
//! roles (`engine_anim::humanoid`) and the recipe's clips step read.
//!
//! UNVERIFIED: endpoint, field names and the price are from documentation as remembered, not
//! checked against the live service (decision 0019).

use crate::http::HttpRequest;
use crate::{Ctx, Generated, Kind, ModelRequest, Output, Provider, ProviderInfo, Request, net};
use engine_core::{Diagnostic, Errors};
use serde_json::{Value, json};

pub struct Tripo;

pub const BASE: &str = "https://api.tripo3d.ai";
pub const DEFAULT_MODEL: &str = "default";
/// Assumed upper price per model, US dollars (UNVERIFIED; Tripo bills in credits).
pub const PRICE_PER_MODEL: f64 = 0.40;
/// Assumed upper price of rigging one model, on top of the model, US dollars (UNVERIFIED;
/// the service's example answer shows 25 credits for a rig job).
pub const PRICE_PER_RIG: f64 = 0.25;

static INFO: ProviderInfo = ProviderInfo {
    name: "tripo",
    title: "Tripo (3D models)",
    kinds: &[Kind::Model3d],
    key_env: Some("TRIPO_API_KEY"),
    network: true,
    default_models: &[(Kind::Model3d, DEFAULT_MODEL)],
    verified: false,
    rigging: true,
    notes: "3D models as GLB from text or an image URL, rigged (Mixamo bone names) on request. Asynchronous job: submit, poll, download. Model `default` lets the service choose its version.",
};

fn image_type(url: &str) -> &'static str {
    let path = url.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
    if path.ends_with(".jpg") || path.ends_with(".jpeg") {
        "jpg"
    } else if path.ends_with(".webp") {
        "webp"
    } else {
        "png"
    }
}

/// Multipart boundary for uploads. Fixed so requests are reproducible in tests; long and
/// random-looking so it does not occur inside an image (checked before sending).
pub const UPLOAD_BOUNDARY: &str = "sproutyard-upload-7f3a9c2e5b1d4086";

/// Upload of a local PNG reference image.
pub fn build_upload(key: &str, png: &[u8]) -> HttpRequest {
    let mut body = Vec::with_capacity(png.len() + 256);
    body.extend_from_slice(
        format!(
            "--{UPLOAD_BOUNDARY}\r\ncontent-disposition: form-data; name=\"file\"; filename=\"reference.png\"\r\ncontent-type: image/png\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(png);
    body.extend_from_slice(format!("\r\n--{UPLOAD_BOUNDARY}--\r\n").as_bytes());
    HttpRequest {
        method: crate::http::Method::Post,
        url: format!("{BASE}/v2/openapi/upload"),
        headers: Vec::new(),
        body: Some(body),
    }
    .header(
        "content-type",
        format!("multipart/form-data; boundary={UPLOAD_BOUNDARY}"),
    )
    .secret_header("authorization", format!("Bearer {key}"))
}

/// Submit with an uploaded image token.
pub fn build_submit_token(model: &str, key: &str, token: &str) -> HttpRequest {
    let mut body = json!({
        "type": "image_to_model",
        "file": { "type": "png", "file_token": token },
    });
    if model != DEFAULT_MODEL {
        body["model_version"] = Value::String(model.to_string());
    }
    HttpRequest::post_json(format!("{BASE}/v2/openapi/task"), &body)
        .secret_header("authorization", format!("Bearer {key}"))
}

pub fn build_submit(model: &str, key: &str, request: &ModelRequest) -> HttpRequest {
    let mut body = match &request.image_url {
        Some(url) if !url.trim().is_empty() => json!({
            "type": "image_to_model",
            "file": { "type": image_type(url), "url": url },
        }),
        _ => json!({
            "type": "text_to_model",
            "prompt": request.prompt.as_deref().unwrap_or(""),
        }),
    };
    if model != DEFAULT_MODEL {
        body["model_version"] = Value::String(model.to_string());
    }
    HttpRequest::post_json(format!("{BASE}/v2/openapi/task"), &body)
        .secret_header("authorization", format!("Bearer {key}"))
}

pub fn build_status(key: &str, task_id: &str) -> HttpRequest {
    HttpRequest::get(format!("{BASE}/v2/openapi/task/{task_id}"))
        .secret_header("authorization", format!("Bearer {key}"))
}

/// A job on an earlier job's model: `animate_prerigcheck` or `animate_rig`.
pub fn build_follow_up(key: &str, kind: &str, model_task_id: &str) -> HttpRequest {
    let mut body = json!({ "type": kind, "original_model_task_id": model_task_id });
    if kind == "animate_rig" {
        body["out_format"] = json!("glb");
        body["spec"] = json!("mixamo");
    }
    HttpRequest::post_json(format!("{BASE}/v2/openapi/task"), &body)
        .secret_header("authorization", format!("Bearer {key}"))
}

/// `data.output` when the job succeeded, `None` while it runs, an error when it failed.
/// The returned value borrows from `v`: the caller keeps the parsed answer alive.
pub fn parse_output(v: &Value) -> Result<Option<&Value>, Errors> {
    let status = net::str_at(v, "/data/status", "tripo")?;
    match status {
        "success" => v
            .pointer("/data/output")
            .map(Some)
            .ok_or_else(|| net::bad_response("tripo", "finished job has no output")),
        "queued" | "running" => Ok(None),
        other => Err(net::job_failed("tripo", other, None)),
    }
}

/// The model URL of a finished model or rig job.
fn model_url(output: &Value) -> Result<String, Errors> {
    ["pbr_model", "model"]
        .iter()
        .find_map(|k| output.get(*k).and_then(Value::as_str))
        .map(str::to_string)
        .ok_or_else(|| net::bad_response("tripo", "finished job has no model URL"))
}

/// `Some(url)` when the job succeeded, `None` while it runs, an error when it failed.
pub fn parse_status(v: &Value) -> Result<Option<String>, Errors> {
    parse_output(v)?.map(model_url).transpose()
}

/// `Ok(())` when the pre-rig check says the model can be rigged.
pub fn parse_riggable(output: &Value) -> Result<(), Errors> {
    match output.get("riggable").and_then(Value::as_bool) {
        Some(true) => Ok(()),
        Some(false) => Err(Diagnostic::error(
            crate::codes::JOB_FAILED,
            "tripo: the pre-rig check says this model cannot be rigged",
        )
        .fix("ask for one standing figure with its arms and legs apart, or drop `model.rig`")
        .into()),
        None => Err(net::bad_response(
            "tripo",
            "pre-rig check answer has no `riggable`",
        )),
    }
}

/// Polls task `task_id` and hands its finished output to `done`. `done` reads from the
/// parsed answer while it is alive, so nothing is copied out of it but what it returns.
fn wait_for<T>(
    ctx: &Ctx,
    key: &str,
    step: &str,
    task_id: &str,
    mut done: impl FnMut(&Value) -> Result<T, Errors>,
) -> Result<T, Errors> {
    net::poll(ctx.max_polls, ctx.wait, "tripo", || {
        let v = net::status(ctx, &build_status(key, task_id), "tripo")?;
        if matches!(
            v.pointer("/data/status").and_then(Value::as_str),
            Some("failed" | "cancelled" | "banned" | "expired")
        ) {
            ctx.call.failed(step); // the service gives the credits back
        }
        parse_output(&v)?.map(&mut done).transpose()
    })
}

/// The steps of a call. The check costs nothing.
const MODEL: &str = "model";
const CHECK: &str = "check";
const RIG: &str = "rig";

/// The task id of `step`: of the job an earlier try started, or of a new one.
fn job(
    ctx: &Ctx,
    step: &str,
    usd: f64,
    request: impl FnOnce() -> Result<HttpRequest, Errors>,
) -> Result<String, Errors> {
    if let Some(id) = ctx.call.job(step) {
        return Ok(id);
    }
    let resp = net::submit(ctx, &request()?, "tripo", step, usd)?;
    let id = net::str_at(&net::json(&resp, "tripo")?, "/data/task_id", "tripo")?.to_string();
    ctx.call.started(step, &id, usd)?;
    Ok(id)
}

/// The first job's request; a local reference image is uploaded for it.
fn model_request(ctx: &Ctx, key: &str, m: &ModelRequest) -> Result<HttpRequest, Errors> {
    let Some(png) = &m.image_png else {
        return Ok(build_submit(ctx.model, key, m));
    };
    if png
        .windows(UPLOAD_BOUNDARY.len())
        .any(|w| w == UPLOAD_BOUNDARY.as_bytes())
    {
        return Err(net::bad_response(
            "tripo",
            "the reference image contains the upload boundary; re-encode it",
        ));
    }
    let up = net::send(ctx.transport, &build_upload(key, png), "tripo")?;
    let v = net::json(&up, "tripo")?;
    let token = net::str_at(&v, "/data/image_token", "tripo")?;
    Ok(build_submit_token(ctx.model, key, token))
}

impl Provider for Tripo {
    fn info(&self) -> &'static ProviderInfo {
        &INFO
    }

    fn estimate_usd(&self, _: &str, request: &Request) -> f64 {
        match request {
            Request::Model(m) if m.rig => PRICE_PER_MODEL + PRICE_PER_RIG,
            Request::Model(_) => PRICE_PER_MODEL,
            _ => 0.0,
        }
    }

    fn run(&self, ctx: &Ctx, request: &Request) -> Result<Generated, Errors> {
        let Request::Model(m) = request else {
            return Err(crate::wrong_kind("tripo"));
        };
        let key = crate::key_of(ctx, "tripo")?;
        let task_id = job(ctx, MODEL, PRICE_PER_MODEL, || model_request(ctx, key, m))?;
        let mut url = wait_for(ctx, key, MODEL, &task_id, model_url)?;
        let mut cost = PRICE_PER_MODEL;
        if m.rig {
            // The check is free and says why a model cannot be rigged; a rig job on such a
            // model would fail with no reason, or bill for a broken skeleton.
            let check = job(ctx, CHECK, 0.0, || {
                Ok(build_follow_up(key, "animate_prerigcheck", &task_id))
            })?;
            wait_for(ctx, key, CHECK, &check, parse_riggable)?;
            let rig = job(ctx, RIG, PRICE_PER_RIG, || {
                Ok(build_follow_up(key, "animate_rig", &task_id))
            })?;
            url = wait_for(ctx, key, RIG, &rig, model_url)?;
            cost += PRICE_PER_RIG;
        }
        let glb = net::download(ctx, url, "tripo")?;
        net::check_glb(&glb, "tripo")?;
        Ok(Generated {
            output: Output::Model(glb),
            cost_usd: cost,
            usage: None,
        })
    }
}
