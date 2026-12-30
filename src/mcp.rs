//! A Model Context Protocol server, so AI assistants can search the notes.
//!
//! It speaks JSON-RPC 2.0 over stdin and stdout, one message per line, and
//! offers a single tool, `search`. Only the protocol lives here; the search
//! itself is passed in.

use std::io::{BufRead, Write};

use anyhow::Result;
use serde_json::{Value, json};

use crate::Mode;

/// Protocol versions this server can speak, newest first.
const VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "pds searches the user's own notes and documents, kept as files on this computer. \
Search them before writing a new note or document on a topic, and extend what is already there instead of \
writing a duplicate.";

const DEFAULT_LIMIT: u64 = 8;
const MAX_LIMIT: u64 = 50;

/// What a `search` call asks for.
#[derive(Debug, PartialEq)]
pub struct Search {
    pub query: String,
    pub mode: Mode,
    pub limit: usize,
}

/// Answer requests from `input` on `output` until `input` ends.
pub fn serve(input: impl BufRead, mut output: impl Write, mut search: impl FnMut(Search) -> Result<String>) -> Result<()> {
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(message) => handle(&message, &mut search),
            Err(e) => Some(error(Value::Null, -32700, &format!("not JSON: {e}"))),
        };
        if let Some(reply) = reply {
            writeln!(output, "{reply}")?;
            output.flush()?;
        }
    }
    Ok(())
}

/// The reply to one message, or none if it does not want one.
fn handle(message: &Value, search: &mut impl FnMut(Search) -> Result<String>) -> Option<Value> {
    // A message without an id is a notification, and one without a method is
    // a reply to something this server never asks.
    let id = message.get("id")?.clone();
    let method = message.get("method")?.as_str()?;
    let params = message.get("params").unwrap_or(&Value::Null);
    let result = match method {
        "initialize" => {
            let asked = params["protocolVersion"].as_str().unwrap_or_default();
            json!({
                "protocolVersion": VERSIONS.iter().find(|v| **v == asked).unwrap_or(&VERSIONS[0]),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "pds", "version": env!("CARGO_PKG_VERSION")},
                "instructions": INSTRUCTIONS,
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools": [tool()]}),
        "tools/call" => match request(params) {
            // A search that fails is a result the assistant can read and act
            // on, such as being told that no folders have been added yet.
            Ok(request) => match search(request) {
                Ok(text) => json!({"content": [{"type": "text", "text": text}], "isError": false}),
                Err(e) => json!({"content": [{"type": "text", "text": format!("{e:#}")}], "isError": true}),
            },
            Err(problem) => return Some(error(id, -32602, &problem)),
        },
        _ => return Some(error(id, -32601, &format!("unknown method '{method}'"))),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

fn error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn tool() -> Value {
    json!({
        "name": "search",
        "description": "Search the user's own notes and documents on this computer, by keyword and by meaning. \
Use it to find what they have already written on a topic: to answer a question from their notes, or before \
writing a new note, so that you extend the existing one instead of duplicating it. Returns the matching \
sections, each with its file path and line number.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Keywords or a question in plain words."
                },
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": MAX_LIMIT,
                    "description": format!("How many sections to return. The default is {DEFAULT_LIMIT}.")
                },
                "mode": {
                    "type": "string",
                    "enum": ["both", "keyword", "meaning"],
                    "description": "The default, both, is best for most searches. Use keyword for exact terms such as names and identifiers."
                }
            },
            "required": ["query"]
        }
    })
}

/// Read the arguments of a `tools/call`, or say what is wrong with them.
fn request(params: &Value) -> Result<Search, String> {
    match params["name"].as_str() {
        Some("search") => {}
        Some(other) => return Err(format!("unknown tool '{other}'")),
        None => return Err("no tool named".to_string()),
    }
    let arguments = &params["arguments"];
    let query = arguments["query"].as_str().unwrap_or_default().trim();
    if query.is_empty() {
        return Err("search needs a query".to_string());
    }
    let mode = match arguments["mode"].as_str() {
        None | Some("both") => Mode::Both,
        Some("keyword") => Mode::Keyword,
        Some("meaning") => Mode::Meaning,
        Some(other) => return Err(format!("unknown mode '{other}'; use both, keyword or meaning")),
    };
    let limit = arguments["limit"].as_u64().unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT) as usize;
    Ok(Search { query: query.to_string(), mode, limit })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Send `lines` to a server whose search echoes its request.
    fn replies(lines: &[&str]) -> Vec<Value> {
        let mut out = Vec::new();
        let search = |s: Search| match s.query.as_str() {
            "fail" => anyhow::bail!("no folders to search yet"),
            _ => Ok(format!("{} {:?} {}", s.query, s.mode, s.limit)),
        };
        serve(lines.join("\n").as_bytes(), &mut out, search).unwrap();
        String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    #[test]
    fn a_session_starts_lists_the_tool_and_searches() {
        let got = replies(&[
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{}}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            r#"{"jsonrpc":"2.0","id":"x","method":"tools/call","params":{"name":"search","arguments":{"query":" rotate keys ","mode":"keyword","limit":900}}}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"search","arguments":{"query":"plain"}}}"#,
        ]);
        assert_eq!(got.len(), 4, "the notification gets no reply");
        assert_eq!(got[0]["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(got[0]["result"]["serverInfo"]["name"], "pds");
        assert_eq!(got[1]["result"]["tools"][0]["name"], "search");
        assert_eq!(got[2]["id"], "x");
        assert_eq!(got[2]["result"]["content"][0]["text"], "rotate keys Keyword 50");
        assert_eq!(got[2]["result"]["isError"], false);
        assert_eq!(got[3]["result"]["content"][0]["text"], "plain Both 8");
    }

    #[test]
    fn an_unknown_protocol_version_gets_the_newest() {
        let got = replies(&[r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}"#]);
        assert_eq!(got[0]["result"]["protocolVersion"], VERSIONS[0]);
    }

    #[test]
    fn problems_come_back_as_errors_and_the_server_carries_on() {
        let got = replies(&[
            "not json",
            r#"{"jsonrpc":"2.0","id":1,"method":"resources/list"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"delete"}}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"search","arguments":{"query":""}}}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"search","arguments":{"query":"q","mode":"fuzzy"}}}"#,
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"search","arguments":{"query":"fail"}}}"#,
            r#"{"jsonrpc":"2.0","id":6,"method":"ping"}"#,
        ]);
        let codes: Vec<_> = got.iter().map(|r| r["error"]["code"].as_i64()).collect();
        assert_eq!(codes, [Some(-32700), Some(-32601), Some(-32602), Some(-32602), Some(-32602), None, None]);
        // A failed search is the tool's own result, not a protocol error.
        assert_eq!(got[5]["result"]["isError"], true);
        assert_eq!(got[5]["result"]["content"][0]["text"], "no folders to search yet");
        assert_eq!(got[6]["result"], json!({}));
    }
}
