//! Ponta a ponta do servidor do quadro: o executável de verdade em modo `--swarm-mcp`, falando
//! JSON-RPC por pipes, como o Claude Code faz. Sem rede e sem modelo.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

#[test]
fn the_app_binary_serves_the_board_over_stdio() {
    let dir = std::env::temp_dir().join(format!("slim-swarm-e2e-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // O registro como o app o escreveria: o coordenador e @backend.
    let add = |n: u64, name: &str, role: &str| {
        json!({"n": n, "from": "app", "at_ms": 1, "kind": "control", "control": {"op": "add", "member": {"name": name, "role": role, "created_by": "app"}}}).to_string()
    };
    std::fs::write(
        dir.join("board.jsonl"),
        format!(
            "{}\n{}\n",
            add(1, "coordinator", "coordinator"),
            add(2, "backend", "worker")
        ),
    )
    .unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_slim-desktop"))
        .args(["--swarm-mcp", dir.to_str().unwrap(), "backend"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut ask = |msg: Value| -> Value {
        writeln!(stdin, "{msg}").unwrap();
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    };

    let init = ask(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "e2e", "version": "1"}}}),
    );
    assert_eq!(init["result"]["serverInfo"]["name"], "slim-swarm");
    let list = ask(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["board_post", "board_read", "team"]);
    let post = ask(
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "board_post", "arguments": {"text": "@coordinator done: 2 issues in src/auth.rs"}}}),
    );
    assert_eq!(post["result"]["isError"], false, "{post}");
    assert!(
        post["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("Posted #3."),
        "{post}"
    );
    let read = ask(
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "board_read", "arguments": {"roster": true}}}),
    );
    assert!(
        read["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("@backend"),
        "{read}"
    );

    // O post chegou ao arquivo, assinado por quem o servidor representa e com a menção resolvida.
    let board = std::fs::read_to_string(dir.join("board.jsonl")).unwrap();
    let last: Value = serde_json::from_str(board.lines().last().unwrap()).unwrap();
    assert_eq!(
        (last["n"].as_u64(), last["from"].as_str()),
        (Some(3), Some("backend"))
    );
    assert_eq!(last["mentions"][0]["to"], "coordinator");

    // Fechar a entrada encerra o servidor sem erro.
    drop(stdin);
    assert!(child.wait().unwrap().success());
    let _ = std::fs::remove_dir_all(&dir);
}
