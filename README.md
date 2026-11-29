This build contains the original game's own files, for the private use of the person who owns the game, on their own computer. It must not be shared or published.

> Nota: esta versão, na prática, não inclui nenhum arquivo do Reason — só reproduz medidas e cores lidas da interface original (ver CREDITS.md).

# Slim Desktop

App de desktop local para trabalhar com agentes de código nas pastas do seu computador,
organizado por Projetos. Sem VM, sem nuvem própria, sem assinatura e sem recursos bloqueados.

- Sidebar: Projetos (nome, pasta, cor, modelo e autonomia por projeto), sessões dentro de
  cada projeto, Fixadas, Arquivadas, busca e ordenação.
- Conversa: mensagens, ferramentas que o agente usou (abrem para mostrar entrada e saída),
  parar o agente, anexar arquivos (@caminho) e seletor de modo no composer (Só leitura, Planejar, Código, Acesso total; ⇧Tab ou `/mode auto|read-only|plan|code` trocam). No modo Código (o `--code` do Slim) o agente age por programas JavaScript: cada programa aparece como "Executou programa" e cada chamada dele (ler, buscar, editar, rodar, MCP) vira um passo logo abaixo, com o diff das edições.
- Painel do projeto: Arquivos, Mudanças (git) e Terminal.
- Harness: só o Slim, embutido no app. Anthropic, OpenAI Codex, OpenCode, Devin e os outros entram como provedores de modelos (login em Configurações → Provedores); o seletor do campo de mensagem lista os modelos de cada provedor conectado. Projetos antigos que usavam Claude Code, Codex ou OpenCode passam para o Slim ao abrir.
- Swarm: `/swarm <tarefa>` numa sessão nova transforma a conversa no coordenador de vários agentes Slim, que conversam por um quadro compartilhado (servidor MCP do próprio app, entregue a cada execução com `--mcp-config`). Teto do swarm em tokens. Detalhes em `SWARM.md`.

Dados ficam em `~/Library/Application Support/Slim Desktop/state.json`. Quem usava o app com o nome antigo (Bancada) tem a pasta de dados movida para a nova na primeira abertura.

Rodar: `cargo run --release`. Como app do macOS (Spotlight e Launchpad): `scripts/bundle-macos.sh --install` monta `Slim Desktop.app` e instala em `/Applications`; sem `--install`, só monta em `target/release/bundle`. O ícone sai de `scripts/make_icon.py`. Checagens: `--screenshot arquivo.png`, `--self-test arquivo.json`. Na foto, `SLIM_DESKTOP_SHOT_VIEW=new|empty|code|settings|settings-projects|settings-about|panel|stall|dialog|toast|providers|providers-login|providers-key|providers-loading` escolhe a tela (foto e autoteste sempre usam contas de exemplo, sem tocar no login de verdade), `SLIM_DESKTOP_SHOT_THEME=light|dark` o tema, `SLIM_DESKTOP_SHOT_POINTER="x,y"` deixa o mouse parado num ponto `SLIM_DESKTOP_SHOT_SCROLL=n` rola a tela n pontos e `SLIM_DESKTOP_SHOT_CLICK="x,y;r:x,y"` clica nesses pontos em ordem antes da foto (`r:` é o botão direito), para fotografar menus abertos.

## Filosofia de desenvolvimento e entrega

- **Código simples e escopo estrito:** implemente o que foi discutido com o código mais simples possível — simples significa fácil de ler e manter, não necessariamente menor. Não mexa fora do escopo: se encontrar algo, aponte em vez de alterar.
- **Revisão e limpeza de resíduos:** ao terminar, revise as suas mudanças procurando qualquer tipo de bug, deadcode, gargalos, casos de borda, tratamento de erro, regressões e custo desnecessário em caminhos quentes. Se algo foi substituído ou modificado, remova os resíduos que ficaram para trás (funções, tipos, imports, flags, arquivos e comentários que não são mais usados); antes de remover, confirme com busca no projeto que nada mais depende deles. Não faça otimização sem medir.
- **Testes, build e lint:** rode testes (`cargo test`), build (`cargo build`) e lint (`cargo clippy`) das partes afetadas, adicione testes para o comportamento novo e corrija o que falhar.
- **Build de Release, Dock e confirmação:** ao final, feche qualquer instância antiga do `Slim Desktop` que esteja rodando, gere o build de Release e substitua o app que o Dock abre (`/Applications/Slim Desktop.app`) com `scripts/bundle-macos.sh --install`. Abra o app pelo Dock e confirme que é o build novo comparando a versão/build number (`CFBundleShortVersionString`/`CFBundleVersion` em `/Applications/Slim Desktop.app/Contents/Info.plist`) e a data de modificação do binário (`/Applications/Slim Desktop.app/Contents/MacOS/slim-desktop`) com o que acabou de ser gerado (`target/release/slim-desktop`). Se não bater, descubra por quê e corrija antes de dizer que terminou.
