use crate::app::*;
/// Bloco de código sem faixa superior (onde já há outro botão de copiar, como na saída das
/// ferramentas). Linhas longas rolam na horizontal em vez de quebrar; blocos longos recolhem após
/// o fim do streaming.
pub(in crate::app) fn code_block(ui: &mut Ui, text: &str, p: &Palette) {
    code_block_styled(ui, text, None, p, ui.next_auto_id(), false, false);
}

pub(in crate::app) fn record_caret_sink(ui: &Ui, galley: &egui::Galley, at: Vec2) {
    if ui.data(|d| d.get_temp::<Option<egui::Rect>>(caret_sink_id()).is_some()) {
        let caret_local = galley.pos_from_cursor(galley.end());
        set_temp(ui.ctx(), caret_sink_id(), Some(caret_local.translate(at)));
    }
}

pub(in crate::app) fn push_find_rects(
    ui: &Ui,
    galley: &egui::Galley,
    at: Vec2,
    p: &Palette,
    shapes: &mut Vec<egui::Shape>,
) {
    if let Some(q) = ui.data(|d| d.get_temp::<String>(find_highlight_id())) {
        let mark = search_mark(p);
        shapes.extend(find_match_rects(galley, &q).into_iter().map(|r| {
            egui::Shape::rect_filled(r.translate(at), CornerRadius::same(theme::RADIUS_XS), mark)
        }));
    }
}

fn paint_code_galley(
    ui: &mut Ui,
    galley: std::sync::Arc<egui::Galley>,
    wrap: bool,
    p: &Palette,
    streaming: bool,
) -> egui::Response {
    let slot = ui.painter().add(egui::Shape::Noop);
    let label = if wrap {
        egui::Label::new(galley.clone()).wrap().selectable(true)
    } else {
        egui::Label::new(galley.clone()).extend().selectable(true)
    };
    let resp = ui.add(label);
    let at = resp.rect.min.to_vec2();
    if streaming {
        record_caret_sink(ui, &galley, at);
    }
    let mut shapes = Vec::new();
    push_find_rects(ui, &galley, at, p, &mut shapes);
    if !shapes.is_empty() {
        ui.painter().set(slot, egui::Shape::Vec(shapes));
    }
    resp
}

pub(in crate::app) fn code_block_styled(
    ui: &mut Ui,
    text: &str,
    copy: Option<&str>,
    p: &Palette,
    base_id: Id,
    streaming: bool,
    rich_bg: bool,
) {
    const COLLAPSE_AT: usize = 28;
    const PREVIEW_LINES: usize = 20;
    // "```rust:src/app.rs" (ou só "```src/app.rs"): a linguagem e o arquivo de onde o trecho veio.
    let (lang, file) = code_info(copy.unwrap_or(""));
    let wrap_id = base_id.with("quebra-linhas");
    let exp_id = base_id.with("expandido");
    let wrap = temp_flag(ui, wrap_id);
    let total_lines = text.lines().count();
    let can_fold = !streaming && total_lines > COLLAPSE_AT;
    let mut expanded = temp_flag(ui, exp_id);
    let shown_text = if can_fold && !expanded {
        let mut end = 0usize;
        for (idx, line) in text.split_inclusive('\n').enumerate() {
            end += line.len();
            if idx + 1 >= PREVIEW_LINES {
                break;
            }
        }
        let fold_hit = ui.data(|d| {
            d.get_temp::<String>(find_highlight_id()).is_some_and(|q| {
                let ql = q.to_lowercase();
                !ql.is_empty() && text[end..].to_lowercase().contains(&ql)
            })
        });
        if fold_hit {
            expanded = true;
            text
        } else {
            text[..end].trim_end_matches('\n')
        }
    } else {
        text
    };
    // Trecho curto concluído: sem barra; os mesmos botões flutuam no canto ao passar o mouse.
    // Durante o streaming, mostra barra logo para evitar salto de 28px na linha 3.
    let bare = !streaming && copy.is_some() && total_lines <= CODE_BARE_LINES;
    let copied_id = base_id.with("copiado-at");
    let actions = |slot: &mut Ui, room: f32| {
        let now_t = slot.input(|i| i.time);
        let just_copied = slot
            .data(|d| d.get_temp::<f64>(copied_id))
            .is_some_and(|at| {
                let elapsed = now_t - at;
                if (0.0..1.4).contains(&elapsed) {
                    slot.ctx().request_repaint_after(Duration::from_millis(120));
                    true
                } else {
                    false
                }
            });
        let copy_resp = if just_copied {
            let (r, resp) = slot.allocate_exact_size(Vec2::splat(22.0), Sense::click());
            paint_icon(slot.painter(), r.center(), "✓", 14.0, p.success);
            resp.on_hover_text("Copiado!")
        } else {
            bar_icon(slot, "⧉", "Copiar", p)
        };
        if copy_resp.clicked() {
            slot.ctx().copy_text(text.to_owned());
            set_temp(slot.ctx(), copied_id, now_t);
        }
        let longest = shown_text
            .lines()
            .map(|l| l.chars().count())
            .max()
            .unwrap_or(0);
        let _ = code_wrap_toggle(
            slot,
            p,
            wrap_id,
            wrap,
            longest,
            theme::MONO,
            2.0 * BLOCK_PAD,
            room,
        );
        if let Some(cmd) = shell_command(lang, text)
            && bar_icon(slot, ">_", "Levar ao terminal do projeto (Enter roda)", p).clicked()
        {
            set_temp(slot.ctx(), terminal_request_id(), cmd);
        }
        if let Some(f) = file
            && bar_icon(slot, "↗", &format!("Abrir {f} no painel"), p).clicked()
        {
            set_temp(slot.ctx(), file_request_id(), f.to_string());
        }
    };
    let surface = theme::adaptive_surface(p, theme::SurfaceRole::CodeBlock, rich_bg, None);
    let bar_fill = p.surface.lerp_to_gamma(p.raised, 0.35);
    let block = block_frame_styled(ui, p, rich_bg, |ui| {
        if copy.is_some() && !bare {
            let name = if lang.is_empty() { "código" } else { lang };
            let title = match file {
                Some(f) if !lang.is_empty() => format!("{f} · {name} · {total_lines} linhas"),
                Some(f) => format!("{f} · {total_lines} linhas"),
                None => format!("{name} · {total_lines} linhas"),
            };
            code_bar(ui, p, &title, Some(bar_fill), p.text2, actions);
        }
        let mut job = code_job(shown_text, lang, p);
        let rows = shown_text.lines().count();
        let show_numbers = copy.is_some() && rows >= CODE_NUMBERS_FROM;
        let body_top = ui.cursor().top();
        let show_hscroll = |ui: &mut Ui, job| {
            let out = egui::ScrollArea::horizontal()
                .id_salt(base_id.with("h"))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(BLOCK_MARGIN)
                        .show(ui, |ui| {
                            let galley = ui.painter().layout_job(job);
                            paint_code_galley(ui, galley, false, p, streaming);
                        });
                });
            scroll_fades_x(ui, &out, surface.fill);
        };
        if wrap && show_numbers {
            let cell = cached_mono_cell(
                ui.painter(),
                FontId::monospace(theme::MONO),
                ui.ctx().pixels_per_point().to_bits(),
                ui.ctx().zoom_factor().to_bits(),
            );
            let digits = rows.max(1).to_string().len();
            let gutter_w = BLOCK_PAD + digits as f32 * cell + 10.0;
            job.wrap.max_width = (ui.available_width() - gutter_w - 2.0 * BLOCK_PAD).max(80.0);
            let galley = ui.painter().layout_job(job);
            let body_h =
                galley.size().y + f32::from(BLOCK_MARGIN.top) + f32::from(BLOCK_MARGIN.bottom);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let (gutter_r, _) =
                    ui.allocate_exact_size(Vec2::new(gutter_w, body_h), Sense::hover());
                ui.painter().vline(
                    gutter_r.right() - 0.5,
                    gutter_r.y_range(),
                    Stroke::new(1.0, p.border.gamma_multiply(0.7)),
                );
                let code_resp = egui::Frame::new()
                    .inner_margin(BLOCK_MARGIN)
                    .show(ui, |ui| {
                        paint_code_galley(ui, galley.clone(), true, p, streaming)
                    })
                    .inner;
                let num_font = FontId::monospace(theme::MONO);
                let num_color = p.text3.gamma_multiply(0.7);
                let code_top = code_resp.rect.top();
                let mut line_no = 1usize;
                let mut is_logical_start = true;
                for placed in &galley.rows {
                    if is_logical_start {
                        paint_text(
                            ui.painter(),
                            egui::pos2(gutter_r.right() - 10.0, code_top + placed.pos.y),
                            egui::Align2::RIGHT_TOP,
                            &line_no.to_string(),
                            num_font.clone(),
                            num_color,
                        );
                        line_no += 1;
                    }
                    is_logical_start = placed.ends_with_newline;
                }
            });
        } else if wrap {
            egui::Frame::new()
                .inner_margin(BLOCK_MARGIN)
                .show(ui, |ui| {
                    job.wrap.max_width = ui.available_width();
                    let galley = ui.painter().layout_job(job);
                    paint_code_galley(ui, galley, true, p, streaming);
                });
        } else if show_numbers {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let gutter_r = egui::Frame::new()
                    .inner_margin(Margin {
                        right: 10,
                        ..BLOCK_MARGIN
                    })
                    .show(ui, |ui| {
                        let num_job = line_numbers_job(
                            rows,
                            theme::MONO,
                            p.text3.gamma_multiply(0.7),
                            theme::MONO * 1.48,
                        );
                        ui.add(egui::Label::new(num_job).selectable(false));
                    })
                    .response
                    .rect;
                ui.painter().vline(
                    gutter_r.right() - 0.5,
                    gutter_r.y_range(),
                    Stroke::new(1.0, p.border.gamma_multiply(0.7)),
                );
                show_hscroll(ui, job);
            });
        } else {
            show_hscroll(ui, job);
        }
        let body_bottom = ui.cursor().top();
        if can_fold && !expanded && body_bottom - body_top > 36.0 {
            let fade_r = egui::Rect::from_min_max(
                egui::pos2(ui.min_rect().left() + 1.0, body_bottom - 28.0),
                egui::pos2(ui.min_rect().right() - 1.0, body_bottom),
            );
            paint_fade(ui.painter(), fade_r, surface.fill, false);
        }
        if can_fold {
            let (foot, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), CODE_BAR_H), Sense::hover());
            ui.painter()
                .hline(foot.x_range(), foot.top() + 0.5, Stroke::new(1.0, p.border));
            let label = if expanded {
                "Recolher".to_string()
            } else {
                format!("Mostrar todas as {total_lines} linhas")
            };
            child_in(
                ui,
                foot.shrink2(Vec2::new(BLOCK_PAD, 0.0)),
                Layout::left_to_right(Align::Center),
                |inner| {
                    if hand(text_link(inner, &label, theme::FS_CAPTION, p)).clicked() {
                        expanded = !expanded;
                        set_temp(inner.ctx(), exp_id, expanded);
                    }
                },
            );
        }
    });
    if bare {
        floating_actions(ui, block, base_id.with("ações"), surface.fill, |slot| {
            actions(slot, block.width())
        });
    }
}

pub(in crate::app) fn code_bar(
    ui: &mut Ui,
    p: &Palette,
    title: &str,
    fill: Option<Color32>,
    title_color: Color32,
    actions: impl FnOnce(&mut Ui, f32),
) {
    let (bar, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), CODE_BAR_H), Sense::hover());
    if let Some(bg) = fill {
        let top_r = theme::BLOCK_RADIUS.saturating_sub(1);
        ui.painter().rect_filled(
            bar,
            CornerRadius {
                nw: top_r,
                ne: top_r,
                sw: 0,
                se: 0,
            },
            bg,
        );
        if p.dark {
            let inset = f32::from(top_r);
            ui.painter().line_segment(
                [
                    egui::pos2(bar.left() + inset, bar.top() + 0.5),
                    egui::pos2(bar.right() - inset, bar.top() + 0.5),
                ],
                Stroke::new(1.0, Color32::from_white_alpha(0x12)),
            );
        }
    }
    ui.painter().hline(
        bar.x_range(),
        bar.bottom() - 0.5,
        Stroke::new(1.0, p.border),
    );
    let inner_shade = Color32::from_black_alpha(if p.dark { 0x26 } else { 0x0a });
    paint_fade_quad(
        ui.painter(),
        egui::Rect::from_min_max(
            egui::pos2(bar.left() + 1.0, bar.bottom()),
            egui::pos2(bar.right() - 1.0, bar.bottom() + 4.0),
        ),
        inner_shade,
        true,
        true,
    );
    let actions_r = child_in(
        ui,
        bar.shrink2(Vec2::new(theme::SPACE_XS, 0.0)),
        Layout::right_to_left(Align::Center),
        |slot| {
            slot.spacing_mut().item_spacing.x = theme::SPACE_XXS;
            actions(slot, bar.width());
            slot.min_rect()
        },
    );
    let title_x = bar.left() + BLOCK_PAD;
    let max_title_w = (actions_r.left() - title_x - 8.0).max(24.0);
    paint_elided(
        ui.painter(),
        egui::pos2(title_x, bar.center().y),
        title,
        FontId::proportional(theme::FS_CAPTION),
        title_color,
        max_title_w,
    );
}

#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn code_wrap_toggle(
    slot: &mut Ui,
    p: &Palette,
    wrap_id: Id,
    wrap: bool,
    longest_chars: usize,
    font_size: f32,
    pad_x: f32,
    room: f32,
) -> bool {
    let cell = cached_mono_cell(
        slot.painter(),
        FontId::monospace(font_size),
        slot.ctx().pixels_per_point().to_bits(),
        slot.ctx().zoom_factor().to_bits(),
    );
    let tip = if wrap {
        "Quebra de linha ativa (clique para rolar)"
    } else {
        "Quebrar linhas longas"
    };
    if wrap || longest_chars as f32 * cell + pad_x > room {
        let clicked = if wrap {
            hand(icon_toggle(slot, "☰", tip, p, true)).clicked()
        } else {
            bar_icon(slot, "☰", tip, p).clicked()
        };
        if clicked {
            let next = !wrap;
            set_temp(slot.ctx(), wrap_id, next);
            return next;
        }
    }
    wrap
}

pub(in crate::app) fn paint_check_or_icon(
    ui: &Ui,
    resp: &egui::Response,
    at: egui::Pos2,
    glyph: &str,
    icon_size: Option<f32>,
    color: Color32,
    success: Color32,
) {
    match (copy_check(ui, resp, glyph), icon_size) {
        (Some(t), sz) => paint_check(ui.painter(), at, sz.unwrap_or(15.0), t, success),
        (None, None) => paint_glyph(
            ui.painter(),
            egui::Rect::from_center_size(at, Vec2::splat(theme::ICON_BUTTON)),
            glyph,
            color,
        ),
        (None, Some(sz)) => paint_icon(ui.painter(), at, glyph, sz, color),
    }
}

/// Pedido de um bloco de código para levar um comando ao terminal do painel (o app atende
/// depois de desenhar a conversa).
pub(in crate::app) fn terminal_request_id() -> Id {
    Id::unique("levar-comando-ao-terminal")
}

/// O comando de um bloco de shell, pronto para o campo do terminal (de uma linha só): sem o
/// "$ " do prompt, sem comentários e com as linhas que terminam em barra invertida juntas. Quando o bloco mostra
/// prompts "$ ", só essas linhas são comando (o resto é saída). None quando não é shell, está
/// vazio ou tem mais de um comando.
pub(in crate::app) fn shell_command(lang: &str, text: &str) -> Option<String> {
    let lang = lang.trim().to_ascii_lowercase();
    if !matches!(
        lang.as_str(),
        "bash" | "sh" | "shell" | "zsh" | "fish" | "console" | "terminal"
    ) {
        return None;
    }
    let prompts = lang == "console" || text.lines().any(|l| l.trim_start().starts_with("$ "));
    let mut cmds: Vec<String> = Vec::new();
    let mut cur = String::new();
    for line in text.lines() {
        let l = line.trim();
        let l = if cur.is_empty() {
            match l.strip_prefix("$ ") {
                Some(c) => c.trim(),
                None if prompts || l.is_empty() || l.starts_with('#') => continue,
                None => l,
            }
        } else {
            l
        };
        match l.strip_suffix('\\') {
            Some(head) => {
                cur.push_str(head.trim_end());
                cur.push(' ');
            }
            None => {
                cur.push_str(l);
                cmds.push(std::mem::take(&mut cur).trim().to_string());
            }
        }
    }
    if !cur.trim().is_empty() {
        cmds.push(cur.trim().to_string());
    }
    cmds.retain(|c| !c.is_empty());
    if cmds.len() == 1 { cmds.pop() } else { None }
}

/// Altura da barra dos blocos (código, saída) e da faixa dos botões que flutuam nos blocos sem barra.
pub(in crate::app) const CODE_BAR_H: f32 = 28.0;
/// Até quantas linhas um bloco de código fica sem barra.
pub(in crate::app) const CODE_BARE_LINES: usize = 2;
/// Respiro do texto dentro dos blocos da conversa (código, saída): dos lados (o mesmo recuo do
/// rótulo da barra) e em cima e embaixo.
pub(in crate::app) const BLOCK_PAD: f32 = theme::SPACE_L;
pub(in crate::app) const BLOCK_MARGIN: Margin = Margin {
    left: BLOCK_PAD as i8,
    right: BLOCK_PAD as i8,
    top: theme::SPACE_M as i8,
    bottom: theme::SPACE_M as i8,
};

/// A partir de quantas linhas um bloco de código da resposta ganha os números.
pub(in crate::app) const CODE_NUMBERS_FROM: usize = 5;

/// "1" a "n", um por linha, alinhados pela direita (" 9", "10").
pub(in crate::app) fn line_numbers(n: usize) -> String {
    use std::fmt::Write;
    let w = n.to_string().len();
    // Um texto só, escrito direto (era uma `String` por linha, a cada quadro).
    let mut out = String::with_capacity(n * (w + 1));
    for k in 1..=n {
        if k > 1 {
            out.push('\n');
        }
        let _ = write!(out, "{k:>w$}");
    }
    out
}

fn line_numbers_job(
    rows: usize,
    font_size: f32,
    color: Color32,
    line_height: f32,
) -> egui::text::LayoutJob {
    type Key = (usize, u32, [u8; 4], u32);
    std::thread_local! {
        static CACHE: std::cell::RefCell<HashMap<Key, egui::text::LayoutJob>> =
            std::cell::RefCell::new(HashMap::new());
    }
    let key = (
        rows,
        font_size.to_bits(),
        color.to_array(),
        line_height.to_bits(),
    );
    CACHE.with(|c| {
        if let Some(hit) = c.borrow().get(&key) {
            return hit.clone();
        }
        let fmt = egui::TextFormat {
            font_id: FontId::monospace(font_size),
            color,
            line_height: Some(line_height),
            ..Default::default()
        };
        let job = egui::text::LayoutJob::single_section(line_numbers(rows), fmt);
        let mut map = c.borrow_mut();
        if map.len() >= 64 {
            map.clear();
        }
        map.insert(key, job.clone());
        job
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) enum Tok {
    Keyword,
    Str,
    Comment,
    Number,
    /// Tipo: nome com inicial maiúscula e os primitivos (famílias do C e Python), além de chaves JSON.
    Type,
    /// Função chamada (`nome(`, `macro!(`) e, no shell, o comando de cada linha.
    Func,
    /// Linhas adicionadas, removidas e cabeçalhos de hunk em blocos `diff`/`patch`.
    Add,
    Del,
    Hunk,
}

/// Primitivos que leem como tipo nas famílias do C.
pub(in crate::app) const PRIMITIVES: &[&str] = &[
    "bool", "char", "f32", "f64", "i8", "i16", "i32", "i64", "i128", "isize", "str", "u8", "u16",
    "u32", "u64", "u128", "usize", "int", "long", "short", "float", "double", "string", "number",
    "boolean", "any", "unknown",
];

/// Realce leve das linguagens comuns (famílias do C, do `#` e SQL): palavras-chave, textos entre
/// aspas (até o fim da linha), números, comentários, tipos e funções (no shell, o comando).
/// Devolve só os trechos coloridos, em bytes; linguagem desconhecida não tem realce.
pub(in crate::app) fn code_tokens(lang: &str, code: &str) -> Vec<(std::ops::Range<usize>, Tok)> {
    const C: &[&str] = &[
        "as",
        "async",
        "await",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "default",
        "do",
        "else",
        "enum",
        "export",
        "extends",
        "false",
        "fn",
        "for",
        "from",
        "func",
        "function",
        "if",
        "impl",
        "import",
        "in",
        "interface",
        "let",
        "loop",
        "match",
        "mod",
        "mut",
        "new",
        "nil",
        "null",
        "package",
        "pub",
        "return",
        "self",
        "Self",
        "static",
        "struct",
        "super",
        "switch",
        "this",
        "throw",
        "trait",
        "true",
        "try",
        "type",
        "typeof",
        "use",
        "var",
        "void",
        "where",
        "while",
        "yield",
    ];
    const HASH: &[&str] = &[
        "and", "as", "case", "class", "def", "do", "done", "elif", "else", "esac", "except",
        "export", "false", "False", "fi", "finally", "for", "from", "function", "if", "import",
        "in", "is", "lambda", "local", "None", "not", "or", "pass", "raise", "return", "then",
        "true", "True", "try", "while", "with", "yield",
    ];
    const SQL: &[&str] = &[
        "and", "as", "by", "create", "delete", "from", "group", "having", "insert", "into", "join",
        "left", "limit", "not", "null", "on", "or", "order", "select", "set", "table", "update",
        "values", "where",
    ];
    let lang = lang.trim().to_ascii_lowercase();
    if matches!(lang.as_str(), "diff" | "patch") {
        let mut out = Vec::new();
        let mut pos = 0usize;
        for chunk in code.split_inclusive('\n') {
            let line = chunk.trim_end_matches(['\r', '\n']);
            let tok = if line.starts_with("@@") || line.starts_with("diff ") {
                Some(Tok::Hunk)
            } else if line.starts_with("+++")
                || line.starts_with("---")
                || line.starts_with("index ")
            {
                Some(Tok::Comment)
            } else if line.starts_with('+') {
                Some(Tok::Add)
            } else if line.starts_with('-') {
                Some(Tok::Del)
            } else {
                None
            };
            if let Some(t) = tok
                && !line.is_empty()
            {
                out.push((pos..pos + line.len(), t));
            }
            pos += chunk.len();
        }
        return out;
    }
    // (comentário de linha, tem /* */, aspas, palavras-chave, a inicial maiúscula é tipo)
    let (line, block, quotes, words, typed): (&str, bool, &str, &[&str], bool) =
        match lang.as_str() {
            "rust" | "rs" => ("//", true, "\"", C, true),
            "json" | "jsonc" => ("//", true, "\"'`", C, false),
            "js" | "javascript" | "jsx" | "ts" | "typescript" | "tsx" | "c" | "h" | "cpp"
            | "c++" | "java" | "kotlin" | "kt" | "swift" | "go" | "cs" | "csharp" | "dart"
            | "scala" => ("//", true, "\"'`", C, true),
            "py" | "python" => ("#", false, "\"'`", HASH, true),
            "sh" | "bash" | "zsh" | "shell" | "console" | "toml" | "yaml" | "yml" | "ruby"
            | "rb" | "dockerfile" | "makefile" | "make" => ("#", false, "\"'`", HASH, false),
            "sql" => ("--", false, "\"'", SQL, false),
            _ => return Vec::new(),
        };
    let shell = matches!(lang.as_str(), "sh" | "bash" | "zsh" | "shell" | "console");
    let is_json = matches!(lang.as_str(), "json" | "jsonc");
    let is_py = matches!(lang.as_str(), "py" | "python");
    let is_js = matches!(
        lang.as_str(),
        "js" | "javascript" | "jsx" | "ts" | "typescript" | "tsx"
    );
    let ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let b = code.as_bytes();
    // No shell, a palavra que abre um comando: no começo da linha (depois do "$ " do prompt) ou
    // depois de `|`, `&`, `;` e `(`.
    let opens_command = |at: usize| {
        let mut j = at;
        while j > 0 && matches!(b[j - 1], b' ' | b'\t') {
            j -= 1;
        }
        if j > 0 && b[j - 1] == b'$' {
            j -= 1;
            while j > 0 && matches!(b[j - 1], b' ' | b'\t') {
                j -= 1;
            }
        }
        j == 0 || matches!(b[j - 1], b'\n' | b'|' | b'&' | b';' | b'(')
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let rest = &code[i..];
        let start = i;
        // `#` só abre comentário no começo de uma palavra (no shell, `$#` não é comentário).
        let tok = if rest.starts_with(line)
            && (line != "#" || i == 0 || b[i - 1].is_ascii_whitespace())
        {
            i += rest.find('\n').unwrap_or(rest.len());
            Tok::Comment
        } else if block && rest.starts_with("/*") {
            i += rest[2..].find("*/").map_or(rest.len(), |k| k + 4);
            Tok::Comment
        } else if quotes.as_bytes().contains(&b[i]) {
            let q = b[i];
            if is_py
                && (q == b'"' || q == b'\'')
                && b.get(i + 1) == Some(&q)
                && b.get(i + 2) == Some(&q)
            {
                let triple = if q == b'"' { "\"\"\"" } else { "'''" };
                i += 3;
                i += code[i..].find(triple).map_or(b.len() - i, |k| k + 3);
                Tok::Str
            } else {
                let multiline = is_js && q == b'`';
                i += 1;
                while i < b.len() && b[i] != q && (multiline || b[i] != b'\n') {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                if b.get(i) == Some(&q) {
                    i += 1;
                }
                if is_json && q == b'"' {
                    let mut j = i.min(b.len());
                    while j < b.len() && matches!(b[j], b' ' | b'\t') {
                        j += 1;
                    }
                    if b.get(j) == Some(&b':') {
                        Tok::Type
                    } else {
                        Tok::Str
                    }
                } else {
                    Tok::Str
                }
            }
        } else if ident(b[i]) {
            let number = b[i].is_ascii_digit();
            while i < b.len()
                && (ident(b[i])
                    || (number && b[i] == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit)))
            {
                i += 1;
            }
            let w = &code[start..i];
            let rest = &code[i..];
            if number {
                Tok::Number
            } else if words.iter().any(|k| {
                if lang == "sql" {
                    k.eq_ignore_ascii_case(w)
                } else {
                    *k == w
                }
            }) {
                Tok::Keyword
            } else if rest.starts_with('(')
                || rest.starts_with("!(")
                || (shell && opens_command(start))
            {
                Tok::Func
            } else if typed
                && (w.starts_with(|c: char| c.is_ascii_uppercase()) || PRIMITIVES.contains(&w))
            {
                Tok::Type
            } else {
                continue;
            }
        } else {
            i += rest.chars().next().map_or(1, char::len_utf8);
            continue;
        };
        // Escape no fim do texto pode pular além do fim.
        i = i.min(b.len());
        out.push((start..i, tok));
    }
    out
}

/// A cor de cada tipo de trecho do realce (o comentário fica no cinza do texto).
pub(in crate::app) fn tok_color(tok: Tok, p: &Palette) -> Color32 {
    let syn = theme::syntax(p);
    match tok {
        Tok::Keyword => syn.keyword,
        Tok::Str => syn.string,
        Tok::Comment => p.text3,
        Tok::Number => syn.number,
        Tok::Type => syn.ty,
        Tok::Func => syn.func,
        Tok::Add => p.success,
        Tok::Del => p.danger,
        Tok::Hunk => p.info,
    }
}

pub(in crate::app) fn cached_mono_cell(
    painter: &egui::Painter,
    font: FontId,
    ppp_bits: u32,
    zoom_bits: u32,
) -> f32 {
    let key = (font.size.to_bits(), ppp_bits, zoom_bits);
    std::thread_local! {
        static CELL: std::cell::RefCell<HashMap<(u32, u32, u32), f32>> =
            std::cell::RefCell::new(HashMap::new());
    }
    CELL.with(|c| {
        let mut map = c.borrow_mut();
        if let Some(&w) = map.get(&key) {
            return w;
        }
        if map.len() >= 16 {
            map.clear();
        }
        let w = painter
            .layout_no_wrap("0".repeat(10), font, Color32::PLACEHOLDER)
            .size()
            .x
            / 10.0;
        map.insert(key, w);
        w
    })
}

/// O código em monoespaçada, com as cores do realce (com cache limitado para não re-tokenizar a cada quadro).
pub(in crate::app) fn code_job(text: &str, lang: &str, p: &Palette) -> egui::text::LayoutJob {
    type Cache = HashMap<(u64, usize, u64, u64), (String, String, egui::text::LayoutJob)>;
    // Duas gerações: ao encher, a nova vira a velha em vez de tudo se perder, e o que segue em
    // uso é promovido de volta. O bloco em streaming não derruba o cache dos outros.
    std::thread_local! {
        static CACHE: std::cell::RefCell<[Cache; 2]> =
            std::cell::RefCell::new([HashMap::new(), HashMap::new()]);
    }
    let key = (text_sig(text), text.len(), text_sig(lang), palette_key(p));
    if let Some(hit) = CACHE.with(|c| {
        let [new, old] = &mut *c.borrow_mut();
        if let Some((s, l, job)) = new.get(&key) {
            return (s == text && l == lang).then(|| job.clone());
        }
        let entry = old
            .remove(&key)
            .filter(|(s, l, _)| s == text && l == lang)?;
        let job = entry.2.clone();
        new.insert(key, entry);
        Some(job)
    }) {
        return hit;
    }
    let job = code_job_sized(text, lang, p, theme::MONO, p.ink);
    CACHE.with(|c| {
        let [new, old] = &mut *c.borrow_mut();
        if new.len() >= 128 {
            *old = std::mem::take(new);
        }
        new.insert(key, (text.to_string(), lang.to_string(), job.clone()));
    });
    job
}
