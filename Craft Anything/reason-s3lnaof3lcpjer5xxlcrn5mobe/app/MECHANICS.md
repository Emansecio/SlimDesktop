# Ficha de valores — Slim Desktop

App de desktop local (não é jogo). Os "números que definem como funciona" são as medidas da
interface e as regras do harness local. Fonte de cada valor ao lado.

Evidências: `ev_71b6…` (js_app_map do app.asar do Reason 0.1.125 — casca Electron que carrega a
interface hospedada em reasonmachines.com) e `ev_1095…` (extração do app.asar). Os tokens de
estilo vieram das folhas CSS da interface hospedada, lidas do cache local do Reason
(`~/Library/Application Support/Reason/Partitions/ara-desktop/Cache`), arquivos
`styles-kokcDqFh.css`, `App-DmU0ZByE.css`, `SessionPage-Bka1OEEI.css`. Nenhum arquivo foi copiado.

## Layout
| Valor | Número | Fonte |
|---|---|---|
| Largura da sidebar | 296 px | medida nas fotos (reference/picture-2.png); o CSS diz 280 px, mas as fotos mostram ~296 |
| Largura da coluna de conversa com painel aberto | 420 px (mín. 360) | `--session-workspace-chat-width,420px` / `minmax(400px, …)` |
| Largura máx. da conversa sem painel | 760 px | estimado |
| Raio de botão | 10 px | `--button-radius:10px` |
| Raio de menu | 14 px | `--menu-radius-lg:14px` |
| Campo de mensagem | pílula de 1 linha (raio 22) na conversa; 2 linhas (raio 16) na tela nova e quando a coluna tem menos de 520 px | fotos (reference/) + regra do app |
| Raio de linha da sidebar | 8 px | `--menu-radius-sm:8px` |
| Altura de botão | 34 px | `--button-height-md:34px` |
| Padding da linha de sessão | 10 px | `--sidebar-session-row-padding:10px` |
| Recuo das sessões sob o projeto | 22 px | `--sidebar-session-thread-indent:28px` (ajustado) |
| Título da tela vazia | 20–24 px, peso 400 | `ui/index.html` (h1 20px/400) |

## Cores (claro / escuro)
| Token | Claro | Escuro | Fonte |
|---|---|---|---|
| página | #fcfcfc | #141414 | `--theme-page` / fotos (escuro) |
| sidebar | #f5f5f5 | #141414 | `--theme-sidebar` / fotos (escuro) |
| texto | #1c1c1c | #f5f5f5 | `--theme-ink` |
| texto 2 / 3 | ink a 0xaf / 0x9a | ink a 0xa8 / 0x8a | `--theme-text-secondary/tertiary` |
| borda / forte | ink a 0x1f / 0x3d | ink a 0x1a / 0x38 | `--theme-border(-strong)` |
| destaque (seleção) | #efefef | #202020 | `--theme-highlight` / fotos |
| campo de mensagem | #ffffff | #2f2f2f | `--theme-composer` / fotos |
| menus | #ffffff | #232323 | fotos (reference/picture-3.png) |
| acento | #0b6dd3 | #4d9bff | `--theme-accent` |
| fonte | -apple-system (SF) | — | `--theme-font-text` |

## Harness local (substitui as VMs na nuvem)
| Regra | Valor | Fonte |
|---|---|---|
| Agentes | só o Slim (nativo); Anthropic, OpenAI Codex, OpenCode, Devin e os outros são provedores de modelos dele. Projetos e sessões de versões antigas com Claude Code, Codex ou OpenCode abrem como Slim (`AgentKind::Legacy` → `Store::migrate_to_slim`) | Slim embutido (`~/Slim`, crates `slim-cli`/`slim-core`/`slim-tui`) |
| Slim | roda dentro do processo do Slim Desktop, sem CLI: `slim_cli::spawn_embedded_runtime` (mesma inicialização do Slim no terminal: config global, login guardado com renovação de OAuth) e eventos ao vivo pelos canais dele | src/slim.rs + teste de ponta a ponta com provedor local |
| Slim: custo do motor por mensagem | ~11 ms para iniciar, responder e desligar (provedor local de teste) | medido em 14/11/2026 |
| Slim: sessões | arquivo durável em `<projeto>/.slim/sessions/<id>.jsonl`, criado na primeira mensagem; as mesmas sessões aparecem no `/resume` do Slim | regra do Slim |
| Slim: autonomia | "Só leitura" → `--read-only`; "Editar arquivos" e "Acesso total" → automático (o Slim só tem dois níveis) | `OperatingMode` do Slim |
| Slim: perguntas e aprovações | sem tela ainda: perguntas recebem resposta automática ("siga com a melhor suposição"), aprovações são recusadas; os dois casos ficam registrados na conversa | escolha |
| Slim: parar | cancela o turno pelo próprio Slim; se não fechar em 5 s, a conversa é liberada mesmo assim | regra do app (mesmo prazo do vigia) |
| Slim: login | Configurações → Provedores: os 9 provedores do `/login` do Slim, no mesmo arquivo (`~/.slim/auth.json`); navegador (Anthropic, OpenAI Codex, xAI, Devin) ou chave de API (os demais); um provedor em uso por vez | src/accounts.rs + src/app/providers.rs |
| Slim: login pelo navegador | o Slim abre a página; a tela mostra o código, "Abrir de novo" e "Copiar link"; ao confirmar, a janela do Slim Desktop volta para a frente | `OAuthService` do Slim |
| Provedores: estado | ponto vermelho "Desconectado" → verde "Conectado" (transição animada), etiqueta "Em uso", destaque verde de 1,6 s em quem acabou de conectar; painéis abrem e fecham em 0,18 s | escolha |
| Provedores: desconectar | pede confirmação no próprio botão ("Confirmar", volta sozinho em 4 s) | escolha |
| Provedores: modelos | lista do provedor em uso (cache primeiro, depois consulta ao vivo; desiste em 20 s); botão ↻ recarrega; os mesmos modelos aparecem no seletor "agente · modelo" do projeto | catálogos do Slim |
| Slim: swarm | cada agente do swarm roda no Slim com `--mcp-config <arquivo temporário>` (o servidor do quadro, `slim-desktop --swarm-mcp <pasta> <agente>`, com `exposure = "direct"`, somado aos servidores da pessoa e apagado no fim da execução); as instruções do papel abrem a primeira mensagem da conversa; agente só leitura roda no automático (no só leitura o Slim não oferece MCP) com a regra em toda mensagem; teto do swarm em tokens, lidos do "Concluído" de cada turno; sem `fork` | src/slim.rs + teste de ponta a ponta (`native_run_streams_persists_and_resumes`) |
| Seletor de modo (composer) | chip à esquerda do "agente · modelo": Read-only (ícone de olho), Editar (lápis), Acesso total (raio vermelho); vale para o projeto a partir da próxima mensagem. O Slim mostra só Read-only e Acesso total, porque nele "Editar" roda igual a acesso total | src/app.rs `mode_chip`, src/agent.rs `autonomy_choices` |
| Avisos (toasts) | canto inferior direito, 84 px acima do rodapé para não cobrir o campo de mensagem; empilhados e alinhados à direita, com sombra; no escuro usam o tom dos menus com contorno; entram em 200 ms, saem nos últimos 400 ms de 6 s | src/app.rs `draw_toasts` |
| Estado sem projetos | sidebar só com o aviso alinhado aos rótulos; na tela central, a marca e um cartão do tamanho do campo de mensagem que abre a escolha da pasta | src/app.rs |
| Botões | texto em peso normal (13,5 px; 13 px nos pequenos) e sem reticências | src/app.rs `Btn` |
| Menus de escolha | linha com ✓ à direita na opção escolhida e fundo ao passar o mouse (`pick_row`), em vez de bolinhas; largura fixa por menu | src/app.rs |
| Campos e bolinhas | contorno de 1 px (`border`, mais forte ao passar o mouse) em campos de texto, caixas de escolha e bolinhas | src/theme.rs |
| Configurações: cabeçalho | todas as abas usam o mesmo cabeçalho (`page_header`), com a mesma altura com ou sem botão | src/app.rs |
| Aba Mudanças | o git roda em segundo plano (a aba mostra "Lendo as mudanças…") e só olha a pasta do projeto: `git status --short -uall -- .`, caminhos relativos à pasta | src/workspace.rs |
| Continuar conversa | guarda o id da sessão do agente; trocar agente ou pasta começa outra | regra do app |
| Saída máx. guardada por ferramenta | 20 000 caracteres | estimado (proteção de disco) |
| Salvamento | a cada 1,5 s quando há mudança + ao fechar; escrita atômica | regra do app |
| Bloqueios / assinatura | nenhum | pedido da pessoa |

## Controles
| Ação | Tecla |
|---|---|
| Enviar | Enter (com o agente trabalhando, a mensagem fica na fila) |
| Nova linha | Shift+Enter |
| Renomear sessão | duplo clique no título ou botão direito na sessão |
| Menu do projeto | "⋯" ao passar o mouse ou botão direito |
| Novo projeto | botão "Novo projeto" ou arrastar uma pasta para a janela |
| Diálogo de projeto (novo e editar) | placa com a inicial na cor do projeto, campo de pasta com botão "Escolher" embutido, nome e 8 cores, agente em cartões com logo e estado (embutido, instalado, não instalado), modo em controle segmentado com ícone; "Escolher" abre o Finder sem travar o app |
| Diálogos de exclusão | mostram num quadro o que será removido (placa, nome e detalhe), a perda em tinta e o que continua em cinza |
| Controle segmentado | trilha de 34 px com pastilha que desliza em 180 ms; usado em tema, linhas da sessão, ordem dos projetos e modo |
| Botão primário | preenchido com a tinta do tema (escuro no claro, claro no escuro) |
| Menu "agente · modelo" | abas dos agentes, busca que filtra e aceita um modelo digitado (Enter), e no Slim todos os provedores: clicar num conectado abre os modelos dele; escolher um modelo de outro provedor passa a usá-lo |
| Seletor de projeto (tela nova sessão) | placa e nome do projeto; o menu lista os projetos com a pasta de cada um |
| Botão de tema da sidebar | alterna direto entre claro e escuro; "igual ao sistema" fica em Configurações |
| Nova sessão no projeto atual | ⌘N |
| Esconder/mostrar sidebar | ⌘B |
| Buscar sessões | ⌘K |
| Ordem dos projetos | Mais recentes, A–Z ou Manual ("Subir/Descer" no menu do projeto passa para Manual) |
| Linhas da sessão | uma (título) ou duas (título + estado e hora), em Configurações |

## Código nativo do original (descompilado)

O programa principal `Reason.app/Contents/MacOS/Reason` (53 KB, sha256 `d9c70180…`) foi aberto e
lido inteiro: tem **2 funções próprias e 2 textos**. Não guarda nenhuma regra de projetos, sessões,
agentes, tema ou cobrança: é só o lançador do Electron. A interface e o harness vêm do `app.asar` e
dos servidores do original.

| Endereço | Função | O que faz |
|---|---|---|
| 0x100000460 | `entry` | se o fusível RunAsNode está ligado **e** `ELECTRON_RUN_AS_NODE` não é vazio → `ElectronInitializeICUandStartNode`; senão → `ElectronMain` |
| 0x1000004c0 | `sub_1000004c0` | para stdin/stdout/stderr: se `fstat` falha com `EBADF` (9), reabre em `/dev/null` |

O único outro programa nativo próprio é `Resources/hang-recovery/reason-hang-recovery` (Swift,
sha256 `f3dc1299…`): o vigia que avisa quando o app trava. As regras dele foram lidas e **aplicadas ao
agente** no Slim Desktop (src/watchdog.rs), onde o "sinal de vida" é qualquer saída do agente:

| Regra | Valor | Endereço / função no original |
|---|---|---|
| Conferência periódica | a cada 1,0 s | 0x100010b5c `ReasonHangRecovery.main` → `scheduledTimer(withTimeInterval: 1.0, repeats: true)` |
| Relógio | tempo desde o boot que não conta o sono (`systemUptime`) | 0x100001544 `RecoveryState.clock` (Slim Desktop: `Instant`) |
| Ainda respondendo | ocupado há menos de 5000 ms | 0x10000161c `RecoveryState.receive` (compara com 5000,0); registro de incidente a partir de 5 s em 0x100004e50 |
| Formato da batida | `beat <seq> <ms ocupado 0…86 400 000> <pid>`; também `healthy` e `stop` | 0x10000161c `RecoveryState.receive` (limite 8,64e7 = 1 dia em ms) |
| Tempo parado | `max(0, agora − última batida)`; o do renderizador = `agora − max(visto desde, agora − ms/1000)` | 0x100001b24 `RecoveryState.health` |
| Salto de relógio | intervalo entre conferências > 10 s (computador dormiu) não conta como parado: as marcas andam junto | 0x100001b24 `RecoveryState.health` (compara com 10,0) |
| Avisar | parado ≥ 30 s **e** não encerrado | 0x100001c98 `RecoveryState.stillHung` (`max(main, renderer) >= 30.0 && !stopped`) |
| Só com a pessoa olhando | app na frente, tela ligada e desbloqueada | 0x100004498 `Attention.watching` (máscara 0x10101 == 1); 0x10000f528 `Attention.read` lê `CGSSessionScreenIsLocked` |
| Aviso some sozinho | se voltar a responder (< 30 s) com o aviso aberto → `abortModal` | 0x100005870–0x100005880, timer `ReasonHangRecovery.main` closure |
| "Esperar" | adia o próximo aviso por 120 s | 0x100001cdc `RecoveryState.deferPrompt` (`postponeUntil = agora + 120.0`) |
| Reiniciar | espera até 5 s, conferindo a cada 0,05 s, antes de forçar | 0x100006524–0x100006574 (5,0 e 0x3fa999999999999a = 0,05; `sleepForTimeInterval`) |
| Segundo limite | 60 s num caminho do timer (0x1000058f4); papel exato não confirmado | 0x1000058f4 |

No Slim Desktop:
- O aviso aparece acima do campo de mensagem da sessão aberta, com a janela em foco, após 30 s sem
  saída do agente; "Esperar" adia 120 s; "Parar o agente" encerra. Some sozinho quando o agente volta a falar.
- Com mais de 5 s sem saída, o cabeçalho "Trabalhando há…" mostra "· sem novidades há N s".
- Parar um agente: TERM ao grupo de processos, até 5 s conferindo a cada 0,05 s, depois KILL
  (sem travar a janela). Ao fechar o app, o mesmo para todos de uma vez, aguardando.
- O registro de incidentes em disco e a captura de pilha do original (`IncidentJournal`,
  `StackCapture`) não foram reproduzidos: servem ao processo da interface, não a um agente.

## Tipografia, ícones e animações (escolhas do Slim Desktop)
| Item | Valor | Fonte |
|---|---|---|
| Fonte do texto | Figtree 400 (corpo), 500 (títulos), 600 (destaques) | escolha da pessoa: "menos itálica, mais arredondada" |
| Fonte de código | JetBrains Mono 400 | escolha |
| Ícones | Lucide (traço 2/24, cantos redondos), 14–16,5 px | escolha: "ícones mais profissionais" |
| Entrada de página (trocar de sessão / tela nova) | 240 ms, cubic-out, aparece e sobe 12 px | estimado |
| Entrada de janela (configurações, diálogos) | 200 ms, cubic-out, fundo escurece até preto 43%, janela cresce de 96% a 100% e sobe 10 px | estimado |
| Sidebar (⌘B) | desliza abrindo/fechando (animação do egui) | estimado |
| Resposta ao mouse (linhas, botões, ícones, links) | fundo e cor mudam em 120 ms; botões escurecem ao pressionar; anel de acento no foco do teclado | estimado |
| Botões de texto | 34 px (28 px nos compactos), raio 10: principal (cheio), secundário (contorno), perigo e "ghost" | `--button-height-md:34px` + escolha |
| Ações de linha na sidebar ("＋", "⋯", ordem) | surgem em 120 ms ao passar o mouse; a sessão ganha "⋯" no lugar do indicador | escolha |
| Setas de abrir/fechar (projeto, bloco "Trabalhou por…") | giram 90° em 120 ms, junto com o conteúdo | estimado |
| Fundo dos diálogos | escurece ao abrir e clareia ao fechar, 200 ms | estimado |
| Aviso de agente parado | surge em 200 ms | estimado |
| Spinner | 30 quadros/s (antes 20) | escolha |
| Recuo das linhas da sidebar | 10 px: seções, projetos e sessões começam na mesma vertical | `--sidebar-session-row-padding:10px` |
| Marca do agente | hexágono do app para o Slim; losango para o agente de teste | src/app.rs `paint_agent_mark` |
| Avisos (toasts) | entram em 200 ms, saem nos últimos 400 ms dos 6 s | estimado |
