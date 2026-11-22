//! The Altair 8800 through the MCP tools, as a model would operate it:
//! key in the bootloader, set the sense switches, run, load the tape, talk
//! to BASIC. Skipped when the tape is not in `media/altair/`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use drl_mcp::Workspace;
use flymcprust::spec::{CallToolResult, ContentBlock};
use flymcprust::testing::TestClient;
use serde_json::{Value, json};

fn media_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../media")
}

fn structured(r: &CallToolResult) -> &Value {
    r.structured_content
        .as_ref()
        .unwrap_or_else(|| panic!("structured content: {r:?}"))
}

fn text(r: &CallToolResult) -> &str {
    match r.content.first() {
        Some(ContentBlock::TextContent(t)) => &t.text,
        other => panic!("expected text, got {other:?}"),
    }
}

async fn call(c: &TestClient, tool: &str, args: Value) -> CallToolResult {
    let r = c.call_tool(tool, args).await.unwrap();
    assert_ne!(r.is_error, Some(true), "{tool}: {r:?}");
    r
}

fn client(tag: &str) -> Option<TestClient> {
    let tape = media_dir().join("altair/8K BASIC Ver 3-2.tap");
    let loader = media_dir().join("altair/LDR8K32.HEX");
    if !tape.is_file() || !loader.is_file() {
        eprintln!("note: Altair media not found; test skipped");
        return None;
    }
    let dir = std::env::temp_dir().join(format!("drl-mcp-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    drl_format::project::create(&dir, "Lab").unwrap();
    let m = dir.join("Lab/media");
    std::fs::create_dir_all(&m).unwrap();
    std::fs::copy(tape, m.join("8K BASIC Ver 3-2.tap")).unwrap();
    std::fs::copy(loader, m.join("LDR8K32.HEX")).unwrap();
    Some(TestClient::new(
        drl_mcp::server(Workspace::new(dir, Some("Lab"))).unwrap(),
    ))
}

#[tokio::test]
async fn basic_through_the_tools() {
    let Some(c) = client("altair") else { return };
    let r = call(&c, "altair_start", json!({})).await;
    let id = structured(&r)["session"].as_str().unwrap().to_string();
    call(&c, "altair_key_in", json!({ "session": id, "hex_file": "LDR8K32.HEX" })).await;
    let r = call(
        &c,
        "disassemble",
        json!({ "session": id, "address": "0000", "count": 3 }),
    )
    .await;
    assert!(text(&r).contains("MVI A,03h"), "{}", text(&r));
    let r = call(
        &c,
        "altair_panel",
        json!({ "session": id, "switches": "0C00", "press": ["RUN"] }),
    )
    .await;
    assert_eq!(structured(&r)["running"], true);
    call(
        &c,
        "altair_load_tape",
        json!({ "session": id, "file": "8K BASIC Ver 3-2.tap" }),
    )
    .await;
    let r = call(
        &c,
        "altair_run",
        json!({ "session": id, "seconds": 60, "until": "MEMORY SIZE?" }),
    )
    .await;
    assert_eq!(structured(&r)["stopped_by"], "until", "{r:?}");
    call(
        &c,
        "altair_run",
        json!({ "session": id, "input": "\n", "until": "WIDTH?" }),
    )
    .await;
    call(
        &c,
        "altair_run",
        json!({ "session": id, "input": "\n", "until": "ATN?" }),
    )
    .await;
    let r = call(
        &c,
        "altair_run",
        json!({ "session": id, "input": "Y\n", "until": "OK" }),
    )
    .await;
    let out = structured(&r)["output"].as_str().unwrap().to_string();
    assert!(out.contains("BASIC VERSION 3.2"), "{out}");
    let r = call(
        &c,
        "altair_run",
        json!({ "session": id, "input": "PRINT 355/113\n", "until": "OK" }),
    )
    .await;
    let out = structured(&r)["output"].as_str().unwrap();
    assert!(out.contains("3.14159"), "{out}");
    let r = call(&c, "altair_panel", json!({ "session": id, "press": ["STOP"] })).await;
    assert_eq!(structured(&r)["running"], false);
    let r = call(
        &c,
        "read_memory",
        json!({ "session": id, "address": "0000", "length": 32 }),
    )
    .await;
    assert!(text(&r).starts_with("0000  "));
    call(&c, "machine_stop", json!({ "session": id })).await;
    let r = c.call_tool("machine_state", json!({ "session": id })).await.unwrap();
    assert_eq!(r.is_error, Some(true));
}

#[tokio::test]
async fn media_names_cannot_be_paths() {
    let Some(c) = client("altair-paths") else { return };
    let r = call(&c, "altair_start", json!({})).await;
    let id = structured(&r)["session"].as_str().unwrap().to_string();
    for bad in ["../x.tap", "a/b", r"..\secret"] {
        let r = c
            .call_tool("altair_load_tape", json!({ "session": id, "file": bad }))
            .await
            .unwrap();
        assert_eq!(r.is_error, Some(true), "{bad}");
    }
}
