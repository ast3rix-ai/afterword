//! afterword-mcp (crate recap-mcp): MCP server over stdio (JSON-RPC 2.0, official Rust SDK `rmcp`).
//! Exposes the user's Afterword meetings to Claude Desktop, Claude Code and any MCP client.
//! Data dir: AFTERWORD_DATA_DIR (or RECAP_DATA_DIR), else the app's storageDir setting, else the app data dir.
//! Logs go to stderr only (stdout is the protocol channel).
mod store;

use rmcp::{
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::*,
    schemars, tool, tool_handler, tool_router, ErrorData as McpError, ServerHandler, ServiceExt,
};
use serde::Deserialize;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
struct ListArgs {
    #[schemars(description = "Maximum number of meetings to return, newest first (default: all)")]
    limit: Option<usize>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct IdArgs {
    #[schemars(description = "Meeting id from list_meetings or search_meetings")]
    id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct TranscriptArgs {
    #[schemars(description = "Meeting id from list_meetings or search_meetings")]
    id: String,
    #[schemars(description = "\"text\" (default): one line per turn, \"[mm:ss] Speaker: text\". \"json\": the raw transcript with segment timings and speaker map.")]
    format: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct SearchArgs {
    #[schemars(description = "Words to look for in notes and transcripts (case and accents are ignored)")]
    query: String,
    #[schemars(description = "Maximum number of meetings to return (default 10)")]
    limit: Option<usize>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct TranscribeArgs {
    #[schemars(description = "Absolute path to an audio or video file on this computer (m4a, mp3, wav, mp4, mov, webm, ogg, opus)")]
    path: String,
    #[schemars(description = "Optional spoken-language code such as \"sk\" or \"en\" (default: auto-detect)")]
    language: Option<String>,
    #[schemars(description = "Optional title hint for the meeting")]
    title: Option<String>,
}

#[derive(Clone)]
struct Afterword {
    data_dir: PathBuf,
    #[allow(dead_code)] // read by the tool_handler macro
    tool_router: ToolRouter<Self>,
}

fn ok(text: impl Into<String>) -> Result<CallToolResult, McpError> {
    Ok(CallToolResult::success(vec![ContentBlock::text(text.into())]))
}

fn fail(text: impl Into<String>) -> Result<CallToolResult, McpError> {
    Ok(CallToolResult::error(vec![ContentBlock::text(text.into())]))
}

fn pretty<T: serde::Serialize>(v: &T) -> String { serde_json::to_string_pretty(v).unwrap_or_default() }

#[tool_router]
impl Afterword {
    fn new(data_dir: PathBuf) -> Self { Self { data_dir, tool_router: Self::tool_router() } }

    #[tool(description = "List the user's Afterword meetings, newest first: id, title, date (ISO 8601), duration, status (recording, transcribing, diarizing, writing-notes, ready, error), language, whether notes exist and how many action items are still open.")]
    async fn list_meetings(&self, Parameters(a): Parameters<ListArgs>) -> Result<CallToolResult, McpError> {
        let rows = store::list(&self.data_dir, a.limit);
        if rows.is_empty() {
            return ok(format!("No meetings found in {}.", self.data_dir.display()));
        }
        ok(pretty(&rows))
    }

    #[tool(description = "Get a meeting's notes as Markdown: title, date, participants, summary, key points, decisions, action items (with owner and due date when stated, [x] when done) and open questions.")]
    async fn get_notes(&self, Parameters(a): Parameters<IdArgs>) -> Result<CallToolResult, McpError> {
        match store::notes_markdown(&self.data_dir, &a.id) { Ok(s) => ok(s), Err(e) => fail(e) }
    }

    #[tool(description = "Get a meeting's transcript with speaker names and timestamps.")]
    async fn get_transcript(&self, Parameters(a): Parameters<TranscriptArgs>) -> Result<CallToolResult, McpError> {
        let json = a.format.as_deref().is_some_and(|f| f.eq_ignore_ascii_case("json"));
        match store::transcript(&self.data_dir, &a.id, json) { Ok(s) => ok(s), Err(e) => fail(e) }
    }

    #[tool(description = "Full-text search across all meetings' notes and transcripts. Returns matching meetings (best first) with the matching lines; transcript matches carry their [mm:ss] timestamp.")]
    async fn search_meetings(&self, Parameters(a): Parameters<SearchArgs>) -> Result<CallToolResult, McpError> {
        if a.query.trim().is_empty() { return fail("query is empty"); }
        let hits = store::search(&self.data_dir, &a.query, a.limit.unwrap_or(10).max(1));
        if hits.is_empty() { return ok(format!("No meeting mentions {:?}.", a.query)); }
        ok(pretty(&hits))
    }

    #[tool(description = "Queue an audio or video file for transcription and notes in the Afterword app (the app must be running; it picks the request up within a few seconds). Returns the meeting id; poll list_meetings until its status is \"ready\", then call get_notes.")]
    async fn transcribe_file(&self, Parameters(a): Parameters<TranscribeArgs>) -> Result<CallToolResult, McpError> {
        let q = match store::enqueue(&self.data_dir, &a.path, a.language.as_deref(), a.title.as_deref()) {
            Ok(q) => q,
            Err(e) => return fail(e),
        };
        // The app's inbox watcher polls every 2 s; wait briefly for its answer.
        for _ in 0..32 {
            if let Some(ans) = store::answer(&self.data_dir, &q.request_id) {
                return match ans {
                    Ok(id) => ok(pretty(&serde_json::json!({"status": "accepted", "meetingId": id, "requestId": q.request_id,
                        "next": "Poll list_meetings until this meeting's status is \"ready\", then call get_notes."}))),
                    Err(e) => fail(format!("The Afterword app rejected the file: {e}")),
                };
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        ok(pretty(&serde_json::json!({"status": "queued", "requestId": q.request_id, "expectedMeetingId": q.expected_meeting_id,
            "requestFile": q.request_file,
            "note": "The Afterword app has not picked the request up yet (is it running?). It will process the file when it starts; the final meeting id is in <requestId>.accepted.json and appears in list_meetings."})))
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for Afterword {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("afterword", env!("CARGO_PKG_VERSION")))
            .with_instructions("Afterword holds the user's recorded meetings: transcripts with speaker names and timestamps, and notes (summary, decisions, action items with owners and due dates, open questions). Start with list_meetings or search_meetings, then get_notes or get_transcript. Quote timestamps like [12:34] when citing the transcript. transcribe_file only queues work for the Afterword app.")
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().any(|a| a == "--version" || a == "-V") {
        println!("afterword-mcp {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let dir = store::data_dir();
    eprintln!("afterword-mcp {}: data dir {}", env!("CARGO_PKG_VERSION"), dir.display());
    let service = Afterword::new(dir).serve(rmcp::transport::stdio()).await?;
    service.waiting().await?;
    Ok(())
}
