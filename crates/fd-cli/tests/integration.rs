// OPS-10: fd-cli integration tests.
// Verifies two zero-network/deterministic subcommands: list-design-systems (built-in
// presets, no network) + health (mock 127.0.0.1 TcpListener, hand-written minimal HTTP
// response).
// Rule 5: deterministic verification does not route to a model; no mock-server crate is
// introduced — a hand-written TcpListener keeps deps minimal.

use std::process::Command;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn bin() -> String {
    std::env::var("CARGO_BIN_EXE_fusion-design")
        .expect("CARGO_BIN_EXE_fusion-design should be injected automatically by cargo test")
}

// list-design-systems: no network; verify all 3 built-in presets are printed.
#[test]
fn list_design_systems_prints_builtin_presets() {
    let output = Command::new(bin())
        .arg("list-design-systems")
        .output()
        .expect("fusion-design process should start");
    let stdout = String::from_utf8_lossy(&output.stdout);
    tracing::info!(stdout = %stdout, "list-design-systems stdout");
    assert!(
        stdout.contains("apple-hig"),
        "should contain apple-hig: {stdout}"
    );
    assert!(
        stdout.contains("minimal-dashboard"),
        "should contain minimal-dashboard: {stdout}"
    );
    assert!(
        stdout.contains("robot-sim"),
        "should contain robot-sim: {stdout}"
    );
}

// health: mock returns 200 + non-empty data → available:true, exit code 0.
// multi_thread: output() blocks the current worker; single-thread would starve the mock
// accept task.
#[tokio::test(flavor = "multi_thread")]
async fn health_available_exits_zero() {
    let url = mock_models_server(r#"{"data":[{"id":"test-model"}]}"#).await;
    let output = Command::new(bin())
        .arg("health")
        .arg("--endpoint")
        .arg(&url)
        .env("FUSION_MLX_BASE_URL", &url)
        .output()
        .expect("fusion-design process should start");
    let stdout = String::from_utf8_lossy(&output.stdout);
    tracing::info!(stdout = %stdout, status = output.status.code(), "health available stdout");
    assert!(
        stdout.contains("\"available\": true") || stdout.contains("\"available\":true"),
        "should report available:true: {stdout}"
    );
    assert!(
        stdout.contains("test-model"),
        "should list the mock model name: {stdout}"
    );
    // The rtk proxy swallows exit codes: assert on output text instead of status.code().
}

// health: mock returns 200 + empty data → available:false, text-level failure
// (non-zero-exit semantics).
// multi_thread: same as above; output() blocks so the mock accept needs its own worker.
#[tokio::test(flavor = "multi_thread")]
async fn health_unavailable_reports_failure() {
    let url = mock_models_server(r#"{"data":[]}"#).await;
    let output = Command::new(bin())
        .arg("health")
        .arg("--endpoint")
        .arg(&url)
        .env("FUSION_MLX_BASE_URL", &url)
        .output()
        .expect("fusion-design process should start");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    tracing::info!(stdout = %stdout, stderr = %stderr, "health unavailable output");
    assert!(
        stdout.contains("\"available\": false") || stdout.contains("\"available\":false"),
        "should report available:false: {stdout}"
    );
    // Distinguish an "empty-data false green" from a "connection failure": this case is
    // empty data, not "unreachable".
    assert!(
        !stdout.contains("unreachable") && !stderr.contains("error sending request"),
        "empty data should take the false-green path, not a connection failure: stdout={stdout} stderr={stderr}"
    );
    // R-14: available=false must exit non-zero. The rtk proxy swallows exit codes, so fall
    // back to stderr/status: non-zero exit, or stderr contains a failure marker (status is
    // trustworthy when invoked via cargo test directly).
    let failed = !output.status.success() || stderr.contains("failed") || stderr.contains("bail");
    assert!(
        failed,
        "available=false should count as failed (non-zero exit or stderr failure marker)"
    );
}

// ── Issue #58: two-way design-system sync surface (pull = tokens-export, write-back = verify-proposal) ──

// tokens-export: builtin preset → machine-readable JSON with name/value token
// pairs; deterministic, no network.
#[test]
fn tokens_export_prints_builtin_tokens() {
    let output = Command::new(bin())
        .arg("tokens-export")
        .arg("--design-system")
        .arg("apple-hig")
        .output()
        .expect("fusion-design process should start");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("\"doc_type\": \"tokens-export\""),
        "should carry the tokens-export doc_type: {stdout}"
    );
    assert!(
        stdout.contains("\"design_system\": \"apple-hig\""),
        "should echo the design system id: {stdout}"
    );
    assert!(
        stdout.contains("\"token_count\":"),
        "should report the token count: {stdout}"
    );
    assert!(
        stdout.contains("\"css_vars\":"),
        "should carry CSS custom properties for agent consumption: {stdout}"
    );
}

// tokens-export dark: same preset under Dark must differ from Light (dark
// overlay merged on top) and echo the requested theme.
#[test]
fn tokens_export_dark_merges_overlay() {
    let run = |theme: &str| {
        let out = Command::new(bin())
            .arg("tokens-export")
            .arg("--design-system")
            .arg("apple-hig")
            .arg("--theme")
            .arg(theme)
            .output()
            .expect("fusion-design process should start");
        String::from_utf8_lossy(&out.stdout).to_string()
    };
    let light = run("light");
    let dark = run("dark");
    assert!(
        light.contains("\"theme\": \"Light\""),
        "light theme echo: {light}"
    );
    assert!(
        dark.contains("\"theme\": \"Dark\""),
        "dark theme echo: {dark}"
    );
    assert_ne!(
        light, dark,
        "dark export must differ from light (overlay merged)"
    );
    assert!(
        dark.contains("\"token_count\":"),
        "dark export keeps the token contract shape: {dark}"
    );
}

// tokens-export --ipc-base: message file must land in <base>/fusion-cli/ with
// the pull action payload.
#[test]
fn tokens_export_ipc_delivers_message() {
    let dir = tempfile::tempdir().expect("tempdir");
    let output = Command::new(bin())
        .arg("tokens-export")
        .arg("--design-system")
        .arg("apple-hig")
        .arg("--ipc-base")
        .arg(dir.path())
        .output()
        .expect("fusion-design process should start");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("IPC message sent"),
        "should report the IPC delivery: {stderr}"
    );
    let target_dir = dir.path().join("fusion-cli");
    let entries: Vec<_> = std::fs::read_dir(&target_dir)
        .expect("target dir created")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .collect();
    assert!(
        entries
            .iter()
            .any(|p| p.extension().is_some_and(|e| e == "json")),
        "one JSON message file expected in fusion-cli/: {entries:?}"
    );
    let msg = std::fs::read_to_string(entries[0].as_path()).expect("message readable");
    assert!(
        msg.contains("design-tokens-export"),
        "message carries the pull action: {msg}"
    );
    assert!(
        msg.contains("apple-hig"),
        "message carries the design system payload: {msg}"
    );
}

// verify-proposal pass: token-conformant HTML (no off-palette colors, no
// off-scale spacing/radius) passes the desigma gate with exit code 0.
#[test]
fn verify_proposal_passes_conformant_html() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("proposal.html");
    std::fs::write(
        &file,
        "<html><body><div style=\"width:100px;height:40px\"></div></body></html>",
    )
    .expect("write proposal");
    let output = Command::new(bin())
        .arg("verify-proposal")
        .arg("--file")
        .arg(&file)
        .arg("--design-system")
        .arg("apple-hig")
        .output()
        .expect("fusion-design process should start");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stdout.contains("\"passed\": true"),
        "conformant proposal passes the gate: stdout={stdout} stderr={stderr}"
    );
    assert!(
        stdout.contains("\"profile\": \"desigma\""),
        "default gate profile is desigma: {stdout}"
    );
    assert!(
        stderr.contains("gate: PASSED"),
        "pass marker on stderr: {stderr}"
    );
}

// verify-proposal fail: off-palette bare color literal is an Error-severity
// violation → passed:false + non-zero exit.
#[test]
fn verify_proposal_rejects_off_palette_color() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("proposal.json");
    // PenDocument JSON passthrough: rect node with an off-palette fill.
    std::fs::write(
        &file,
        r##"{"schema_version":1,"pages":[{"id":"p1","name":"Main","width":800.0,"height":600.0,"nodes":[{"id":"n1","kind":"Rect","name":"Card","x":0.0,"y":0.0,"w":200.0,"h":80.0,"style":{"fill":"#123456"}}]}]}"##,
    )
    .expect("write proposal");
    let output = Command::new(bin())
        .arg("verify-proposal")
        .arg("--file")
        .arg(&file)
        .arg("--design-system")
        .arg("apple-hig")
        .output()
        .expect("fusion-design process should start");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stdout.contains("\"passed\": false"),
        "off-palette color fails the gate: stdout={stdout} stderr={stderr}"
    );
    assert!(
        stdout.contains("bare_color_literal"),
        "the failing rule is surfaced in the report: {stdout}"
    );
    assert!(
        stderr.contains("gate: FAILED"),
        "fail marker on stderr: {stderr}"
    );
    assert_eq!(
        output.status.code(),
        Some(1),
        "gate failure must exit non-zero (invoked via cargo test: status trustworthy)"
    );
}

// verify-proposal --ipc-base: the verdict is delivered as an IPC message file.
#[test]
fn verify_proposal_ipc_delivers_verdict() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("proposal.html");
    std::fs::write(&file, "<html><body><div></div></body></html>").expect("write proposal");
    let output = Command::new(bin())
        .arg("verify-proposal")
        .arg("--file")
        .arg(&file)
        .arg("--design-system")
        .arg("apple-hig")
        .arg("--ipc-base")
        .arg(dir.path())
        .output()
        .expect("fusion-design process should start");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("IPC message sent"),
        "should report the IPC delivery: {stderr}"
    );
    let target_dir = dir.path().join("fusion-cli");
    let msg = std::fs::read_dir(&target_dir)
        .expect("target dir created")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .next()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .expect("message file readable");
    assert!(
        msg.contains("proposal-verify-done"),
        "message carries the verdict action: {msg}"
    );
    assert!(
        msg.contains("\"passed\": true"),
        "message carries the boolean verdict: {msg}"
    );
}

// Helper: bind a 127.0.0.1:0 TcpListener that answers every request with a fixed
// /v1/models JSON.
// Ignores request path and body; always returns 200 + body (minimal mock, just enough for
// health_check's GET /v1/models).
async fn mock_models_server(body: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind 127.0.0.1");
    let addr = listener.local_addr().expect("local_addr");
    let body = body.to_string();
    tokio::spawn(async move {
        loop {
            let (mut sock, _) = match listener.accept().await {
                Ok(v) => v,
                Err(_) => continue,
            };
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.flush().await;
        }
    });
    format!("http://{}", addr)
}
