//! The MCP server through FlyMCPRust's in-process test client.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use drl_mcp::Workspace;
use flymcprust::spec::{CallToolResult, ContentBlock};
use flymcprust::testing::TestClient;
use serde_json::{Value, json};

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("drl-mcp-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn client(tag: &str) -> (TestClient, PathBuf) {
    let dir = temp_dir(tag);
    (
        TestClient::new(drl_mcp::server(Workspace::new(dir.clone(), None)).unwrap()),
        dir,
    )
}

fn text(r: &CallToolResult) -> &str {
    match r.content.first() {
        Some(ContentBlock::TextContent(t)) => &t.text,
        other => panic!("expected text, got {other:?}"),
    }
}

fn structured(r: &CallToolResult) -> &Value {
    r.structured_content.as_ref().expect("structured content")
}

async fn call(c: &TestClient, tool: &str, args: Value) -> CallToolResult {
    c.call_tool(tool, args).await.unwrap()
}

const ADDER: &str = "chip HALF\n  in A, B\n  out S, C\n  S = XOR(A, B)\n  C = AND(A, B)\nend\n\
chip ADD4\n  in X:4, Y:4\n  out S:5\n  h = HALF(X[0], Y[0])\n  S = {0:1, X[3:1], h.S}\nend\n";

#[tokio::test]
async fn advertises_tools_and_resources() {
    let (c, _) = client("list");
    let mut names: Vec<String> = c
        .list_tools()
        .await
        .unwrap()
        .tools
        .into_iter()
        .map(|t| t.name)
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "altair_key_in",
            "altair_load_tape",
            "altair_panel",
            "altair_run",
            "altair_start",
            "capture_waveform",
            "check_circuit",
            "compare_reference",
            "create_project",
            "delete_chip",
            "disassemble",
            "get_chip",
            "list_chips",
            "list_projects",
            "machine_state",
            "machine_stop",
            "read_memory",
            "save_circuit",
            "test_circuit",
            "truth_table",
            "verify_circuit"
        ]
    );
    let uris: Vec<String> = c
        .list_resources()
        .await
        .unwrap()
        .resources
        .into_iter()
        .map(|r| r.uri)
        .collect();
    assert!(uris.iter().any(|u| u == "drl://docs/format"), "{uris:?}");
}

#[tokio::test]
async fn check_table_verify_and_errors() {
    let (c, _) = client("check");
    let r = call(&c, "check_circuit", json!({ "source": ADDER })).await;
    assert_eq!(structured(&r)["ok"], true, "{r:?}");
    let r = call(&c, "truth_table", json!({ "source": ADDER, "chip": "HALF" })).await;
    assert!(text(&r).contains("A B | S C"), "{}", text(&r));
    let r = call(
        &c,
        "verify_circuit",
        json!({ "source": ADDER, "chip": "HALF", "rule": "S + 2*C == A + B" }),
    )
    .await;
    let s = structured(&r);
    assert_eq!(
        (s["passed"].as_u64(), s["engine"].as_str()),
        (Some(4), Some("bit-parallel")),
        "{s}"
    );
    let r = call(
        &c,
        "verify_circuit",
        json!({ "source": ADDER, "chip": "ADD4", "rule": "S == X + Y" }),
    )
    .await;
    assert!(structured(&r)["failed"].as_u64().unwrap() > 0);
    let r = call(
        &c,
        "check_circuit",
        json!({ "source": "chip X\n in A:8\n out Y\n Y = A\nend" }),
    )
    .await;
    let s = structured(&r);
    assert_eq!(s["ok"], false);
    assert!(
        s["errors"][0]["message"].as_str().unwrap().contains("width mismatch"),
        "{s}"
    );
}

#[tokio::test]
async fn sequential_test_with_clock_and_x() {
    let (c, _) = client("seq");
    let src = "chip CNT\n in RESET, CLK\n out Q:4\n q = REG(ADD(q), 1, RESET, CLK)\n Q = q\nend\n\
               chip ADD\n in X:4\n out Y:4\n Y = {XOR(X[3], AND(X[2], X[1], X[0])), XOR(X[2], AND(X[1], X[0])), XOR(X[1], X[0]), NOT(X[0])}\nend\n";
    let r = call(
        &c,
        "test_circuit",
        json!({ "source": src, "chip": "CNT", "clock": "CLK", "cases": [
            { "expect": {} },
            { "inputs": { "RESET": 1 }, "expect": { "Q": 0 } },
            { "inputs": { "RESET": 0 }, "expect": { "Q": 1 } },
            { "repeat": 15, "expect": { "Q": 0 } }
        ]}),
    )
    .await;
    let s = structured(&r);
    assert_eq!(s["failed"], 0, "{s}");
    // Before the reset the register is unknown.
    let first = s["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["index"] == 0)
        .unwrap();
    assert_eq!(first["outputs"]["Q"], Value::Null);
}

#[tokio::test]
async fn projects_save_get_and_delete() {
    let (c, dir) = client("proj");
    let r = call(&c, "create_project", json!({ "name": "Lab" })).await;
    assert!(text(&r).contains("created"));
    let r = call(
        &c,
        "save_circuit",
        json!({ "source": ADDER, "project": "Lab", "file": "adder" }),
    )
    .await;
    assert_eq!(structured(&r)["file"], "Circuits/adder.drl", "{r:?}");
    assert!(dir.join("Lab/Circuits/adder.drl").is_file());
    let r = call(&c, "list_chips", json!({ "project": "Lab" })).await;
    assert!(
        structured(&r)["chips"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "ADD4")
    );
    let r = call(&c, "get_chip", json!({ "name": "half", "project": "Lab" })).await;
    assert!(text(&r).starts_with("chip HALF"), "{}", text(&r));
    // Uses a saved chip.
    let r = call(
        &c,
        "verify_circuit",
        json!({ "project": "Lab", "chip": "HALF", "rule": "C == A & B" }),
    )
    .await;
    assert_eq!(structured(&r)["failed"], 0);
    let r = c
        .call_tool("delete_chip", json!({ "name": "HALF", "project": "Lab" }))
        .await
        .unwrap();
    assert_eq!(r.is_error, Some(true), "HALF is used by ADD4");
    let r = call(&c, "delete_chip", json!({ "name": "ADD4", "project": "Lab" })).await;
    assert!(text(&r).contains("deleted"));
    let r = call(&c, "list_projects", json!({})).await;
    assert_eq!(structured(&r)["projects"], json!(["Lab"]));
}

#[tokio::test]
async fn names_from_the_model_cannot_be_paths() {
    let (c, _) = client("paths");
    for bad in ["../x", "a/b", r"C:\x", ".."] {
        let r = c.call_tool("list_chips", json!({ "project": bad })).await.unwrap();
        assert_eq!(r.is_error, Some(true), "{bad}");
        let r = c.call_tool("create_project", json!({ "name": bad })).await.unwrap();
        assert_eq!(r.is_error, Some(true), "{bad}");
    }
}

#[tokio::test]
async fn dbl_circuits_work_with_the_dbl_dialect() {
    let (c, _) = client("dbl");
    let gates = include_str!("../../../examples/dbl/gates.dbl");
    let r = call(
        &c,
        "verify_circuit",
        json!({ "source": gates, "chip": "XOR", "rule": "OUT == A ^ B", "dialect": "dbl" }),
    )
    .await;
    assert_eq!(structured(&r)["passed"], 4, "{r:?}");
}

#[tokio::test]
async fn logic_analyzer_captures_a_shift_register() {
    let (c, _) = client("wave");
    // Two flip-flops in a row; the second needs its input still for 95 ns
    // before the edge, but the first changes it 10 ns after each edge (90 ns before the next).
    let src = "chip SHIFT2
 in D
 out Q:2, CLK
 clk = CLOCK() with period=100ns
 a = DFF(D, clk) with delay=10ns
 b = DFF(a, clk) with delay=10ns, setup=95ns
 Q = {b, a}
 CLK = clk
end
";
    let r = call(
        &c,
        "capture_waveform",
        json!({ "source": src, "probes": ["CLK", "Q"], "time": "400ns", "trigger": "CLK", "pre": 2, "inputs": { "D": 1 } }),
    )
    .await;
    let s = structured(&r);
    assert_eq!(s["engine"], "event", "{s}");
    assert_eq!(s["triggered_ns"], 50.0, "{s}");
    let qs: Vec<(f64, &str)> = s["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["probe"] == "Q")
        .map(|c| (c["ns"].as_f64().unwrap(), c["value"].as_str().unwrap()))
        .collect();
    assert_eq!(qs, vec![(60.0, "x1"), (160.0, "0x3")], "{s}");
    assert_eq!(s["violation_count"], 1, "the second flip-flop's setup at 150 ns: {s}");
    assert_eq!(s["violations"][0]["margin_ns"], 90.0, "{s}");
}
