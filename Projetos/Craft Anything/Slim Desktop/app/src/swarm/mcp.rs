//! Servidor MCP mínimo por stdio: JSON-RPC 2.0, uma mensagem por linha. Só ferramentas
//! (`initialize`, `tools/list`, `tools/call`, `ping`); o que cada ferramenta faz fica em
//! `tools.rs`, atrás de `ToolHost`, para o protocolo ser testado sem quadro nem agente.

use serde_json::{Value, json};
use std::io::{BufRead, Write};

/// Versão do protocolo usada quando o cliente não pede uma.
const PROTOCOL: &str = "2025-06-18";

pub trait ToolHost {
    /// A lista para `tools/list`: `[{name, description, inputSchema}]`.
    fn tools(&self) -> Value;
    /// Executa; `Ok` vira texto de resultado, `Err` vira resultado com `isError` (o modelo lê e
    /// corrige), não erro de protocolo.
    fn call(&mut self, name: &str, args: &Value) -> Result<String, String>;
    /// Texto de `instructions` do `initialize`.
    fn instructions(&self) -> String;
}

/// Limite máximo de uma linha JSON-RPC no transporte stdio (16 MiB).
const MAX_MCP_LINE_BYTES: usize = 16 * 1024 * 1024;

enum BoundedLine {
    Eof,
    Ok,
    TooLong,
}

fn read_bounded_line(
    input: &mut impl BufRead,
    max_bytes: usize,
    buf: &mut Vec<u8>,
) -> std::io::Result<BoundedLine> {
    buf.clear();
    let mut oversized = false;
    loop {
        let chunk = input.fill_buf()?;
        if chunk.is_empty() {
            if oversized {
                return Ok(BoundedLine::TooLong);
            }
            return Ok(if buf.is_empty() {
                BoundedLine::Eof
            } else {
                BoundedLine::Ok
            });
        }
        if let Some(pos) = chunk.iter().position(|&b| b == b'\n') {
            if !oversized && buf.len() + pos <= max_bytes {
                buf.extend_from_slice(&chunk[..pos]);
            } else {
                oversized = true;
            }
            input.consume(pos + 1);
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
            return Ok(if oversized {
                BoundedLine::TooLong
            } else {
                BoundedLine::Ok
            });
        }
        let len = chunk.len();
        if !oversized && buf.len() + len <= max_bytes {
            buf.extend_from_slice(chunk);
        } else {
            oversized = true;
            buf.clear();
        }
        input.consume(len);
    }
}

/// Atende até a entrada fechar (o agente saiu).
pub fn serve(
    input: impl BufRead,
    output: impl Write,
    host: &mut dyn ToolHost,
) -> std::io::Result<()> {
    serve_with_limit(input, output, host, MAX_MCP_LINE_BYTES)
}

fn serve_with_limit(
    mut input: impl BufRead,
    mut output: impl Write,
    host: &mut dyn ToolHost,
    max_line_bytes: usize,
) -> std::io::Result<()> {
    // Em bytes: uma linha com UTF-8 inválido vira erro de parse, não derruba o servidor.
    let mut buf = Vec::new();
    loop {
        match read_bounded_line(&mut input, max_line_bytes, &mut buf)? {
            BoundedLine::Eof => break,
            BoundedLine::TooLong => {
                let reply = error(Value::Null, -32600, "request line exceeds maximum size");
                serde_json::to_writer(&mut output, &reply)?;
                output.write_all(b"\n")?;
                output.flush()?;
            }
            BoundedLine::Ok => {
                let line = String::from_utf8_lossy(&buf);
                if line.trim().is_empty() {
                    continue;
                }
                if let Some(reply) = handle(&line, host) {
                    serde_json::to_writer(&mut output, &reply)?;
                    output.write_all(b"\n")?;
                    output.flush()?;
                }
            }
        }
    }
    Ok(())
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// A resposta a uma linha; `None` para notificações (sem `id`) e respostas JSON-RPC.
pub fn handle(line: &str, host: &mut dyn ToolHost) -> Option<Value> {
    let Ok(msg) = serde_json::from_str::<Value>(line) else {
        return Some(error(Value::Null, -32700, "parse error"));
    };
    let id = msg.get("id").cloned();
    let method_opt = msg.get("method").and_then(Value::as_str);
    // Resposta JSON-RPC (com `result`/`error` e sem `method`): nada a dizer.
    if method_opt.is_none() && (msg.get("result").is_some() || msg.get("error").is_some()) {
        return None;
    }
    let method = method_opt.unwrap_or("");
    // Notificação (initialized, cancelled…) ou resposta a algo que não pedimos: nada a dizer.
    let id = id?;
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => {
            let version = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(PROTOCOL);
            json!({
                "protocolVersion": version,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": "slim-swarm", "version": env!("CARGO_PKG_VERSION")},
                "instructions": host.instructions(),
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools": host.tools()}),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(error(id, -32602, "tools/call needs a tool name"));
            };
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match host.call(name, &args) {
                Ok(text) => json!({"content": [{"type": "text", "text": text}], "isError": false}),
                Err(text) => json!({"content": [{"type": "text", "text": text}], "isError": true}),
            }
        }
        _ => return Some(error(id, -32601, &format!("method not found: {method}"))),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct DummyHost;
    impl ToolHost for DummyHost {
        fn tools(&self) -> Value {
            json!([])
        }
        fn call(&mut self, _name: &str, _args: &Value) -> Result<String, String> {
            Ok("ok".into())
        }
        fn instructions(&self) -> String {
            String::new()
        }
    }

    #[test]
    fn handle_ignores_json_rpc_responses_without_method_not_found() {
        let mut host = DummyHost;
        assert!(handle(r#"{"jsonrpc":"2.0","id":7,"result":{}}"#, &mut host).is_none());
        assert!(
            handle(
                r#"{"jsonrpc":"2.0","id":8,"error":{"code":-1,"message":"err"}}"#,
                &mut host
            )
            .is_none()
        );
        let unknown = handle(r#"{"jsonrpc":"2.0","id":9,"method":"bogus"}"#, &mut host).unwrap();
        assert_eq!(unknown["error"]["code"], -32601);
    }

    #[test]
    fn serve_rejects_oversized_line_and_processes_next_request() {
        let mut host = DummyHost;
        let big = "x".repeat(100);
        let input = format!("{big}\n{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}}\n");
        let mut out = Vec::new();
        serve_with_limit(input.as_bytes(), &mut out, &mut host, 64).unwrap();
        let text = String::from_utf8(out).unwrap();
        let lines: Vec<Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["error"]["code"], -32600);
        assert_eq!(lines[1]["id"], 1);
        assert_eq!(lines[1]["result"], json!({}));
    }
}
