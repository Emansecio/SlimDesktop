//! Modo swarm: vários agentes coordenados por um quadro de mensagens compartilhado.
//! Plano e estado de cada fase em `SWARM.md`.
//!
//! Fase 1: o quadro em arquivo, menções, registro dos agentes, cursores de leitura, campainhas e
//! reconhecimento de erro de cota. Fase 2: o servidor MCP (`mcp`, `tools`) e o motor do app
//! (`engine`); a ligação com as sessões fica em `app/swarm.rs`. Fase 3: papéis, divisão de
//! trabalho, `fork`, pastas próprias com integração (`worktree`), lista de modelos e o vigia do
//! silêncio. Fase 4: o que o painel mostra (`view`); o desenho fica em `app/swarm_panel.rs`.

pub mod board;
pub mod cursors;
pub mod engine;
pub mod inprocess;
pub mod mcp;
pub mod mentions;
pub mod quota;
pub mod roster;
pub mod tools;
pub mod view;
pub mod wake;
pub mod worktree;

#[cfg(test)]
mod tests;
