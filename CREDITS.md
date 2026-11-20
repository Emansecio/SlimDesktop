# Créditos e fontes

Nenhum arquivo do app original (imagem, ícone, fonte, código ou texto longo) foi copiado para este projeto.

Usados só como referência de medidas e cores (lidos, não copiados):
- `/Applications/Reason.app/Contents/Resources/app.asar` — estrutura do app (Electron, interface hospedada).
- `~/Library/Application Support/Reason/Partitions/ara-desktop/Cache/Cache_Data/` — folhas CSS da interface
  (`styles-kokcDqFh.css`, `App-DmU0ZByE.css`, `SessionPage-Bka1OEEI.css`, `ConversationSidebar-NIzjUxui.css`):
  tokens `--theme-*`, `--app-sidebar-width`, raios de botão e menu.
- `/Applications/Reason.app/Contents/Resources/app.asar` → `ui/index.html`: tamanho do título da tela vazia.

Também lidos (código nativo, descompilado só para tirar números e regras): `Contents/MacOS/Reason` e
`Contents/Resources/hang-recovery/reason-hang-recovery`.

## Fontes e ícones que vão junto (licenças livres, textos em `assets/fonts/`)
- **Inter** 4.1 400/500/600 (Rasmus Andersson) — SIL Open Font License 1.1 (`OFL-Inter.txt`). Arquivos
  estáticos oficiais do repositório `rsms/inter` (cobre português e símbolos).
- **JetBrains Mono** 400 (JetBrains) — SIL Open Font License 1.1 (`OFL-JetBrainsMono.txt`).
- **Lucide** 1.72.0 (lucide-static) — licença ISC (`LICENSE-Lucide.txt`); recortado para os ~50 ícones usados
  (de 997 KB para 14 KB) com fontTools.
- Reserva para símbolos de teclado (⌘, ⇧): a fonte do sistema do macOS (`/System/Library/Fonts/SFNS.ttf`),
  lida na hora; não vem junto.

## Logos dos provedores (`assets/logos/`)
- Anthropic, OpenAI, xAI, OpenCode, Cline, Command Code e Devin: silhuetas de uma cor do pacote
  `@lobehub/icons-static-svg` (LobeHub, licença MIT), convertidas para PNG 96×96. As marcas pertencem
  a cada empresa; aqui só identificam a conta a conectar.
- Open Design não tem logo no pacote: usa a marca padrão do Slim Desktop, desenhada no código (`spark_parts`).
