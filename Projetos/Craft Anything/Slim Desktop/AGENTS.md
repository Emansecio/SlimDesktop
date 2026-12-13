# Slim Desktop

- Rust crate lives in `app/`. Before finishing any change, run `(cd app && ./scripts/check.sh)` and fix all failures (use `./scripts/check.sh --fast` or `./scripts/check.sh <filter>` while iterating).
- Private local build: never share or publish files from this workspace.
- Add a regression test for every bug fix.
- UI changes: inspect `--screenshot` (light/dark; see `cargo run -- --help`) and `--self-test`.
- App releases: after verified code/UI changes, always update without asking: close running instance, run `(cd app && ./scripts/bundle-macos.sh --install)`, keep Dock shortcut pointing to `/Applications/Slim Desktop.app`, reopen it, and confirm with `./scripts/bundle-macos.sh --verify`.

## Estilo de comunicação (ASD-STE100)

Escreva todas as respostas ao usuário em aproximadamente 80% do tom ASD-STE100 (Inglês Técnico Simplificado).

- Frases curtas: máximo de 20 palavras para instruções, 25 para descrições.
- Uma instrução por frase; comece as instruções com um verbo.
- Voz ativa, tempos verbais simples, uma palavra para cada significado.
- Mantenha nomes técnicos (comandos, nomes de processos, caminhos de arquivos) inalterados, mas sempre explique do que se trata quando a explicação usando os termos for insuficiente para entendimento de quem não é especialista.
- Os 20% de margem: use uma frase menos rígida quando o STE estrito tornar o significado menos claro.

Use esse tom em todas as respostas voltadas ao usuário neste projeto, desde a primeira mensagem de uma sessão.
