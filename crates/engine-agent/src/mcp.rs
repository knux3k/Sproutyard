//! MCP server over stdio, built on the official Rust SDK (`rmcp`). Every operation in the
//! agent's table becomes one tool; input and output schemas come from the same types.
//! Operation errors are returned as tool results with `isError: true` and the diagnostics as
//! structured content, so the calling model can read and fix them.

use crate::progress::{Progress, RunControl};
use crate::{Agent, Engine, skills};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, GetPromptRequestParams, GetPromptResponse,
    GetPromptResult, Implementation, InitializeResult, JsonObject, ListPromptsResult,
    ListResourceTemplatesResult, ListResourcesResult, ListToolsResult, PaginatedRequestParams,
    ProgressNotificationParam, Prompt, PromptArgument, PromptMessage, ReadResourceRequestParams,
    ReadResourceResponse, ReadResourceResult, Resource, ResourceContents, ResourceTemplate, Role,
    ServerCapabilities, SubscriptionFilter, Tool, ToolAnnotations,
};
use rmcp::service::{NotificationContext, RequestContext, SubscriptionContext};
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

const INSTRUCTIONS: &str = "Sproutyard game engine. Before working, read the project's PROTOCOL.md \
(the owner's rules) and AGENTS.md, and run handoff_status (work in progress, latest notes); end a \
session with handoff_note. Loop: project_validate, edit with entity_*/component_* (validated \
before writing), run with scene_run or session_start/session_step, observe with observe_*, check with \
test_run. For a task with a tested procedure (porting, assets, scripts, jobs, lighting, performance), \
skills_list names it and skills_get returns the steps (also resources `sproutyard://skills/<name>`, \
and prompts for the main loops). Errors come back as diagnostics with a code, a JSON pointer and a suggested fix. This server \
lists only the core operation groups (`sproutyard mcp --tools all` lists everything): find any other \
operation with ops_find and run it with ops_call.";

/// Operation groups in the `core` preset: the edit, run, observe and test loop.
pub const CORE_GROUPS: &[&str] = &[
    "project",
    "scene",
    "entity",
    "component",
    "resource",
    "session",
    "observe",
    "test",
    "batch",
    "skills",
    "handoff",
    "ops",
];

/// Which tools the server lists (decision 0061). Every listed tool costs the client's context
/// on every request, so a client that only edits and runs scenes can ask for less.
#[derive(Debug, Clone, Default)]
pub struct McpOptions {
    /// Groups (`scene`, `observe`, ...: an operation's name up to its first `_`), operation
    /// names, `core` (see [`CORE_GROUPS`]) or `all`. Empty means `core` (decision 0657); the
    /// rest stay callable through `ops_call`.
    pub tools: Vec<String>,
    /// Leave output schemas out of `tools/list`. Calls return the same results.
    pub lean: bool,
}

/// The group of an operation: its name up to the first `_` (`observe_tree` is in `observe`).
pub fn group_of(name: &str) -> &str {
    name.split('_').next().unwrap_or(name)
}

/// Resolves a `--tools` list to operation names, in table order. Unknown entries are an
/// error naming the groups that exist.
pub fn select_operations(agent: &Agent, spec: &[String]) -> Result<Vec<&'static str>, String> {
    let names: Vec<&'static str> = agent.operations().map(|o| o.name).collect();
    if spec.is_empty() || spec.iter().any(|s| s == "all") {
        return Ok(names);
    }
    let groups: BTreeSet<&str> = names.iter().map(|n| group_of(n)).collect();
    let mut wanted: BTreeSet<&str> = BTreeSet::new();
    for item in spec.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if item == "core" {
            wanted.extend(CORE_GROUPS.iter().copied());
        } else if groups.contains(item) || names.contains(&item) {
            wanted.insert(item);
        } else {
            return Err(format!(
                "unknown tool group or operation `{item}`; use all, core, an operation name or a group: {}",
                groups.into_iter().collect::<Vec<_>>().join(", ")
            ));
        }
    }
    Ok(names
        .into_iter()
        .filter(|n| wanted.contains(n) || wanted.contains(group_of(n)))
        .collect())
}

/// Resource URI of a skill (`sproutyard://skills/<name>`) and of one of its pages
/// (`.../<name>/<page>`).
pub const SKILL_URI: &str = "sproutyard://skills/";
/// Resource URI of the scene file schema (every component and resource).
pub const SCENE_SCHEMA_URI: &str = "sproutyard://schema/scene";
/// Resource URI prefix of one type of the scene schema (`.../scene/Transform`).
const SCENE_TYPE_URI: &str = "sproutyard://schema/scene/";

/// One prompt: the core loop of a main skill, as one section of its `SKILL.md`.
struct PromptDef {
    name: &'static str,
    skill: &'static str,
    /// Heading (without `## `) of the section that holds the loop.
    section: &'static str,
    description: &'static str,
}

/// The prompts (decision 0668). A test checks that every section exists, so renaming a
/// heading in a skill fails there rather than serving an empty prompt.
const PROMPTS: &[PromptDef] = &[
    PromptDef {
        name: "build_scene",
        skill: "sproutyard-build-scene",
        section: "Loop",
        description: "Build or change a scene through validated operations, then look at it.",
    },
    PromptDef {
        name: "write_script",
        skill: "sproutyard-write-script",
        section: "Loop",
        description: "Write or fix a deterministic TypeScript gameplay script.",
    },
    PromptDef {
        name: "test_game",
        skill: "sproutyard-test-game",
        section: "Scenario tests",
        description: "Test behaviour with a scenario file (seed, ticks, input, assertions).",
    },
    PromptDef {
        name: "find_slowdown",
        skill: "sproutyard-find-slowdown",
        section: "Split the frame",
        description: "Measure where a slow tick or frame goes, then fix the largest part.",
    },
    PromptDef {
        name: "make_game",
        skill: "sproutyard-make-game",
        section: "Steps",
        description: "Make a playable, tested game from an idea.",
    },
    PromptDef {
        name: "port_code",
        skill: "sproutyard-port-unity-unreal",
        section: "Steps",
        description: "Port Unity C# or Unreal C++ code with the scan, map and convert tools.",
    },
    PromptDef {
        name: "start_session",
        skill: "sproutyard-handoff",
        section: "Start of a session",
        description: "Pick up work in a game project: read the rules, the claims and the latest notes.",
    },
];

/// The section under `## heading` of a skill text, without the heading line; `None` when
/// the skill has no such heading.
fn section<'a>(text: &'a str, heading: &str) -> Option<&'a str> {
    let marker = format!("\n## {heading}\n");
    let at = text.find(&marker)? + marker.len();
    let rest = &text[at..];
    let end = rest.find("\n## ").unwrap_or(rest.len());
    Some(rest[..end].trim())
}

/// What `tools/list` shows, rebuilt when the engine changes.
struct Listing {
    tools: Arc<Vec<Tool>>,
    enabled: Arc<BTreeSet<&'static str>>,
}

/// The MCP handler: shares one [`Agent`] (and its live sessions) across calls.
///
/// Ownership: the agent sits behind `Arc<Mutex<..>>` because the SDK clones the handler per
/// request and an operation runs on a blocking thread; the mutex makes calls one at a time,
/// as the agent's sessions require. The tool listing has its own small mutex so `tools/list`
/// never waits for a long operation. `changed` is a watch channel (a counter plus a wake-up):
/// `set_engine` bumps it from any thread and every connected client's notifier wakes.
#[derive(Clone)]
pub struct McpServer {
    agent: Arc<Mutex<Agent>>,
    listing: Arc<Mutex<Listing>>,
    /// The `--tools` selection, kept to rebuild the listing for a new engine.
    spec: Arc<Vec<String>>,
    lean: bool,
    changed: Arc<watch::Sender<u64>>,
    /// The scene schema as JSON text, made on first read (it is large) and dropped when the
    /// engine changes.
    schema: Arc<Mutex<Option<Arc<Value>>>>,
}

fn object(v: Value) -> JsonObject {
    match v {
        Value::Object(m) => m,
        _ => JsonObject::new(),
    }
}

/// The tools of `agent` named in `enabled`; `lean` leaves out output schemas.
fn listing(agent: &Agent, enabled: BTreeSet<&'static str>, lean: bool) -> Listing {
    let read_only = agent.read_only();
    let tools = agent
        .operations()
        .filter(|o| !(read_only && o.mutating) && enabled.contains(o.name))
        .map(|o| {
            let tool = Tool::new(o.name, o.description, Arc::new(object(o.input_schema.clone())));
            let tool = if lean {
                tool
            } else {
                tool.with_raw_output_schema(Arc::new(object(o.output_schema.clone())))
            };
            tool.with_annotations(
                ToolAnnotations::new()
                    .read_only(!o.mutating)
                    .destructive(o.mutating),
            )
        })
        .collect();
    Listing {
        tools: Arc::new(tools),
        enabled: Arc::new(enabled),
    }
}

fn not_found(uri: &str) -> ErrorData {
    ErrorData::resource_not_found(
        format!("no resource `{uri}`; resources/list names them (skills, their pages, the scene schema)"),
        None,
    )
}

impl McpServer {
    /// Every operation as a tool, with output schemas.
    pub fn new(agent: Agent) -> Self {
        let all = agent.operations().map(|o| o.name).collect();
        Self::with_tools(agent, all, vec!["all".to_string()], false)
    }

    /// Only the tools `options` select. Errors name an unknown group or operation.
    pub fn with_options(agent: Agent, options: &McpOptions) -> Result<Self, String> {
        let spec = if options.tools.is_empty() {
            vec!["core".to_string()]
        } else {
            options.tools.clone()
        };
        let enabled = select_operations(&agent, &spec)?.into_iter().collect();
        Ok(Self::with_tools(agent, enabled, spec, options.lean))
    }

    fn with_tools(agent: Agent, enabled: BTreeSet<&'static str>, spec: Vec<String>, lean: bool) -> Self {
        let mut agent = agent;
        agent.record_stats();
        agent.serve_remote();
        let listing = listing(&agent, enabled, lean);
        let (changed, _) = watch::channel(0);
        Self {
            agent: Arc::new(Mutex::new(agent)),
            listing: Arc::new(Mutex::new(listing)),
            spec: Arc::new(spec),
            lean,
            changed: Arc::new(changed),
            schema: Arc::new(Mutex::new(None)),
        }
    }

    fn agent(&self) -> std::sync::MutexGuard<'_, Agent> {
        // A panic inside an operation is caught by `Agent::call`; a poisoned lock still
        // holds a usable agent.
        self.agent.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn current(&self) -> std::sync::MutexGuard<'_, Listing> {
        self.listing.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The listed tools (what `tools/list` returns). A shared handle, not a copy.
    pub fn tools(&self) -> Arc<Vec<Tool>> {
        Arc::clone(&self.current().tools)
    }

    /// Swaps in another engine (a game host that rebuilt its own modules and operations),
    /// rebuilds the tool listing with the same `--tools` selection, and tells every connected
    /// client that the tool list changed (decision 0668). Waits for a running call to end.
    /// When the selection names an operation the new engine lacks, the old engine stays and
    /// the error names it.
    pub fn set_engine(&self, engine: Engine) -> Result<(), String> {
        let mut agent = self.agent();
        let old = agent.engine().clone();
        agent.set_engine(engine);
        let enabled = match select_operations(&agent, &self.spec) {
            Ok(names) => names.into_iter().collect(),
            Err(e) => {
                agent.set_engine(old);
                return Err(e);
            }
        };
        let fresh = listing(&agent, enabled, self.lean);
        drop(agent);
        *self.current() = fresh;
        *self.schema.lock().unwrap_or_else(|p| p.into_inner()) = None;
        self.changed.send_modify(|n| *n += 1);
        Ok(())
    }

    /// Runs one tool call; shared by the MCP handler and tests. A tool left out by
    /// `--tools` is refused like an unknown operation.
    pub fn call(&self, name: &str, arguments: Value) -> CallToolResult {
        self.call_with(name, arguments, None)
    }

    /// [`McpServer::call`] with progress reports and a cancel flag for long operations.
    pub fn call_with(&self, name: &str, arguments: Value, run: Option<RunControl>) -> CallToolResult {
        let enabled = Arc::clone(&self.current().enabled);
        if !enabled.contains(name) {
            let diagnostics = engine_core::Errors::from(
                engine_core::Diagnostic::error(
                    crate::codes::NOT_ENABLED,
                    format!("`{name}` is not one of this server's tools"),
                )
                .fix("call it through ops_call (find it with ops_find), or restart the server with `sproutyard mcp --tools all`"),
            );
            return CallToolResult::structured_error(json!({ "ok": false, "diagnostics": diagnostics }));
        }
        let mut agent = self.agent();
        agent.set_run_control(run);
        let result = agent.call(name, arguments);
        agent.set_run_control(None);
        match result {
            Ok(v) => CallToolResult::structured(v),
            Err(e) => CallToolResult::structured_error(json!({ "ok": false, "diagnostics": e })),
        }
    }

    /// Every resource: the game skills compiled into this build, their pages, and the scene
    /// schema. Static apart from the schema entry, so no lock is taken.
    pub fn resources(&self) -> Vec<Resource> {
        let mut out = Vec::new();
        for s in skills::ALL
            .iter()
            .filter(|s| s.compiled_in() && s.audience() == "game")
        {
            out.push(
                Resource::new(format!("{SKILL_URI}{}", s.name), s.name)
                    .with_description(s.description())
                    .with_mime_type("text/markdown"),
            );
            for p in s.pages {
                out.push(
                    Resource::new(
                        format!("{SKILL_URI}{}/{}", s.name, p.name),
                        format!("{}/{}", s.name, p.name),
                    )
                    .with_mime_type("text/markdown"),
                );
            }
        }
        out.push(
            Resource::new(SCENE_SCHEMA_URI, "scene-schema")
                .with_description(
                    "JSON Schema of scene files, every component and resource (large: read one type \
                     with sproutyard://schema/scene/<Type>, or names with project_schema).",
                )
                .with_mime_type("application/schema+json"),
        );
        out
    }

    /// The text and MIME type of one resource. Engine skills are readable by URI too; they
    /// are not listed, as `skills_list` leaves them out by default.
    pub fn read_resource_text(&self, uri: &str) -> Result<(String, &'static str), ErrorData> {
        if let Some(rest) = uri.strip_prefix(SKILL_URI) {
            let (name, page) = match rest.split_once('/') {
                Some((n, p)) => (n, Some(p)),
                None => (rest, None),
            };
            let skill = skills::ALL
                .iter()
                .find(|s| s.name == name && s.compiled_in())
                .ok_or_else(|| not_found(uri))?;
            let text = match page {
                None => skill.text,
                Some(p) => {
                    skill
                        .pages
                        .iter()
                        .find(|x| x.name == p)
                        .ok_or_else(|| not_found(uri))?
                        .text
                }
            };
            return Ok((text.to_string(), "text/markdown"));
        }
        if uri == SCENE_SCHEMA_URI {
            return Ok((self.scene_schema().to_string(), "application/schema+json"));
        }
        if let Some(ty) = uri.strip_prefix(SCENE_TYPE_URI) {
            let doc = self.scene_schema();
            let def = doc["$defs"].get(ty).ok_or_else(|| not_found(uri))?;
            return Ok((def.to_string(), "application/schema+json"));
        }
        Err(not_found(uri))
    }

    /// The scene schema of the current engine, made once.
    fn scene_schema(&self) -> Arc<Value> {
        let mut cached = self.schema.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(doc) = cached.as_ref() {
            return Arc::clone(doc);
        }
        // The registry lives in the agent; this waits for a running call.
        let doc = Arc::new(engine_core::schema::schema(self.agent().registry()));
        *cached = Some(Arc::clone(&doc));
        doc
    }

    /// The prompts this build can serve (a prompt whose skill is left out is not listed).
    pub fn prompts(&self) -> Vec<Prompt> {
        PROMPTS
            .iter()
            .filter(|p| skills::ALL.iter().any(|s| s.name == p.skill && s.compiled_in()))
            .map(|p| {
                Prompt::new(
                    p.name,
                    Some(p.description),
                    Some(vec![
                        PromptArgument::new("task")
                            .with_description("What to do, in a sentence (optional).")
                            .with_required(false),
                    ]),
                )
            })
            .collect()
    }

    /// The text of one prompt: the task when given, the skill's loop, its checks, and where
    /// the whole skill is.
    pub fn prompt_text(&self, name: &str, task: Option<&str>) -> Result<String, ErrorData> {
        let unknown =
            || ErrorData::invalid_params(format!("no prompt `{name}`; prompts/list names them"), None);
        let def = PROMPTS.iter().find(|p| p.name == name).ok_or_else(unknown)?;
        let skill = skills::ALL
            .iter()
            .find(|s| s.name == def.skill && s.compiled_in())
            .ok_or_else(unknown)?;
        let body = skills::body(skill.text);
        let mut text = String::new();
        if let Some(task) = task.map(str::trim).filter(|t| !t.is_empty()) {
            text.push_str(&format!("Task: {task}\n\n"));
        }
        text.push_str(&format!(
            "Work through this loop from the skill `{}` (all of it: resource {SKILL_URI}{}, or skills_get).\n\n## {}\n\n{}\n",
            skill.name,
            skill.name,
            def.section,
            section(body, def.section).unwrap_or_default()
        ));
        if def.section != "Checks"
            && let Some(checks) = section(body, "Checks")
        {
            text.push_str(&format!("\n## Checks\n\n{checks}\n"));
        }
        Ok(text)
    }

    /// Runs a call on a blocking thread, forwarding its progress to the client when the
    /// request carried a progress token, and raising the cancel flag when the client cancels.
    async fn call_tool_async(
        &self,
        name: String,
        arguments: Value,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let token = context.meta.get_progress_token();
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Progress>();
        let run = RunControl::new(Arc::clone(&cancel), token.is_some().then_some(tx));
        let server = self.clone();
        // Operations block (GPU readback, file I/O); keep them off the async reactor.
        let mut job = tokio::task::spawn_blocking(move || server.call_with(&name, arguments, Some(run)));
        loop {
            tokio::select! {
                done = &mut job => {
                    return done.map_err(|e| ErrorData::internal_error(format!("operation panicked: {e}"), None));
                }
                Some(p) = rx.recv() => {
                    if let Some(token) = &token {
                        let mut note = ProgressNotificationParam::new(token.clone(), p.done as f64)
                            .with_message(p.message.into_owned());
                        if p.total > 0 {
                            note = note.with_total(p.total as f64);
                        }
                        // A client that stopped listening does not stop the work.
                        let _ = context.peer.notify_progress(note).await;
                    }
                }
                _ = context.ct.cancelled(), if !cancel.load(Ordering::Relaxed) => {
                    // The operation sees the flag at its next step and returns
                    // `agent.cancelled`; the SDK sends no answer to a cancelled request.
                    cancel.store(true, Ordering::Relaxed);
                }
            }
        }
    }
}

impl ServerHandler for McpServer {
    fn get_info(&self) -> InitializeResult {
        InitializeResult::new(
            ServerCapabilities::builder()
                .enable_prompts()
                .enable_resources()
                .enable_tools()
                .enable_tool_list_changed()
                .build(),
        )
        .with_server_info(Implementation::new(
            engine_core::brand::SLUG,
            env!("CARGO_PKG_VERSION"),
        ))
        .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(self.tools().as_ref().clone()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let name = request.name.to_string();
        let arguments = request.arguments.map(Value::Object).unwrap_or(Value::Null);
        Ok(self.call_tool_async(name, arguments, context).await?.into())
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        Ok(ListResourcesResult::with_all_items(self.resources()))
    }

    async fn list_resource_templates(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, ErrorData> {
        Ok(ListResourceTemplatesResult::with_all_items(vec![
            ResourceTemplate::new(format!("{SCENE_TYPE_URI}{{type}}"), "scene-schema-type")
                .with_description("One component or resource of the scene schema.")
                .with_mime_type("application/schema+json"),
        ]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        let server = self.clone();
        let uri = request.uri;
        // The schema needs the agent, which a long call may hold: wait off the reactor.
        tokio::task::spawn_blocking(move || {
            let (text, mime) = server.read_resource_text(&uri)?;
            Ok(ReadResourceResult::new(vec![ResourceContents::text(text, uri).with_mime_type(mime)]).into())
        })
        .await
        .map_err(|e| ErrorData::internal_error(format!("resource read panicked: {e}"), None))?
    }

    async fn list_prompts(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, ErrorData> {
        Ok(ListPromptsResult::with_all_items(self.prompts()))
    }

    async fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, ErrorData> {
        let task = request
            .arguments
            .as_ref()
            .and_then(|a| a.get("task"))
            .and_then(Value::as_str);
        let text = self.prompt_text(&request.name, task)?;
        Ok(GetPromptResult::new(vec![PromptMessage::new_text(Role::User, text)]).into())
    }

    /// Clients on the handshake protocol get `notifications/tools/list_changed` unscoped.
    async fn on_initialized(&self, context: NotificationContext<RoleServer>) {
        let mut rx = self.changed.subscribe();
        let peer = context.peer;
        tokio::spawn(async move {
            // Ends when the server is dropped (the sender closes) or the client is gone.
            while rx.changed().await.is_ok() {
                if peer.notify_tool_list_changed().await.is_err() {
                    break;
                }
            }
        });
    }

    /// Clients on protocol 2026-07-28 ask for the notice with `subscriptions/listen`.
    fn accepted_subscription_filter(&self, _requested: &SubscriptionFilter) -> Option<SubscriptionFilter> {
        Some(SubscriptionFilter::builder().tools_list_changed().build())
    }

    async fn listen(&self, context: SubscriptionContext) -> Result<(), ErrorData> {
        let mut rx = self.changed.subscribe();
        loop {
            tokio::select! {
                _ = context.cancelled() => return Ok(()),
                changed = rx.changed() => {
                    if changed.is_err() || context.sink().notify_tool_list_changed().await.is_err() {
                        return Ok(());
                    }
                }
            }
        }
    }
}

/// Serves MCP on stdin/stdout until the client disconnects.
pub fn serve_stdio(agent: Agent, options: &McpOptions) -> Result<(), String> {
    let server = McpServer::with_options(agent, options)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start async runtime: {e}"))?;
    runtime.block_on(async {
        let running = rmcp::serve_server(server, rmcp::transport::stdio())
            .await
            .map_err(|e| format!("MCP initialization failed: {e}"))?;
        running
            .waiting()
            .await
            .map_err(|e| format!("MCP server stopped with an error: {e}"))?;
        Ok(())
    })
}
