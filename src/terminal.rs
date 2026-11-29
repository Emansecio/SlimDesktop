//! Terminal interativo real (PTY + emulador VT100/xterm) embutido na aba Terminal do painel do
//! projeto. Roda o shell de verdade do usuário (`$SHELL`, ex.: `zsh`) na pasta do projeto, com
//! suporte a cores ANSI 16/256/truecolor, tela alternativa (`vim`, `htop`, `slim`, `claude`),
//! teclas de controle (`⌃C`, `⌃D`, `Tab`, setas, `Esc`), seleção/cópia e redimensionamento ao vivo.

use crate::theme::{self, Palette};
use eframe::egui::{
    self, Color32, CornerRadius, Event, EventFilter, FontId, Id, Key, Margin, Modifiers, Pos2,
    Rect, Sense, Stroke, Ui, Vec2,
};
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

const SCROLLBACK_LINES: usize = 5_000;
const MIN_COLS: u16 = 20;
const MIN_ROWS: u16 = 5;
static NEXT_TERM_ID: AtomicU64 = AtomicU64::new(1);

pub struct TerminalSession {
    pub id: u64,
    pub cwd: PathBuf,
    pub shell_name: String,
    parser: Arc<Mutex<vt100::Parser>>,
    master: Box<dyn MasterPty + Send>,
    writer_tx: Option<std::sync::mpsc::SyncSender<Vec<u8>>>,
    child: Option<Box<dyn portable_pty::Child + Send + Sync>>,
    exited: Arc<AtomicBool>,
    rows: u16,
    cols: u16,
    scroll_offset: usize,
    /// Seleção por arraste do mouse em coordenadas `(linha, coluna)` da tela visível.
    selection: Option<((u16, u16), (u16, u16))>,
    selecting: bool,
    /// Comando pendente (ex.: enviado por "Abrir no terminal") para escrever assim que possível.
    pending_input: Option<String>,
    /// Sobe a cada mudança da tela do shell (saída nova, tamanho, rolagem): com ele igual, a
    /// grade desenhada no quadro anterior ainda vale.
    generation: Arc<AtomicU64>,
    /// A aba do terminal está na tela: só assim a saída do shell acorda a tela.
    visible: Arc<AtomicBool>,
    grid: Option<Grid>,
    /// URLs locais detectadas na tela visível, em cache por `generation`.
    detected_urls: (u64, Vec<String>),
}

/// A grade já montada: um texto por linha e os fundos mesclados. Reaproveitada enquanto nada do
/// que ela mostra muda (o shell parado não refaz 24×80 células a cada quadro).
struct Grid {
    key: GridKey,
    lines: Vec<(u16, Arc<egui::Galley>)>,
    /// Fundos: (linha, coluna inicial, coluna final, cor).
    bgs: Vec<(u16, u16, u16, Color32)>,
    /// Cursor vazado (terminal sem foco), quando aparece.
    hollow: Option<(u16, u16)>,
}

#[derive(Clone, Copy, PartialEq)]
struct GridKey {
    generation: u64,
    rows: u16,
    cols: u16,
    sel: Option<(u16, u16, u16, u16)>,
    focused: bool,
    exited: bool,
    scroll: usize,
    colors: [Color32; 4],
    dark: bool,
    ppp: u32,
    cell_h: u32,
}

fn kill_and_reap_child(mut child: Box<dyn portable_pty::Child + Send + Sync>) {
    #[cfg(unix)]
    if let Some(pid) = child.process_id()
        && pid > 0
    {
        // Encerra o grupo de processos do shell (netos como vite/cargo watch) para que o lado
        // slave do PTY feche e a thread leitora encerre sem vazar.
        unsafe {
            libc::kill(-(pid as libc::pid_t), libc::SIGHUP);
            libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
        }
    }
    let _ = child.kill();
    if matches!(child.try_wait(), Ok(Some(_))) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("slim-pty-reap".into())
        .spawn(move || {
            let _ = child.wait();
        });
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        self.writer_tx = None;
        if let Some(child) = self.child.take() {
            kill_and_reap_child(child);
        }
    }
}

fn pty_size(rows: u16, cols: u16) -> PtySize {
    PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    }
}

impl TerminalSession {
    pub fn spawn(cwd: &Path, rows: u16, cols: u16) -> Result<Self, String> {
        let rows = rows.max(MIN_ROWS);
        let cols = cols.max(MIN_COLS);
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(pty_size(rows, cols))
            .map_err(|e| format!("Não consegui abrir o PTY: {e}"))?;

        let shell = default_shell();
        let shell_name = Path::new(&shell)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("sh")
            .to_string();

        let mut cmd = CommandBuilder::new(&shell);
        #[cfg(unix)]
        cmd.arg("-l");
        cmd.cwd(cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("PATH", crate::agent::child_path_env());

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| format!("Não consegui iniciar {shell}: {e}"))?;
        // Fecha o lado slave no processo pai para receber EOF limpo quando o shell encerrar.
        drop(pair.slave);
        let mut child_guard = Some(child);

        let mut reader = match pair.master.try_clone_reader() {
            Ok(r) => r,
            Err(e) => {
                if let Some(c) = child_guard.take() {
                    kill_and_reap_child(c);
                }
                return Err(format!("Não consegui ler do PTY: {e}"));
            }
        };
        let mut writer = match pair.master.take_writer() {
            Ok(w) => w,
            Err(e) => {
                if let Some(c) = child_guard.take() {
                    kill_and_reap_child(c);
                }
                return Err(format!("Não consegui escrever no PTY: {e}"));
            }
        };

        let parser = Arc::new(Mutex::new(vt100::Parser::new(rows, cols, SCROLLBACK_LINES)));
        let exited = Arc::new(AtomicBool::new(false));
        let parser_bg = Arc::clone(&parser);
        let exited_bg = Arc::clone(&exited);
        let generation = Arc::new(AtomicU64::new(0));
        let visible = Arc::new(AtomicBool::new(true));
        let (generation_bg, visible_bg) = (Arc::clone(&generation), Arc::clone(&visible));

        if let Err(e) = std::thread::Builder::new()
            .name(format!("slim-pty-{shell_name}"))
            .spawn(move || {
                let mut buf = [0u8; 8192];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => {
                            exited_bg.store(true, Ordering::Relaxed);
                            crate::agent::wake();
                            break;
                        }
                        Ok(n) => {
                            if let Ok(mut p) = parser_bg.lock() {
                                p.process(&buf[..n]);
                            }
                            generation_bg.fetch_add(1, Ordering::Release);
                            // Com a aba escondida ninguém vê a saída: a tela não é redesenhada por
                            // ela (ao voltar à aba, o quadro lê a tela do shell como estiver).
                            if visible_bg.load(Ordering::Acquire) {
                                crate::agent::wake();
                            }
                        }
                    }
                }
            })
        {
            if let Some(c) = child_guard.take() {
                kill_and_reap_child(c);
            }
            return Err(format!("Não consegui iniciar a thread do terminal: {e}"));
        }

        let (writer_tx, writer_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(128);
        if let Err(e) = std::thread::Builder::new()
            .name(format!("slim-pty-w-{shell_name}"))
            .spawn(move || {
                while let Ok(bytes) = writer_rx.recv() {
                    if writer.write_all(&bytes).is_err() || writer.flush().is_err() {
                        break;
                    }
                }
            })
        {
            if let Some(c) = child_guard.take() {
                kill_and_reap_child(c);
            }
            return Err(format!(
                "Não consegui iniciar a thread de escrita do terminal: {e}"
            ));
        }

        Ok(Self {
            id: NEXT_TERM_ID.fetch_add(1, Ordering::Relaxed),
            cwd: cwd.to_path_buf(),
            shell_name,
            parser,
            master: pair.master,
            writer_tx: Some(writer_tx),
            child: child_guard,
            exited,
            rows,
            cols,
            scroll_offset: 0,
            selection: None,
            selecting: false,
            pending_input: None,
            generation,
            visible,
            grid: None,
            detected_urls: (u64::MAX, Vec::new()),
        })
    }

    /// O app diz, a cada quadro, se a aba do terminal foi desenhada.
    pub fn set_visible(&self, visible: bool) {
        self.visible.store(visible, Ordering::Release);
    }

    fn touched(&self) {
        self.generation.fetch_add(1, Ordering::Release);
    }

    pub fn is_exited(&self) -> bool {
        self.exited.load(Ordering::Relaxed)
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        let rows = rows.max(MIN_ROWS);
        let cols = cols.max(MIN_COLS);
        if rows == self.rows && cols == self.cols {
            return;
        }
        self.rows = rows;
        self.cols = cols;
        let _ = self.master.resize(pty_size(rows, cols));
        if let Ok(mut p) = self.parser.lock() {
            p.set_size(rows, cols);
        }
        self.touched();
        self.selection = None;
    }

    fn reset_scroll(&mut self) {
        self.scroll_offset = 0;
        if let Ok(mut p) = self.parser.lock() {
            p.set_scrollback(0);
        }
        self.touched();
    }

    pub fn write_bytes(&mut self, bytes: &[u8]) {
        if bytes.is_empty() || self.is_exited() {
            return;
        }
        if self.scroll_offset > 0 {
            self.reset_scroll();
        }
        if let Some(tx) = &self.writer_tx {
            let _ = tx.try_send(bytes.to_vec());
        }
    }

    pub fn queue_text(&mut self, text: String) {
        self.pending_input = Some(text);
    }

    fn flush_pending(&mut self) {
        if let Some(text) = self.pending_input.take() {
            self.write_bytes(text.as_bytes());
        }
    }

    pub fn clear_screen(&mut self) {
        self.selection = None;
        self.reset_scroll();
        // Envia Ctrl+L para limpar a tela visível mantendo o prompt do shell sincronizado.
        self.write_bytes(b"\x0c");
    }

    /// O que "Copiar" leva: a seleção ou, sem ela, a tela visível.
    pub fn copy_text(&self) -> String {
        self.selected_text().unwrap_or_else(|| self.visible_text())
    }

    fn selected_text(&self) -> Option<String> {
        let ((r0, c0), (r1, c1)) = self.selection?;
        let (sr, sc, er, ec) = normalize_selection((r0, c0), (r1, c1));
        if sr == er && sc == ec {
            return None;
        }
        let p = self.parser.lock().ok()?;
        let screen = p.screen();
        Some(screen.contents_between(sr, sc, er, ec))
    }

    fn visible_text(&self) -> String {
        self.parser
            .lock()
            .map(|p| p.screen().contents())
            .unwrap_or_default()
    }

    /// URLs locais (`localhost`, `127.0.0.1`, `0.0.0.0`, `[::1]`) presentes na tela visível.
    /// Só reanalisa quando `generation` muda — em quadros ociosos custa O(1).
    pub fn local_urls(&mut self) -> &[String] {
        let generation = self.generation.load(Ordering::Acquire);
        if self.detected_urls.0 != generation {
            let text = self.visible_text();
            self.detected_urls = (generation, extract_local_urls(&text));
        }
        &self.detected_urls.1
    }

    pub fn recent_output(&self, max_lines: usize) -> String {
        if let Some(sel) = self.selected_text()
            && !sel.trim().is_empty()
        {
            return sel.trim_end().to_string();
        }
        let text = self.visible_text();
        let mut lines: Vec<&str> = text.lines().collect();
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        let start = lines.len().saturating_sub(max_lines);
        lines[start..].join("\n")
    }
}

pub enum TermUiAction {
    None,
    Restart,
    Copied,
    SendToAgent(String),
}

/// Desenha o terminal interativo real dentro da área disponível da aba Terminal.
pub fn show_terminal(
    ui: &mut Ui,
    session: &mut TerminalSession,
    p: &Palette,
    request_focus: bool,
) -> TermUiAction {
    let mut action = TermUiAction::None;
    session.flush_pending();

    let bg = p.code_bg;
    let fg_default = p.ink;
    let term_id = Id::unique(("pty-terminal", session.id));

    let outer = ui.available_rect_before_wrap();
    let resp = ui.interact(outer, term_id, Sense::click_and_drag());
    if request_focus || resp.clicked() || resp.drag_started() {
        ui.memory_mut(|m| m.request_focus(term_id));
    }
    let focused = ui.memory(|m| m.has_focus(term_id));
    if focused {
        // Impede o egui de roubar Tab, setas e Esc quando o terminal está focado.
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                term_id,
                EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            );
        });
    }

    // Um poço no painel: o fundo já o separa do resto, e o contorno só marca o foco do teclado.
    let stroke = if focused {
        Stroke::new(1.0, p.border_strong)
    } else {
        Stroke::NONE
    };
    ui.painter().rect(
        outer,
        CornerRadius::same(theme::RADIUS_M),
        bg,
        stroke,
        egui::StrokeKind::Inside,
    );

    let pad = Margin::symmetric(10, 8);
    let canvas = Rect::from_min_max(
        Pos2::new(
            outer.left() + f32::from(pad.left),
            outer.top() + f32::from(pad.top),
        ),
        Pos2::new(
            (outer.right() - f32::from(pad.right)).max(outer.left() + 40.0),
            (outer.bottom() - f32::from(pad.bottom)).max(outer.top() + 40.0),
        ),
    );

    let mono = FontId::monospace(theme::MONO);
    let cell_w = ui
        .painter()
        .layout_no_wrap("M".to_owned(), mono.clone(), fg_default)
        .size()
        .x
        .max(6.0);
    let cell_h = (theme::MONO * 1.45).round().max(14.0);
    let cols = ((canvas.width() / cell_w).floor() as u16).max(MIN_COLS);
    let rows = ((canvas.height() / cell_h).floor() as u16).max(MIN_ROWS);
    session.resize(rows, cols);

    // Seleção de texto por clique e arraste.
    let pos_to_cell = |pos: Pos2| -> (u16, u16) {
        let c = (((pos.x - canvas.left()) / cell_w).floor().max(0.0) as u16)
            .min(cols.saturating_sub(1));
        let r =
            (((pos.y - canvas.top()) / cell_h).floor().max(0.0) as u16).min(rows.saturating_sub(1));
        (r, c)
    };
    if resp.drag_started()
        && let Some(pos) = resp.interact_pointer_pos()
    {
        let start = pos_to_cell(pos);
        session.selection = Some((start, start));
        session.selecting = true;
    } else if session.selecting
        && resp.dragged()
        && let Some(pos) = resp.interact_pointer_pos()
    {
        if let Some((start, _)) = session.selection {
            session.selection = Some((start, pos_to_cell(pos)));
        }
    } else if resp.drag_stopped() {
        session.selecting = false;
    } else if resp.clicked() {
        session.selection = None;
    }

    // Rolagem do histórico (scrollback) com a roda do mouse / trackpad.
    if resp.hovered() {
        let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll_y.abs() > 0.5 {
            let lines = ((scroll_y.abs() / cell_h).ceil() as usize).max(1);
            let alt = session
                .parser
                .lock()
                .map(|p| p.screen().alternate_screen())
                .unwrap_or(false);
            if alt {
                let seq = if scroll_y > 0.0 { b"\x1b[A" } else { b"\x1b[B" };
                for _ in 0..lines.min(5) {
                    session.write_bytes(seq);
                }
            } else if let Ok(mut p) = session.parser.lock() {
                if scroll_y > 0.0 {
                    session.scroll_offset = (session.scroll_offset + lines).min(SCROLLBACK_LINES);
                } else {
                    session.scroll_offset = session.scroll_offset.saturating_sub(lines);
                }
                p.set_scrollback(session.scroll_offset);
                // Ajusta ao limite real de scrollback disponível.
                session.scroll_offset = p.screen().scrollback();
                session.generation.fetch_add(1, Ordering::Release);
            }
        }
    }

    // Entrada de teclado quando o terminal está focado.
    if focused {
        let (app_cursor, bracketed) = session
            .parser
            .lock()
            .map(|p| {
                (
                    p.screen().application_cursor(),
                    p.screen().bracketed_paste(),
                )
            })
            .unwrap_or((false, false));

        let events = ui.input(|i| i.events.clone());
        let mut to_send: Vec<u8> = Vec::new();
        let mut copy_sel = false;
        let mut restart_on_enter = false;

        for ev in events {
            match ev {
                Event::Copy => {
                    if session.selected_text().is_some() {
                        copy_sel = true;
                    }
                }
                Event::Paste(text) => {
                    if !text.is_empty() {
                        if bracketed {
                            to_send.extend_from_slice(b"\x1b[200~");
                            to_send.extend_from_slice(text.as_bytes());
                            to_send.extend_from_slice(b"\x1b[201~");
                        } else {
                            to_send.extend_from_slice(text.as_bytes());
                        }
                    }
                }
                Event::Text(text) => {
                    if !text.is_empty() {
                        to_send.extend_from_slice(text.as_bytes());
                    }
                }
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    if session.is_exited() && key == Key::Enter && !modifiers.any() {
                        restart_on_enter = true;
                        continue;
                    }
                    // ⌘C copia seleção quando há texto selecionado; sem seleção deixa quieto.
                    if modifiers.mac_cmd && key == Key::C && session.selected_text().is_some() {
                        copy_sel = true;
                        continue;
                    }
                    // Atalhos com ⌘ ficam para o app (exceto ⌘V que chega como Event::Paste).
                    if modifiers.mac_cmd {
                        continue;
                    }
                    if let Some(bytes) = encode_key(key, modifiers, app_cursor) {
                        to_send.extend_from_slice(&bytes);
                    }
                }
                _ => {}
            }
        }

        if copy_sel && let Some(sel) = session.selected_text() {
            ui.ctx().copy_text(sel);
            action = TermUiAction::Copied;
        }
        if restart_on_enter {
            action = TermUiAction::Restart;
        } else if !to_send.is_empty() {
            session.selection = None;
            session.write_bytes(&to_send);
        }
    }

    // Desenho da grade VT100 (1 LayoutJob por linha + retângulos mesclados de fundo). A grade
    // montada vale enquanto a tela do shell, a seleção, o foco e as cores forem os mesmos.
    let painter = ui.painter().with_clip_rect(canvas.expand(2.0));
    let sel_norm = session.selection.map(|(a, b)| normalize_selection(a, b));
    let sel_bg = p.accent.gamma_multiply(0.35);
    let exited = session.is_exited();
    let key = GridKey {
        // Lido antes da tela do shell: saída que chegar no meio só faz a grade ser refeita de novo.
        generation: session.generation.load(Ordering::Acquire),
        rows,
        cols,
        sel: sel_norm,
        focused,
        exited,
        scroll: session.scroll_offset,
        colors: [bg, fg_default, sel_bg, p.text2],
        dark: p.dark,
        ppp: ui.ctx().pixels_per_point().to_bits(),
        cell_h: cell_h.to_bits(),
    };
    if session.grid.as_ref().is_none_or(|g| g.key != key) {
        session.grid = build_grid(session, key, &mono, cell_h).map(|(jobs, bgs, hollow)| {
            // A trava da tela do shell já foi solta: medir o texto não segura quem lê o PTY.
            let lines = jobs
                .into_iter()
                .map(|(r, job)| (r, painter.layout_job(job)))
                .collect();
            Grid {
                key,
                lines,
                bgs,
                hollow,
            }
        });
    }
    if let Some(grid) = &session.grid {
        for &(r, c0, c1, color) in &grid.bgs {
            let y = canvas.top() + f32::from(r) * cell_h;
            let (x0, x1) = (
                canvas.left() + f32::from(c0) * cell_w,
                canvas.left() + f32::from(c1) * cell_w,
            );
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(x0, y), Pos2::new(x1, y + cell_h)),
                0.0,
                color,
            );
        }
        for (r, galley) in &grid.lines {
            painter.galley(
                Pos2::new(canvas.left(), canvas.top() + f32::from(*r) * cell_h),
                galley.clone(),
                fg_default,
            );
        }
        // Cursor vazado quando o terminal não está focado.
        if let Some((cur_r, cur_c)) = grid.hollow {
            let x = canvas.left() + f32::from(cur_c) * cell_w;
            let y = canvas.top() + f32::from(cur_r) * cell_h;
            painter.rect_stroke(
                Rect::from_min_size(Pos2::new(x, y), Vec2::new(cell_w, cell_h)),
                0.0,
                Stroke::new(1.0, p.text2),
                egui::StrokeKind::Inside,
            );
        }
    }

    // O estado que a aba não mostra, no canto da tela do shell: encerrado, ou quanto a rolagem subiu.
    let status = if exited {
        Some("encerrado".to_owned())
    } else if session.scroll_offset > 0 {
        Some(format!("↑ {} linhas", session.scroll_offset))
    } else {
        None
    };
    if let Some(text) = status {
        let galley =
            ui.painter()
                .layout_no_wrap(text, FontId::proportional(theme::FS_CAPTION), p.text3);
        let pad = Vec2::new(theme::SPACE_S, theme::SPACE_XXS);
        let tag = Rect::from_min_size(
            Pos2::new(
                outer.right() - theme::SPACE_M - galley.size().x - 2.0 * pad.x,
                outer.top() + theme::SPACE_S,
            ),
            galley.size() + 2.0 * pad,
        );
        ui.painter()
            .rect_filled(tag, CornerRadius::same(theme::RADIUS_XS), p.raised);
        ui.painter().galley(tag.min + pad, galley, p.text3);
    }

    action
}

/// O texto de cada linha e os fundos, lidos da tela do shell com a trava presa só durante a
/// leitura. Os fundos saem na ordem em que eram pintados (por linha, da esquerda para a direita).
#[allow(clippy::type_complexity)]
fn build_grid(
    session: &TerminalSession,
    key: GridKey,
    mono: &FontId,
    cell_h: f32,
) -> Option<(
    Vec<(u16, egui::text::LayoutJob)>,
    Vec<(u16, u16, u16, Color32)>,
    Option<(u16, u16)>,
)> {
    let [bg, fg_default, sel_bg, _] = key.colors;
    let (rows, cols, focused) = (key.rows, key.cols, key.focused);
    let parser = session.parser.lock().ok()?;
    let screen = parser.screen();
    let (cur_r, cur_c) = screen.cursor_position();
    let show_cursor = !screen.hide_cursor() && key.scroll == 0 && !key.exited;
    let mut jobs = Vec::with_capacity(usize::from(rows));
    let mut bgs: Vec<(u16, u16, u16, Color32)> = Vec::new();
    let mut run_text = String::new();
    for r in 0..rows {
        let mut job = egui::text::LayoutJob::default();
        run_text.clear();
        let mut run_fg: Option<Color32> = None;
        let mut run_underline = false;
        let mut bg_start: Option<(u16, Color32)> = None;

        let flush_text =
            |job: &mut egui::text::LayoutJob, text: &mut String, fg: Color32, underline: bool| {
                if text.is_empty() {
                    return;
                }
                let mut fmt = egui::TextFormat::simple(mono.clone(), fg);
                fmt.line_height = Some(cell_h);
                if underline {
                    fmt.underline = Stroke::new(1.0, fg);
                }
                job.append(text, 0.0, fmt);
                text.clear();
            };

        for c in 0..cols {
            let Some(cell) = screen.cell(r, c) else {
                continue;
            };
            if cell.is_wide_continuation() {
                continue;
            }
            let is_selected = key
                .sel
                .is_some_and(|(sr, sc, er, ec)| cell_in_selection(r, c, sr, sc, er, ec));
            let is_cursor_cell = show_cursor && focused && r == cur_r && c == cur_c;

            let mut fg = map_color(cell.fgcolor(), fg_default, key.dark, cell.bold());
            let mut cell_bg = match cell.bgcolor() {
                vt100::Color::Default => None,
                other => Some(map_color(other, bg, key.dark, false)),
            };
            if cell.inverse() {
                let old_fg = fg;
                fg = cell_bg.unwrap_or(bg);
                cell_bg = Some(old_fg);
            }
            if is_cursor_cell {
                fg = bg;
                cell_bg = Some(fg_default);
            } else if is_selected {
                cell_bg = Some(sel_bg);
            }

            // Fundo mesclado por trecho contínuo da mesma cor.
            match (bg_start, cell_bg) {
                (Some((_, cur_color)), Some(next_color)) if cur_color == next_color => {}
                (Some((c0, color)), next) => {
                    bgs.push((r, c0, c, color));
                    bg_start = next.map(|n| (c, n));
                }
                (None, Some(next_color)) => bg_start = Some((c, next_color)),
                (None, None) => {}
            }

            let ul = cell.underline();
            if run_fg != Some(fg) || run_underline != ul {
                if let Some(prev_fg) = run_fg {
                    flush_text(&mut job, &mut run_text, prev_fg, run_underline);
                }
                run_fg = Some(fg);
                run_underline = ul;
            }
            // A célula vazia (a maioria) não monta texto nenhum: `contents()` aloca a cada chamada.
            if cell.has_contents() {
                run_text.push_str(&cell.contents());
            } else {
                run_text.push(' ');
            }
        }

        if let Some((c0, color)) = bg_start {
            bgs.push((r, c0, cols, color));
        }
        if let Some(prev_fg) = run_fg {
            flush_text(&mut job, &mut run_text, prev_fg, run_underline);
        }
        if !job.is_empty() {
            jobs.push((r, job));
        }
    }
    let hollow =
        (show_cursor && !focused && cur_r < rows && cur_c < cols).then_some((cur_r, cur_c));
    Some((jobs, bgs, hollow))
}

fn default_shell() -> String {
    #[cfg(unix)]
    {
        crate::util::user_shell()
    }
    #[cfg(windows)]
    {
        std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into())
    }
}

fn normalize_selection(a: (u16, u16), b: (u16, u16)) -> (u16, u16, u16, u16) {
    if a <= b {
        (a.0, a.1, b.0, b.1)
    } else {
        (b.0, b.1, a.0, a.1)
    }
}

fn cell_in_selection(r: u16, c: u16, sr: u16, sc: u16, er: u16, ec: u16) -> bool {
    (sr, sc) <= (r, c) && (r, c) <= (er, ec)
}

/// Traduz teclas especiais e atalhos `Ctrl`/`Alt` para sequências ANSI/VT100 enviadas ao PTY.
fn encode_key(key: Key, mods: Modifiers, app_cursor: bool) -> Option<Vec<u8>> {
    if mods.ctrl
        && let Some(ctrl_byte) = ctrl_key_byte(key)
    {
        return Some(vec![ctrl_byte]);
    }
    if mods.alt {
        match key {
            Key::Backspace => return Some(vec![0x1b, 0x7f]),
            Key::ArrowLeft => return Some(b"\x1bb".to_vec()),
            Key::ArrowRight => return Some(b"\x1bf".to_vec()),
            _ => {}
        }
    }
    let bytes: &[u8] = match key {
        Key::Enter => b"\r",
        Key::Backspace => b"\x7f",
        Key::Tab if mods.shift => b"\x1b[Z",
        Key::Tab => b"\t",
        Key::Escape => b"\x1b",
        Key::ArrowUp => {
            if app_cursor {
                b"\x1bOA"
            } else {
                b"\x1b[A"
            }
        }
        Key::ArrowDown => {
            if app_cursor {
                b"\x1bOB"
            } else {
                b"\x1b[B"
            }
        }
        Key::ArrowRight => {
            if app_cursor {
                b"\x1bOC"
            } else {
                b"\x1b[C"
            }
        }
        Key::ArrowLeft => {
            if app_cursor {
                b"\x1bOD"
            } else {
                b"\x1b[D"
            }
        }
        Key::Home => b"\x1b[H",
        Key::End => b"\x1b[F",
        Key::Insert => b"\x1b[2~",
        Key::Delete => b"\x1b[3~",
        Key::PageUp => b"\x1b[5~",
        Key::PageDown => b"\x1b[6~",
        Key::F1 => b"\x1bOP",
        Key::F2 => b"\x1bOQ",
        Key::F3 => b"\x1bOR",
        Key::F4 => b"\x1bOS",
        Key::F5 => b"\x1b[15~",
        Key::F6 => b"\x1b[17~",
        Key::F7 => b"\x1b[18~",
        Key::F8 => b"\x1b[19~",
        Key::F9 => b"\x1b[20~",
        Key::F10 => b"\x1b[21~",
        Key::F11 => b"\x1b[23~",
        Key::F12 => b"\x1b[24~",
        _ => return None,
    };
    Some(bytes.to_vec())
}

fn ctrl_key_byte(key: Key) -> Option<u8> {
    if let &[b @ b'A'..=b'Z'] = key.name().as_bytes() {
        return Some(b & 0x1f);
    }
    match key {
        Key::OpenBracket => Some(0x1b),
        Key::Backslash => Some(0x1c),
        Key::CloseBracket => Some(0x1d),
        _ => None,
    }
}

fn map_color(color: vt100::Color, default: Color32, dark: bool, bold_bright: bool) -> Color32 {
    match color {
        vt100::Color::Default => default,
        vt100::Color::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
        vt100::Color::Idx(mut idx) => {
            if bold_bright && idx < 8 {
                idx += 8;
            }
            ansi_256_color(idx, dark)
        }
    }
}

fn ansi_256_color(idx: u8, dark: bool) -> Color32 {
    // Paleta ANSI 16 cores ajustada para contraste limpo em tema escuro e claro.
    const DARK16: [(u8, u8, u8); 16] = [
        (0x28, 0x2a, 0x30),
        (0xe0, 0x6c, 0x75),
        (0x98, 0xc3, 0x79),
        (0xe5, 0xc0, 0x7b),
        (0x61, 0xaf, 0xef),
        (0xc6, 0x78, 0xdd),
        (0x56, 0xb6, 0xc2),
        (0xd8, 0xdc, 0xe4),
        (0x6c, 0x73, 0x80),
        (0xf2, 0x8b, 0x94),
        (0xb4, 0xdc, 0x96),
        (0xf2, 0xd2, 0x94),
        (0x84, 0xc4, 0xf8),
        (0xd8, 0x9b, 0xec),
        (0x78, 0xcf, 0xda),
        (0xf4, 0xf6, 0xfa),
    ];
    const LIGHT16: [(u8, u8, u8); 16] = [
        (0x1f, 0x23, 0x28),
        (0xc0, 0x39, 0x2b),
        (0x2e, 0x7d, 0x32),
        (0x9a, 0x67, 0x00),
        (0x1f, 0x6f, 0xeb),
        (0x82, 0x50, 0xdf),
        (0x1b, 0x7c, 0x83),
        (0x57, 0x60, 0x6a),
        (0x6e, 0x77, 0x81),
        (0xd7, 0x3a, 0x49),
        (0x22, 0x86, 0x3a),
        (0xb0, 0x88, 0x00),
        (0x03, 0x66, 0xd6),
        (0x6f, 0x42, 0xc1),
        (0x31, 0x92, 0xaa),
        (0x24, 0x29, 0x2f),
    ];
    if idx < 16 {
        let (r, g, b) = if dark {
            DARK16[idx as usize]
        } else {
            LIGHT16[idx as usize]
        };
        return Color32::from_rgb(r, g, b);
    }
    if idx < 232 {
        let n = idx - 16;
        let levels = [0u8, 95, 135, 175, 215, 255];
        let r = levels[(n / 36) as usize];
        let g = levels[((n % 36) / 6) as usize];
        let b = levels[(n % 6) as usize];
        return Color32::from_rgb(r, g, b);
    }
    let v = 8 + (idx - 232) * 10;
    Color32::from_rgb(v, v, v)
}

/// Extrai URLs locais (`http(s)://(localhost|127.0.0.1|0.0.0.0|[::1]):<porta>[/caminho]`) de um
/// texto de terminal. Normaliza `0.0.0.0` para `localhost`, limpa pontuação à direita e remove
/// duplicatas mantendo as até 3 mais recentes.
pub fn extract_local_urls(text: &str) -> Vec<String> {
    const MAX_URLS: usize = 3;
    let mut found: Vec<String> = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        let rest = &text[i..];
        let Some(scheme_len) = match_scheme_prefix(rest) else {
            // Avança para o próximo caractere UTF-8 válido.
            i += rest.chars().next().map_or(1, char::len_utf8);
            continue;
        };
        let scheme = if scheme_len == 8 {
            "https://"
        } else {
            "http://"
        };
        let after_scheme = &rest[scheme_len..];

        let Some((host_len, norm_host)) = match_local_host(after_scheme) else {
            i += scheme_len;
            continue;
        };
        let after_host = &after_scheme[host_len..];
        if !after_host.starts_with(':') {
            i += scheme_len + host_len;
            continue;
        }
        let port_src = &after_host[1..];
        let port_digits = port_src.bytes().take_while(u8::is_ascii_digit).count();
        if port_digits == 0 || port_digits > 5 {
            i += scheme_len + host_len + 1;
            continue;
        }
        let Ok(port) = port_src[..port_digits].parse::<u16>() else {
            i += scheme_len + host_len + 1 + port_digits;
            continue;
        };
        if port == 0 {
            i += scheme_len + host_len + 1 + port_digits;
            continue;
        }
        let after_port = &port_src[port_digits..];
        let tail_len = if let Some(first) = after_port.chars().next() {
            if matches!(first, '/' | '?' | '#') {
                after_port
                    .find(|c: char| !is_url_tail_char(c))
                    .unwrap_or(after_port.len())
            } else if first.is_ascii_alphanumeric()
                || first == '.' && after_port[1..].starts_with(|c: char| c.is_ascii_alphanumeric())
            {
                // Rejeita lixo colado à porta (ex.: `:3000abc`).
                i += scheme_len + host_len + 1 + port_digits;
                continue;
            } else {
                0
            }
        } else {
            0
        };

        let raw_tail = &after_port[..tail_len];
        let clean_tail = raw_tail.trim_end_matches(['.', ',', ';', ':', ')', ']', '}', '\'', '"']);
        let url = format!("{scheme}{norm_host}:{port}{clean_tail}");
        if let Some(pos) = found.iter().position(|u| u == &url) {
            found.remove(pos);
        }
        found.push(url);
        i += scheme_len + host_len + 1 + port_digits + tail_len;
    }

    if found.len() > MAX_URLS {
        found.drain(..found.len() - MAX_URLS);
    }
    found
}

fn match_scheme_prefix(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    if b.get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"https://"))
    {
        Some(8)
    } else if b
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"http://"))
    {
        Some(7)
    } else {
        None
    }
}

fn match_local_host(s: &str) -> Option<(usize, &'static str)> {
    let b = s.as_bytes();
    if b.get(..9)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"localhost"))
    {
        Some((9, "localhost"))
    } else if s.starts_with("127.0.0.1") {
        Some((9, "127.0.0.1"))
    } else if s.starts_with("0.0.0.0") {
        Some((7, "localhost"))
    } else if s.starts_with("[::1]") {
        Some((5, "[::1]"))
    } else {
        None
    }
}

fn is_url_tail_char(c: char) -> bool {
    c.is_ascii()
        && !c.is_ascii_whitespace()
        && !c.is_ascii_control()
        && !matches!(c, '<' | '>' | '"' | '`' | '\\' | '|' | '^')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_control_navigation_and_application_cursor_keys() {
        assert_eq!(encode_key(Key::C, Modifiers::CTRL, false), Some(vec![0x03]));
        assert_eq!(encode_key(Key::D, Modifiers::CTRL, false), Some(vec![0x04]));
        assert_eq!(encode_key(Key::L, Modifiers::CTRL, false), Some(vec![0x0c]));
        assert_eq!(
            encode_key(Key::Enter, Modifiers::NONE, false),
            Some(b"\r".to_vec())
        );
        assert_eq!(
            encode_key(Key::Tab, Modifiers::SHIFT, false),
            Some(b"\x1b[Z".to_vec())
        );
        assert_eq!(
            encode_key(Key::ArrowUp, Modifiers::NONE, false),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(
            encode_key(Key::ArrowUp, Modifiers::NONE, true),
            Some(b"\x1bOA".to_vec())
        );
        assert_eq!(
            encode_key(Key::ArrowLeft, Modifiers::ALT, false),
            Some(b"\x1bb".to_vec())
        );
    }

    #[test]
    fn ansi_palette_and_selection_normalization_work() {
        assert_eq!(ansi_256_color(196, true), Color32::from_rgb(255, 0, 0));
        assert_eq!(ansi_256_color(232, true), Color32::from_rgb(8, 8, 8));
        assert_eq!(normalize_selection((3, 5), (1, 2)), (1, 2, 3, 5));
        assert!(cell_in_selection(2, 0, 1, 5, 3, 2));
        assert!(!cell_in_selection(1, 4, 1, 5, 3, 2));
        assert!(!cell_in_selection(3, 3, 1, 5, 3, 2));
    }

    #[test]
    fn pty_session_spawns_runs_command_and_renders_output() {
        let mut session = TerminalSession::spawn(&std::env::temp_dir(), 24, 80).expect("spawn PTY");
        session.write_bytes(b"echo SLIM_PTY_OK\r");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut saw = false;
        while std::time::Instant::now() < deadline {
            if session.visible_text().contains("SLIM_PTY_OK") {
                saw = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(
            saw,
            "PTY deve executar comandos reais e renderizar a saída: {}",
            session.visible_text()
        );
    }

    #[test]
    fn extract_local_urls_normalizes_trims_and_keeps_latest_three() {
        let log = "\
            ➜  Local:   http://0.0.0.0:3000/app.\n\
            ➜  API:     http://127.0.0.1:4000/v1; (ok)\n\
            ➜  Secure:  https://[::1]:8443/docs),\n\
            ignore https://example.com:8080 and http://localhost:0 and http://localhost:3000abc\n\
            reopened: \"http://localhost:3000/app\"\n\
            extra: http://localhost:5173/\n";
        let urls = extract_local_urls(log);
        assert_eq!(
            urls,
            vec![
                "https://[::1]:8443/docs",
                "http://localhost:3000/app",
                "http://localhost:5173/",
            ]
        );
    }
}
