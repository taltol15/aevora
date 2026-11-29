//! Aevora AI in the kernel: ask in plain words, and the model answers or
//! acts through a few kernel tools.
//!
//! Requests go to the Aevora Cloud this machine is linked to (the Aevora AI
//! relay, `/api/ai/aevora/v1/messages`, the shape of Anthropic's Messages
//! API). The relay holds the provider key and the person's allowance; the
//! kernel only ever has its own session. The model can do exactly what the
//! tools below allow: open one of the kernel's programs, list, read and write
//! files (never the kernel's private ones), and read system status. There is
//! no tool for running arbitrary commands.
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

use serde_json::{json, Value};
use spin::Mutex;

use crate::{arch, cloud, fs, memory, net, sched};

/// The relay picks the real model for this tier.
const MODEL: &str = "aevora-smart";
const MAX_STEPS: usize = 8;
const MAX_TOKENS: u32 = 4096;
/// Earlier questions and answers kept for follow-ups.
const HISTORY: usize = 6;

const SYSTEM: &str = "You are Aevora AI, built into the Aevora Kernel: a small operating system kernel \
written in Rust, with a terminal, windows, a file system with folders, and live sync with the person's \
Aevora account. You can act through your tools: open programs, list, read and write files, and check \
the system's status. When the person asks for something you can do with a tool, do it rather than \
explaining how. Answer in plain text without Markdown, in at most a few short sentences: it's shown in \
a small terminal window. If a request needs something your tools can't do, say so briefly.";

#[derive(Debug)]
pub enum Error {
    NotLinked,
    Net(net::Error),
    /// The relay said no (allowance used, AI not set up, …).
    Service(String),
    BadAnswer,
    /// The model declined the request.
    Declined,
    TooManySteps,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::NotLinked => write!(f, "link this machine to your Aevora ID first (cloud link <code>) to use Aevora AI"),
            Error::Net(e) => write!(f, "can't reach Aevora AI: {e}"),
            Error::Service(msg) => write!(f, "{msg}"),
            Error::BadAnswer => write!(f, "Aevora AI's answer didn't make sense"),
            Error::Declined => write!(f, "Aevora AI declined that request"),
            Error::TooManySteps => write!(f, "that took too many steps; try a simpler request"),
        }
    }
}

pub struct Answer {
    pub text: String,
    /// What the kernel did on the model's behalf, in plain words.
    pub actions: Vec<String>,
}

/// Programs the model may open.
const PROGRAMS: &[&str] = &["edit", "clock", "sketch", "hello", "dice", "files"];

fn tools() -> Value {
    json!([
        {
            "name": "open_program",
            "description": "Open one of the kernel's programs in a window (or, for hello/dice/files, run it in the terminal). edit is a text editor, clock shows the time, sketch is for drawing.",
            "input_schema": {
                "type": "object",
                "properties": { "name": { "type": "string", "enum": PROGRAMS } },
                "required": ["name"],
                "additionalProperties": false
            }
        },
        {
            "name": "list_files",
            "description": "List the files and folders directly inside a folder on the disk. Use \"\" for the top folder.",
            "input_schema": {
                "type": "object",
                "properties": { "folder": { "type": "string" } },
                "required": ["folder"],
                "additionalProperties": false
            }
        },
        {
            "name": "read_file",
            "description": "Read a text file from the disk, by its path (for example notes/todo.txt).",
            "input_schema": {
                "type": "object",
                "properties": { "path": { "type": "string" } },
                "required": ["path"],
                "additionalProperties": false
            }
        },
        {
            "name": "write_file",
            "description": "Create or replace a text file on the disk (folders are made as needed). If the machine is linked, the file also syncs to the person's other devices.",
            "input_schema": {
                "type": "object",
                "properties": { "path": { "type": "string" }, "content": { "type": "string" } },
                "required": ["path", "content"],
                "additionalProperties": false
            }
        },
        {
            "name": "system_info",
            "description": "Read the system's status.",
            "input_schema": {
                "type": "object",
                "properties": { "topic": { "type": "string", "enum": ["date", "uptime", "memory", "processes", "network", "cloud", "disk"] } },
                "required": ["topic"],
                "additionalProperties": false
            }
        }
    ])
}

/// Run one tool. Returns (result text, is_error, action for the person).
fn run_tool(name: &str, input: &Value) -> (String, bool, Option<String>) {
    let s = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or("");
    let path_ok = |p: &str| -> Result<String, String> {
        let clean = fs::clean_path(p).ok_or_else(|| format!("{p:?} isn't a valid path"))?;
        if fs::is_private(&clean) {
            return Err("that file is private to the kernel".into());
        }
        Ok(clean)
    };
    match name {
        "open_program" => {
            let program = s("name");
            if !PROGRAMS.contains(&program) {
                return (format!("there's no program called {program:?}"), true, None);
            }
            match sched::spawn(program, sched::caps_for(program)) {
                Ok(pid) => (format!("{program} is open (process {pid})"), false, Some(format!("opened {program}"))),
                Err(e) => (format!("couldn't open {program}: {e}"), true, None),
            }
        }
        "list_files" => {
            let folder = s("folder").trim_matches('/');
            let folder = if folder.is_empty() {
                String::new()
            } else {
                match path_ok(folder) {
                    Ok(p) => p,
                    Err(e) => return (e, true, None),
                }
            };
            match fs::list_dir(&folder) {
                Ok(items) if items.is_empty() => ("(empty)".into(), false, None),
                Ok(items) => {
                    let lines: Vec<String> =
                        items.iter().map(|d| if d.is_dir { format!("{}/", d.name) } else { format!("{} ({} bytes)", d.name, d.size) }).collect();
                    (lines.join("\n"), false, None)
                }
                Err(e) => (format!("{e}"), true, None),
            }
        }
        "read_file" => match path_ok(s("path")) {
            Ok(p) => match fs::read(&p) {
                Ok(data) => match String::from_utf8(data) {
                    Ok(text) => (text.chars().take(12_000).collect(), false, None),
                    Err(_) => ("that file isn't text".into(), true, None),
                },
                Err(e) => (format!("{e}"), true, None),
            },
            Err(e) => (e, true, None),
        },
        "write_file" => match path_ok(s("path")) {
            Ok(p) => {
                let content = s("content");
                match fs::write(&p, content.as_bytes()) {
                    Ok(()) => (format!("saved {p} ({} bytes)", content.len()), false, Some(format!("saved {p}"))),
                    Err(e) => (format!("{e}"), true, None),
                }
            }
            Err(e) => (e, true, None),
        },
        "system_info" => {
            let text = match s("topic") {
                "date" => format!("{}", crate::rtc::now()),
                "uptime" => format!("up {} seconds", arch::uptime_ms() / 1000),
                "memory" => {
                    let m = memory::stats();
                    format!("heap {} of {} KiB used; {} of {} 4 KiB frames in use", m.heap_used / 1024, m.heap_size / 1024, m.frames_allocated, m.frames_total)
                }
                "processes" => {
                    let list: Vec<String> = sched::list().iter().map(|p| format!("{} {} ({})", p.pid, p.name, p.state.short())).collect();
                    if list.is_empty() { "no processes".into() } else { list.join("\n") }
                }
                "network" => match net::config() {
                    Some(c) => format!("address {} via gateway {}", net::format_ip(c.ip), net::format_ip(c.gateway)),
                    None => "no network".into(),
                },
                "cloud" => format!("linked: {}; live sync: {}", cloud::linked_server().unwrap_or_else(|| "no".into()), cloud::live_status()),
                "disk" => match fs::usage() {
                    Ok((free, total)) => format!("{free} KiB free of {total} KiB"),
                    Err(e) => format!("{e}"),
                },
                other => return (format!("unknown topic {other:?}"), true, None),
            };
            (text, false, None)
        }
        other => (format!("unknown tool {other:?}"), true, None),
    }
}

/// Earlier turns, as plain question/answer pairs.
static HISTORY_LOG: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

pub fn forget() {
    HISTORY_LOG.lock().clear();
}

async fn call(server: &str, token: &str, body: &Value) -> Result<Value, Error> {
    let auth = format!("Bearer {token}");
    let r = net::http_request(
        "POST",
        &format!("{server}/api/ai/aevora/v1/messages"),
        &[("Authorization", &auth), ("Content-Type", "application/json"), ("anthropic-version", "2023-06-01")],
        body.to_string().as_bytes(),
    )
    .await
    .map_err(Error::Net)?;
    let v: Value = serde_json::from_slice(&r.body).map_err(|_| Error::BadAnswer)?;
    if r.status != 200 {
        let msg = v.pointer("/error/message").and_then(Value::as_str).unwrap_or("Aevora AI isn't available right now").to_string();
        return Err(Error::Service(msg));
    }
    Ok(v)
}

/// Ask Aevora AI. It may use the tools above before it answers.
pub async fn ask(question: String) -> Result<Answer, Error> {
    let (server, token) = cloud::credentials().ok_or(Error::NotLinked)?;
    let mut messages: Vec<Value> = Vec::new();
    for (q, a) in HISTORY_LOG.lock().iter() {
        messages.push(json!({ "role": "user", "content": q }));
        messages.push(json!({ "role": "assistant", "content": a }));
    }
    messages.push(json!({ "role": "user", "content": question }));
    let mut actions = Vec::new();
    for _ in 0..MAX_STEPS {
        let body = json!({
            "model": MODEL,
            "max_tokens": MAX_TOKENS,
            "system": SYSTEM,
            "tools": tools(),
            "output_config": { "effort": "low" },
            "messages": messages,
        });
        let response = call(&server, &token, &body).await?;
        let content = response.get("content").and_then(Value::as_array).cloned().ok_or(Error::BadAnswer)?;
        let stop = response.get("stop_reason").and_then(Value::as_str).unwrap_or("");
        if stop == "refusal" {
            return Err(Error::Declined);
        }
        let text: Vec<&str> =
            content.iter().filter(|b| b.get("type").and_then(Value::as_str) == Some("text")).filter_map(|b| b.get("text").and_then(Value::as_str)).collect();
        let text = text.join("\n").trim().to_string();
        if stop != "tool_use" {
            let answer = if text.is_empty() && stop == "max_tokens" { "(the answer was cut off)".to_string() } else { text };
            let mut log = HISTORY_LOG.lock();
            log.push((question, if answer.is_empty() { "(done)".into() } else { answer.clone() }));
            let excess = log.len().saturating_sub(HISTORY / 2);
            log.drain(..excess);
            return Ok(Answer { text: answer, actions });
        }
        // Run every tool call, then send all the results back in one message.
        let mut results = Vec::new();
        for block in content.iter().filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_use")) {
            let id = block.get("id").and_then(Value::as_str).unwrap_or("");
            let name = block.get("name").and_then(Value::as_str).unwrap_or("");
            let empty = json!({});
            let (result, is_error, action) = run_tool(name, block.get("input").unwrap_or(&empty));
            if let Some(a) = action {
                actions.push(a);
            }
            results.push(json!({ "type": "tool_result", "tool_use_id": id, "content": result, "is_error": is_error }));
        }
        // The assistant's turn goes back unchanged (thinking blocks included).
        messages.push(json!({ "role": "assistant", "content": content }));
        messages.push(json!({ "role": "user", "content": results }));
    }
    Err(Error::TooManySteps)
}
