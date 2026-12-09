//! The MCP server driven by the SDK's own client over an in-memory pipe (decision 0668):
//! resources, prompts, progress and cancel of a long run, and the tool-list notice.

use engine_agent::mcp::{McpServer, SCENE_SCHEMA_URI, SKILL_URI};
use engine_agent::{Agent, Engine, op};
use engine_core::Errors;
use rmcp::model::{
    CallToolRequestParams, ClientRequest, GetPromptRequestParams, ProgressNotificationParam,
    ReadResourceRequestParams, Request, ResourceContents,
};
use rmcp::service::{NotificationContext, PeerRequestOptions, RunningService};
use rmcp::{ClientHandler, RoleClient, ServiceExt};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Notify, mpsc};

/// Bytes of `resources/list` and `prompts/list`. Measured 2026-12-06: resources 10,121 (the game
/// skills with their descriptions, their pages, the schema), prompts 1,453. Like the tool listing
/// limits (decision 0657), raising one needs a decision record. Resources went to 12,500 with
/// the crowd skill page (decision 0492): 12,081 with it on top of the pages added since, and
/// stays there with the multiplayer skill's page `desync.md` (decision 0575) and the skill page
/// `sproutyard-find-slowdown/profiles.md` (decision 0634): 12,353 with both on main 6ebab32.
const RESOURCES_LIMIT: usize = 12_500;
const PROMPTS_LIMIT: usize = 2_000;
/// Longest prompt text: one skill section and its checks (longest measured: 1,971).
const PROMPT_TEXT_LIMIT: usize = 3_000;

struct Client {
    progress: mpsc::UnboundedSender<ProgressNotificationParam>,
    tools_changed: Arc<Notify>,
}

impl ClientHandler for Client {
    async fn on_progress(&self, params: ProgressNotificationParam, _: NotificationContext<RoleClient>) {
        let _ = self.progress.send(params);
    }

    async fn on_tool_list_changed(&self, _: NotificationContext<RoleClient>) {
        self.tools_changed.notify_one();
    }
}

struct Connected {
    client: RunningService<RoleClient, Client>,
    progress: mpsc::UnboundedReceiver<ProgressNotificationParam>,
    tools_changed: Arc<Notify>,
}

fn repo_root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

async fn connect(server: McpServer) -> Connected {
    let (server_io, client_io) = tokio::io::duplex(1 << 16);
    tokio::spawn(async move {
        if let Ok(running) = server.serve(server_io).await {
            let _ = running.waiting().await;
        }
    });
    let (tx, progress) = mpsc::unbounded_channel();
    let tools_changed = Arc::new(Notify::new());
    let client = Client {
        progress: tx,
        tools_changed: Arc::clone(&tools_changed),
    }
    .serve(client_io)
    .await
    .unwrap();
    Connected {
        client,
        progress,
        tools_changed,
    }
}

fn text_of(contents: &[ResourceContents]) -> String {
    match &contents[0] {
        ResourceContents::TextResourceContents { text, .. } => text.clone(),
        other => panic!("not text: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_sdk_client_reads_a_resource_and_runs_a_prompt() {
    let server = McpServer::new(Agent::new(repo_root(), true));
    let c = connect(server).await;

    let resources = c.client.list_resources(None).await.unwrap();
    let bytes = serde_json::to_string(&resources).unwrap().len();
    assert!(
        bytes <= RESOURCES_LIMIT,
        "resources/list is {bytes} bytes, limit {RESOURCES_LIMIT}"
    );
    let uris: Vec<&str> = resources.resources.iter().map(|r| r.uri.as_str()).collect();
    let skill = format!("{SKILL_URI}sproutyard-build-scene");
    let page = format!("{SKILL_URI}sproutyard-build-scene/prefabs.md");
    for want in [skill.as_str(), page.as_str(), SCENE_SCHEMA_URI] {
        assert!(uris.contains(&want), "{want} listed: {uris:?}");
    }
    assert!(
        !uris.iter().any(|u| u.contains("engine-add-operation")),
        "engine skills are readable, not listed"
    );

    let read = c
        .client
        .read_resource(ReadResourceRequestParams::new(skill.clone()))
        .await
        .unwrap();
    let text = text_of(&read.contents);
    assert!(text.starts_with("---") && text.contains("## Loop"), "{text}");
    let read = c
        .client
        .read_resource(ReadResourceRequestParams::new(format!(
            "{SCENE_SCHEMA_URI}/Transform"
        )))
        .await
        .unwrap();
    let def: Value = serde_json::from_str(&text_of(&read.contents)).unwrap();
    assert!(def["properties"]["translation"].is_object(), "{def}");
    let missing = c
        .client
        .read_resource(ReadResourceRequestParams::new(format!(
            "{SKILL_URI}no-such-skill"
        )))
        .await;
    assert!(missing.is_err(), "an unknown resource is an error");

    let prompts = c.client.list_prompts(None).await.unwrap();
    let bytes = serde_json::to_string(&prompts).unwrap().len();
    assert!(
        bytes <= PROMPTS_LIMIT,
        "prompts/list is {bytes} bytes, limit {PROMPTS_LIMIT}"
    );
    assert!(prompts.prompts.len() >= 5, "{prompts:?}");
    for p in &prompts.prompts {
        let got = c
            .client
            .get_prompt(GetPromptRequestParams::new(p.name.clone()))
            .await
            .unwrap();
        let text = serde_json::to_value(&got.messages[0].content).unwrap()["text"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        // Every prompt has its section: a renamed heading in a skill fails here.
        let body_lines = text.lines().filter(|l| !l.trim().is_empty()).count();
        assert!(body_lines >= 4, "{}: {text}", p.name);
        assert!(
            text.len() <= PROMPT_TEXT_LIMIT,
            "{}: {} bytes",
            p.name,
            text.len()
        );
    }
    let mut args = serde_json::Map::new();
    args.insert("task".into(), json!("add a red cube"));
    let got = c
        .client
        .get_prompt(GetPromptRequestParams::new("build_scene").with_arguments(args))
        .await
        .unwrap();
    let text = serde_json::to_string(&got.messages).unwrap();
    assert!(
        text.contains("Task: add a red cube") && text.contains("## Loop"),
        "{text}"
    );
    c.client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_sdk_client_sees_progress_and_cancels_a_long_run() {
    let server = McpServer::new(Agent::new(repo_root(), true));
    let mut c = connect(server).await;

    // A short run reports progress against its tick count and finishes.
    let call = |ticks: u64| {
        let args = json!({ "scene": "examples/drift.scene.json", "ticks": ticks, "warmup": 0 });
        ClientRequest::CallToolRequest(Request::new(
            CallToolRequestParams::new("perf_sim")
                .with_arguments(args.as_object().cloned().unwrap_or_default()),
        ))
    };
    let handle = c
        .client
        .send_cancellable_request(call(2_000), PeerRequestOptions::no_options())
        .await
        .unwrap();
    let done = handle.await_response().await.unwrap();
    assert!(
        !serde_json::to_string(&done).unwrap().contains("isError\":true"),
        "{done:?}"
    );
    let mut seen = Vec::new();
    while let Ok(p) = c.progress.try_recv() {
        seen.push(p);
    }
    assert!(seen.len() >= 50, "about one report per percent: {}", seen.len());
    assert!(seen.iter().all(|p| p.total == Some(2_000.0)), "{seen:?}");

    // A long run: cancel after its first report; the server stops it and serves the next call.
    let handle = c
        .client
        .send_cancellable_request(call(3_000_000), PeerRequestOptions::no_options())
        .await
        .unwrap();
    let first = tokio::time::timeout(Duration::from_secs(120), c.progress.recv())
        .await
        .expect("a progress report within two minutes")
        .unwrap();
    assert_eq!(first.total, Some(3_000_000.0));
    handle.cancel(Some("test".into())).await.unwrap();
    let stats = tokio::time::timeout(
        Duration::from_secs(60),
        c.client.call_tool(CallToolRequestParams::new("ops_stats")),
    )
    .await
    .expect("the cancelled run let go of the server within a minute")
    .unwrap();
    let stats = stats.structured_content.unwrap();
    let row = stats["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["op"] == "perf_sim" && r["errors"].get("agent.cancelled").is_some())
        .cloned();
    assert!(row.is_some(), "perf_sim ended as cancelled: {stats}");
    c.client.cancel().await.unwrap();
}

#[derive(Deserialize, JsonSchema)]
struct Nothing {}

#[derive(Serialize, JsonSchema)]
struct Hello {
    hello: bool,
}

fn hello(_: &mut Agent, _: Nothing) -> Result<Hello, Errors> {
    Ok(Hello { hello: true })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_engine_notifies_the_client_and_lists_its_operations() {
    let server = McpServer::new(Agent::new(repo_root(), true));
    let host = server.clone();
    let c = connect(server).await;
    let before = c.client.list_tools(None).await.unwrap();
    assert!(!before.tools.iter().any(|t| t.name == "mygame_hello"));

    let engine: Engine = Engine::builder()
        .op(op("mygame_hello", "Says hello.", false, hello))
        .build()
        .unwrap();
    let waiting = c.tools_changed.notified();
    host.set_engine(engine).unwrap();
    tokio::time::timeout(Duration::from_secs(10), waiting)
        .await
        .expect("notifications/tools/list_changed");
    let after = c.client.list_tools(None).await.unwrap();
    assert!(
        after.tools.iter().any(|t| t.name == "mygame_hello"),
        "the cached list was refreshed"
    );
    let called = c
        .client
        .call_tool(CallToolRequestParams::new("mygame_hello"))
        .await
        .unwrap();
    assert_eq!(called.structured_content.unwrap()["hello"], true);
    c.client.cancel().await.unwrap();
}
