use super::*;

/// Linhas roladas para fora de uma lista continuam no mapa de acessibilidade com o retângulo
/// inteiro, por cima do que está à vista (a busca, outras linhas): leitor de tela e automação
/// acertavam o item errado. Aqui o retângulo vira só a parte visível, e a linha escondida sai
/// do mapa. Vai depois do `widget_info`, que escreve o retângulo inteiro.
pub(in crate::app) fn ax_clip(ui: &Ui, resp: &egui::Response) {
    let Some(shown) = ax_visible(resp.rect, ui.clip_rect()) else {
        ui.ctx().accesskit_node_builder(resp.id, |b| b.set_hidden());
        return;
    };
    if shown != resp.rect {
        ui.ctx().accesskit_node_builder(resp.id, |b| {
            b.set_bounds(egui::accesskit::Rect {
                x0: shown.min.x.into(),
                y0: shown.min.y.into(),
                x1: shown.max.x.into(),
                y1: shown.max.y.into(),
            });
        });
    }
}

/// A parte de `r` dentro do recorte, ou None quando nada aparece.
pub(in crate::app) fn ax_visible(r: egui::Rect, clip: egui::Rect) -> Option<egui::Rect> {
    let shown = r.intersect(clip);
    shown.is_positive().then_some(shown)
}

/// Navegação por teclado numa lista de menu: ↑/↓ movem o destaque, Enter escolhe. Cada linha
/// navegável pede o seu número com `row`; a contagem do quadro anterior limita o cursor.
#[derive(Default)]
pub(in crate::app) struct ListNav {
    pub(in crate::app) cursor: Option<usize>,
    /// Linhas contadas no quadro anterior e no atual.
    pub(in crate::app) count: usize,
    pub(in crate::app) next: usize,
    /// Enter neste quadro (vale para a linha do cursor).
    pub(in crate::app) activate: bool,
    /// O cursor andou pelo teclado neste quadro: a linha dele rola para a vista.
    pub(in crate::app) moved: bool,
}

impl ListNav {
    /// Começo do quadro, com as teclas já consumidas.
    pub(in crate::app) fn begin(&mut self, up: bool, down: bool, enter: bool) {
        self.count = self.next;
        self.next = 0;
        if self.count == 0 {
            self.cursor = None;
        } else if let Some(c) = self.cursor
            && c >= self.count
        {
            self.cursor = Some(self.count - 1);
        }
        self.moved = false;
        if down && self.count > 0 {
            self.cursor = Some(self.cursor.map_or(0, |c| (c + 1).min(self.count - 1)));
            self.moved = true;
        }
        if up && self.count > 0 {
            self.cursor = Some(self.cursor.map_or(0, |c| c.saturating_sub(1)));
            self.moved = true;
        }
        self.activate = enter && self.cursor.is_some();
    }

    /// Reserva a próxima linha; devolve o número dela e se ela está com o destaque.
    pub(in crate::app) fn row(&mut self) -> (usize, bool) {
        let i = self.next;
        self.next += 1;
        (i, self.cursor == Some(i))
    }

    /// Depois de desenhar a linha `i`: o mouse que se mexe sobre ela leva o cursor junto, e a
    /// linha do cursor rola para a vista quando ele andou pelo teclado. Devolve se ela foi escolhida.
    pub(in crate::app) fn track(&mut self, ui: &Ui, i: usize, resp: &egui::Response) -> bool {
        ax_clip(ui, resp);
        if resp.hovered() && ui.input(|inp| inp.pointer.delta() != Vec2::ZERO) {
            self.cursor = Some(i);
        }
        let hot = self.cursor == Some(i);
        if hot && self.moved {
            resp.scroll_to_me(None);
        }
        resp.clicked() || (hot && self.activate)
    }
}

/// Campo de busca de menu, sem moldura: a lupa na mesma vertical dos ícones das linhas, botão ✕
/// discreto para limpar quando há texto e uma linha fina embaixo separando a busca da lista.
pub(in crate::app) fn menu_search(
    ui: &mut Ui,
    p: &Palette,
    text: &mut String,
    hint: &str,
) -> egui::Response {
    let has_text = !text.is_empty();
    let resp = ui.add(
        TextEdit::singleline(text)
            .frame(egui::Frame::NONE.inner_margin(Margin {
                left: (MENU_PAD + ICON + 9.0) as i8,
                right: if has_text { 30 } else { 10 },
                top: 10,
                bottom: 10,
            }))
            .desired_width(f32::INFINITY)
            .font(FontId::proportional(theme::FS_UI))
            .hint_text(RichText::new(hint).color(p.text3)),
    );
    paint_icon(
        ui.painter(),
        egui::pos2(
            resp.rect.left() + MENU_PAD + ICON / 2.0,
            resp.rect.center().y,
        ),
        "⌕",
        15.0,
        p.text3
            .lerp_to_gamma(p.text2, if resp.has_focus() { 1.0 } else { 0.0 }),
    );
    if has_text {
        let xr = egui::Rect::from_center_size(
            egui::pos2(resp.rect.right() - 16.0, resp.rect.center().y),
            Vec2::splat(20.0),
        );
        let xresp = ui.interact(xr, resp.id.with("clear"), Sense::click());
        let xh = anim(ui, xresp.id.with("hover"), xresp.hovered());
        if xh > 0.0 {
            ui.painter().rect_filled(
                xr,
                CornerRadius::same(theme::RADIUS_FULL),
                p.hover.gamma_multiply(xh),
            );
        }
        paint_icon(
            ui.painter(),
            xr.center(),
            "✕",
            11.0,
            p.text3.lerp_to_gamma(p.ink, xh),
        );
        if xresp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Limpar busca")
            .clicked()
        {
            text.clear();
            resp.request_focus();
        }
    }
    resp
}

/// Linha fina de lado a lado do menu, sem respiro (o respiro fica por conta de quem chama).
pub(in crate::app) fn menu_rule(ui: &mut Ui, p: &Palette) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    let full = egui::Rect::from_x_y_ranges(
        r.left() - theme::MENU_MARGIN as f32..=r.right() + theme::MENU_MARGIN as f32,
        r.y_range(),
    );
    ui.painter().rect_filled(full, CornerRadius::ZERO, p.border);
}

/// Esmaecimento em cima e embaixo de uma lista que rola, só do lado em que ainda há conteúdo.
pub(in crate::app) fn scroll_fades<R>(
    ui: &Ui,
    out: &egui::scroll_area::ScrollAreaOutput<R>,
    bg: Color32,
) {
    scroll_fades_h(ui, out, bg, 18.0);
}

/// Como `scroll_fades`, com a altura do degradê: as áreas grandes (a conversa, as Configurações)
/// pedem um mais longo, para o texto sumir aos poucos em vez de cortar.
pub(in crate::app) fn scroll_fades_h<R>(
    ui: &Ui,
    out: &egui::scroll_area::ScrollAreaOutput<R>,
    bg: Color32,
    h: f32,
) {
    let r = out.inner_rect;
    let hidden_below = out.content_size.y - out.state.clamped_offset().y - r.height();
    let top = (out.state.clamped_offset().y / h).clamp(0.0, 1.0);
    let bottom = (hidden_below / h).clamp(0.0, 1.0);
    let painter = ui.painter_at(r);
    if top > 0.0 {
        paint_fade(
            &painter,
            egui::Rect::from_min_size(r.min, Vec2::new(r.width(), h)),
            bg.gamma_multiply(top),
            true,
        );
    }
    if bottom > 0.0 {
        paint_fade(
            &painter,
            egui::Rect::from_min_size(
                egui::pos2(r.left(), r.bottom() - h),
                Vec2::new(r.width(), h),
            ),
            bg.gamma_multiply(bottom),
            false,
        );
    }
}

/// Retângulo em degradê: `color` de um lado, transparente do outro (`opaque_top` diz qual).
pub(in crate::app) fn paint_fade(
    painter: &egui::Painter,
    r: egui::Rect,
    color: Color32,
    opaque_top: bool,
) {
    let (a, b) = if opaque_top {
        (color, Color32::TRANSPARENT)
    } else {
        (Color32::TRANSPARENT, color)
    };
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(r.left_top(), a);
    mesh.colored_vertex(r.right_top(), a);
    mesh.colored_vertex(r.right_bottom(), b);
    mesh.colored_vertex(r.left_bottom(), b);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

/// Esmaecimento nas pontas esquerda e direita de uma faixa horizontal que rola.
pub(in crate::app) fn scroll_fades_x<R>(
    ui: &Ui,
    out: &egui::scroll_area::ScrollAreaOutput<R>,
    bg: Color32,
) {
    const W: f32 = 18.0;
    let r = out.inner_rect;
    let hidden_right = out.content_size.x - out.state.clamped_offset().x - r.width();
    let left = (out.state.clamped_offset().x / W).clamp(0.0, 1.0);
    let right = (hidden_right / W).clamp(0.0, 1.0);
    let painter = ui.painter_at(r);
    if left > 0.0 {
        paint_fade_x(
            &painter,
            egui::Rect::from_min_size(r.min, Vec2::new(W, r.height())),
            bg.gamma_multiply(left),
            true,
        );
    }
    if right > 0.0 {
        paint_fade_x(
            &painter,
            egui::Rect::from_min_size(egui::pos2(r.right() - W, r.top()), Vec2::new(W, r.height())),
            bg.gamma_multiply(right),
            false,
        );
    }
}

pub(in crate::app) fn paint_fade_x(
    painter: &egui::Painter,
    r: egui::Rect,
    color: Color32,
    opaque_left: bool,
) {
    let (a, b) = if opaque_left {
        (color, Color32::TRANSPARENT)
    } else {
        (Color32::TRANSPARENT, color)
    };
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(r.left_top(), a);
    mesh.colored_vertex(r.right_top(), b);
    mesh.colored_vertex(r.right_bottom(), b);
    mesh.colored_vertex(r.left_bottom(), a);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

/// Pílula discreta na divisória de um painel ao passar o mouse (indica arraste e duplo clique).
pub(in crate::app) fn paint_splitter_pill(
    ui: &Ui,
    ctx: &egui::Context,
    resize_id: Id,
    p: &Palette,
) {
    let Some(resp) = ctx.read_response(resize_id) else {
        return;
    };
    let h = anim(ui, resize_id.with("pill"), resp.hovered() || resp.dragged());
    if h <= 0.0 {
        return;
    }
    let c = resp.rect.center();
    let pill = egui::Rect::from_center_size(c, Vec2::new(3.0, 28.0));
    ui.painter().rect_filled(
        pill,
        CornerRadius::same(theme::RADIUS_XXS),
        p.text3.lerp_to_gamma(p.ink, h * 0.5).gamma_multiply(h),
    );
}

/// Multiplica a opacidade de um `Shape` já montado (usado na entrada suave da sessão escolhida).
pub(in crate::app) fn fade_shape(shape: &mut egui::Shape, alpha: f32) {
    match shape {
        egui::Shape::Rect(s) => {
            s.fill = s.fill.gamma_multiply(alpha);
            s.stroke.color = s.stroke.color.gamma_multiply(alpha);
        }
        egui::Shape::LineSegment { stroke, .. } => {
            stroke.color = stroke.color.gamma_multiply(alpha);
        }
        _ => {}
    }
}

/// Anel discreto de uso da janela de contexto no cabeçalho.
pub(in crate::app) fn paint_ctx_ring(
    painter: &egui::Painter,
    c: egui::Pos2,
    r: f32,
    share: f32,
    color: Color32,
    track: Color32,
) {
    painter.circle_stroke(c, r, Stroke::new(1.5, track));
    let n = ((share.clamp(0.0, 1.0) * 16.0).round() as usize).max(if share > 0.0 { 2 } else { 0 });
    if n < 2 {
        return;
    }
    let start = -std::f32::consts::FRAC_PI_2;
    let pts: Vec<egui::Pos2> = (0..=n)
        .map(|k| {
            let a = start + std::f32::consts::TAU * share.clamp(0.0, 1.0) * (k as f32 / n as f32);
            c + Vec2::new(a.cos(), a.sin()) * r
        })
        .collect();
    painter.add(egui::Shape::line(pts, Stroke::new(1.6, color)));
}

/// Realce de `/comando` no início e `@arquivo` no texto do campo de mensagem.
pub(in crate::app) fn composer_layout_job(
    text: &str,
    wrap_width: f32,
    font: &FontId,
    p: &Palette,
) -> egui::text::LayoutJob {
    use egui::text::{LayoutJob, TextFormat};
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width;
    let line_h = Some(font.size * theme::PROSE_LINE);
    let base = TextFormat {
        font_id: font.clone(),
        color: p.ink,
        line_height: line_h,
        ..Default::default()
    };
    let token = TextFormat {
        font_id: font.clone(),
        color: p.ink,
        line_height: line_h,
        background: p.hover.gamma_multiply(1.8),
        underline: Stroke::new(1.0, p.border_strong),
        ..Default::default()
    };
    let mut at = 0usize;
    let bytes = text.as_bytes();
    // Comando "/" no começo do texto (após espaços).
    let lead = text.len() - text.trim_start().len();
    if bytes.get(lead) == Some(&b'/') {
        if lead > 0 {
            job.append(&text[..lead], 0.0, base.clone());
        }
        let end = text[lead..]
            .find(char::is_whitespace)
            .map_or(text.len(), |i| lead + i);
        job.append(&text[lead..end], 0.0, token.clone());
        at = end;
    }
    while at < text.len() {
        let rest = &text[at..];
        let Some(rel) = rest.find('@') else {
            job.append(rest, 0.0, base.clone());
            break;
        };
        let pos = at + rel;
        let boundary = pos == 0 || text[..pos].ends_with(char::is_whitespace);
        let tail = &text[pos + 1..];
        let len = tail.find(char::is_whitespace).unwrap_or(tail.len());
        if boundary && len > 0 {
            if pos > at {
                job.append(&text[at..pos], 0.0, base.clone());
            }
            let end = pos + 1 + len;
            job.append(&text[pos..end], 0.0, token.clone());
            at = end;
        } else {
            job.append(&text[at..pos + 1], 0.0, base.clone());
            at = pos + 1;
        }
    }
    if text.is_empty() {
        job.append("", 0.0, base);
    }
    job
}

/// Argumentos de ferramenta em JSON formatados como pares `chave: valor` legíveis; cai em
/// `code_block` se não for um objeto JSON simples.
pub(in crate::app) fn tool_input_view(ui: &mut Ui, input: &str, p: &Palette) {
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(input)
    else {
        code_block(ui, input, None, p);
        return;
    };
    let rows: Vec<(&str, String)> = map
        .iter()
        .filter_map(|(k, v)| {
            let val = match v {
                serde_json::Value::Null => return None,
                serde_json::Value::String(s) if s.trim().is_empty() => return None,
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Bool(b) => b.to_string(),
                serde_json::Value::Number(n) => n.to_string(),
                other => other.to_string(),
            };
            Some((k.as_str(), val))
        })
        .collect();
    if rows.is_empty() {
        code_block(ui, input, None, p);
        return;
    }
    egui::Frame::new()
        .fill(p.code_bg)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(theme::BLOCK_RADIUS))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            for (k, v) in rows {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(
                        RichText::new(k)
                            .font(FontId::monospace(theme::MONO_SMALL))
                            .color(p.text3),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(v)
                                .font(FontId::monospace(theme::MONO_SMALL))
                                .color(p.ink),
                        )
                        .wrap()
                        .selectable(true),
                    );
                });
            }
        });
}

/// Extensão em minúsculas extraída do caminho/nome de arquivo.
pub(in crate::app) fn lower_ext(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// Metadados unificados por extensão: `(lang, ícone, tom na paleta, entra em file_ref)`.
pub(in crate::app) fn ext_meta(ext: &str) -> (&'static str, &'static str, Option<usize>, bool) {
    match ext {
        "rs" => ("rs", "📄", Some(1), true),
        "swift" => ("swift", "📄", Some(0), true),
        "kt" => ("kt", "📄", Some(0), true),
        "java" => ("java", "📄", Some(0), true),
        "go" => ("go", "📄", Some(0), true),
        "c" => ("c", "📄", Some(0), true),
        "h" => ("c", "📄", Some(0), true),
        "cpp" | "hpp" => ("cpp", "📄", Some(0), true),
        "rb" => ("rb", "📄", Some(0), true),
        "cc" | "cxx" => ("cpp", "📄", Some(0), false),
        "cs" => ("", "📄", Some(0), false),
        "js" | "mjs" => ("js", "📄", Some(4), true),
        "cjs" => ("js", "📄", Some(4), false),
        "jsx" => ("jsx", "📄", Some(4), true),
        "ts" => ("ts", "📄", Some(4), true),
        "tsx" => ("tsx", "📄", Some(4), true),
        "mts" | "cts" => ("ts", "📄", Some(4), false),
        "py" => ("py", "📄", Some(3), true),
        "sh" => ("sh", ">_", Some(3), true),
        "bash" | "zsh" => ("sh", ">_", Some(3), false),
        "fish" | "ps1" => ("", ">_", Some(3), false),
        "json" => ("json", "⚙", Some(2), true),
        "jsonc" => ("json", "📄", Some(2), false),
        "toml" => ("toml", "⚙", Some(2), true),
        "yaml" | "yml" => ("yaml", "⚙", Some(2), true),
        "lock" => ("", "⚙", Some(2), true),
        "ini" | "env" => ("", "⚙", Some(2), false),
        "sql" => ("sql", "📄", None, true),
        "php" => ("", "📄", None, true),
        "md" | "txt" => ("", "📄", Some(5), true),
        "mdx" | "rst" => ("", "📄", Some(5), false),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "ico" | "icns" | "pdf" => {
            ("", "📄", Some(6), false)
        }
        "html" | "css" | "scss" => ("", "🌐", Some(7), true),
        "htm" | "svg" => ("", "🌐", Some(7), false),
        "vue" => ("", "📄", Some(7), true),
        "svelte" => ("", "📄", Some(7), false),
        _ => ("", "📄", None, false),
    }
}

/// Extensão de arquivo para o realce de sintaxe de `code_tokens`.
pub(in crate::app) fn path_lang(path: &Path) -> &'static str {
    ext_meta(&lower_ext(path)).0
}

/// Abas das Configurações: ícone e nome, na ordem da coluna e dos atalhos ⌘1 a ⌘7.
pub(in crate::app) const SETTINGS_TABS: [(SettingsTab, &str, &str); 7] = [
    (SettingsTab::General, "⚌", "Geral"),
    (SettingsTab::Backdrop, "image", "Fundo"),
    (SettingsTab::Providers, "🌐", "Provedores"),
    (SettingsTab::Mcp, "plug", "MCP"),
    (SettingsTab::Projects, "📁", "Projetos"),
    (SettingsTab::Shortcuts, "keyboard", "Atalhos"),
    (SettingsTab::About, "ⓘ", "Sobre"),
];
/// Abaixo desta largura (do conteúdo do diálogo) a coluna das abas fica só com os ícones.
pub(in crate::app) const SETTINGS_WIDE: f32 = 760.0;
pub(in crate::app) const SETTINGS_KEYS: [Key; 7] = [
    Key::Num1,
    Key::Num2,
    Key::Num3,
    Key::Num4,
    Key::Num5,
    Key::Num6,
    Key::Num7,
];
/// Folga entre os cartões e a barra de rolagem das Configurações.
pub(in crate::app) const SCROLL_GUTTER: f32 = 12.0;
/// Coluna que o cabeçalho de cada página deixa livre para o × de fechar.
pub(in crate::app) const HEADER_CLOSE_W: f32 = theme::ICON_BUTTON + 8.0;
/// Coluna das ações de uma linha de projeto: abrir a pasta, o "⋯" e os vãos.
pub(in crate::app) const PROJECT_ACTIONS_W: f32 = theme::ICON_BUTTON * 2.0 + theme::SPACE_XXL;
/// Respiro entre os grupos de uma página das Configurações.
pub(in crate::app) const GROUP_GAP: f32 = 24.0;

/// Formato único dos atalhos: cada símbolo é uma tecla, separada por espaço ("⌘ ⇧ P", "↑ ↓").
pub(in crate::app) fn fmt_keys(keys: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut word = String::new();
    for ch in keys.chars() {
        if "⌘⇧⌥⌃↑↓←→".contains(ch) || ch.is_whitespace() {
            if !word.is_empty() {
                parts.push(std::mem::take(&mut word));
            }
            if !ch.is_whitespace() {
                parts.push(ch.to_string());
            }
        } else {
            word.push(ch);
        }
    }
    if !word.is_empty() {
        parts.push(word);
    }
    parts.join(" ")
}

/// Tecla num quadradinho, alinhada à esquerda da caixa e do tamanho do texto.
pub(in crate::app) fn key_cap(painter: &egui::Painter, r: egui::Rect, keys: &str, p: &Palette) {
    let key = tracked(
        painter,
        &fmt_keys(keys),
        FontId::proportional(theme::FS_CAPTION),
        p.text2,
        theme::TRACK_SMALL,
    );
    let w = (key.size().x + 12.0).max(r.height());
    let kr = egui::Rect::from_min_size(r.min, Vec2::new(w.min(r.width()), r.height()));
    painter.rect(
        kr,
        CornerRadius::same(theme::RADIUS_XS),
        p.hover,
        Stroke::new(1.0, p.border),
        egui::StrokeKind::Inside,
    );
    painter.galley(kr.center() - key.size() / 2.0, key, p.text2);
}

/// Dica de atalho: a tecla num quadradinho de 18 px e o que ela faz, em texto apagado.
pub(in crate::app) fn key_hint(ui: &mut Ui, keys: &str, what: &str, p: &Palette) {
    let key = tracked(
        ui.painter(),
        &fmt_keys(keys),
        FontId::proportional(theme::FS_CAPTION),
        p.text2,
        theme::TRACK_SMALL,
    );
    let word = ui.painter().layout_no_wrap(
        what.to_owned(),
        FontId::proportional(theme::FS_CAPTION),
        p.text3,
    );
    let kw = (key.size().x + 10.0).max(18.0);
    let (r, _) = ui.allocate_exact_size(Vec2::new(kw + 6.0 + word.size().x, 18.0), Sense::hover());
    let kr = egui::Rect::from_min_size(r.min, Vec2::new(kw, 18.0));
    ui.painter().rect(
        kr,
        CornerRadius::same(theme::RADIUS_XS),
        p.hover,
        Stroke::new(1.0, p.border),
        egui::StrokeKind::Inside,
    );
    ui.painter()
        .galley(kr.center() - key.size() / 2.0, key, p.text2);
    ui.painter().galley(
        egui::pos2(kr.right() + 6.0, r.center().y - word.size().y / 2.0),
        word,
        p.text3,
    );
}

/// Vão entre o texto do status de fim de turno e as ações da resposta, na mesma linha.
pub(in crate::app) const ACTIONS_GAP: f32 = 12.0;
/// Altura da linha das ações da resposta, quando ela não divide a linha com o status.
pub(in crate::app) const REPLY_ACTIONS_H: f32 = 24.0;

/// Quanto das ações da resposta ("Tentar de novo", "Copiar resposta" e a hora) cabe ao lado do
/// status, do mais completo ao mais enxuto.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::app) enum ActionsFit {
    /// Nem os dois ícones: as ações vão para uma linha própria.
    None,
    /// Só os ícones (o nome fica na dica).
    Icons,
    /// Ícones com rótulo.
    Labeled,
    /// Rótulos e a hora da resposta.
    Timed,
}

impl ActionsFit {
    /// Larguras medidas na tela, com folga: dois ícones de 24; os dois rótulos em `FS_SMALL`
    /// (236); mais a hora em `FS_CAPTION` ("Respondida ontem às 14:32", 150).
    pub(in crate::app) fn of(room: f32) -> Self {
        match room {
            r if r >= 400.0 => ActionsFit::Timed,
            r if r >= 250.0 => ActionsFit::Labeled,
            r if r >= 52.0 => ActionsFit::Icons,
            _ => ActionsFit::None,
        }
    }
}

/// Link com ícone do rodapé dos menus: clareia ao passar o mouse.
pub(in crate::app) fn icon_link(
    ui: &mut Ui,
    glyph: &str,
    text: &str,
    p: &Palette,
) -> egui::Response {
    icon_action(ui, glyph, text, true, p)
}

/// Botão da barra de um bloco (código, saída, diff): só o ícone, com o nome na dica. Assim
/// "Copiar" e "Terminal" não se repetem por extenso em cada bloco da resposta.
pub(in crate::app) fn bar_icon(ui: &mut Ui, glyph: &str, tip: &str, p: &Palette) -> egui::Response {
    icon_action(ui, glyph, tip, false, p)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip)
}

/// O miolo de `icon_link` e `bar_icon`: ícone e, se `labeled`, o texto ao lado. O texto é
/// sempre o nome que o leitor de tela diz.
pub(in crate::app) fn icon_action(
    ui: &mut Ui,
    glyph: &str,
    text: &str,
    labeled: bool,
    p: &Palette,
) -> egui::Response {
    let galley = labeled.then(|| {
        ui.painter().layout_no_wrap(
            text.to_owned(),
            FontId::proportional(theme::FS_SMALL),
            Color32::PLACEHOLDER,
        )
    });
    let width = galley
        .as_ref()
        .map_or(24.0, |g| ICON + 6.0 + g.size().x + 12.0);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(width, 24.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    ui.painter().rect_filled(
        pressed(ui, &resp, r),
        CornerRadius::same(theme::RADIUS_S),
        p.hover.gamma_multiply(h),
    );
    let c = p.text3.lerp_to_gamma(p.ink, h);
    let at = if labeled {
        egui::pos2(r.left() + 6.0 + ICON / 2.0 - 1.0, r.center().y)
    } else {
        r.center()
    };
    match copy_check(ui, &resp, glyph) {
        Some(t) => paint_check(ui.painter(), at, 13.0, t, p.success),
        None => paint_icon(ui.painter(), at, glyph, 13.0, c),
    }
    if let Some(galley) = galley {
        ui.painter().galley(
            egui::pos2(
                r.left() + 6.0 + ICON + 4.0,
                r.center().y - galley.size().y / 2.0,
            ),
            galley,
            c,
        );
    }
    focus_ring(ui, &resp, r, theme::RADIUS_S, p);
    resp
}

/// O branch do git no começo de `room` (o ícone e o nome, cortado se precisar); some quando não
/// cabe nem um pedaço legível.
pub(in crate::app) fn branch_tag(ui: &mut Ui, p: &Palette, room: egui::Rect, name: &str) {
    if room.width() < 64.0 {
        return;
    }
    // Cortado no fim: o começo do nome ("feat/…", "fix/…") é o que se reconhece de relance, e o
    // nome inteiro está na dica.
    let at = egui::pos2(room.left() + 6.0, room.center().y);
    paint_icon(
        ui.painter(),
        egui::pos2(at.x + 6.0, at.y),
        "repo",
        13.0,
        p.text3,
    );
    let max_w = (room.right() - (at.x + 17.0) - 10.0).max(24.0);
    let r = paint_elided(
        ui.painter(),
        egui::pos2(at.x + 17.0, at.y),
        name,
        FontId::monospace(theme::MONO_SMALL),
        p.text2,
        max_w,
    );
    let resp = ui.interact(
        egui::Rect::from_min_max(egui::pos2(at.x, r.top()), r.max),
        Id::unique("branch-do-projeto"),
        Sense::hover(),
    );
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Label, true, format!("Branch do git: {name}"))
    });
    resp.on_hover_text(format!("Branch do git nesta pasta: {name}"));
}

/// `/compact [instruções]`: o Slim resume a conversa para liberar contexto (como no terminal).
pub(in crate::app) const COMPACT_COMMAND: &str = "/compact";

/// Comandos do campo de mensagem que o app entende: (comando, o que faz).
pub(in crate::app) const SLASH_COMMANDS: &[(&str, &str)] = &[
    (
        SUBAGENTS_COMMAND,
        "Paraleliza a tarefa usando até 6 subagentes avulsos nesta conversa",
    ),
    (
        SWARM_COMMAND,
        "Monta uma equipe de agentes Slim para a tarefa; esta sessão vira o coordenador",
    ),
    (
        COMPACT_COMMAND,
        "Resume a conversa para liberar contexto; o que vier depois orienta o resumo",
    ),
    (
        "/mode",
        "Troca o modo do projeto: auto, read-only, plan ou code (o mesmo do ⇧ Tab)",
    ),
];

/// As instruções de um `/compact` (vazias: o resumo padrão). None quando o texto não é esse comando.
pub(in crate::app) fn compact_args(text: &str) -> Option<&str> {
    let rest = text.strip_prefix(COMPACT_COMMAND)?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim())
}

/// `!& comando` (true: em segundo plano) ou `!comando`, como no terminal; `!!…` continua texto
/// para o agente. O comando vem sem os espaços das pontas (vazio: falta o comando).
pub(in crate::app) fn bang_command(text: &str) -> Option<(bool, &str)> {
    let body = text.strip_prefix('!')?;
    if let Some(background) = body.strip_prefix('&') {
        return Some((true, background.trim()));
    }
    (!body.starts_with('!')).then(|| (false, body.trim()))
}

/// Níveis de esforço que o próprio Slim conhece para um modelo fora do catálogo carregado (os
/// mesmos que ele confere ao abrir e ao trocar de modelo). `None`: o Slim não restringe (o
/// modelo foi digitado; a escolha é da pessoa). Vazio: o modelo não tem esse ajuste.
pub(in crate::app) fn known_effort_levels(
    kind: slim_core::provider::ProviderKind,
    id: &str,
) -> Option<&'static [&'static str]> {
    use slim_core::provider::{
        ProviderKind as K, claude_reasoning_levels, gateway_reasoning_levels, open_code_model,
        zen_model,
    };
    match kind {
        K::Anthropic => Some(claude_reasoning_levels(id)),
        K::OpenCodeGo => open_code_model(id).map(|m| m.reasoning_levels),
        K::OpenCodeZen => zen_model(id).map(|m| m.reasoning_levels),
        // Nos gateways, lista vazia é "aceita qualquer um".
        K::ClinePass | K::CommandCode | K::OpenDesign | K::Xai => {
            Some(gateway_reasoning_levels(kind, id)).filter(|l| !l.is_empty())
        }
        _ => None,
    }
}

/// O esforço que fica ao trocar de modelo: o mesmo, se o novo modelo o aceita e ele não está
/// acima do padrão do modelo; senão vazio (o padrão). Evita herdar "Alto" de um GPT para um
/// Opus 5.5, cujo padrão é Médio.
pub(in crate::app) fn effort_for_new_model(
    effort: &str,
    levels: &[&str],
    default: Option<&str>,
) -> String {
    let effort = effort.trim();
    if effort.is_empty() {
        return String::new();
    }
    let Some(index) = levels.iter().position(|level| *level == effort) else {
        return String::new();
    };
    if let Some(default) =
        default.and_then(|default| levels.iter().position(|level| *level == default))
        && index > default
    {
        return String::new();
    }
    effort.to_string()
}

/// O aviso de que o esforço voltou ao padrão ao trocar de modelo.
pub(in crate::app) fn effort_reset_note(default: Option<&str>) -> String {
    match default {
        Some(default) => format!(
            "Esforço voltou ao padrão do modelo ({}).",
            AgentKind::effort_label(default)
        ),
        None => "Esforço voltou ao padrão do modelo.".to_string(),
    }
}

/// Janela de contexto conhecida (em tokens) para o provedor/modelo escolhido, usada para atualizar
/// o medidor de contexto imediatamente ao trocar de modelo.
pub(in crate::app) fn model_context_window(
    provider: Option<slim_tui::api::LoginProvider>,
    model: &str,
) -> Option<u64> {
    use slim_core::provider as sp;
    use slim_tui::api::LoginProvider;
    let model = model.trim();
    if model.is_empty() {
        return None;
    }
    match provider? {
        LoginProvider::Anthropic => sp::command_code_model(model)
            .map(|m| m.context_window)
            .or_else(|| sp::claude_context_window(model)),
        LoginProvider::OpenAiCodex => sp::codex_model(model).map(|m| m.context_window),
        LoginProvider::OpenCodeGo => {
            sp::resolve_open_code_model(model).and_then(|m| m.context_window)
        }
        LoginProvider::OpenCodeZen => sp::zen_model(model).and_then(|m| m.context_window),
        LoginProvider::ClinePass => sp::clinepass_model(model).map(|m| m.context_window),
        LoginProvider::CommandCode => sp::command_code_model(model).map(|m| m.context_window),
        LoginProvider::Xai => sp::xai_model(model).map(|m| m.context_window),
        LoginProvider::OpenDesign => sp::open_design_model(model).map(|m| m.context_window),
        LoginProvider::Devin => sp::devin_model(model).map(|m| m.context_window),
        LoginProvider::AntigravityCli => sp::antigravity_model(model).map(|m| m.context_window),
    }
}

/// Um texto que é comando (`/…` do app, do Slim ou uma skill; `!…` do shell): na fila ele é um
/// item próprio, porque o comando leva o texto inteiro (um "!ls" junto de uma mensagem rodaria a
/// mensagem no shell).
pub(in crate::app) fn is_command(text: &str) -> bool {
    let t = text.trim_start();
    t.starts_with('/') || bang_command(t).is_some()
}

/// Mais um texto no fim da fila: junta com o último se os dois forem texto comum.
pub(in crate::app) fn queue_push(q: &mut Vec<String>, text: String) {
    match q.last_mut() {
        Some(last) if !is_command(last) && !is_command(&text) => {
            last.push_str("\n\n");
            last.push_str(&text);
        }
        _ => q.push(text),
    }
}

/// Comandos em segundo plano que terminaram mostrados na linha dos comandos, acima do campo (o
/// `/jobs` lista todos os que o motor guarda).
pub(in crate::app) const JOBS_DONE_SHOWN: usize = 3;

/// O `/jobs`: os comandos em segundo plano que rodam e os que terminaram (do mais recente).
pub(in crate::app) fn jobs_list(
    running: &[crate::slim::JobView],
    done: &[crate::slim::JobView],
) -> String {
    if running.is_empty() && done.is_empty() {
        return "Nenhum comando em segundo plano nesta conversa.".to_string();
    }
    let line = |j: &crate::slim::JobView| {
        let mut l = format!(
            "• {} · {} · {}",
            j.id,
            j.command.lines().next().unwrap_or(""),
            fmt_secs(j.elapsed_s)
        );
        if let Some(outcome) = &j.outcome {
            l.push_str(&format!(" · {outcome}"));
        }
        l
    };
    let mut out = Vec::new();
    if running.is_empty() {
        out.push("Nenhum comando em segundo plano rodando nesta conversa.".to_string());
    } else {
        out.extend(running.iter().map(line));
    }
    if !done.is_empty() {
        out.push("Terminados:".to_string());
        out.extend(done.iter().map(line));
    }
    let hint = if running.is_empty() {
        "A saída dos últimos que terminaram fica na linha dos comandos, acima do campo."
    } else {
        "Ver a saída, interromper e parar ficam na linha dos comandos, acima do campo (com a saída dos últimos que terminaram)."
    };
    out.push(hint.to_string());
    out.join("\n")
}

/// Aviso de quem manda, com o agente trabalhando, uma mensagem com imagem ou `@arquivo`.
pub(in crate::app) const ATTACHMENT_WAITS: &str = "Mensagem com anexo vai quando o agente terminar: o Slim só anexa arquivos e imagens no começo de uma resposta.";

/// "N comandos em segundo plano param." (fechar o app, excluir a conversa ou o projeto).
pub(in crate::app) fn jobs_stop_text(n: usize) -> String {
    if n == 1 {
        "O comando em segundo plano que está rodando vai parar.".to_string()
    } else {
        format!("Os {n} comandos em segundo plano que estão rodando vão parar.")
    }
}

/// O modo de `/mode NOME`, com os nomes do terminal ("auto" é o Acesso total).
pub(in crate::app) fn mode_arg(name: &str) -> Option<Autonomy> {
    match name.to_ascii_lowercase().as_str() {
        "auto" => Some(Autonomy::Full),
        "read-only" | "readonly" => Some(Autonomy::ReadOnly),
        "plan" => Some(Autonomy::Plan),
        "code" => Some(Autonomy::Code),
        _ => None,
    }
}

/// O nome de um comando do próprio Slim no começo do texto ("/mcp trust" → "mcp"). `/compact`
/// tem caminho próprio; skills e o `/swarm` do desktop não são comandos do Slim.
pub(in crate::app) fn native_slash(text: &str) -> Option<&str> {
    let name = text.split_whitespace().next()?.strip_prefix('/')?;
    (name != "compact" && slim_tui::reducer::is_native_slash_command(name)).then_some(name)
}

/// Arquivos que o "@" lista de cada vez, quantos o índice guarda e por quanto tempo ele vale.
pub(in crate::app) const MENTION_ROWS: usize = 8;
pub(in crate::app) const FILES_INDEX_MAX: usize = 20_000;
pub(in crate::app) const FILES_INDEX_TTL: Duration = Duration::from_secs(30);

/// O que o menu do campo mostra.
pub(in crate::app) enum ComposerMenu {
    /// (comando, o que faz): os do app e as skills do projeto.
    Slash(Vec<(String, String)>),
    /// `range` é o "@busca" no texto (em bytes); `loading` enquanto os arquivos não chegam.
    Mention {
        range: std::ops::Range<usize>,
        query: String,
        hits: Vec<String>,
        loading: bool,
    },
}

impl ComposerMenu {
    pub(in crate::app) fn rows(&self) -> usize {
        match self {
            ComposerMenu::Slash(c) => c.len(),
            ComposerMenu::Mention { hits, .. } => hits.len(),
        }
    }

    /// Muda quando a lista muda: o destaque volta para a primeira linha.
    pub(in crate::app) fn key(&self) -> String {
        match self {
            ComposerMenu::Slash(c) => format!("/{}", c.len()),
            ComposerMenu::Mention { query, hits, .. } => format!("@{query}\0{}", hits.len()),
        }
    }
}

pub(in crate::app) enum MenuPick {
    Command(String),
    File(String),
}

/// Título e detalhe de um erro na conversa. O erro cru do provedor ("provider error: …") ganha
/// um título em português e o texto dele vira o detalhe; os outros usam a primeira linha como
/// título e o resto como detalhe.
pub(in crate::app) fn error_parts(text: &str) -> (String, String) {
    const PROVIDER: &str = "provider error:";
    let text = text.trim();
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    if first
        .get(..PROVIDER.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(PROVIDER))
    {
        let detail: Vec<&str> = [first[PROVIDER.len()..].trim(), rest.trim()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();
        return ("O provedor devolveu um erro".into(), detail.join("\n"));
    }
    (first.trim().to_string(), rest.trim().to_string())
}

/// Põe o foco no campo de mensagem com o cursor no fim de `text` (o que acabou de ir para ele).
pub(in crate::app) fn focus_composer_at_end(ctx: &egui::Context, text: &str) {
    let mut st = egui::text_edit::TextEditState::load(ctx, composer_id()).unwrap_or_default();
    st.cursor.set_char_range(Some(egui::text::CCursorRange::one(
        egui::text::CCursor::new(text.chars().count()),
    )));
    st.store(ctx, composer_id());
    ctx.memory_mut(|m| m.request_focus(composer_id()));
}

/// Coluna do ícone dos avisos da conversa e o vão até o título: o corpo começa onde o título começa.
pub(in crate::app) const NOTICE_ICON: f32 = 18.0;
pub(in crate::app) const NOTICE_GAP: f32 = 8.0;

/// Estado do auto-scroll cooperativo: desengata imediatamente em qualquer rolagem para cima (roda,
/// trackpad, arrasto da barra ou PageUp) e só reengata quando o usuário volta ao fundo ou pede.
pub(in crate::app) fn update_chat_pin(
    pinned: bool,
    prev: Option<(f32, f32)>,
    cur_off: f32,
    cur_h: f32,
    hidden: f32,
    wheel_y: f32,
    jump: bool,
) -> bool {
    if jump {
        return true;
    }
    if wheel_y > 0.0 {
        return false;
    }
    if let Some((prev_off, prev_h)) = prev {
        // O offset recuou sem o conteúdo ter encolhido: o usuário arrastou a barra ou usou PageUp.
        if cur_off + 1.0 < prev_off && cur_h + 1.0 >= prev_h {
            return false;
        }
        // Rolou para baixo até encostar no fim: reengata.
        if hidden <= 8.0 && (wheel_y < 0.0 || cur_off > prev_off + 1.0) {
            return true;
        }
    }
    if !pinned && hidden <= 2.0 && prev.is_none_or(|(_, prev_h)| cur_h <= prev_h + 1.0) {
        return true;
    }
    pinned
}

/// Respiro interno dos avisos.
pub(in crate::app) const NOTICE_MARGIN: Margin = Margin {
    left: 14,
    right: 14,
    top: 12,
    bottom: 12,
};

/// Respiro de uma faixa da bandeja acima do campo e a altura do miolo dela: com os dois, toda
/// faixa de uma linha mede 32 (o miolo é a altura do botão pequeno).
pub(in crate::app) const DOCK_PAD: Margin = Margin {
    left: 6,
    right: 6,
    top: 2,
    bottom: 2,
};
pub(in crate::app) const DOCK_ROW_H: f32 = theme::BUTTON_HEIGHT_SM;
/// A partir da borda interna da faixa: o centro do ícone e o começo do texto.
pub(in crate::app) const DOCK_ICON_X: f32 = 13.0;
pub(in crate::app) const DOCK_TEXT_X: f32 = 28.0;

/// Uma faixa da bandeja acima do campo (`App::dock`): o mesmo respiro em todas. O fundo, a borda
/// e o fio entre as faixas são da bandeja.
pub(in crate::app) fn dock_row<R>(
    ui: &mut Ui,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    dock_frame(ui, DOCK_PAD, add)
}

/// O que um chip abre, logo embaixo da linha dele e sem respiro entre os dois.
pub(in crate::app) fn dock_body<R>(
    ui: &mut Ui,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    dock_frame(ui, Margin { top: 0, ..DOCK_PAD }, add)
}

pub(in crate::app) fn dock_frame<R>(
    ui: &mut Ui,
    margin: Margin,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    egui::Frame::new().inner_margin(margin).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    })
}

/// As peças de trabalho da bandeja, que dividem a linha de chips (`App::work_strip`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum TrayPart {
    Plan,
    Queue,
    Subagents,
    Jobs,
}

/// O resumo de uma peça na linha de chips.
pub(in crate::app) struct TrayChip {
    pub(in crate::app) part: TrayPart,
    /// O nome da peça, para o leitor de tela.
    pub(in crate::app) name: &'static str,
    pub(in crate::app) icon: &'static str,
    /// O que um clique abre (a dica com o chip fechado).
    pub(in crate::app) hint: &'static str,
    pub(in crate::app) text: String,
    /// O texto é o assunto do momento (a tarefa atual), não um rótulo.
    pub(in crate::app) strong: bool,
    /// À direita, em algarismos alinhados ("2 de 5", o tempo).
    pub(in crate::app) meta: String,
    /// Trabalhando: um giro no lugar do ícone.
    pub(in crate::app) busy: bool,
    pub(in crate::app) failed: bool,
    /// A peça já terminou e pode sair da bandeja: a dica do ✕.
    pub(in crate::app) clear: Option<&'static str>,
}

impl TrayChip {
    pub(in crate::app) fn new(
        part: TrayPart,
        name: &'static str,
        icon: &'static str,
        hint: &'static str,
    ) -> Self {
        TrayChip {
            part,
            name,
            icon,
            hint,
            text: String::new(),
            strong: false,
            meta: String::new(),
            busy: false,
            failed: false,
            clear: None,
        }
    }
}

pub(in crate::app) enum ChipPick {
    Toggle,
    Clear,
}

/// Vão entre os chips da linha.
pub(in crate::app) const CHIP_GAP: f32 = theme::SPACE_XS;
/// Largura do ✕ de um chip e da seta dele.
pub(in crate::app) const CHIP_END_W: f32 = 24.0;

/// Um chip da bandeja em `r`: ícone (ou giro), texto cortado no que couber, o número e a seta que
/// abre a peça; com `clear`, o ✕ que a dispensa.
pub(in crate::app) fn tray_chip(
    ui: &mut Ui,
    p: &Palette,
    id: Id,
    r: egui::Rect,
    chip: &TrayChip,
    open: bool,
) -> Option<ChipPick> {
    let hit = if chip.clear.is_some() {
        r.with_max_x(r.right() - CHIP_END_W)
    } else {
        r
    };
    let resp = ui.interact(hit, id, Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            true,
            open,
            format!("{}: {} {}", chip.name, chip.text, chip.meta),
        )
    });
    let h = anim(ui, id.with("hover"), resp.hovered());
    let o = anim(ui, id.with("open"), open);
    // Aberto, o chip fica marcado: é ele que diz de quem é a lista embaixo.
    ui.painter().rect_filled(
        hit,
        CornerRadius::same(theme::ROW_RADIUS),
        p.hover.gamma_multiply(h.max(o)),
    );
    let mid = r.center().y;
    let icon_at = egui::pos2(r.left() + DOCK_ICON_X, mid);
    if chip.busy {
        spinner(ui, icon_at, 3.5, p.accent);
    } else {
        paint_icon(
            ui.painter(),
            icon_at,
            chip.icon,
            13.0,
            if chip.failed { p.danger } else { p.text3 },
        );
    }
    let painter = ui.painter();
    paint_chevron(
        painter,
        egui::pos2(hit.right() - CHIP_END_W / 2.0, mid),
        o,
        p.text3.lerp_to_gamma(p.ink, h),
    );
    let font = FontId::proportional(theme::FS_SMALL);
    let mut right = hit.right() - CHIP_END_W;
    if !chip.meta.is_empty() {
        right -= tabular_width(painter, &chip.meta, &font);
        paint_tabular(painter, egui::pos2(right, mid), &chip.meta, &font, p.text3);
        right -= theme::SPACE_M;
    }
    let left = r.left() + DOCK_TEXT_X;
    let (font, color) = if chip.strong {
        (theme::medium(theme::FS_SMALL), p.ink)
    } else {
        (font, p.text2.lerp_to_gamma(p.ink, h))
    };
    paint_elided(
        painter,
        egui::pos2(left, mid),
        &chip.text,
        font,
        color,
        (right - left).max(0.0),
    );
    focus_ring(ui, &resp, hit, theme::ROW_RADIUS, p);
    let mut pick = resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if open { "Recolher" } else { chip.hint })
        .clicked()
        .then_some(ChipPick::Toggle);
    if let Some(tip) = chip.clear {
        let end = egui::Rect::from_min_max(egui::pos2(hit.right(), r.top()), r.max);
        let mut bar = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(end)
                .layout(Layout::right_to_left(Align::Center)),
        );
        if bar_icon(&mut bar, "✕", tip, p).clicked() {
            pick = Some(ChipPick::Clear);
        }
    }
    pick
}

/// A lista do plano: cresce só até a altura real dos itens (teto de `PLAN_LIST_MAX_H`), sem
/// colapsar no `ScrollArea` e sem reservar espaço morto quando há poucos itens.
pub(in crate::app) fn plan_body(ui: &mut Ui, p: &Palette, sid: u64, items: &[(String, TodoState)]) {
    let draw = |ui: &mut Ui| {
        egui::Frame::new()
            .inner_margin(Margin {
                left: 6,
                right: 6,
                top: 0,
                bottom: 4,
            })
            .show(ui, |ui| todo_rows(ui, p, items));
    };
    if items.len() as f32 * 24.0 + 10.0 <= PLAN_LIST_MAX_H {
        draw(ui);
    } else {
        let out = egui::ScrollArea::vertical()
            .id_salt(("plano-lista", sid))
            .min_scrolled_height(PLAN_LIST_MAX_H)
            .max_height(PLAN_LIST_MAX_H)
            .auto_shrink([false, false])
            .show(ui, draw);
        scroll_fades(ui, &out, p.surface);
    }
}

/// Os comandos em segundo plano de uma conversa, como o Slim os deu neste quadro.
pub(in crate::app) struct JobsPart {
    pub(in crate::app) id: String,
    pub(in crate::app) cwd: PathBuf,
    pub(in crate::app) running: Vec<crate::slim::JobView>,
    pub(in crate::app) done_all: Vec<crate::slim::JobView>,
}

impl JobsPart {
    /// Os terminados que ainda aparecem: sem os dispensados, até `JOBS_DONE_SHOWN`.
    pub(in crate::app) fn done(
        &self,
        dismissed: Option<&HashSet<String>>,
    ) -> Vec<&crate::slim::JobView> {
        self.done_all
            .iter()
            .filter(|j| !dismissed.is_some_and(|set| set.contains(&j.id)))
            .take(JOBS_DONE_SHOWN)
            .collect()
    }
}

/// O texto do chip dos comandos: quantos rodam ou, sem nenhum rodando, quantos terminaram.
pub(in crate::app) fn jobs_summary(running: usize, done: usize, failed: usize) -> String {
    match (running, failed) {
        (0, 0) => plural(done, "comando terminado", "comandos terminados"),
        (0, _) => format!(
            "{} · {}",
            plural(done, "comando terminado", "comandos terminados"),
            plural(failed, "falhou", "falharam")
        ),
        _ => plural(running, "comando rodando", "comandos rodando"),
    }
}

/// Um comando terminou mal: é o que pinta o estado dele (e o do chip) de vermelho.
pub(in crate::app) fn job_failed(j: &crate::slim::JobView) -> bool {
    j.outcome
        .as_deref()
        .is_some_and(|o| o.starts_with("falhou") || o.contains("erro"))
}

/// Uma linha por comando: o estado, o comando em mono e, à direita, o tempo; com o mouse em cima,
/// as ações no lugar do tempo (links curtos, sem botões ocupando a linha toda).
pub(in crate::app) fn job_row(
    ui: &mut Ui,
    p: &Palette,
    j: &crate::slim::JobView,
    act: &mut Option<(String, Option<bool>)>,
    dismiss_one: &mut Option<String>,
) {
    let (r, row) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), JOB_ROW_H), Sense::hover());
    let hovered = ui.rect_contains_pointer(r);
    let h = anim(ui, row.id.with(("job-hover", &j.id)), hovered);
    if h > 0.0 {
        ui.painter().rect_filled(
            r,
            CornerRadius::same(theme::ROW_RADIUS),
            p.hover.gamma_multiply(h),
        );
    }
    let failed = job_failed(j);
    let meta = match &j.outcome {
        Some(outcome) => format!("{} · {outcome}", fmt_secs(j.elapsed_s)),
        None if j.state != "running" => format!("{} · parando", fmt_secs(j.elapsed_s)),
        None => fmt_secs(j.elapsed_s),
    };
    let right_edge = if hovered {
        let mut bar = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(r.shrink2(Vec2::new(8.0, 0.0)))
                .layout(Layout::right_to_left(Align::Center)),
        );
        bar.spacing_mut().item_spacing.x = 12.0;
        if j.outcome.is_some() {
            if text_link(&mut bar, "Dispensar", theme::FS_CAPTION, p)
                .on_hover_text("Tira este comando da lista")
                .clicked()
            {
                *dismiss_one = Some(j.id.clone());
            }
        } else {
            if text_link(&mut bar, "Parar", theme::FS_CAPTION, p)
                .on_hover_text("Encerra o comando (só no Acesso total)")
                .clicked()
            {
                *act = Some((j.id.clone(), Some(false)));
            }
            if text_link(&mut bar, "Ctrl-C", theme::FS_CAPTION, p)
                .on_hover_text("Interrompe o comando como um Ctrl-C (só no Acesso total)")
                .clicked()
            {
                *act = Some((j.id.clone(), Some(true)));
            }
        }
        if text_link(&mut bar, "Ver saída", theme::FS_CAPTION, p)
            .on_hover_text("Mostra o fim da saída na conversa")
            .clicked()
        {
            *act = Some((j.id.clone(), None));
        }
        bar.min_rect().left() - 12.0
    } else {
        let meta_r = ui.painter().text(
            egui::pos2(r.right() - 8.0, r.center().y),
            egui::Align2::RIGHT_CENTER,
            meta,
            FontId::proportional(theme::FS_CAPTION),
            if failed { p.danger } else { p.text3 },
        );
        meta_r.left() - 12.0
    };
    let mark = egui::pos2(r.left() + DOCK_ICON_X, r.center().y);
    if j.outcome.is_none() {
        spinner(ui, mark, 3.5, p.accent);
    } else {
        ui.painter()
            .circle_filled(mark, 2.5, if failed { p.danger } else { p.text3 });
    }
    let cmd_left = r.left() + DOCK_TEXT_X;
    let first = j.command.lines().next().unwrap_or("").trim();
    let cmd_c = if j.outcome.is_some() { p.text2 } else { p.ink };
    paint_elided(
        ui.painter(),
        egui::pos2(cmd_left, r.center().y),
        first,
        FontId::monospace(theme::MONO),
        cmd_c,
        (right_edge - cmd_left).max(0.0),
    );
    let who = if j.user {
        "Começado por você (!&)"
    } else {
        "Começado pelo agente"
    };
    row.on_hover_text(format!("{}\n{who}", j.command));
}

/// O miolo comum dos avisos, em qualquer moldura: a largura toda e o vão entre ícone, texto e botões.
pub(in crate::app) fn notice_in<R>(
    frame: egui::Frame,
    ui: &mut Ui,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing = Vec2::new(NOTICE_GAP, 4.0);
        add(ui)
    })
}

/// Um aviso na largura da conversa (erro, recuperação, agente parado): `notice_head` e, se
/// houver, `notice_body` vão dentro. Moldura neutra, sem fundo colorido.
pub(in crate::app) fn notice_card<R>(
    ui: &mut Ui,
    p: &Palette,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    notice_card_tinted(ui, p, None, add)
}

/// Aviso com filete lateral sutil (3 px) na cor semântica (`p.danger` para erro fatal, `p.warning` para espera).
pub(in crate::app) fn notice_card_tinted<R>(
    ui: &mut Ui,
    p: &Palette,
    accent: Option<Color32>,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    let fill = match accent {
        Some(c) => p.surface.lerp_to_gamma(c, if p.dark { 0.04 } else { 0.03 }),
        None => p.surface,
    };
    let stroke_c = match accent {
        Some(c) => p.border.lerp_to_gamma(c, 0.25),
        None => p.border,
    };
    // Sem faixa lateral: o ícone, a borda e o fundo tingidos já dizem o tom.
    notice_in(
        egui::Frame::new()
            .fill(fill)
            .stroke(Stroke::new(1.0, stroke_c))
            .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
            .inner_margin(NOTICE_MARGIN),
        ui,
        add,
    )
}

/// Detalhe técnico de erro fatal: quando longo (>3 linhas ou >280 chars), trunca numa caixa
/// monoespaçada compacta com toggle de 1 clique ("Ver detalhe completo").
pub(in crate::app) fn notice_error_detail(ui: &mut Ui, p: &Palette, id: Id, text: &str) {
    let lines: Vec<&str> = text.lines().collect();
    let long = lines.len() > 3 || text.chars().count() > 280;
    if !long {
        notice_detail(ui, p, text);
        return;
    }
    let open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let preview: String = if open {
        text.to_string()
    } else {
        let head = lines.iter().take(3).copied().collect::<Vec<_>>().join("\n");
        elide_chars(&head, 260)
    };
    egui::Frame::new()
        .fill(p.code_bg)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(theme::RADIUS_S))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if open && lines.len() > 10 {
                let out = egui::ScrollArea::vertical()
                    .id_salt(id.with("scroll"))
                    .min_scrolled_height(180.0)
                    .max_height(220.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&preview)
                                    .font(FontId::monospace(theme::MONO_SMALL))
                                    .color(p.text2),
                            )
                            .wrap()
                            .selectable(true),
                        );
                    });
                scroll_fades(ui, &out, p.code_bg);
            } else {
                ui.add(
                    egui::Label::new(
                        RichText::new(&preview)
                            .font(FontId::monospace(theme::MONO_SMALL))
                            .color(p.text2),
                    )
                    .wrap()
                    .selectable(true),
                );
            }
        });
    let label = if open {
        "Ocultar detalhe completo".to_string()
    } else {
        format!(
            "Ver detalhe completo ({})",
            plural(lines.len(), "linha", "linhas")
        )
    };
    if text_link(ui, &label, theme::FS_CAPTION, p)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        ui.data_mut(|d| d.insert_temp(id, !open));
    }
}

/// Cabeçalho de um aviso: o ícone, o título (quebra se precisar) e, na ponta direita, um dado
/// curto (ex.: há quanto tempo).
pub(in crate::app) fn notice_head(
    ui: &mut Ui,
    p: &Palette,
    icon: &str,
    tint: Color32,
    title: &str,
    right: Option<&str>,
) {
    let title_font = theme::medium(theme::FS_UI);
    // As três peças seguem a primeira linha do título (ele pode quebrar): o ícone centrado nela
    // e o dado da direita na mesma linha de base. Antes cada um se alinhava por conta própria
    // (título no topo, os outros no meio da caixa do ícone) e a linha saía torta.
    let title_h = ui
        .painter()
        .layout_no_wrap("Ag".to_owned(), title_font.clone(), p.ink)
        .size()
        .y;
    let line = title_h.max(NOTICE_ICON);
    let pad = (line - title_h) / 2.0;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = NOTICE_GAP;
        let (r, _) = ui.allocate_exact_size(Vec2::new(NOTICE_ICON, line), Sense::hover());
        paint_icon(ui.painter(), r.center(), icon, 15.0, tint);
        let right_g = right.map(|a| {
            ui.painter().layout_no_wrap(
                a.to_owned(),
                FontId::proportional(theme::FS_CAPTION),
                p.text3,
            )
        });
        let right_w = right_g.as_ref().map_or(0.0, |g| g.size().x + 12.0);
        ui.vertical(|ui| {
            ui.set_max_width(ui.available_width() - right_w);
            ui.add_space(pad);
            ui.add(
                egui::Label::new(RichText::new(title).font(title_font).color(p.ink))
                    .wrap()
                    .selectable(true),
            );
        });
        if let Some(g) = right_g {
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::new(g.size().x, line), Sense::hover());
                let y = r.top() + pad + (title_h - g.size().y) * FONT_ASCENT;
                ui.painter().galley(egui::pos2(r.left(), y), g, p.text3);
            });
        }
    });
}

/// Quanto da altura de uma linha fica acima da linha de base, na fonte da interface: dois textos
/// de tamanhos diferentes dividem a linha de base quando o menor desce essa fração da diferença.
pub(in crate::app) const FONT_ASCENT: f32 = 0.8;

/// Corpo de um aviso, recuado até a vertical do título.
pub(in crate::app) fn notice_body<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal_top(|ui| {
        // `add_space` não soma o vão entre peças: o corpo começa onde o título começa.
        ui.add_space(NOTICE_ICON + NOTICE_GAP);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            add(ui)
        })
        .inner
    })
    .inner
}

/// Texto de apoio de um aviso (o motivo, o que cada botão faz).
pub(in crate::app) fn notice_detail(ui: &mut Ui, p: &Palette, text: &str) {
    let g = prose(ui, text, p.text2, ui.available_width());
    ui.add(egui::Label::new(g).selectable(true));
}

/// Texto secundário que quebra em linhas (descrição de uma opção, detalhe de um aviso): no
/// tamanho pequeno e com a entrelinha de leitura. A do egui (~1,2) cola uma linha na outra.
pub(in crate::app) fn prose(
    ui: &Ui,
    text: &str,
    color: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let format = egui::TextFormat {
        font_id: FontId::proportional(theme::FS_SMALL),
        color,
        line_height: Some(theme::FS_SMALL * theme::PROSE_LINE),
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), format);
    job.wrap.max_width = width;
    ui.painter().layout_job(job)
}

/// Opção de uma pergunta do agente: uma linha na largura do cartão, com o título e, embaixo, a
/// descrição inteira (quebra em vez de cortar ou de ficar escondida numa dica).
pub(in crate::app) fn option_row(
    ui: &mut Ui,
    p: &Palette,
    title: &str,
    desc: &str,
) -> egui::Response {
    const PAD: Vec2 = Vec2::new(12.0, 8.0);
    let w = ui.available_width();
    let inner = (w - PAD.x * 2.0).max(40.0);
    let t = ui.painter().layout(
        title.to_owned(),
        FontId::proportional(theme::FS_UI),
        p.ink,
        inner,
    );
    let d = (!desc.is_empty()).then(|| prose(ui, desc, p.text2, inner));
    let content = t.size().y + d.as_ref().map_or(0.0, |d| 2.0 + d.size().y);
    let (r, resp) = ui.allocate_exact_size(
        Vec2::new(w, (content + PAD.y * 2.0).max(theme::ROW_H)),
        Sense::click(),
    );
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            true,
            if desc.is_empty() {
                title.to_owned()
            } else {
                format!("{title}. {desc}")
            },
        )
    });
    if ui.is_rect_visible(r) {
        let lit = anim(ui, resp.id.with("hover"), resp.hovered());
        let fill = if resp.is_pointer_button_down_on() {
            p.border
        } else {
            (if p.dark {
                theme::raised_fill(p)
            } else {
                p.highlight
            })
            .gamma_multiply(lit)
        };
        ui.painter().rect(
            r,
            CornerRadius::same(theme::ROW_RADIUS),
            fill,
            Stroke::new(1.0, p.border.lerp_to_gamma(p.border_strong, lit)),
            egui::StrokeKind::Inside,
        );
        let top = r.top() + (r.height() - content) / 2.0;
        let x = r.left() + PAD.x;
        let th = t.size().y;
        ui.painter().galley(egui::pos2(x, top), t, p.ink);
        if let Some(d) = d {
            ui.painter()
                .galley(egui::pos2(x, top + th + 2.0), d, p.text3);
        }
    }
    focus_ring(ui, &resp, r, theme::ROW_RADIUS, p);
    resp
}

/// O comando sendo digitado: o texto começa com "/" e ainda não tem espaço.
pub(in crate::app) fn slash_query(text: &str) -> Option<&str> {
    let q = text.strip_prefix('/')?;
    (!q.contains(char::is_whitespace)).then_some(q)
}

/// A palavra que termina no cursor (em letras), quando ela começa com "@": o começo dela em bytes
/// e o que vem depois do "@". O cursor tem que estar no fim da palavra, e um "@" no meio dela
/// (um e-mail) não conta.
pub(in crate::app) fn mention_at(text: &str, cursor: usize) -> Option<(usize, &str)> {
    let end = text
        .char_indices()
        .nth(cursor)
        .map_or(text.len(), |(b, _)| b);
    if text[end..]
        .chars()
        .next()
        .is_some_and(|c| !c.is_whitespace())
    {
        return None;
    }
    let before = &text[..end];
    let start = before
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(0, |(b, c)| b + c.len_utf8());
    let q = before[start..].strip_prefix('@')?;
    (!q.contains('@')).then_some((start, q))
}

/// Consome um pressionamento de tecla apenas quando os modificadores batem exatamente
/// (diferente de `InputState::consume_key`, que usa `matches_logically` e ignora Shift/Alt extras).
pub(in crate::app) fn consume_exact_key(ui: &Ui, mods: egui::Modifiers, key: Key) -> bool {
    ui.input_mut(|i| {
        let mut hit = false;
        i.events.retain(|e| {
            if !hit && matches!(e, egui::Event::Key { key: k, pressed: true, modifiers, .. } if *k == key && modifiers.matches_exact(mods)) {
                hit = true;
                return false;
            }
            true
        });
        hit
    })
}

pub(crate) fn composer_id() -> Id {
    ids::composer()
}

/// Largura reservada aos controles da pílula de uma linha (anexar, modo, modelo, enviar).
pub(in crate::app) const COMPOSER_CONTROLS_W: f32 = 360.0;
/// Largura mínima da coluna para o campo em pílula: sobram 160 px de texto, o bastante para a
/// dica; abaixo disso (painel aberto em janela estreita) o campo usa duas linhas.
pub(in crate::app) const COMPOSER_PILL_MIN_W: f32 = COMPOSER_CONTROLS_W + 160.0;
/// Do fim do ícone "+" até o texto: o texto e os anexos começam 16 px depois da borda.
pub(in crate::app) const TEXT_INSET: f32 = 9.0;
/// O campo cresce com o texto até umas 8 linhas; depois rola.
pub(in crate::app) const COMPOSER_MAX_H: f32 = 160.0;
/// Altura máxima da lista de modelos.
pub(in crate::app) const MODEL_LIST_H: f32 = 320.0;

/// Botão de ícone da barra do campo de mensagem, na altura dos chips.
pub(in crate::app) fn control_button(
    ui: &mut Ui,
    glyph: &str,
    tip: &str,
    p: &Palette,
) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(theme::CONTROL_H), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    let bg = if resp.is_pointer_button_down_on() {
        p.border
    } else {
        p.hover.gamma_multiply(h)
    };
    if bg.a() > 0 {
        ui.painter()
            .rect_filled(r, CornerRadius::same(theme::BUTTON_RADIUS), bg);
    }
    // Mesmo tamanho dos outros ícones da barra; o traço fino do Lucide já basta.
    paint_icon(
        ui.painter(),
        r.center(),
        glyph,
        16.0,
        p.text3.lerp_to_gamma(p.ink, h),
    );
    focus_ring(ui, &resp, r, theme::BUTTON_RADIUS, p);
    resp.on_hover_text(tip)
}

/// Pasta das imagens coladas no campo (fora do projeto, para não sujar o repositório).
pub(in crate::app) fn pasted_dir() -> PathBuf {
    std::env::temp_dir().join("slim-desktop-anexos")
}

/// Grava a imagem colada como PNG e devolve o caminho.
pub(in crate::app) fn save_pasted_image(img: &egui::ColorImage) -> Result<PathBuf, String> {
    if img.size[0] == 0 || img.size[1] == 0 {
        return Err("a imagem está vazia".into());
    }
    let path = pasted_dir().join(format!("imagem-colada-{}.png", store::now_ms()));
    crate::save_png(&path, img)?;
    Ok(path)
}

/// Lado maior da miniatura dos anexos de imagem, em pixels da imagem.
pub(in crate::app) const THUMB_PX: usize = 96;
/// Imagens maiores que isto não ganham miniatura (ler tudo travaria a tela).
pub(in crate::app) const THUMB_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Lê um PNG, reduzindo opcionalmente ao maior lado `max_side` (amostra simples, sem suavizar).
pub(in crate::app) fn decode_png(path: &Path, max_side: Option<usize>) -> Option<egui::ColorImage> {
    if std::fs::metadata(path).ok()?.len() > THUMB_MAX_BYTES {
        return None;
    }
    let mut dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).ok()?));
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width as usize, info.height as usize);
    let channels = info.color_type.samples();
    if w == 0 || h == 0 || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let step = max_side.map_or(1, |m| w.max(h).div_ceil(m).max(1));
    let (tw, th) = (w.div_ceil(step), h.div_ceil(step));
    let mut pixels = Vec::with_capacity(tw * th);
    for y in (0..h).step_by(step) {
        for x in (0..w).step_by(step) {
            let i = (y * w + x) * channels;
            let px = &buf[i..i + channels];
            pixels.push(match channels {
                1 => Color32::from_gray(px[0]),
                2 => Color32::from_rgba_unmultiplied(px[0], px[0], px[0], px[1]),
                3 => Color32::from_rgb(px[0], px[1], px[2]),
                _ => Color32::from_rgba_unmultiplied(px[0], px[1], px[2], px[3]),
            });
        }
    }
    Some(egui::ColorImage {
        size: [tw, th],
        source_size: Vec2::new(tw as f32, th as f32),
        pixels,
    })
}

pub(in crate::app) fn png_thumbnail(path: &Path) -> Option<egui::ColorImage> {
    decode_png(path, Some(THUMB_PX))
}

pub(in crate::app) fn png_full(path: &Path) -> Option<egui::ColorImage> {
    decode_png(path, Some(1600))
}

/// Miniatura de um anexo PNG, lida uma vez e guardada.
pub(in crate::app) fn attachment_thumb(
    ui: &Ui,
    path: &str,
    thumbs: &mut HashMap<String, Option<egui::TextureHandle>>,
) -> Option<egui::TextureHandle> {
    if !path.to_lowercase().ends_with(".png") {
        return None;
    }
    thumbs
        .entry(path.to_string())
        .or_insert_with(|| {
            png_thumbnail(Path::new(path)).map(|img| {
                ui.ctx()
                    .load_texture(format!("anexo:{path}"), img, egui::TextureOptions::LINEAR)
            })
        })
        .clone()
}

pub(in crate::app) fn attachment_pill(
    ui: &mut Ui,
    p: &Palette,
    path: &str,
    thumbs: &mut HashMap<String, Option<egui::TextureHandle>>,
) -> egui::Response {
    const H: f32 = 28.0;
    const X: f32 = 18.0;
    let name = std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string());
    let galley = ui.painter().layout_no_wrap(
        elide_chars(&name, 32),
        FontId::proportional(theme::FS_SMALL),
        Color32::PLACEHOLDER,
    );
    let w = 8.0 + 14.0 + 6.0 + galley.size().x + 4.0 + X + 5.0;
    let (r, body) = ui.allocate_exact_size(Vec2::new(w, H), Sense::hover());
    ui.painter().rect(
        r,
        CornerRadius::same(theme::ROW_RADIUS),
        p.hover.gamma_multiply(1.4),
        Stroke::new(1.0, p.border),
        egui::StrokeKind::Inside,
    );
    // Imagem: a miniatura no lugar do ícone de arquivo.
    let icon = egui::Rect::from_center_size(
        egui::pos2(r.left() + 8.0 + 7.0, r.center().y),
        Vec2::splat(18.0),
    );
    match attachment_thumb(ui, path, thumbs) {
        Some(tex) => {
            let fit = tex.size_vec2() * (icon.width() / tex.size_vec2().max_elem());
            let at = egui::Rect::from_center_size(icon.center(), fit);
            egui::Image::new((tex.id(), fit))
                .corner_radius(CornerRadius::same(theme::RADIUS_XS))
                .paint_at(ui, at);
        }
        None => paint_icon(ui.painter(), icon.center(), "📄", 13.5, p.text2),
    }
    ui.painter().galley(
        egui::pos2(
            r.left() + 8.0 + 14.0 + 6.0,
            r.center().y - galley.size().y / 2.0,
        ),
        galley,
        p.ink,
    );
    let xr = egui::Rect::from_center_size(
        egui::pos2(r.right() - 5.0 - X / 2.0, r.center().y),
        Vec2::splat(X),
    );
    let x = ui.interact(xr, body.id.with("tirar"), Sense::click());
    x.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Tirar {name}")));
    let h = anim(ui, x.id.with("hover"), x.hovered());
    ui.painter().rect_filled(
        xr,
        CornerRadius::same(theme::RADIUS_S),
        p.hover.gamma_multiply(1.6 * h),
    );
    paint_icon(
        ui.painter(),
        xr.center(),
        "✕",
        12.0,
        p.text3.lerp_to_gamma(p.ink, h),
    );
    focus_ring(ui, &x, xr, theme::RADIUS_S, p);
    body.on_hover_text(path);
    x.on_hover_text("Tirar o anexo")
}

/// Linha de menu que participa da navegação por teclado. Devolve se foi escolhida (clique ou
/// Enter com o destaque nela) e a resposta, para dicas.
pub(in crate::app) fn nav_row(
    ui: &mut Ui,
    p: &Palette,
    nav: &mut ListNav,
    row: MenuRow,
) -> (bool, egui::Response) {
    let (i, hot) = nav.row();
    let resp = MenuRow {
        hot: Some(hot),
        ..row
    }
    .show(ui, p);
    (nav.track(ui, i, &resp), resp)
}

/// Rodapé dos menus do campo: uma faixa de 30 px com o recuo das linhas.
pub(in crate::app) fn menu_footer(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_height(30.0);
        ui.add_space(MENU_PAD - 2.0);
        add(ui);
    });
}

/// Moldura padrão de cartão com preenchimento, borda de 1 px, raio e margem interna.
pub(in crate::app) fn card<R>(
    ui: &mut Ui,
    fill: Color32,
    border: Color32,
    radius: u8,
    margin: Margin,
    body: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(radius))
        .inner_margin(margin)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui)
        })
}

/// Tecla de atalho num quadradinho.
pub(in crate::app) fn kbd(ui: &mut Ui, key: &str, p: &Palette) {
    egui::Frame::new()
        .fill(p.highlight)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(theme::RADIUS_S))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(key).size(theme::FS_SMALL).color(p.text2));
        });
}

/// Categoria semântica de cada ferramenta dos agentes (sem alocar `String`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum ToolKind {
    Read,
    Edit,
    Shell,
    ShellOutput,
    Search,
    Web,
    Subagent,
    CodeMode,
    CodeIntel,
    Mcp,
    Todo,
    Other,
}

impl ToolKind {
    pub(in crate::app) fn from_name(name: &str) -> Self {
        let eq = |s: &str| name.eq_ignore_ascii_case(s);
        if eq("read") || eq("notebookread") {
            Self::Read
        } else if eq("edit")
            || eq("multiedit")
            || eq("write")
            || eq("notebookedit")
            || eq("apply_patch")
            || eq("patch")
            || name == "edição"
            || (!name.is_ascii() && name.to_lowercase() == "edição")
        {
            Self::Edit
        } else if eq("bash") || eq("shell") || eq("exec") || eq("command") {
            Self::Shell
        } else if eq("shell_job") || eq("bashoutput") || eq("bash_output") || eq("job_output") {
            Self::ShellOutput
        } else if eq("grep") || eq("glob") || eq("ls") || eq("list") || eq("find") || eq("search") {
            Self::Search
        } else if eq("webfetch") || eq("websearch") || eq("fetch") || eq("web_search") {
            Self::Web
        } else if eq("task") || eq("agent") || eq("subagent") || eq("subagent_control") {
            Self::Subagent
        } else if eq("codemode") || eq("batch_code") {
            Self::CodeMode
        } else if eq("code_intel") {
            Self::CodeIntel
        } else if eq("mcp") {
            Self::Mcp
        } else if eq("todowrite")
            || eq("todoread")
            || eq("update_plan")
            || eq("write_todos")
            || eq("todo_write")
        {
            Self::Todo
        } else {
            Self::Other
        }
    }

    pub(in crate::app) fn icon(self) -> &'static str {
        match self {
            Self::Read => "📄",
            Self::Edit => "✏",
            Self::Shell | Self::ShellOutput => ">_",
            Self::Search | Self::CodeIntel => "⌕",
            Self::Web => "🌐",
            Self::Subagent => "◇",
            Self::CodeMode => "code",
            Self::Mcp => "plug",
            Self::Todo => "☑",
            Self::Other => "•",
        }
    }

    pub(in crate::app) fn verb(self) -> Option<&'static str> {
        Some(match self {
            Self::Read => "Leu",
            Self::Edit => "Editou",
            Self::Shell => "Rodou",
            Self::ShellOutput => "Leu a saída",
            Self::Search => "Buscou",
            Self::Web => "Web",
            Self::Subagent => "Subagente",
            Self::CodeMode => "Executou programa",
            Self::CodeIntel => "Analisou",
            Self::Mcp => "Chamou",
            Self::Todo => "Tarefas",
            Self::Other => return None,
        })
    }

    pub(in crate::app) fn running_verb(self) -> Option<&'static str> {
        Some(match self {
            Self::Read => "Lendo",
            Self::ShellOutput => "Lendo a saída",
            Self::Edit => "Editando",
            Self::Shell => "Rodando",
            Self::Search => "Buscando",
            Self::Web => "Na web",
            Self::CodeMode => "Executando programa",
            Self::CodeIntel => "Analisando",
            Self::Mcp => "Chamando",
            Self::Subagent => "Subagente",
            Self::Todo => "Tarefas",
            Self::Other => return None,
        })
    }

    pub(in crate::app) fn noun(self, n: usize) -> String {
        match self {
            Self::Read | Self::Edit => plural(n, "arquivo", "arquivos"),
            Self::Shell => plural(n, "comando", "comandos"),
            Self::Search => plural(n, "busca", "buscas"),
            Self::CodeMode => plural(n, "programa", "programas"),
            Self::CodeIntel => plural(n, "análise", "análises"),
            Self::Mcp => plural(n, "ferramenta", "ferramentas"),
            _ => plural(n, "vez", "vezes"),
        }
    }

    pub(in crate::app) fn is_explore(self) -> bool {
        matches!(self, Self::Read | Self::Search | Self::CodeIntel)
    }
}

/// Ícone e verbo de cada ferramenta dos agentes.
#[cfg(test)]
pub(in crate::app) fn tool_icon(name: &str) -> (&'static str, String) {
    let kind = ToolKind::from_name(name);
    (kind.icon(), kind.verb().unwrap_or(name).to_string())
}

/// O verbo de um passo ainda em andamento ("Leu" → "Lendo").
#[cfg(test)]
pub(in crate::app) fn running_verb(done: &str) -> &str {
    match done {
        "Leu" => "Lendo",
        "Leu a saída" => "Lendo a saída",
        "Editou" => "Editando",
        "Rodou" => "Rodando",
        "Buscou" => "Buscando",
        "Web" => "Na web",
        "Executou programa" => "Executando programa",
        "Analisou" => "Analisando",
        "Chamou" => "Chamando",
        other => other,
    }
}

/// Alvo curto de um passo para frases de andamento: o nome do arquivo (sem a pasta) ou o
/// começo do comando.
pub(in crate::app) fn short_target(input: &str) -> String {
    let sum = tool_summary(input);
    let sum = sum.trim();
    let looks_like_path = sum.contains('/') && !sum.contains(' ');
    let short = if looks_like_path {
        sum.rsplit('/').find(|p| !p.is_empty()).unwrap_or(sum)
    } else {
        sum
    };
    elide_chars(short, 40)
}

/// O que o agente está fazendo agora, para a sidebar e o cabeçalho dos passos: o passo em
/// andamento ("Editando app.rs"), "Pensando" ou "Escrevendo a resposta". Olha só o turno atual.
pub(in crate::app) fn activity_label(msgs: &[Msg]) -> Option<String> {
    match msgs.last()? {
        Msg::Tool {
            name,
            input,
            output: None,
            ..
        } => {
            let verb = ToolKind::from_name(name).running_verb().unwrap_or(name);
            let target = short_target(input);
            Some(if target.is_empty() {
                verb.to_string()
            } else {
                format!("{verb} {target}")
            })
        }
        Msg::Thinking { .. } => Some("Pensando".to_string()),
        Msg::Assistant { .. } => Some("Escrevendo a resposta".to_string()),
        _ => None,
    }
}

/// O agente está preso numa chamada de subagente (`subagent` sem `background`, ou
/// `subagent_control` esperando): olha o lote de chamadas ainda abertas no fim do turno.
pub(in crate::app) fn awaits_subagents(msgs: &[Msg]) -> bool {
    msgs.iter()
        .rev()
        .take_while(|m| matches!(m, Msg::Tool { .. }))
        .any(|m| matches!(m, Msg::Tool { name, output: None, .. } if ToolKind::from_name(name) == ToolKind::Subagent))
}

/// O que o agente está fazendo de fato. Fonte única do rótulo de atividade (cabeçalho dos
/// passos, sidebar) e do aviso de agente parado, para os dois nunca se contradizerem.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum Doing {
    /// Preso numa chamada de subagente: quem trabalha são eles. `live` rodam, `paused` esperam
    /// a pessoa; os dois em zero quando o app não enxerga os subagentes desse agente.
    Delegating { live: usize, paused: usize },
    /// Um passo próprio aberto (comando, edição, leitura), com `parallel` subagentes ao lado.
    Step { label: String, parallel: usize },
    /// Entre passos: pensando, escrevendo ou esperando o provedor (`label` vazio = sem notícia).
    Model {
        label: Option<String>,
        parallel: usize,
    },
}

impl Doing {
    /// `live_activity`: a fase que o provedor informou por último, crua.
    pub(in crate::app) fn of(
        msgs: &[Msg],
        live_activity: Option<&str>,
        subs: crate::slim::SubagentPulse,
    ) -> Self {
        if awaits_subagents(msgs) {
            return Doing::Delegating {
                live: subs.live,
                paused: subs.paused,
            };
        }
        let label = activity_label(msgs);
        match (msgs.last(), label) {
            (Some(Msg::Tool { output: None, .. }), Some(label)) => Doing::Step {
                label,
                parallel: subs.live,
            },
            (_, label) => {
                let phase = live_activity
                    .map(friendly_live_activity)
                    .filter(|a| !a.is_empty());
                Doing::Model {
                    label: label.or(phase),
                    parallel: subs.live,
                }
            }
        }
    }

    /// Todos os subagentes esperados estão pausados: a vez é da pessoa, não do agente.
    pub(in crate::app) fn waits_on_person(&self) -> bool {
        matches!(self, Doing::Delegating { live: 0, paused } if *paused > 0)
    }

    /// Rótulo curto de atividade ("Esperando 2 subagentes", "Rodando cargo test · 1 subagente em
    /// paralelo"); `None` quando não há nada a dizer além de "trabalhando".
    pub(in crate::app) fn label(&self) -> Option<String> {
        let (own, parallel) = match self {
            Doing::Delegating { live: 0, paused: 0 } => {
                return Some("Esperando o subagente".to_string());
            }
            Doing::Delegating { live: 0, paused } => {
                return Some(format!(
                    "Esperando você retomar {}",
                    plural(*paused, "subagente", "subagentes")
                ));
            }
            Doing::Delegating { live, paused } => {
                return Some(format!(
                    "Esperando {}",
                    plural(live + paused, "subagente", "subagentes")
                ));
            }
            Doing::Step { label, parallel } => (Some(label.as_str()), *parallel),
            Doing::Model { label, parallel } => (label.as_deref(), *parallel),
        };
        match (own, Self::beside(parallel)) {
            (Some(own), Some(side)) => Some(format!("{own} · {side}")),
            (Some(own), None) => Some(own.to_string()),
            (None, side) => side,
        }
    }

    pub(in crate::app) fn beside(parallel: usize) -> Option<String> {
        (parallel > 0).then(|| {
            format!(
                "{} em paralelo",
                plural(parallel, "subagente", "subagentes")
            )
        })
    }

    /// O que a lista de passos aberta ainda não mostra: a espera e os subagentes ao lado (o
    /// passo ou a fase do próprio agente já aparecem logo abaixo do cabeçalho).
    pub(in crate::app) fn beyond_steps(&self) -> Option<String> {
        match self {
            Doing::Delegating { .. } => self.label(),
            Doing::Step { parallel, .. } | Doing::Model { parallel, .. } => Self::beside(*parallel),
        }
    }

    /// Título e detalhe do aviso de agente parado há `t` (já formatado), dizendo quem está calado.
    pub(in crate::app) fn stall_copy(&self, t: &str) -> (String, &'static str) {
        match self {
            Doing::Delegating { live, paused } => (
                if live + paused > 1 {
                    format!("Os subagentes não dão sinal há {t}")
                } else {
                    format!("O subagente não dá sinal há {t}")
                },
                "O agente espera o resultado deles e segue assim que terminarem. Esperar dá mais tempo; parar encerra o agente e o que ele abriu, e a conversa fica salva.",
            ),
            Doing::Step { label, .. } => (
                format!("{label}: sem saída há {t}"),
                "Um passo demorado pode ficar em silêncio até terminar. Esperar dá mais tempo; parar encerra o agente e o que ele abriu, e a conversa fica salva.",
            ),
            Doing::Model {
                label: Some(phase), ..
            } if ["Escrevendo arquivo", "Editando arquivo", "Preparando"]
                .iter()
                .any(|p| phase.starts_with(p)) =>
            {
                (
                    format!("{phase} há {t} (sem novos bytes)"),
                    "O provedor pode estar montando um arquivo ou bloco grande antes de enviar. Esperar dá mais tempo; parar encerra a execução e salva a conversa.",
                )
            }
            Doing::Model { .. } => (
                format!("O agente não manda nada há {t}"),
                "O provedor pode estar lento ou a conexão caiu sem avisar. Parar encerra o agente e o que ele abriu; a conversa fica salva.",
            ),
        }
    }
}

/// O fim do turno sem mais nada a dizer: com passos, nem linha ganha (o cabeçalho do bloco já diz).
pub(in crate::app) const DONE: &str = "Concluído";

/// Texto da linha de fim do turno. Com passos, o tempo e a contagem já estão no cabeçalho do
/// bloco ("Trabalhou por 48 s, 3 passos"): aqui sobra "Concluído" e o custo, se houver.
pub(in crate::app) fn done_label(text: &str, has_steps: bool) -> String {
    let Some(rest) = text.strip_prefix("Concluído: ") else {
        return text.to_string();
    };
    if !has_steps {
        return text.to_string();
    }
    let cost: Vec<&str> = rest
        .split(", ")
        .filter(|part| part.starts_with("US$"))
        .collect();
    if cost.is_empty() {
        DONE.to_string()
    } else {
        format!("{DONE}: {}", cost.join(", "))
    }
}

pub(in crate::app) fn is_edit_tool(name: &str) -> bool {
    ToolKind::from_name(name) == ToolKind::Edit
}

/// Pedido do agente na tela, esperando a pessoa.
pub(in crate::app) struct PendingAsk {
    pub(in crate::app) id: String,
    pub(in crate::app) kind: AskKind,
    pub(in crate::app) text: String,
    pub(in crate::app) options: Vec<String>,
    /// Resposta escrita (perguntas e informações).
    pub(in crate::app) draft: String,
}

/// Mensagens mandadas até as dicas de teclado da tela inicial saírem.
pub(in crate::app) const HINTS_UNTIL: u32 = 5;

/// Intervalo entre salvamentos com mudanças pendentes; maior com um agente escrevendo.
pub(in crate::app) const SAVE_EVERY: Duration = Duration::from_millis(1500);
pub(in crate::app) const SAVE_EVERY_RUNNING: Duration = Duration::from_secs(15);
/// Depois de uma gravação que falhou, quanto esperar para tentar de novo.
pub(in crate::app) const SAVE_RETRY: Duration = Duration::from_secs(30);

pub(in crate::app) fn rel_to_workspace(path: &Path, ws_dir: &Path, proj_path: &Path) -> String {
    path.strip_prefix(ws_dir)
        .or_else(|_| path.strip_prefix(proj_path))
        .unwrap_or(path)
        .display()
        .to_string()
}

/// Assinatura O(1) para caches de altura/culling: comprimento + pontas da mensagem.
pub(in crate::app) fn fast_msg_sig(s: &str) -> u64 {
    let b = s.as_bytes();
    let mut h = crate::util::Fnv64::seeded((b.len() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    h.bytes(&b[..b.len().min(64)]);
    h.bytes(&b[b.len().saturating_sub(64)..]);
    h.finish_u64()
}

pub(in crate::app) fn palette_key(p: &Palette) -> u64 {
    let mut h = crate::util::Fnv64::seeded(u64::from(p.dark));
    for c in [
        p.ink,
        p.text2,
        p.text3,
        p.accent,
        p.highlight,
        p.page,
        p.code_bg,
        p.border,
    ] {
        h.bytes(&c.to_array());
    }
    h.finish_u64()
}

#[derive(Clone, Default)]
pub(in crate::app) struct WrapRows {
    pub(in crate::app) key: (usize, u64, i32),
    pub(in crate::app) offsets: Vec<f32>,
}

impl WrapRows {
    pub(in crate::app) fn prepare(
        &mut self,
        n: usize,
        sig: u64,
        text_w: f32,
        digit: f32,
        line_chars: impl Fn(usize) -> usize,
    ) {
        let key = (n, sig, (text_w * 2.0) as i32);
        if self.key == key && self.offsets.len() == n + 1 {
            return;
        }
        self.key = key;
        self.offsets.clear();
        self.offsets.reserve(n + 1);
        let cols = (text_w / digit.max(1.0)).floor().max(1.0) as usize;
        let mut acc = 0.0f32;
        for i in 0..n {
            self.offsets.push(acc);
            let wraps = line_chars(i).max(1).div_ceil(cols);
            acc += (wraps as f32 * CODE_ROW_H).max(CODE_ROW_H);
        }
        self.offsets.push(acc);
    }

    pub(in crate::app) fn range(&self, n: usize, vp: egui::Rect) -> std::ops::Range<usize> {
        let start = self.offsets[1..]
            .partition_point(|&bottom| bottom < vp.min.y)
            .min(n);
        let end = self.offsets[..n]
            .partition_point(|&top| top <= vp.max.y)
            .min(n);
        start..end.max(start)
    }

    pub(in crate::app) fn apply_fixes(&mut self, fixes: &[(usize, f32)]) {
        if fixes.is_empty() {
            return;
        }
        let n = self.offsets.len().saturating_sub(1);
        let mut shift = 0.0f32;
        let mut fi = 0;
        let mut prev_old = self.offsets[0];
        for idx in 0..n {
            let cur_old = self.offsets[idx + 1];
            let old_h = cur_old - prev_old;
            prev_old = cur_old;
            if fi < fixes.len() && fixes[fi].0 == idx {
                shift += fixes[fi].1 - old_h;
                fi += 1;
            }
            self.offsets[idx + 1] += shift;
        }
    }
}

pub(in crate::app) enum SaveTask {
    #[cfg(test)]
    Bytes(Vec<u8>),
    Store(Box<Store>),
}

/// Grava o estado em outra thread. Se chegarem vários salvamentos enquanto um grava, só o
/// mais novo é escrito.
pub(in crate::app) struct Saver {
    pub(in crate::app) tx: Option<std::sync::mpsc::Sender<SaveTask>>,
    pub(in crate::app) errors: std::sync::mpsc::Receiver<String>,
    pub(in crate::app) thread: Option<std::thread::JoinHandle<()>>,
}

impl Saver {
    pub(in crate::app) fn start(path: PathBuf, mut saved_revs: HashMap<u64, u64>) -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<SaveTask>();
        let (err_tx, errors) = std::sync::mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("slim-desktop-salvar".into())
            .spawn(move || {
                // Reaproveita o buffer, o mapa de revisões e o hash do cabeçalho já gravados em disco.
                let mut buf = Vec::with_capacity(4096);
                let mut last_header_hash = None;
                while let Ok(mut task) = rx.recv() {
                    while let Ok(newer) = rx.try_recv() {
                        task = newer;
                    }
                    let res = match task {
                        #[cfg(test)]
                        SaveTask::Bytes(bytes) => store::write_atomic(&path, &bytes),
                        SaveTask::Store(snapshot) => {
                            let res = store::save_sharded_with_header_hash(
                                &path,
                                &snapshot,
                                &mut saved_revs,
                                &mut last_header_hash,
                                &mut buf,
                            );
                            // Solta o retrato logo após serializar.
                            drop(snapshot);
                            res
                        }
                    };
                    if let Err(e) = res {
                        let _ = err_tx.send(e.to_string());
                        crate::agent::wake();
                    }
                }
            })
            .ok();
        Saver {
            tx: Some(tx),
            errors,
            thread,
        }
    }

    /// Entrega bytes já serializados para gravar (usado nos testes); devolve-os se não há quem grave.
    #[cfg(test)]
    pub(in crate::app) fn write(&self, bytes: Vec<u8>) -> Result<(), Vec<u8>> {
        match (&self.tx, &self.thread) {
            (Some(tx), Some(_)) => tx.send(SaveTask::Bytes(bytes)).map_err(|e| match e.0 {
                SaveTask::Bytes(b) => b,
                SaveTask::Store(_) => unreachable!(),
            }),
            _ => Err(bytes),
        }
    }

    /// Entrega o estado para serializar e gravar em segundo plano; devolve-o se não há quem grave.
    pub(in crate::app) fn write_store(&self, snapshot: Store) -> Result<(), Box<Store>> {
        let boxed = Box::new(snapshot);
        match (&self.tx, &self.thread) {
            (Some(tx), Some(_)) => tx.send(SaveTask::Store(boxed)).map_err(|e| match e.0 {
                SaveTask::Store(s) => s,
                #[cfg(test)]
                SaveTask::Bytes(_) => unreachable!(),
            }),
            _ => Err(boxed),
        }
    }

    pub(in crate::app) fn failed(&self) -> Option<String> {
        self.errors.try_iter().last()
    }

    /// Termina o que estiver na fila e devolve o último erro, se houve.
    pub(in crate::app) fn finish(mut self) -> Option<Result<(), String>> {
        drop(self.tx.take());
        let thread = self.thread.take()?;
        let _ = thread.join();
        Some(self.errors.try_iter().last().map_or(Ok(()), Err))
    }
}

/// Quantos passos guardar lidos antes de recomeçar a lista (cada um é pequeno).
pub(in crate::app) const TOOL_FACTS_MAX: usize = 50_000;

/// O que a tela usa da entrada de um passo.
pub(in crate::app) struct ToolFacts {
    /// Tamanho do nome e da entrada: confere que o índice ainda é o mesmo passo.
    pub(in crate::app) key: (usize, usize),
    pub(in crate::app) summary: String,
    pub(in crate::app) files: Vec<String>,
    pub(in crate::app) stats: Option<(usize, usize)>,
    pub(in crate::app) todos: Option<Vec<(String, TodoState)>>,
    /// O diff do passo de edição, montado na primeira vez que o passo é aberto.
    pub(in crate::app) diff: std::sync::OnceLock<Option<Vec<workspace::DiffLine>>>,
}

impl ToolFacts {
    pub(in crate::app) fn read(name: &str, input: &str) -> Self {
        ToolFacts {
            key: (name.len(), input.len()),
            summary: tool_summary(input),
            files: edited_files(name, input),
            stats: edit_stats(name, input),
            todos: todo_items(name, input),
            diff: Default::default(),
        }
    }
}

/// Linhas acrescentadas e tiradas por um passo de edição, quando a entrada diz: Edit (antes e
/// depois), MultiEdit, Write (o arquivo todo) e patches (linhas com + e −).
pub(in crate::app) fn edit_stats(name: &str, input: &str) -> Option<(usize, usize)> {
    if !is_edit_tool(name) {
        return None;
    }
    let lines = |s: &str| if s.is_empty() { 0 } else { s.lines().count() };
    let patch = |t: &str| {
        let add = t
            .lines()
            .filter(|l| l.starts_with('+') && !l.starts_with("+++"))
            .count();
        let del = t
            .lines()
            .filter(|l| l.starts_with('-') && !l.starts_with("---"))
            .count();
        (add > 0 || del > 0).then_some((add, del))
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(input) else {
        return patch(input);
    };
    // O Slim informa as contas da edição (mesmo quando o diff mostrado foi cortado).
    let count = |k: &str| {
        v.get(k)
            .and_then(|x| x.as_u64())
            .and_then(|n| usize::try_from(n).ok())
    };
    if let (Some(added), Some(removed)) = (count("added"), count("removed")) {
        return Some((added, removed));
    }
    let text =
        |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_owned);
    if let (Some(old), Some(new)) = (text(&v, "old_string"), text(&v, "new_string")) {
        return Some((lines(&new), lines(&old)));
    }
    if let Some(edits) = v.get("edits").and_then(|e| e.as_array()) {
        return Some(edits.iter().fold((0, 0), |(a, d), e| {
            (
                a + lines(&text(e, "new_string").unwrap_or_default()),
                d + lines(&text(e, "old_string").unwrap_or_default()),
            )
        }));
    }
    if let Some(content) = text(&v, "content") {
        return Some((lines(&content), 0));
    }
    ["patch", "input"]
        .iter()
        .find_map(|k| text(&v, k))
        .and_then(|t| patch(&t))
}

/// Arquivos mexidos por um passo de edição (o caminho como o agente escreveu).
pub(in crate::app) fn edited_files(name: &str, input: &str) -> Vec<String> {
    if !is_edit_tool(name) {
        return Vec::new();
    }
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(input) {
        if let Some(p) = ["file_path", "path", "notebook_path"]
            .iter()
            .find_map(|k| v.get(*k).and_then(|x| x.as_str()))
        {
            return vec![p.to_string()];
        }
        let patch = ["patch", "input"]
            .iter()
            .find_map(|k| v.get(*k).and_then(|x| x.as_str()))
            .unwrap_or("");
        return patch_files(patch);
    }
    // Codex manda "update caminho" por linha; patches crus, "*** Update File: caminho".
    let files = patch_files(input);
    if !files.is_empty() {
        return files;
    }
    input
        .lines()
        .filter_map(|l| l.split_once(' ').map(|(_, path)| path.trim().to_string()))
        .filter(|p| !p.is_empty())
        .collect()
}

pub(in crate::app) fn patch_files(patch: &str) -> Vec<String> {
    patch
        .lines()
        .filter_map(|l| {
            ["*** Update File: ", "*** Add File: ", "*** Delete File: "]
                .iter()
                .find_map(|k| l.strip_prefix(k))
        })
        .map(|p| p.trim().to_string())
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum TodoState {
    Done,
    Doing,
    Todo,
}

/// Itens de uma lista de tarefas do agente (TodoWrite do Claude Code e do OpenCode, update_plan
/// do Codex, write_todos do Gemini). Os cancelados saem: não são mais parte do plano.
pub(in crate::app) fn todo_items(name: &str, input: &str) -> Option<Vec<(String, TodoState)>> {
    if ToolKind::from_name(name) != ToolKind::Todo {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(input).ok()?;
    let list = v.get("todos").or_else(|| v.get("plan"))?.as_array()?;
    let items: Vec<(String, TodoState)> = list
        .iter()
        .filter_map(|t| {
            let text = ["content", "step", "text", "description"]
                .iter()
                .find_map(|k| t.get(*k).and_then(|x| x.as_str()))?;
            let state = match t.get("status").and_then(|x| x.as_str()).unwrap_or("") {
                "cancelled" | "canceled" => return None,
                "completed" | "done" => TodoState::Done,
                "in_progress" | "active" => TodoState::Doing,
                _ => TodoState::Todo,
            };
            Some((text.to_string(), state))
        })
        .collect();
    (!items.is_empty()).then_some(items)
}

/// Quantas letras da resposta mostrar no próximo quadro: um ritmo mínimo constante que acelera
/// quando o texto que chegou fica para trás (alcança o atraso em cerca de 0,05 s).
pub(in crate::app) fn reveal_step(shown: f32, total: usize, dt: f32) -> f32 {
    let total = total as f32;
    if shown >= total {
        return total;
    }
    let rate = REVEAL_MIN_CPS.max((total - shown) * REVEAL_CATCH_UP);
    (shown + rate * dt.max(0.0)).min(total)
}

/// Revelação imediata no primeiro quadro de uma resposta nova para evitar atraso perceptível.
pub(in crate::app) fn initial_reveal_step(total: usize) -> f32 {
    reveal_step(0.0, total, 1.0 / 60.0).max(4.min(total) as f32)
}

/// Tira do fim tokens de Markdown incompletos na janela de revelação do streaming (cerca parcial,
/// `#` sem título, link `[texto](url` sem fecho, ou `**`/`~~`/`` ` `` solto no fim) para não
/// piscar sintaxe crua por alguns quadros.
pub(in crate::app) fn sanitize_streaming_tail(text: &str) -> &str {
    // Descobre se estamos dentro de uma cerca de código aberta.
    let mut open_fence: Option<(u8, usize)> = None;
    let mut last_line_start = 0usize;
    let mut pos = 0usize;
    for chunk in text.split_inclusive('\n') {
        last_line_start = pos;
        pos += chunk.len();
        let line = chunk.trim_end_matches(['\r', '\n']);
        let t = line.trim_start();
        if let Some((fch, flen, finfo)) = parse_fence(t) {
            match open_fence {
                Some((och, olen)) => {
                    if fch == och && flen >= olen && finfo.trim().is_empty() {
                        open_fence = None;
                    }
                }
                None => {
                    if fch != b'`' || !finfo.contains('`') {
                        open_fence = Some((fch, flen));
                    }
                }
            }
        }
    }
    if text.ends_with('\n') {
        return text;
    }
    let last_raw = &text[last_line_start..];
    let last = last_raw.trim();
    if let Some((och, olen)) = open_fence {
        // Dentro de cerca aberta: só esconde começo parcial da cerca de fechamento.
        if !last.is_empty() && last.len() < olen && last.bytes().all(|b| b == och) {
            return &text[..last_line_start];
        }
        return text;
    }
    // Fora de cerca: esconde começo parcial de cerca (` `` `, `~~`) ou título vazio (`###`).
    if !last.is_empty()
        && last.len() < 3
        && (last.chars().all(|c| c == '`') || last.chars().all(|c| c == '~'))
    {
        return &text[..last_line_start];
    }
    if !last.is_empty() && last.len() <= 6 && last.chars().all(|c| c == '#') {
        return &text[..last_line_start];
    }
    // Link incompleto `[rótulo](https://...` na última linha: segura até o `)` chegar.
    if let Some(mid_rel) = last_raw.rfind("](")
        && !last_raw[mid_rel + 2..].contains(')')
        && let Some(open_rel) = last_raw[..mid_rel].rfind('[')
    {
        return &text[..last_line_start + open_rel];
    }
    // Delimitador inline recém-aberto colado no fim (`text **` / `text ~~` / `text \``).
    for delim in ["***", "**", "~~", "`"] {
        if let Some(before) = text.strip_suffix(delim) {
            let prev_ws = before.is_empty()
                || before
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_whitespace() || matches!(c, '(' | '[' | '{'));
            if prev_ws {
                return before;
            }
        }
    }
    text
}

/// Primeira letra em minúscula ("Editando app.rs" → "editando app.rs").
pub(in crate::app) fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_lowercase().chain(c).collect(),
        None => String::new(),
    }
}

/// Altura máxima (px) da lista aberta no plano fixo acima do campo.
pub(in crate::app) const PLAN_LIST_MAX_H: f32 = 180.0;

/// Lista de tarefas do agente num passo da conversa.
pub(in crate::app) fn todo_list(ui: &mut Ui, p: &Palette, items: &[(String, TodoState)]) {
    egui::Frame::new()
        .fill(p.code_bg)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(theme::BLOCK_RADIUS))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| todo_rows(ui, p, items));
}

/// Itens da lista: feita (✓, apagada), em andamento (em destaque) e por fazer (○).
pub(in crate::app) fn todo_rows(ui: &mut Ui, p: &Palette, items: &[(String, TodoState)]) {
    ui.set_width(ui.available_width());
    ui.spacing_mut().item_spacing.y = 4.0;
    for (text, state) in items {
        ui.horizontal(|ui| {
            let (icon, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
            // As três marcas no mesmo tamanho: ✓ feita, anel com miolo na atual, anel vazio na que falta.
            let rich = match state {
                TodoState::Done => RichText::new(text).size(theme::FS_SMALL).color(p.text3),
                TodoState::Doing => RichText::new(text)
                    .font(theme::medium(theme::FS_SMALL))
                    .color(p.ink),
                TodoState::Todo => RichText::new(text).size(theme::FS_SMALL).color(p.text2),
            };
            match state {
                TodoState::Done => paint_icon(ui.painter(), icon.center(), "✓", 13.0, p.text3),
                TodoState::Doing => {
                    ui.painter()
                        .circle_stroke(icon.center(), 4.5, Stroke::new(1.2, p.ink));
                    ui.painter().circle_filled(icon.center(), 2.2, p.ink);
                }
                TodoState::Todo => {
                    ui.painter()
                        .circle_stroke(icon.center(), 4.5, Stroke::new(1.2, p.text3));
                }
            }
            ui.add(egui::Label::new(rich).wrap());
        });
    }
}

/// Ritmo mínimo da resposta chegando (letras por segundo) e quanto do atraso some por segundo.
pub(in crate::app) const REVEAL_MIN_CPS: f32 = 180.0;
pub(in crate::app) const REVEAL_CATCH_UP: f32 = 36.0;
/// Piso de opacidade durante a revelação de streaming: evita texto invisível no primeiro quadro.
pub(in crate::app) const STREAM_FADE_FLOOR: f32 = 0.45;

pub(in crate::app) fn stream_fade_opacity(progress: f32) -> f32 {
    STREAM_FADE_FLOOR + (1.0 - STREAM_FADE_FLOOR) * progress.clamp(0.0, 1.0)
}

/// As três opções do seletor de tema, com os ícones.
pub(in crate::app) fn theme_items(
    p: &Palette,
) -> [(&'static str, Option<(&'static str, Color32)>); 3] {
    [
        ("Sistema", Some(("◐", p.ink))),
        ("Claro", Some(("☀", p.ink))),
        ("Escuro", Some(("☾", p.ink))),
    ]
}

/// Altura dos títulos de seção da sidebar.
pub(in crate::app) const SECTION_H: f32 = theme::ROW_DENSE;
/// Respiro acima do convite de uma tela vazia.
pub(in crate::app) const EMPTY_STATE_TOP: f32 = theme::SPACE_XXL + theme::SPACE_XL;

/// Título de seção da sidebar ("Fixadas", "Projetos"), no eixo dos nomes de projeto e de sessão.
pub(in crate::app) fn section_label(
    ui: &mut Ui,
    t: &str,
    p: &Palette,
) -> (egui::Rect, egui::Response) {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), SECTION_H), Sense::hover());
    let g = tracked(
        ui.painter(),
        t,
        FontId::proportional(theme::FS_CAPTION),
        p.text3.gamma_multiply(0.85),
        theme::TRACK_SMALL,
    );
    ui.painter().galley(
        rect.left_center() + Vec2::new(SESSION_X, -g.size().y / 2.0),
        g,
        Color32::PLACEHOLDER,
    );
    (rect, resp)
}

/// Título de seção que abre e fecha ("Arquivadas"): a linha inteira é o alvo, com a seta ao lado
/// do nome (como nos projetos) e a contagem na coluna dos indicadores.
pub(in crate::app) fn section_toggle(
    ui: &mut Ui,
    t: &str,
    count: usize,
    open: bool,
    p: &Palette,
) -> egui::Response {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), SECTION_H), Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, true, open, format!("{t}: {count}"))
    });
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    if h > 0.0 {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(theme::ROW_RADIUS),
            p.hover.gamma_multiply(h),
        );
    }
    let color = p.text3.gamma_multiply(0.85).lerp_to_gamma(p.text2, h);
    let g = tracked(
        ui.painter(),
        t,
        FontId::proportional(theme::FS_CAPTION),
        color,
        theme::TRACK_SMALL,
    );
    let name = egui::Rect::from_min_size(
        rect.left_center() + Vec2::new(SESSION_X, -g.size().y / 2.0),
        g.size(),
    );
    ui.painter().galley(name.min, g, Color32::PLACEHOLDER);
    paint_chevron(
        ui.painter(),
        name.right_center() + Vec2::new(9.0, 0.5),
        anim(ui, resp.id.with("open"), open),
        color,
    );
    ui.painter().text(
        egui::pos2(rect.right() - 12.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        count.to_string(),
        FontId::proportional(theme::FS_CAPTION),
        p.text3.gamma_multiply(0.8),
    );
    focus_ring(ui, &resp, rect, theme::ROW_RADIUS, p);
    resp
}

/// Colunas de ação na ponta direita das linhas da sidebar, da borda para dentro:
/// índice 0 = menu (`dx = 14`), índice 1 = ação ao lado (`dx = 38`), índice 2 = próxima (`dx = 62`).
pub(in crate::app) fn edge_actions_n<const N: usize>(right_center: egui::Pos2) -> [egui::Rect; N] {
    std::array::from_fn(|i| {
        let dx = 14.0 + i as f32 * 24.0;
        egui::Rect::from_center_size(right_center - Vec2::new(dx, 0.0), Vec2::splat(22.0))
    })
}

/// As duas colunas de ação na ponta direita das linhas da sidebar: a da borda (o menu) e a do
/// lado (a ação direta). As mesmas no rótulo "Projetos" e nos projetos.
pub(in crate::app) fn edge_actions(right_center: egui::Pos2) -> [egui::Rect; 2] {
    edge_actions_n::<2>(right_center)
}

/// As ordens da lista de projetos, com o ícone e o nome de cada uma no menu.
pub(in crate::app) const SORT_CHOICES: [(SortOrder, &str, &str); 3] = [
    (SortOrder::Recent, "⏱", "Mais recentes"),
    (SortOrder::Alphabetical, "A–Z", "Alfabética"),
    (SortOrder::Manual, "☰", "Manual"),
];

/// Texto numa linha com espaço extra entre as letras (ver `theme::TRACK_SMALL`).
pub(in crate::app) fn tracked(
    painter: &egui::Painter,
    text: &str,
    font: FontId,
    color: Color32,
    spacing: f32,
) -> std::sync::Arc<egui::Galley> {
    let format = egui::text::TextFormat {
        font_id: font,
        color,
        extra_letter_spacing: spacing,
        ..Default::default()
    };
    painter.layout_job(egui::text::LayoutJob::single_section(
        text.to_owned(),
        format,
    ))
}

/// Altura das etiquetas em pílula.
pub(in crate::app) const TAG_H: f32 = 18.0;

pub(in crate::app) fn tag_width(painter: &egui::Painter, text: &str) -> f32 {
    (tracked(
        painter,
        text,
        FontId::proportional(theme::FS_CAPTION),
        Color32::PLACEHOLDER,
        theme::TRACK_SMALL,
    )
    .size()
    .x + 14.0)
        .max(TAG_H)
}

/// Etiqueta em pílula ("Padrão", "em uso", contagens), a partir do meio da borda esquerda.
pub(in crate::app) fn paint_tag(
    painter: &egui::Painter,
    left_center: egui::Pos2,
    text: &str,
    ink: Color32,
    fill: Color32,
) -> egui::Rect {
    let g = tracked(
        painter,
        text,
        FontId::proportional(theme::FS_CAPTION),
        ink,
        theme::TRACK_SMALL,
    );
    let r = egui::Rect::from_min_size(
        egui::pos2(left_center.x, left_center.y - TAG_H / 2.0),
        Vec2::new((g.size().x + 14.0).max(TAG_H), TAG_H),
    );
    painter.rect_filled(r, CornerRadius::same((TAG_H / 2.0) as u8), fill);
    painter.galley(r.center() - g.size() / 2.0, g, ink);
    r
}

/// Rótulo de campo: 18 px acima (separa os grupos) e os 6 px do egui até o campo.
pub(in crate::app) fn field_label(ui: &mut Ui, t: &str, p: &Palette) {
    ui.add_space(theme::SPACE_L);
    ui.label(
        RichText::new(t)
            .font(theme::medium(theme::FS_SMALL))
            .color(p.text2),
    );
}

/// Recuo dos campos de formulário: com uma linha de texto dá a altura dos botões (36).
pub(in crate::app) const FIELD_PAD: Margin = Margin {
    left: 12,
    right: 12,
    top: 9,
    bottom: 9,
};

/// Campo de texto de formulário: 38 px, largura toda.
pub(in crate::app) fn text_field(ui: &mut Ui, text: &mut String, hint: &str) -> egui::Response {
    ui.add(
        TextEdit::singleline(text)
            .desired_width(f32::INFINITY)
            .margin(FIELD_PAD)
            .hint_text(hint),
    )
}

/// Campo da pasta: ícone à esquerda e o botão de escolher dentro do próprio campo, à direita.
/// A janela do Finder abre sem travar o app; `pending` recebe a pasta quando a pessoa escolhe.
pub(in crate::app) fn folder_field(
    ui: &mut Ui,
    path: &mut String,
    pending: &mut bg::BgSlot<Option<PathBuf>>,
    p: &Palette,
) {
    field_label(ui, "Pasta", p);
    if let Some(Some(dir)) = pending.poll() {
        // O nome não é preenchido: o campo mostra o nome da pasta como sugestão.
        *path = dir.display().to_string();
    }
    let busy = pending.is_busy();
    let pick_w = Btn::new("Escolher", Kind::Secondary).small().width(ui, p);
    let mut pick = Btn::new(if busy { "Abrindo" } else { "Escolher" }, Kind::Secondary).small();
    pick.min.x = pick_w;
    let pad = Margin {
        left: 36,
        right: (pick_w + 14.0) as i8,
        ..FIELD_PAD
    };
    let r = ui
        .add(
            TextEdit::singleline(path)
                .desired_width(f32::INFINITY)
                .margin(pad)
                .font(egui::TextStyle::Monospace)
                .hint_text(
                    RichText::new("Escolha a pasta ou cole o caminho dela")
                        .font(FontId::monospace(theme::MONO))
                        .color(p.text3),
                ),
        )
        .rect;
    paint_icon(
        ui.painter(),
        egui::pos2(r.left() + 20.0, r.center().y),
        "📁",
        15.0,
        p.text3,
    );
    let slot = egui::Rect::from_min_max(
        egui::pos2(r.right() - pick_w - 5.0, r.top()),
        egui::pos2(r.right() - 5.0, r.bottom()),
    );
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(slot)
            .layout(Layout::right_to_left(Align::Center)),
    );
    if pick
        .show(&mut inner, p)
        .on_hover_text("Escolher a pasta no Finder")
        .clicked()
        && !busy
    {
        let start = PathBuf::from(path.trim());
        let mut dlg = rfd::AsyncFileDialog::new();
        if start.is_dir() {
            dlg = dlg.set_directory(&start);
        }
        // Criado aqui (na thread da interface) o painel já começa a abrir; a espera fica noutra thread.
        let choice = dlg.pick_folder();
        pending.spawn(ui.ctx(), move || {
            crate::util::block_on(choice).map(|h| h.path().to_path_buf())
        });
    }
}

/// Placa do projeto: neutra, só a pasta em cinza. O projeto se reconhece pelo nome ao lado.
pub(in crate::app) fn project_tile(painter: &egui::Painter, r: egui::Rect, p: &Palette) {
    painter.rect(
        r,
        CornerRadius::same((r.width() * 0.26) as u8),
        p.hover,
        Stroke::new(1.0, p.border),
        egui::StrokeKind::Inside,
    );
    paint_glyph(painter, r.shrink(r.width() * 0.24), "📁", p.text2);
}

/// Contorno de um retângulo arredondado como linha fechada (para o tracejado).
pub(in crate::app) fn rounded_rect_points(r: egui::Rect, radius: f32) -> Vec<egui::Pos2> {
    let rad = radius.min(r.width() / 2.0).min(r.height() / 2.0);
    let corners = [
        (egui::pos2(r.right() - rad, r.top() + rad), -90.0_f32),
        (egui::pos2(r.right() - rad, r.bottom() - rad), 0.0),
        (egui::pos2(r.left() + rad, r.bottom() - rad), 90.0),
        (egui::pos2(r.left() + rad, r.top() + rad), 180.0),
    ];
    let mut pts = Vec::with_capacity(4 * 7 + 1);
    for (c, start) in corners {
        for k in 0..=6 {
            let a = (start + 15.0 * k as f32).to_radians();
            pts.push(c + rad * Vec2::new(a.cos(), a.sin()));
        }
    }
    pts.push(pts[0]);
    pts
}

/// Até duas iniciais de um nome: "slim-desktop" → "SD", "Thiago Santos" → "TS", "app" → "A".
pub(in crate::app) fn initials(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| c.is_whitespace() || "-_./".contains(c))
        .filter(|w| w.chars().next().is_some_and(char::is_alphanumeric))
        .collect();
    let first = |w: &str| {
        w.chars()
            .next()
            .map(|c| c.to_uppercase().collect::<String>())
            .unwrap_or_default()
    };
    match words.as_slice() {
        [] => String::new(),
        [one] => first(one),
        [a, .., b] if words.len() > 2 && name.contains(' ') => format!("{}{}", first(a), first(b)),
        [a, b, ..] => format!("{}{}", first(a), first(b)),
    }
}

/// Caminho que cabe na largura, cortado por pasta: mantém o começo ("~") e as últimas pastas
/// que couberem ("~/…/projetos/app"). Se nem a última pasta couber, corta o meio dela.
pub(in crate::app) fn elide_path(full: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(full) {
        return full.to_string();
    }
    let parts: Vec<&str> = full.trim_end_matches('/').split('/').collect();
    if parts.len() < 3 {
        return elide_middle(full, full.chars().count() * 2 / 3);
    }
    let head = parts[0];
    let mut best = None;
    for k in (2..parts.len()).rev() {
        let t = format!("{head}/…/{}", parts[k..].join("/"));
        if fits(&t) {
            best = Some(t);
        } else {
            break;
        }
    }
    best.unwrap_or_else(|| {
        let last = format!("…/{}", parts[parts.len() - 1]);
        if fits(&last) {
            last
        } else {
            elide_middle(&last, 24)
        }
    })
}

/// Caminho no topo da prévia e do diff. Sem espaço, corta as pastas do meio ("src/…/app.rs") em
/// vez do fim: o nome do arquivo, que é o que diz qual é, fica sempre à vista.
pub(in crate::app) fn path_label(ui: &mut Ui, path: &str) -> egui::Response {
    let font = theme::medium(theme::FS_SMALL);
    let max_w = ui.available_width();
    let shown = elide_path(path, |t| {
        ui.painter()
            .layout_no_wrap(t.to_owned(), font.clone(), Color32::PLACEHOLDER)
            .size()
            .x
            <= max_w
    });
    ui.add(egui::Label::new(RichText::new(shown).font(font)).truncate())
        .on_hover_text(path)
}

/// Opção de "Tamanho do texto" mais perto do zoom atual.
pub(in crate::app) fn nearest_step(scale: f32) -> usize {
    ZOOM_STEPS
        .iter()
        .enumerate()
        .min_by(|a, b| (a.1 - scale).abs().total_cmp(&(b.1 - scale).abs()))
        .map_or(1, |(i, _)| i)
}

/// Ícone de cada modo: olho (só lê), lista (planeja), lápis (edita), `</>` (código: acesso total
/// por programas) e cadeado aberto (acesso total). Todos na cor do texto: o modo se lê pelo
/// ícone, não por uma cor de alerta.
pub(in crate::app) fn mode_icon(a: Autonomy, p: &Palette) -> (&'static str, Color32) {
    let glyph = match a {
        Autonomy::ReadOnly => "eye",
        Autonomy::Plan => "☑",
        Autonomy::Edit => "✏",
        Autonomy::Full => "lock-open",
        Autonomy::Code => "code",
    };
    (glyph, p.text2)
}

/// Placa de um objeto (projeto ou sessão): a marca dele, o nome e uma linha de detalhe.
/// `well` põe a placa num quadro, para mostrar o que um diálogo de exclusão vai remover.
pub(in crate::app) fn plate(
    ui: &mut Ui,
    p: &Palette,
    tile: f32,
    well: bool,
    paint: impl FnOnce(&egui::Painter, egui::Rect),
    title: &str,
    sub: &str,
) {
    let frame = if well {
        egui::Frame::new()
            .fill(if p.dark { p.highlight } else { p.surface })
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(theme::BUTTON_RADIUS))
            .inner_margin(Margin::same(theme::SPACE_L as i8))
    } else {
        egui::Frame::NONE
    };
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = theme::SPACE_L;
            let (r, _) = ui.allocate_exact_size(Vec2::splat(tile), Sense::hover());
            paint(ui.painter(), r);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = theme::SPACE_XXS;
                // No alto de um diálogo, o título de todos os diálogos; dentro de um poço, o do texto.
                ui.add(
                    egui::Label::new(RichText::new(title).font(theme::medium(if well {
                        theme::FS_READ
                    } else {
                        theme::FS_TITLE
                    })))
                    .truncate(),
                );
                ui.add(
                    egui::Label::new(RichText::new(sub).size(theme::FS_SMALL).color(p.text3))
                        .truncate(),
                );
            });
        });
    });
}

/// O que um diálogo de exclusão faz: a perda em tinta e, em cinza, o que continua como está.
pub(in crate::app) fn consequence(ui: &mut Ui, p: &Palette, lose: &str, keep: &str) {
    ui.spacing_mut().item_spacing.y = 2.0;
    ui.add(egui::Label::new(RichText::new(lose).size(theme::FS_UI)).wrap());
    ui.add(egui::Label::new(RichText::new(keep).size(theme::FS_UI).color(p.text2)).wrap());
}

/// Rodapé de um formulário: o erro (se houver) à esquerda e os botões à direita.
pub(in crate::app) fn footer(ui: &mut Ui, p: &Palette, error: &str, buttons: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), theme::BUTTON_HEIGHT),
        Layout::right_to_left(Align::Center),
        |ui| {
            buttons(ui);
            if !error.is_empty() {
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let (dot, _) = ui.allocate_exact_size(Vec2::new(14.0, 16.0), Sense::hover());
                    paint_icon(ui.painter(), dot.center(), "alert", 13.5, p.danger);
                    ui.add(
                        egui::Label::new(
                            RichText::new(error).color(p.danger).size(theme::FS_SMALL),
                        )
                        .truncate(),
                    );
                });
            }
        },
    );
}

/// Respiro de cada lado do texto num segmento, e o vão entre a trilha e a pastilha.
pub(in crate::app) const SEG_PAD: f32 = 14.0;
pub(in crate::app) const SEG_INSET: f32 = 3.0;

/// Largura do texto (e do ícone) de cada opção, medida no peso da escolhida: a trilha não
/// muda de tamanho quando a escolha muda.
pub(in crate::app) fn seg_contents(ui: &Ui, items: &[(&str, Option<(&str, Color32)>)]) -> Vec<f32> {
    items
        .iter()
        .map(|(label, dot)| {
            seg_galley(
                ui,
                label,
                theme::medium(theme::FS_UI),
                Color32::PLACEHOLDER,
                Color32::PLACEHOLDER,
            )
            .size()
            .x + if dot.is_some() { ICON + ICON_GAP } else { 0.0 }
        })
        .collect()
}

/// Texto de uma opção dos seletores segmentados. "Rótulo\tnúmero" mostra o número menor e em
/// cinza, à parte do rótulo (ex.: "Mudanças\t11").
pub(in crate::app) fn seg_galley(
    ui: &Ui,
    label: &str,
    font: FontId,
    ink: Color32,
    count: Color32,
) -> std::sync::Arc<egui::Galley> {
    let (name, num) = label.split_once('\t').unwrap_or((label, ""));
    let mut job = egui::text::LayoutJob::default();
    job.append(
        name,
        0.0,
        egui::TextFormat {
            valign: Align::Center,
            ..egui::TextFormat::simple(font, ink)
        },
    );
    if !num.is_empty() {
        job.append(
            num,
            6.0,
            egui::TextFormat {
                valign: Align::Center,
                ..egui::TextFormat::simple(FontId::proportional(theme::FS_SMALL), count)
            },
        );
    }
    ui.painter().layout_job(job)
}

/// Largura justa para um controle segmentado: o texto de cada opção com o mesmo respiro.
pub(in crate::app) fn seg_fit_width(ui: &Ui, items: &[(&str, Option<(&str, Color32)>)]) -> f32 {
    (seg_contents(ui, items)
        .iter()
        .map(|c| c + 2.0 * SEG_PAD)
        .sum::<f32>()
        + 2.0 * SEG_INSET)
        .ceil()
}

/// Conteúdo de uma aba das `segmented`: ao trocar de aba, o novo esmaece por `MOTION_FAST` e
/// chega 4 px do lado da aba de onde veio.
pub(in crate::app) fn tab_enter<R>(
    ui: &mut Ui,
    id: Id,
    tab: usize,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let key = id.with("entrada");
    let now = ui.input(|i| i.time);
    let (last, mut since, mut sign) = ui
        .data(|d| d.get_temp::<(usize, f64, f32)>(key))
        .unwrap_or((tab, f64::NEG_INFINITY, 0.0));
    if last != tab {
        (since, sign) = (now, if tab > last { 1.0 } else { -1.0 });
    }
    ui.data_mut(|d| d.insert_temp(key, (tab, since, sign)));
    let dur = motion(ui.ctx(), theme::MOTION_FAST);
    let t = if dur > 0.0 {
        anim_progress(ui.ctx(), since, dur as f64)
    } else {
        1.0
    };
    let rect = ui
        .available_rect_before_wrap()
        .translate(Vec2::new((1.0 - t) * 4.0 * sign, 0.0));
    // Id fixo: as áreas de rolagem e animações dentro não dependem do que veio antes na tela.
    ui.scope_builder(
        egui::UiBuilder::new()
            .id_salt(key)
            .max_rect(rect)
            .layout(*ui.layout()),
        |ui| {
            ui.multiply_opacity(t);
            add(ui)
        },
    )
    .inner
}

/// Fundo de uma opção não escolhida com o mouse em cima (`h`) ou pressionada: uma pastilha
/// fantasma que mostra onde o clique vai cair.
pub(in crate::app) fn seg_ghost(p: &Palette, h: f32, down: bool) -> Color32 {
    if down {
        p.border_strong.gamma_multiply(0.7)
    } else {
        p.border.gamma_multiply(h)
    }
}

/// Cor do ícone de uma opção: aceso na escolhida; nas outras, apagado até o mouse chegar.
pub(in crate::app) fn seg_icon_color(p: &Palette, on: bool, h: f32) -> Color32 {
    if on {
        p.ink
    } else {
        p.text3.lerp_to_gamma(p.text2, h)
    }
}

/// Controle segmentado: uma trilha com as opções lado a lado e uma pastilha que desliza até a
/// escolhida. Cada segmento tem o tamanho do texto, com a sobra da trilha dividida por igual.
/// `items` são o texto e, se houver, um ícone. Devolve o índice clicado.
pub(in crate::app) fn segmented(
    ui: &mut Ui,
    p: &Palette,
    id: Id,
    width: f32,
    items: &[(&str, Option<(&str, Color32)>)],
    selected: usize,
) -> Option<usize> {
    segmented_sized(
        ui,
        p,
        id,
        Vec2::new(width, theme::BUTTON_HEIGHT),
        items,
        &[],
        selected,
    )
}

pub(in crate::app) struct SegTrack {
    pub(in crate::app) id: Id,
    pub(in crate::app) rect: egui::Rect,
    pub(in crate::app) track_radius: u8,
    pub(in crate::app) pill_radius: u8,
    pub(in crate::app) inset: f32,
    pub(in crate::app) selected: usize,
    pub(in crate::app) hover_cursor: bool,
}

pub(in crate::app) fn segmented_core<'a>(
    ui: &mut Ui,
    p: &Palette,
    track: SegTrack,
    spans: &[(f32, f32)],
    label_for: impl Fn(usize) -> String,
    tooltip_for: impl Fn(usize) -> Option<&'a str>,
    paint_item: impl Fn(&mut Ui, usize, egui::Rect, bool, f32),
) -> Option<usize> {
    let rect = |(left, w): (f32, f32)| {
        egui::Rect::from_min_size(
            track.rect.min + Vec2::new(left, track.inset),
            Vec2::new(w, track.rect.height() - 2.0 * track.inset),
        )
    };
    ui.painter()
        .add(theme::well(track.rect, track.track_radius, p));
    let ghosts = ui.painter().add(egui::Shape::Noop);
    let sel = track.selected.min(spans.len().saturating_sub(1));
    if let Some(&(left, w)) = spans.get(sel) {
        let left = ease_to(ui.ctx(), track.id.with("l"), left, theme::MOTION_MOVE);
        let w = ease_to(ui.ctx(), track.id.with("w"), w, theme::MOTION_MOVE);
        ui.painter()
            .extend(theme::raised(rect((left, w)), track.pill_radius, p));
    }
    let mut clicked = None;
    let mut under = Vec::new();
    for (i, &span) in spans.iter().enumerate() {
        let r = rect(span);
        let resp = ui.interact(r, track.id.with(i), Sense::click());
        let on = i == sel;
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, label_for(i))
        });
        let resp = match tooltip_for(i) {
            Some(tip) => resp.on_hover_text(tip),
            None => resp,
        };
        if resp.clicked() && !on {
            clicked = Some(i);
        }
        let h = anim(ui, resp.id.with("hover"), resp.hovered());
        if !on {
            let fill = seg_ghost(p, h, resp.is_pointer_button_down_on());
            if fill.a() > 0 {
                under.push(egui::Shape::rect_filled(
                    pressed(ui, &resp, r),
                    CornerRadius::same(track.pill_radius),
                    fill,
                ));
            }
            if track.hover_cursor && resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        }
        paint_item(ui, i, r, on, h);
        focus_ring(ui, &resp, r, track.pill_radius, p);
    }
    ui.painter().set(ghosts, egui::Shape::Vec(under));
    clicked
}

/// O `segmented` numa altura própria. `names`, quando vem, dá a cada opção o nome que o leitor
/// de tela diz e que aparece na dica: é o que uma opção só de ícone precisa.
pub(in crate::app) fn segmented_sized(
    ui: &mut Ui,
    p: &Palette,
    id: Id,
    size: Vec2,
    items: &[(&str, Option<(&str, Color32)>)],
    names: &[&str],
    selected: usize,
) -> Option<usize> {
    let (track, _) = ui.allocate_exact_size(size, Sense::hover());
    let contents = seg_contents(ui, items);
    let extra = ((track.width() - 2.0 * SEG_INSET - contents.iter().sum::<f32>())
        / items.len().max(1) as f32)
        .max(0.0);
    let mut x = SEG_INSET;
    let spans: Vec<(f32, f32)> = contents
        .iter()
        .map(|c| {
            let s = (x, c + extra);
            x += c + extra;
            s
        })
        .collect();
    segmented_core(
        ui,
        p,
        SegTrack {
            id,
            rect: track,
            track_radius: theme::BUTTON_RADIUS,
            pill_radius: theme::BUTTON_RADIUS - 3,
            inset: SEG_INSET,
            selected,
            hover_cursor: true,
        },
        &spans,
        |i| {
            names
                .get(i)
                .copied()
                .map_or_else(|| items[i].0.replace('\t', " "), str::to_owned)
        },
        |i| names.get(i).copied(),
        |ui, i, r, on, h| {
            let (label, dot) = items[i];
            let font = if on {
                theme::medium(theme::FS_UI)
            } else {
                FontId::proportional(theme::FS_UI)
            };
            let ink = if on {
                p.ink
            } else {
                p.text2.lerp_to_gamma(p.ink, h)
            };
            let galley = seg_galley(ui, label, font, ink, p.text3);
            let content = galley.size().x + if dot.is_some() { ICON + ICON_GAP } else { 0.0 };
            let mut at = r.center().x - content / 2.0;
            if let Some((glyph, _)) = dot {
                paint_icon(
                    ui.painter(),
                    egui::pos2(at + ICON / 2.0, r.center().y),
                    glyph,
                    ICON,
                    seg_icon_color(p, on, h),
                );
                at += ICON + ICON_GAP;
            }
            ui.painter().galley(
                egui::pos2(at, r.center().y - galley.size().y / 2.0),
                galley,
                ink,
            );
        },
    )
}

/// Controle segmentado dos menus: cada segmento do tamanho do texto (com a sobra dividida por
/// igual) e uma pastilha que desliza até o escolhido. `mark_w` > 0 reserva uma marca antes do
/// texto, desenhada por `mark(painter, caixa, índice, cor)`. Devolve o índice clicado.
pub(in crate::app) fn fit_segmented(
    ui: &mut Ui,
    p: &Palette,
    id: Id,
    labels: &[&str],
    selected: usize,
    mark_w: f32,
    mark: impl Fn(&egui::Painter, egui::Rect, usize, Color32),
) -> Option<usize> {
    const INSET: f32 = 3.0;
    const H: f32 = 32.0;
    if labels.is_empty() {
        return None;
    }
    let (track, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), H), Sense::hover());
    let font = FontId::proportional(theme::FS_SMALL);
    let galleys: Vec<_> = labels
        .iter()
        .map(|l| {
            ui.painter()
                .layout_no_wrap((*l).to_owned(), font.clone(), Color32::PLACEHOLDER)
        })
        .collect();
    let lead = if mark_w > 0.0 { mark_w + 6.0 } else { 0.0 };
    let contents: Vec<f32> = galleys.iter().map(|g| lead + g.size().x).collect();
    let extra = ((track.width() - 2.0 * INSET - contents.iter().sum::<f32>())
        / labels.len() as f32)
        .max(0.0);
    let mut x = INSET;
    let spans: Vec<(f32, f32)> = contents
        .iter()
        .map(|c| {
            let s = (x, c + extra);
            x += c + extra;
            s
        })
        .collect();
    segmented_core(
        ui,
        p,
        SegTrack {
            id,
            rect: track,
            track_radius: theme::ROW_RADIUS,
            pill_radius: theme::ROW_RADIUS - 2,
            inset: INSET,
            selected,
            hover_cursor: false,
        },
        &spans,
        |i| labels[i].to_owned(),
        |_| None,
        |ui, i, r, on, h| {
            let color = if on {
                p.ink
            } else {
                p.text2.lerp_to_gamma(p.ink, h)
            };
            let mut at = r.center().x - contents[i] / 2.0;
            if mark_w > 0.0 {
                mark(
                    ui.painter(),
                    egui::Rect::from_min_size(
                        egui::pos2(at, r.center().y - mark_w / 2.0),
                        Vec2::splat(mark_w),
                    ),
                    i,
                    color,
                );
                at += lead;
            }
            ui.painter().galley(
                egui::pos2(at, r.center().y - galleys[i].size().y / 2.0),
                galleys[i].clone(),
                color,
            );
        },
    )
}

/// Ícone da interface. Os nomes curtos ("＋", "⌕"…) apontam para ícones Lucide (traço fino,
/// cantos arredondados), desenhados pela fonte de ícones embutida; o centro do ícone fica no
/// centro de `r`. "■" (parar) é desenhado como quadrado cheio.
pub(in crate::app) fn paint_glyph(painter: &egui::Painter, r: egui::Rect, glyph: &str, c: Color32) {
    let size = (r.width().min(r.height()) * 0.66).clamp(14.0, 16.5);
    // Os desenhos que a fonte de ícones não tem (ou que são vetoriais próprios, como o Swarm).
    if is_vector_icon(glyph) {
        paint_icon(painter, r.center(), glyph, size, c);
        return;
    }
    if glyph == "■" {
        let q = egui::Rect::from_center_size(r.center(), Vec2::splat(size * 0.6));
        painter.rect_filled(q, CornerRadius::same(theme::RADIUS_XXS), c);
        return;
    }
    // Mencionar (@arquivo): o próprio caractere, no tamanho do ícone.
    if glyph == "@" {
        painter.text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            "@",
            FontId::proportional(size),
            c,
        );
        return;
    }
    let Some(ch) = lucide(glyph) else {
        painter.circle_filled(r.center(), 2.0, c);
        return;
    };
    painter.text(
        r.center(),
        egui::Align2::CENTER_CENTER,
        ch,
        theme::icons(size),
        c,
    );
}

/// Os ícones que o `paint_icon` desenha em vetor, por não estarem na fonte.
pub(in crate::app) fn is_vector_icon(glyph: &str) -> bool {
    matches!(
        glyph,
        "dot-ring" | "lock-open" | "code" | "image" | "keyboard" | "◇" | "−" | "↓" | "↩"
    )
}

/// Ícone Lucide num tamanho exato, centrado em `c` (o `paint_glyph` escolhe o tamanho pela caixa).
pub(crate) fn paint_icon(
    painter: &egui::Painter,
    c: egui::Pos2,
    glyph: &str,
    size: f32,
    color: Color32,
) {
    // Desenhos que a fonte de ícones não tem: o anel com ponto (não lida), o cadeado aberto e o
    // `</>` (o modo Code e o programa que ele roda).
    match glyph {
        "dot-ring" => {
            painter.circle_stroke(c, size * 0.36, Stroke::new(1.3, color));
            painter.circle_filled(c, size * 0.14, color);
            return;
        }
        // O "lock-open" do Lucide (grade de 24, traço 2): a caixa e a haste aberta à direita.
        "lock-open" => {
            let u = size / 24.0;
            let at = |x: f32, y: f32| c + Vec2::new((x - 12.0) * u, (y - 12.0) * u);
            let stroke = Stroke::new((2.0 * u).max(1.1), color);
            painter.rect_stroke(
                egui::Rect::from_min_max(at(3.0, 11.0), at(21.0, 22.0)),
                CornerRadius::same((2.0 * u).round() as u8),
                stroke,
                egui::StrokeKind::Middle,
            );
            // Sobe do lado esquerdo e faz o arco (raio 5, centro em 12,7) até o ponto (16,9, 6).
            let (from, to) = (
                std::f32::consts::PI,
                (-1.0f32).atan2(4.9) + std::f32::consts::TAU,
            );
            let mut pts = vec![at(7.0, 11.0)];
            pts.extend(
                (0..=16)
                    .map(|k| from + (to - from) * k as f32 / 16.0)
                    .map(|a| at(12.0 + 5.0 * a.cos(), 7.0 + 5.0 * a.sin())),
            );
            painter.add(egui::Shape::line(pts, stroke));
            return;
        }
        // O "code" do Lucide (grade de 24, traço 2): `<` de (8,6) a (8,18) e `>` de (16,6) a (16,18).
        "code" => {
            let u = size / 24.0;
            let at = |x: f32, y: f32| c + Vec2::new((x - 12.0) * u, (y - 12.0) * u);
            let stroke = Stroke::new((2.0 * u).max(1.1), color);
            painter.add(egui::Shape::line(
                vec![at(8.0, 6.0), at(2.0, 12.0), at(8.0, 18.0)],
                stroke,
            ));
            painter.add(egui::Shape::line(
                vec![at(16.0, 6.0), at(22.0, 12.0), at(16.0, 18.0)],
                stroke,
            ));
            return;
        }
        // O "image" do Lucide (grade de 24, traço 2): a moldura, o sol e a encosta.
        "image" => {
            let u = size / 24.0;
            let at = |x: f32, y: f32| c + Vec2::new((x - 12.0) * u, (y - 12.0) * u);
            let stroke = Stroke::new((2.0 * u).max(1.1), color);
            painter.rect_stroke(
                egui::Rect::from_min_max(at(3.0, 3.0), at(21.0, 21.0)),
                CornerRadius::same((2.0 * u).round() as u8),
                stroke,
                egui::StrokeKind::Middle,
            );
            painter.circle_stroke(at(9.0, 9.0), 2.0 * u, stroke);
            painter.add(egui::Shape::line(
                vec![at(21.0, 15.0), at(16.0, 10.0), at(5.0, 21.0)],
                stroke,
            ));
            return;
        }
        // O "keyboard" do Lucide (grade de 24, traço 2): a caixa, duas fileiras de teclas e a barra.
        "keyboard" => {
            let u = size / 24.0;
            let at = |x: f32, y: f32| c + Vec2::new((x - 12.0) * u, (y - 12.0) * u);
            let stroke = Stroke::new((2.0 * u).max(1.1), color);
            painter.rect_stroke(
                egui::Rect::from_min_max(at(2.0, 4.0), at(22.0, 20.0)),
                CornerRadius::same((2.0 * u).round() as u8),
                stroke,
                egui::StrokeKind::Middle,
            );
            for (x, y) in [
                (6.0, 8.0),
                (10.0, 8.0),
                (14.0, 8.0),
                (18.0, 8.0),
                (8.0, 12.0),
                (12.0, 12.0),
                (16.0, 12.0),
            ] {
                painter.circle_filled(at(x, y), stroke.width * 0.5, color);
            }
            painter.line_segment([at(7.0, 16.0), at(17.0, 16.0)], stroke);
            return;
        }
        // Ícone vetorial do Swarm (grade de 24, traço fino Lucide): constelação/grafo de 3 nós conectados
        // (coordenador no topo + dois agentes na base) no lugar do robô antigo.
        "◇" => {
            let u = size / 24.0;
            let at = |x: f32, y: f32| c + Vec2::new((x - 12.0) * u, (y - 12.0) * u);
            let sw = (1.85 * u).max(1.1);
            let stroke = Stroke::new(sw, color);
            let n0 = at(12.0, 5.2);
            let n1 = at(5.2, 18.2);
            let n2 = at(18.8, 18.2);
            let r0 = 2.8 * u;
            let r1 = 2.5 * u;
            let edge = |a: egui::Pos2, ra: f32, b: egui::Pos2, rb: f32| {
                let d = b - a;
                let len = d.length().max(1e-3);
                let dir = d / len;
                painter.line_segment(
                    [a + dir * (ra + sw * 0.15), b - dir * (rb + sw * 0.15)],
                    stroke,
                );
            };
            edge(n0, r0, n1, r1);
            edge(n0, r0, n2, r1);
            edge(n1, r1, n2, r1);
            painter.circle_stroke(n0, r0, stroke);
            painter.circle_filled(n0, (1.0 * u).max(0.8), color);
            painter.circle_stroke(n1, r1, stroke);
            painter.circle_stroke(n2, r1, stroke);
            return;
        }
        // "minus", "arrow-down" e "undo-2" do Lucide (grade de 24, traço 2).
        "−" | "↓" | "↩" => {
            let u = size / 24.0;
            let at = |x: f32, y: f32| c + Vec2::new((x - 12.0) * u, (y - 12.0) * u);
            let stroke = Stroke::new((2.0 * u).max(1.1), color);
            let line = |pts: Vec<egui::Pos2>| {
                painter.add(egui::Shape::line(pts, stroke));
            };
            match glyph {
                "−" => line(vec![at(5.0, 12.0), at(19.0, 12.0)]),
                "↓" => {
                    line(vec![at(12.0, 5.0), at(12.0, 19.0)]);
                    line(vec![at(5.0, 12.0), at(12.0, 19.0), at(19.0, 12.0)]);
                }
                _ => {
                    // A ponta em (4,9), a haste até (14,5, 9), a meia-volta (raio 5,5, centro em 14,5, 14,5) e o fim em (11,20).
                    line(vec![at(9.0, 14.0), at(4.0, 9.0), at(9.0, 4.0)]);
                    let mut pts = vec![at(4.0, 9.0)];
                    pts.extend(
                        (0..=16)
                            .map(|k| std::f32::consts::PI * (k as f32 / 16.0 - 0.5))
                            .map(|a| at(14.5 + 5.5 * a.cos(), 14.5 + 5.5 * a.sin())),
                    );
                    pts.push(at(11.0, 20.0));
                    line(pts);
                }
            }
            return;
        }
        _ => {}
    }
    if let Some(ch) = lucide(glyph) {
        painter.text(
            c,
            egui::Align2::CENTER_CENTER,
            ch,
            theme::icons(size),
            color,
        );
    }
}

/// Duração das animações de entrada (s) e quanto a página sobe ao aparecer (px).
pub(in crate::app) const PAGE_ANIM_S: f64 = theme::MOTION_PAGE as f64;
/// Limites do zoom (tamanho do texto).
pub(in crate::app) const ZOOM_MIN: f32 = 0.8;
pub(in crate::app) const ZOOM_MAX: f32 = 1.5;
/// Opções de "Tamanho do texto".
pub(in crate::app) const ZOOM_STEPS: [f32; 4] = [0.9, 1.0, 1.1, 1.25];
pub(in crate::app) const MODAL_ANIM_S: f64 = theme::MOTION_MOVE as f64;
pub(in crate::app) const MODAL_EXIT_S: f64 = theme::MOTION_FAST as f64;
pub(in crate::app) const DIALOG_HEIGHT_ID: &str = "dialog-height";
pub(in crate::app) const DIALOG_EXIT_HEIGHT_ID: &str = "dialog-exit-height";
/// Troca de tema, entrada dos menus e saída de uma linha arquivada.
pub(in crate::app) const THEME_FADE_S: f64 = theme::MOTION_PAGE as f64;
pub(in crate::app) const POPUP_ANIM_S: f64 = theme::MOTION_FAST as f64;
pub(in crate::app) const BUBBLE_ANIM_S: f32 = theme::MOTION_PAGE;
pub(in crate::app) const ROW_ANIM_S: f64 = theme::MOTION_MOVE as f64;
pub(in crate::app) const PAGE_RISE_PX: f32 = 12.0;

/// Progresso 0→1 com desaceleração (cubic-out) de uma animação que começou em `since`
/// (tempo do egui). Enquanto não termina, pede o próximo quadro.
pub(in crate::app) fn anim_progress(ctx: &egui::Context, since: f64, dur: f64) -> f32 {
    let x = ((ctx.input(|i| i.time) - since) / dur).clamp(0.0, 1.0) as f32;
    if x < 1.0 {
        ctx.request_repaint();
    }
    egui::emath::easing::cubic_out(x)
}

/// Altura da faixa da barra de título e largura dos botões da janela, em pontos (somem em tela
/// cheia, onde o macOS esconde a barra).
pub(in crate::app) fn titlebar(ctx: &egui::Context) -> (f32, f32) {
    if ctx.input(|i| i.viewport().fullscreen.unwrap_or(false)) {
        return (0.0, 0.0);
    }
    let z = ctx.zoom_factor();
    (theme::TITLEBAR_PX / z, theme::TRAFFIC_LIGHTS_PX / z)
}

/// A faixa do alto arrasta a janela e, com dois cliques, amplia (como a barra de título do
/// macOS). Registrada antes de tudo: botões e campos desenhados depois nela ganham o clique.
pub(in crate::app) fn titlebar_drag(ui: &mut Ui) {
    let (bar, _) = titlebar(ui.ctx());
    if bar <= 0.0 {
        return;
    }
    let strip = egui::Rect::from_min_size(
        ui.ctx().content_rect().min,
        Vec2::new(ui.ctx().content_rect().width(), bar),
    );
    let resp = ui.interact(
        strip,
        Id::unique("barra-de-titulo"),
        Sense::click_and_drag(),
    );
    if resp.drag_started() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    if resp.double_clicked() {
        let zoomed = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Maximized(!zoomed));
    }
}

/// Movimento de um diálogo em `t` (0 → 1): de 96% a 100% em volta do centro, deslocado `rise`
/// px no começo (positivo: vem de baixo).
pub(in crate::app) fn modal_motion(
    rect: egui::Rect,
    t: f32,
    rise: f32,
) -> egui::emath::TSTransform {
    let s = 0.96 + 0.04 * t;
    egui::emath::TSTransform::new(
        rect.center().to_vec2() * (1.0 - s) + Vec2::new(0.0, (1.0 - t) * rise),
        s,
    )
}

/// Conteúdo cuja altura desliza até a nova quando ele cresce ou encolhe (um erro que aparece, um
/// campo a mais), em vez de saltar; o que passa da altura do momento fica cortado.
pub(in crate::app) fn eased_height(ui: &mut Ui, id: Id, add: impl FnOnce(&mut Ui)) {
    let measured = id.with("medida");
    let top = ui.cursor().min;
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(egui::Rect::from_min_size(top, ui.available_size()))
            .layout(*ui.layout()),
    );
    if let Some(h) = ui.data(|d| d.get_temp::<f32>(measured)) {
        let shown = ease_to(ui.ctx(), id, h, theme::MOTION_MOVE);
        child.shrink_clip_rect(egui::Rect::from_min_size(
            top,
            Vec2::new(f32::INFINITY, shown),
        ));
    }
    add(&mut child);
    let size = child.min_rect().size();
    ui.data_mut(|d| d.insert_temp(measured, size.y));
    let shown = ease_to(ui.ctx(), id, size.y, theme::MOTION_MOVE);
    ui.allocate_exact_size(Vec2::new(size.x, shown), Sense::hover());
}

/// Esquece a altura de `eased_height`: a próxima vez começa na altura do conteúdo.
pub(in crate::app) fn eased_height_forget(ctx: &egui::Context, id: Id) {
    ctx.data_mut(|d| {
        d.remove::<f32>(id.with("medida"));
        d.remove::<(f32, f32, f64)>(id);
    });
}

pub(in crate::app) fn reduce_motion_id() -> Id {
    Id::unique("reduzir-animacoes")
}

/// Duração de um movimento: zero com "Reduzir animações" ligado (as cores ainda esmaecem).
pub(in crate::app) fn motion(ctx: &egui::Context, dur: f32) -> f32 {
    if ctx
        .data(|d| d.get_temp::<bool>(reduce_motion_id()))
        .unwrap_or(false)
    {
        0.0
    } else {
        dur
    }
}

/// Valor que desliza até `target` com desaceleração (cubic-out), em `dur` segundos. Se o alvo
/// muda no meio, o movimento recomeça de onde está. Para posições, passe medidas relativas
/// (ex.: ao começo da trilha), para a rolagem da página não arrastar o desenho.
pub(in crate::app) fn ease_to(ctx: &egui::Context, id: Id, target: f32, dur: f32) -> f32 {
    let now = ctx.input(|i| i.time);
    let dur = motion(ctx, dur);
    let Some((from, to, since)) = ctx.data(|d| d.get_temp::<(f32, f32, f64)>(id)) else {
        ctx.data_mut(|d| d.insert_temp(id, (target, target, now)));
        return target;
    };
    let x = if dur <= 0.0 {
        1.0
    } else {
        (((now - since) as f32) / dur).clamp(0.0, 1.0)
    };
    let current = from + (to - from) * egui::emath::easing::cubic_out(x);
    if to != target {
        ctx.data_mut(|d| d.insert_temp(id, (current, target, now)));
        if dur > 0.0 {
            ctx.request_repaint();
            return current;
        }
        return target;
    }
    if x < 1.0 {
        ctx.request_repaint();
    }
    current
}

/// A linha de quem respondeu, embaixo do balão do pedido.
pub(in crate::app) const MODEL_ROW_H: f32 = 24.0;
/// Vão entre as ações da mensagem (editar, voltar, copiar) e a largura que as três ocupam.
pub(in crate::app) const MSG_ACTIONS_GAP: f32 = 2.0;
pub(in crate::app) const MSG_ACTIONS_W: f32 = 3.0 * 24.0 + 2.0 * MSG_ACTIONS_GAP;

/// Recuo do conteúdo das linhas da sidebar: tudo começa na mesma vertical.
pub(in crate::app) const ROW_PAD: f32 = 10.0;
/// Margem acima da faixa de ações da sidebar e do cabeçalho da conversa (menor sob a barra de
/// título do macOS, que já dá o respiro).
pub(in crate::app) const SIDEBAR_PAD_TOP: i8 = if theme::TITLEBAR_PX > 0.0 { 6 } else { 10 };
/// Largura do trilho que fica no lugar da sidebar recolhida e o raio do ponto de cada projeto.
pub(in crate::app) const RAIL_W: f32 = 48.0;
pub(in crate::app) const RAIL_DOT_R: f32 = 5.0;
/// Rodapé da sidebar: a linha da conta mais o fio acima dela.
pub(in crate::app) const SIDEBAR_FOOT_H: f32 = theme::ROW_H + theme::SPACE_XS;
/// Raio do disco com as iniciais na linha da conta.
pub(in crate::app) const ACCOUNT_DISC_R: f32 = 9.0;
/// Corpo das iniciais dentro do disco da conta.
pub(in crate::app) const ACCOUNT_INITIALS_FS: f32 = 9.5;
/// Linha de sessão com segunda linha (trecho da busca ou o ajuste "Linhas da sessão").
pub(in crate::app) const SESSION_ROW_TWO: f32 = 38.0;

/// Altura da linha de sessão na sidebar; a densidade compacta tira um passo da escala de cada linha.
pub(in crate::app) fn session_row_h(two_lines: bool, compact: bool) -> f32 {
    let h = if two_lines {
        SESSION_ROW_TWO
    } else {
        theme::LIST_ROW
    };
    if compact { h - theme::SPACE_XXS } else { h }
}

/// Altura máxima do texto de um pedido do agente (preso acima do campo) antes de rolar.
pub(in crate::app) const ASK_TEXT_MAX_H: f32 = 180.0;
/// Altura das linhas do cartão de comandos em segundo plano (título e cada comando).
pub(in crate::app) const JOB_ROW_H: f32 = 24.0;

/// Largura da coluna da conversa numa área de largura `full`. Com as colunas laterais deslizando
/// (`pending` px ainda a ceder), vale a largura de "tudo aberto": só a margem muda a cada quadro,
/// e as linhas do texto são quebradas uma vez em vez de em todo quadro do deslize.
pub(in crate::app) fn chat_col(full: f32, pending: f32) -> f32 {
    let col = |w: f32| (w - 48.0).min(theme::TRANSCRIPT_MAX);
    col(full).min(col(full - pending.max(0.0)).max(theme::CHAT_MIN - 48.0))
}

/// Altura do degradê nas pontas das áreas grandes que rolam.
pub(in crate::app) const BIG_FADE: f32 = 32.0;

/// Vão do ponto de cor do projeto até o nome dele (o ponto mais o respiro).
pub(in crate::app) const PROJECT_DOT_W: f32 = 14.0;
/// Onde começa o título de uma sessão na sidebar: embaixo do nome do projeto dela.
pub(in crate::app) const SESSION_X: f32 = ROW_PAD + PROJECT_DOT_W;

/// O tom do projeto: vem da pasta, que não muda quando o projeto é renomeado.
pub(in crate::app) fn project_tone(proj: &Project, p: &Palette) -> Color32 {
    theme::hue(theme::tag_hue(&proj.path.to_string_lossy()), p)
}

/// Tempo (s) das respostas ao mouse: fundo, cor do ícone, giro das setas.
pub(in crate::app) const HOVER_ANIM_S: f32 = theme::MOTION_FAST;

/// 0→1 suave para um estado liga/desliga (mouse em cima, escolhido, aberto) em vez de piscar.
pub(in crate::app) fn anim(ui: &Ui, id: Id, on: bool) -> f32 {
    ui.ctx().animate_bool_with_time(id, on, HOVER_ANIM_S)
}

/// O ícone como caractere, para pôr no meio de um texto (a fonte de ícones é reserva das outras).
pub(in crate::app) fn ic(glyph: &str) -> char {
    lucide(glyph).unwrap_or('•')
}

/// Código do ícone Lucide (lucide-static 1.72) para cada nome curto usado na interface.
pub(in crate::app) fn lucide(glyph: &str) -> Option<char> {
    let code = match glyph {
        "＋" | "+" => 0xe13d, // plus
        "✎" => 0xe172,        // square-pen (nova sessão)
        "⌕" => 0xe151,        // search
        "⚙" => 0xe154,        // settings
        "☀" => 0xe178,        // sun
        "☾" => 0xe11e,        // moon
        "◐" => 0xe2b2,        // sun-moon (tema do sistema)
        "⏱" => 0xe087,        // clock (mais recentes)
        "⋯" => 0xe0b6,        // ellipsis
        "▯" => 0xe12a,        // panel-left (sidebar)
        "◫" => 0xe431,        // panel-right (painel do projeto)
        "▣" => 0xe0d9,        // folder-plus (novo projeto)
        "💻" => 0xe1cd,       // laptop (sessão local)
        "⌄" => 0xe06d,        // chevron-down
        "⌃" => 0xe070,        // chevron-up
        "›" => 0xe06f,        // chevron-right
        "📄" => 0xe0cc,       // file-text
        "✏" => 0xe1f9,        // pencil
        ">_" => 0xe20a,       // square-terminal
        "🌐" => 0xe0e8,       // globe
        "◇" => 0xe1bb,        // bot (agentes)
        "☑" => 0xe1d0,        // list-checks
        "•" => 0xe44f,        // dot
        "ⓘ" => 0xe0f9,        // info
        "☰" => 0xe106,        // list (ordem manual)
        "A–Z" => 0xe415,      // arrow-down-a-z
        "↑" => 0xe04a,        // arrow-up (enviar)
        "📁" => 0xe0d7,       // folder
        "📂" => 0xe247,       // folder-open
        "⇄" => 0xe359,        // git-compare
        "↻" => 0xe145,        // refresh-cw
        "✕" => 0xe1b2,        // x
        "✓" => 0xe06c,        // check
        "←" => 0xe048,        // arrow-left
        "📌" => 0xe259,       // pin
        "🗄" => 0xe041,        // archive
        "🗑" => 0xe18e,        // trash-2
        "↗" => 0xe0b9,        // external-link
        "📎" => 0xe12d,       // paperclip
        "⧉" => 0xe09e,        // copy
        "⚌" => 0xe29a,        // sliders-horizontal
        "🖥" => 0xe11d,        // monitor
        "eye" => 0xe0ba,      // eye (read-only)
        "ok" => 0xe226,       // circle-check
        "fail" => 0xe084,     // circle-x
        "alert" => 0xe077,    // circle-alert
        "key" => 0xe4a3,      // key-round
        "spark" => 0xe412,    // sparkles
        "updown" => 0xe211,   // chevrons-up-down
        "cpu" => 0xe0a9,      // cpu (modelo)
        "plug" => 0xe37f,     // plug
        "repo" => 0xe40a,     // folder-git-2
        _ => return None,
    };
    char::from_u32(code)
}

/// Nó de acessibilidade que o leitor de tela anuncia quando aparece (região "polite"), para
/// avisos que surgem sem a pessoa pedir. Não ocupa espaço nem desenha nada.
pub(in crate::app) fn announce(ui: &mut Ui, id: Id, text: &str) {
    let resp = ui.interact(
        egui::Rect::from_min_size(ui.cursor().min, Vec2::ZERO),
        id,
        Sense::hover(),
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Status, true, text));
    ui.ctx()
        .accesskit_node_builder(resp.id, |n| n.set_live(egui::accesskit::Live::Polite));
}

pub(in crate::app) fn icon_button(
    ui: &mut Ui,
    glyph: &str,
    tip: &str,
    p: &Palette,
) -> egui::Response {
    icon_toggle(ui, glyph, tip, p, false)
}

/// Botão de ícone; `active` deixa o fundo de seleção (ex.: painel do projeto aberto).
pub(in crate::app) fn icon_toggle(
    ui: &mut Ui,
    glyph: &str,
    tip: &str,
    p: &Palette,
    active: bool,
) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(theme::ICON_BUTTON), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, tip));
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    let bg = if resp.is_pointer_button_down_on() {
        p.border
    } else if active {
        p.highlight
    } else {
        p.hover.gamma_multiply(h)
    };
    if bg.a() > 0 {
        ui.painter().rect_filled(
            pressed(ui, &resp, r),
            CornerRadius::same(theme::BUTTON_RADIUS),
            bg,
        );
    }
    match copy_check(ui, &resp, glyph) {
        Some(t) => paint_check(ui.painter(), r.center(), 15.0, t, p.success),
        None => paint_glyph(
            ui.painter(),
            r,
            glyph,
            if active {
                p.ink
            } else {
                p.text2.lerp_to_gamma(p.ink, h)
            },
        ),
    }
    focus_ring(ui, &resp, r, theme::BUTTON_RADIUS, p);
    resp.on_hover_text(tip)
}

/// Filtro em pílula (busca da sidebar): contorno quando desligado, fundo marcado quando ligado.
pub(in crate::app) fn filter_chip(
    ui: &mut Ui,
    label: &str,
    on: bool,
    p: &Palette,
) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(
        label.to_owned(),
        FontId::proportional(theme::FS_SMALL),
        Color32::PLACEHOLDER,
    );
    let (r, resp) = ui.allocate_exact_size(Vec2::new(galley.size().x + 20.0, 24.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, label));
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    let radius = CornerRadius::same(theme::RADIUS_FULL);
    let fill = if resp.is_pointer_button_down_on() {
        p.border
    } else if on {
        p.highlight
    } else {
        p.hover.gamma_multiply(h)
    };
    let stroke = Stroke::new(1.0, if on { p.border_strong } else { p.border });
    ui.painter().rect(
        pressed(ui, &resp, r),
        radius,
        fill,
        stroke,
        egui::StrokeKind::Inside,
    );
    let color = if on {
        p.ink
    } else {
        p.text2.lerp_to_gamma(p.ink, h)
    };
    ui.painter()
        .galley(r.center() - galley.size() / 2.0, galley, color);
    focus_ring(ui, &resp, r, 12, p);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(in crate::app) fn sidebar_action(
    ui: &mut Ui,
    glyph: &str,
    label: &str,
    p: &Palette,
    active: bool,
) -> egui::Response {
    sidebar_item(ui, glyph, label, p, active, true)
}

/// Linha de ação. Com `sel_bg` falso a linha ativa não pinta o próprio fundo: quem chama desenha
/// um marcador único que desliza entre as linhas.
pub(in crate::app) fn sidebar_item(
    ui: &mut Ui,
    glyph: &str,
    label: &str,
    p: &Palette,
    active: bool,
    sel_bg: bool,
) -> egui::Response {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, label));
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    let sel = anim(ui, resp.id.with("sel"), active);
    let bg = if resp.is_pointer_button_down_on() && !active {
        p.border
    } else if sel_bg {
        p.hover.gamma_multiply(h).lerp_to_gamma(p.highlight, sel)
    } else {
        // Sobre o fundo do diálogo, o cinza de passar o mouse do app quase não aparece.
        p.border.gamma_multiply(0.8 * h * (1.0 - sel))
    };
    if bg.a() > 0 {
        ui.painter()
            .rect_filled(r, CornerRadius::same(theme::ROW_RADIUS), bg);
    }
    let ir = egui::Rect::from_center_size(
        r.left_center() + Vec2::new(ROW_PAD + 7.0, 0.0),
        Vec2::splat(18.0),
    );
    // Com o marcador deslizante (abas das Configurações), a aba escolhida ganha o nome em peso médio.
    let icon = p.text2.lerp_to_gamma(p.ink, h.max(sel));
    let font = if !sel_bg && active {
        theme::medium(theme::FS_UI)
    } else {
        FontId::proportional(theme::FS_UI)
    };
    paint_glyph(ui.painter(), ir, glyph, icon);
    ui.painter().text(
        r.left_center() + Vec2::new(ROW_PAD + 22.0, 0.0),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        p.ink,
    );
    focus_ring(ui, &resp, r, theme::ROW_RADIUS, p);
    resp
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum Kind {
    /// Ação principal: fundo cheio na cor do texto.
    Primary,
    /// Ação principal contida (ex.: cartões de erro no escuro): elevada com contorno forte no escuro,
    /// preenchimento escuro no claro, evitando clarão branco excessivo.
    Soft,
    /// Ação secundária: contorno, fundo só ao passar o mouse.
    Secondary,
    /// Ação que apaga ou encerra algo.
    Danger,
    /// Sem contorno: só texto, com fundo ao passar o mouse.
    Ghost,
    /// Ação destrutiva discreta (Remover, Desconectar): texto apagado que fica vermelho ao passar
    /// o mouse. A confirmação vem depois, num diálogo ou num botão `Danger`.
    Quiet,
}

/// Botão de texto do app. Todos têm a mesma altura (34 px; 28 px no `small`), o mesmo raio e a
/// mesma resposta ao mouse: a cor muda suavemente ao passar, escurece ao pressionar e ganha um
/// anel quando está com o foco do teclado.
#[derive(Clone, Copy)]
pub(in crate::app) struct Btn<'a> {
    pub(in crate::app) label: &'a str,
    pub(in crate::app) kind: Kind,
    pub(in crate::app) small: bool,
    pub(in crate::app) selected: bool,
    pub(in crate::app) min: Vec2,
    /// Ícone antes do texto (chip do modo, seletor de projeto).
    pub(in crate::app) icon: Option<(&'static str, Color32)>,
    /// Seta no fim que vira para cima enquanto o menu do botão está aberto.
    pub(in crate::app) chevron: bool,
    /// Barrinhas de nível depois do texto: (acesas, total). O esforço no chip do modelo.
    pub(in crate::app) bars: Option<(usize, usize)>,
    /// Desligado: apagado e sem clique (ex.: "Criar projeto" antes de escolher a pasta).
    pub(in crate::app) enabled: bool,
}

/// Tamanho do ícone antes do texto e o vão até ele.
pub(in crate::app) const ICON: f32 = 14.0;
pub(in crate::app) const ICON_GAP: f32 = 6.0;

impl<'a> Btn<'a> {
    pub(in crate::app) fn new(label: &'a str, kind: Kind) -> Self {
        Btn {
            label,
            kind,
            small: false,
            selected: false,
            min: Vec2::new(0.0, theme::BUTTON_HEIGHT),
            icon: None,
            chevron: false,
            bars: None,
            enabled: true,
        }
    }

    pub(in crate::app) fn small(mut self) -> Self {
        self.small = true;
        self.min.y = theme::BUTTON_HEIGHT_SM;
        self
    }

    /// Marcado (aba escolhida). Hoje só os testes usam; os chips marcam sozinhos com o menu aberto.
    #[cfg(test)]
    pub(in crate::app) fn selected(mut self, on: bool) -> Self {
        self.selected = on;
        self
    }

    pub(in crate::app) fn icon(mut self, glyph: &'static str, color: Color32) -> Self {
        self.icon = Some((glyph, color));
        self
    }

    pub(in crate::app) fn chevron(mut self) -> Self {
        self.chevron = true;
        self
    }

    pub(in crate::app) fn bars(mut self, lit: usize, total: usize) -> Self {
        self.bars = (total > 0).then_some((lit.min(total), total));
        self
    }

    pub(in crate::app) fn height(mut self, h: f32) -> Self {
        self.min.y = h;
        self
    }

    pub(in crate::app) fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    /// Largura do conteúdo: o ícone (se houver), o texto e a seta.
    pub(in crate::app) fn content_w(&self, galley: &egui::Galley) -> f32 {
        galley.size().x
            + if self.icon.is_some() {
                ICON + ICON_GAP
            } else {
                0.0
            }
            + if self.chevron {
                CHEVRON_GAP + CHEVRON_W
            } else {
                0.0
            }
            + self.bars.map_or(0.0, |(_, n)| BARS_GAP + bars_w(n))
    }

    pub(in crate::app) fn galley(&self, ui: &Ui, _p: &Palette) -> std::sync::Arc<egui::Galley> {
        // Botões de ação em peso médio; os chips (com seta de menu) ficam no peso normal.
        let size = if self.small {
            theme::FS_SMALL
        } else {
            theme::FS_UI
        };
        let font = if self.chevron {
            FontId::proportional(size)
        } else {
            theme::medium(size)
        };
        ui.painter()
            .layout_no_wrap(self.label.to_owned(), font, Color32::PLACEHOLDER)
    }

    pub(in crate::app) fn size(&self, galley: &egui::Galley) -> Vec2 {
        let pad = if self.small { 10.0 } else { 14.0 };
        // Com seta, o lado dela fica mais curto: o vazio da seta já faz o respiro.
        let right = if self.chevron { pad - 3.0 } else { pad };
        Vec2::new(
            (self.content_w(galley) + pad + right)
                .ceil()
                .max(self.min.x),
            self.min.y,
        )
    }

    /// Largura que o botão vai ocupar (para reservar espaço ao lado de um campo).
    pub(in crate::app) fn width(&self, ui: &Ui, p: &Palette) -> f32 {
        self.size(&self.galley(ui, p)).x
    }

    /// Fundo, contorno e texto para o estado dado (`h`: mouse em cima, 0→1).
    pub(in crate::app) fn colors(
        &self,
        p: &Palette,
        h: f32,
        down: bool,
    ) -> (Color32, Color32, Color32) {
        let h = if down { 1.0 } else { h };
        match self.kind {
            Kind::Primary => (
                p.ink
                    .lerp_to_gamma(p.page, if down { 0.26 } else { 0.14 * h }),
                Color32::TRANSPARENT,
                p.page,
            ),
            Kind::Soft if p.dark => (
                theme::raised_fill(p).lerp_to_gamma(p.ink, if down { 0.14 } else { 0.06 * h }),
                p.border_strong.lerp_to_gamma(p.ink, 0.18 * h),
                p.ink,
            ),
            Kind::Soft => (
                p.ink
                    .lerp_to_gamma(p.page, if down { 0.26 } else { 0.14 * h }),
                Color32::TRANSPARENT,
                p.page,
            ),
            Kind::Danger => (
                p.danger
                    .lerp_to_gamma(p.ink, if down { 0.24 } else { 0.12 * h }),
                Color32::TRANSPARENT,
                if p.dark { p.page } else { Color32::WHITE },
            ),
            Kind::Quiet => (
                p.danger.gamma_multiply(if down { 0.18 } else { 0.10 * h }),
                Color32::TRANSPARENT,
                p.text3.lerp_to_gamma(p.danger, h),
            ),
            Kind::Secondary | Kind::Ghost => {
                let fill = if self.selected {
                    p.highlight
                        .lerp_to_gamma(p.ink, if down { 0.12 } else { 0.06 * h })
                } else if down {
                    p.border
                } else {
                    // Mais forte que o cinza de passar o mouse das linhas: sobre os cartões, o
                    // botão precisa mostrar que vai responder.
                    p.border.gamma_multiply(0.75 * h)
                };
                let stroke = if self.kind == Kind::Ghost {
                    Color32::TRANSPARENT
                } else {
                    p.border.lerp_to_gamma(p.border_strong, h)
                };
                // Secundário com texto cheio (não parece desligado); o fantasma fica mais apagado.
                let text = if self.selected || self.kind == Kind::Secondary {
                    p.ink
                } else {
                    p.text2.lerp_to_gamma(p.ink, h)
                };
                (fill, stroke, text)
            }
        }
    }

    pub(in crate::app) fn show(mut self, ui: &mut Ui, p: &Palette) -> egui::Response {
        let galley = self.galley(ui, p);
        let (r, resp) = ui.allocate_exact_size(
            self.size(&galley),
            if self.enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, self.enabled, self.selected, self.label)
        });
        if ui.is_rect_visible(r) {
            let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(r));
            // Principal ou de apagar desligado: fundo neutro e texto apagado, legível (a 40% de
            // opacidade o texto branco some no cinza). Os outros só esmaecem.
            let solid = matches!(self.kind, Kind::Primary | Kind::Danger);
            if !self.enabled {
                if !solid {
                    ui.multiply_opacity(0.45);
                }
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::NotAllowed);
                }
            }
            // Menu do botão aberto: fica marcado e a seta vira para cima.
            let open = self.chevron
                && egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
            let open_t = anim(ui, resp.id.with("open"), open);
            self.selected |= open;
            let h = anim(ui, resp.id.with("hover"), self.enabled && resp.hovered());
            let (mut fill, mut stroke, mut text) =
                self.colors(p, h, self.enabled && resp.is_pointer_button_down_on());
            if !self.enabled && solid {
                (fill, stroke, text) = disabled_solid(p);
            }
            let radius = CornerRadius::same(theme::BUTTON_RADIUS);
            ui.painter().rect(
                pressed(ui, &resp, r),
                radius,
                fill,
                Stroke::new(1.0, stroke),
                egui::StrokeKind::Inside,
            );
            let pad = if self.small { 10.0 } else { 14.0 };
            let mut x = if self.chevron {
                r.left() + pad
            } else {
                r.center().x - self.content_w(&galley) / 2.0
            };
            if let Some((glyph, color)) = self.icon {
                let at = egui::pos2(x + ICON / 2.0, r.center().y);
                match copy_check(ui, &resp, glyph) {
                    Some(t) => paint_check(ui.painter(), at, ICON, t, p.success),
                    None => paint_icon(ui.painter(), at, glyph, ICON, color),
                }
                x += ICON + ICON_GAP;
            }
            let mut end = x + galley.size().x;
            ui.painter().galley(
                egui::pos2(x, r.center().y - galley.size().y / 2.0),
                galley,
                text,
            );
            if let Some((lit, n)) = self.bars {
                paint_bars(
                    ui.painter(),
                    egui::pos2(end + BARS_GAP, r.center().y),
                    lit,
                    n,
                    p.text2.lerp_to_gamma(p.ink, h),
                    p.border_strong,
                );
                end += BARS_GAP + bars_w(n);
            }
            if self.chevron {
                let c = egui::pos2(end + CHEVRON_GAP + CHEVRON_W / 2.0, r.center().y);
                paint_flip_chevron(
                    ui.painter(),
                    c,
                    open_t,
                    p.text3.lerp_to_gamma(text, 0.5 * h),
                );
            }
            focus_ring(ui, &resp, r, theme::BUTTON_RADIUS, p);
        }
        resp
    }
}

/// Barrinhas de nível: largura, vão entre elas e vão até o texto.
pub(in crate::app) const BAR_W: f32 = 2.0;
pub(in crate::app) const BAR_STEP: f32 = 3.5;
pub(in crate::app) const BARS_GAP: f32 = 8.0;

pub(in crate::app) fn bars_w(n: usize) -> f32 {
    n as f32 * BAR_STEP - (BAR_STEP - BAR_W)
}

/// `n` barrinhas crescentes (de 4 a 11 px), as `lit` primeiras acesas; `left_center` é o meio da
/// borda esquerda.
pub(in crate::app) fn paint_bars(
    painter: &egui::Painter,
    left_center: egui::Pos2,
    lit: usize,
    n: usize,
    on: Color32,
    off: Color32,
) {
    let base = left_center.y + 5.5;
    for i in 0..n {
        let h = 4.0
            + 7.0
                * if n > 1 {
                    i as f32 / (n - 1) as f32
                } else {
                    1.0
                };
        let x = left_center.x + i as f32 * BAR_STEP;
        let r = egui::Rect::from_min_max(egui::pos2(x, base - h), egui::pos2(x + BAR_W, base));
        painter.rect_filled(
            r,
            CornerRadius::same(theme::RADIUS_XXS),
            if i < lit { on } else { off },
        );
    }
}

/// Seta dos chips: largura e vão até o texto.
pub(in crate::app) const CHEVRON_W: f32 = 8.0;
pub(in crate::app) const CHEVRON_GAP: f32 = 6.0;

/// Seta "⌄" que vira "⌃" conforme `up` vai de 0 a 1 (menu do chip aberto).
pub(in crate::app) fn paint_flip_chevron(
    painter: &egui::Painter,
    c: egui::Pos2,
    up: f32,
    color: Color32,
) {
    let dy = 1.6 * (1.0 - 2.0 * up.clamp(0.0, 1.0));
    let pts = vec![
        c + Vec2::new(-3.6, -dy),
        c + Vec2::new(0.0, dy),
        c + Vec2::new(3.6, -dy),
    ];
    painter.add(egui::Shape::line(pts, Stroke::new(1.4, color)));
}

/// Marca do agente: o anel do app para o Slim; o losango para o agente de teste e para o que
/// sobrou de um programa antigo.
pub(in crate::app) fn paint_agent_mark(
    painter: &egui::Painter,
    r: egui::Rect,
    kind: AgentKind,
    color: Color32,
) {
    if kind == AgentKind::Slim {
        paint_logo(painter, r.center(), r.width() * 0.5, color);
    } else {
        paint_glyph(painter, r.expand(3.0), "◇", color);
    }
}

/// Linha de botões de um diálogo, alinhada à direita (o primeiro que entra fica na ponta).
pub(in crate::app) fn button_row(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), theme::BUTTON_HEIGHT),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            add(ui);
        },
    );
}

/// Anel de foco do teclado (Tab), para quem navega sem mouse.
pub(in crate::app) fn focus_ring(
    ui: &Ui,
    resp: &egui::Response,
    r: egui::Rect,
    radius: u8,
    p: &Palette,
) {
    if resp.has_focus() {
        ui.painter().rect_stroke(
            r.expand(2.0),
            CornerRadius::same(radius + 2),
            Stroke::new(1.5, p.accent),
            egui::StrokeKind::Outside,
        );
    }
}

/// O cursor fica aceso enquanto o texto corre e por mais este tempo (s); depois pisca devagar.
pub(in crate::app) const CARET_HOLD_S: f64 = 0.6;
/// Por quanto tempo (s) as ações da resposta ficam à vista depois que o agente termina.
pub(in crate::app) const ACTIONS_SHOWN_S: f32 = 2.0;
/// Depois do "Concluído", quanto o motor do agente pode levar para desligar antes do pedido de fim.
pub(in crate::app) const CLOSING_GRACE: Duration = Duration::from_secs(10);
/// Passos à vista enquanto o agente trabalha (os anteriores ficam dobrados no topo).
pub(in crate::app) const KEEP_STEPS: usize = 5;
/// Quanto tempo (s) o ✓ verde fica no passo que acabou de terminar.
pub(in crate::app) const STEP_FLASH_S: f32 = 0.6;
pub(in crate::app) const CARET_BLINK_HZ: f64 = 0.9;

/// Últimos `max_chars` caracteres do raciocínio em streaming, alinhados a uma quebra de palavra.
pub(in crate::app) fn thinking_tail(text: &str, max_chars: usize) -> (String, bool) {
    let trimmed = text.trim();
    let slice = if max_chars == 0 {
        if trimmed.is_empty() {
            return (String::new(), false);
        }
        trimmed
    } else {
        let mut rev = trimmed.char_indices().rev();
        let Some((start_byte, _)) = rev.nth(max_chars - 1) else {
            return (trimmed.to_string(), false);
        };
        if rev.next().is_none() {
            return (trimmed.to_string(), false);
        }
        &trimmed[start_byte..]
    };
    let aligned = slice
        .find(char::is_whitespace)
        .map_or(slice, |ws| slice[ws..].trim_start());
    let body = if aligned.is_empty() { slice } else { aligned };
    (format!("… {body}"), true)
}

/// "Pensando…" com um brilho que corre pelas letras. Com animações reduzidas, texto parado.
pub(in crate::app) fn shimmer(ui: &mut Ui, text: &str, size: f32, p: &Palette, reduced: bool) {
    if reduced {
        ui.label(RichText::new(text).size(size).color(p.text3));
        return;
    }
    let t = ui.input(|i| i.time) as f32;
    let n = text.chars().count() as f32;
    // O brilho atravessa o texto e some um pouco além das pontas antes de voltar.
    let x = (t * 8.0) % (n + 10.0) - 5.0;
    let font = FontId::proportional(size);
    let mut job = egui::text::LayoutJob::default();
    let mut buf = [0u8; 4];
    for (i, ch) in text.chars().enumerate() {
        let d = i as f32 - x;
        let k = (-d * d / 5.0).exp();
        job.append(
            ch.encode_utf8(&mut buf),
            0.0,
            egui::TextFormat::simple(font.clone(), p.text3.lerp_to_gamma(p.ink, 0.8 * k)),
        );
    }
    ui.label(job);
    ui.ctx().request_repaint_after(anim_tick(ui.ctx()));
}

/// Intervalo entre quadros de uma animação decorativa: 30 Hz com a janela em foco, 10 Hz sem.
pub(in crate::app) fn anim_tick(ctx: &egui::Context) -> Duration {
    Duration::from_millis(if ctx.input(|i| i.focused) { 33 } else { 100 })
}

/// Texto com algarismos tabulares na fonte do texto: cada dígito fica centrado numa célula da
/// largura do mais largo, e contadores que mudam ao vivo não fazem o resto da linha andar. O
/// `LayoutJob` serve tanto para pintar quanto para um `Label` que corta. Devolve também a folga
/// depois do último dígito, que o `LayoutJob` não guarda (não há espaço no fim de um trecho).
pub(crate) fn tabular_job(
    painter: &egui::Painter,
    text: &str,
    font: &FontId,
    color: Color32,
) -> (egui::text::LayoutJob, f32) {
    let widths: [f32; 10] = std::array::from_fn(|d| {
        painter
            .layout_no_wrap(d.to_string(), font.clone(), color)
            .size()
            .x
    });
    let cell = widths.iter().copied().fold(0.0, f32::max);
    let fmt = egui::TextFormat::simple(font.clone(), color);
    let mut job = egui::text::LayoutJob::default();
    let mut slack = 0.0;
    for (run, digit) in tabular_runs(text) {
        if !digit {
            job.append(run, slack, fmt.clone());
            slack = 0.0;
            continue;
        }
        for (k, d) in run.bytes().enumerate() {
            let half = (cell - widths[(d - b'0') as usize]) / 2.0;
            job.append(&run[k..k + 1], slack + half, fmt.clone());
            slack = half;
        }
    }
    (job, slack)
}

/// Largura que `paint_tabular` vai ocupar.
pub(in crate::app) fn tabular_width(painter: &egui::Painter, text: &str, font: &FontId) -> f32 {
    let (job, slack) = tabular_job(painter, text, font, Color32::PLACEHOLDER);
    painter.layout_job(job).size().x + slack
}

/// Trechos seguidos de algarismos e de não algarismos.
pub(in crate::app) fn tabular_runs(text: &str) -> impl Iterator<Item = (&str, bool)> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let first = rest.chars().next()?;
        let digit = first.is_ascii_digit();
        let end = rest
            .find(|c: char| c.is_ascii_digit() != digit)
            .unwrap_or(rest.len());
        let (run, tail) = rest.split_at(end);
        rest = tail;
        Some((run, digit))
    })
}

/// Texto numa linha com algarismos tabulares; devolve a largura ocupada.
pub(in crate::app) fn paint_tabular(
    painter: &egui::Painter,
    left_center: egui::Pos2,
    text: &str,
    font: &FontId,
    color: Color32,
) -> f32 {
    let (job, slack) = tabular_job(painter, text, font, color);
    let g = painter.layout_job(job);
    let w = g.size().x + slack;
    painter.galley(
        egui::pos2(left_center.x, left_center.y - g.size().y / 2.0),
        g,
        color,
    );
    w
}

/// Um passo do agente como aparece na linha.
pub(in crate::app) struct StepRow<'a> {
    pub(in crate::app) glyph: &'a str,
    /// Verbo apagado: no presente enquanto roda ("Lendo"), no passado depois ("Leu").
    pub(in crate::app) verb: &'a str,
    /// O alvo em mono (o arquivo, o comando).
    pub(in crate::app) target: &'a str,
    /// Alvo que é frase, não código ("2 de 5 feitas"): na fonte do texto.
    pub(in crate::app) prose: bool,
    pub(in crate::app) error: bool,
    /// Erro de ferramenta já recuperado no mesmo turno: alerta âmbar discreto em vez de vermelho forte.
    pub(in crate::app) recovered: bool,
    pub(in crate::app) running: bool,
    pub(in crate::app) took: &'a str,
    /// Linhas acrescentadas e tiradas (edições).
    pub(in crate::app) stats: Option<(usize, usize)>,
    /// Entrada do passo novo (0→1): sobe 4 px e clareia.
    pub(in crate::app) enter: f32,
    /// Logo depois de terminar (1→0): um ✓ verde que dá lugar ao ícone do passo.
    pub(in crate::app) flash: f32,
    /// Recuo (os passos dentro de um grupo aberto ou filhos de Code Mode).
    pub(in crate::app) indent: f32,
    /// Um dado curto depois do alvo ("12 resultados").
    pub(in crate::app) note: Option<&'a str>,
    /// Quanto do passo mais demorado do bloco este levou (0 = sem barra).
    pub(in crate::app) share: f32,
    /// É o passo mais demorado do bloco.
    pub(in crate::app) slow: bool,
    /// Altura da linha (segue `ChatDensity::tool_row_h`).
    pub(in crate::app) row_h: f32,
    /// Seta discreta na margem esquerda para linhas recolhíveis (grupos e células Code Mode).
    pub(in crate::app) chevron: Option<f32>,
    /// Arquivo para atalho rápido `↗` no hover (abre no painel sem expandir o passo).
    pub(in crate::app) open_file: Option<&'a str>,
}

impl StepRow<'static> {
    /// Uma linha parada, já na tela e sem nada além do ícone e do verbo: a base das linhas simples.
    pub(in crate::app) const PLAIN: Self = StepRow {
        glyph: "",
        verb: "",
        target: "",
        prose: true,
        error: false,
        recovered: false,
        running: false,
        took: "",
        stats: None,
        enter: 1.0,
        flash: 0.0,
        indent: 0.0,
        note: None,
        share: 0.0,
        slow: false,
        row_h: 0.0,
        chevron: None,
        open_file: None,
    };
}

/// Colunas da linha de passo, a partir da borda dela: a seta dos grupos, o ícone e o texto. As
/// caixas de detalhe (saída, diff) abrem embaixo do ícone; a linha que explica uma falha, embaixo do texto.
pub(in crate::app) const STEP_CHEVRON_X: f32 = 6.0;
pub(in crate::app) const STEP_ICON_X: f32 = 22.0;
pub(in crate::app) const STEP_TEXT_X: f32 = 36.0;

/// Resposta de `tool_row`: distingue o clique na linha do clique no botão rápido de abrir arquivo.
pub(in crate::app) struct StepRowOut {
    pub(in crate::app) resp: egui::Response,
    pub(in crate::app) opened_file: bool,
}

/// Passo do agente: ícone, verbo, alvo, o que mudou (edições) e a duração logo depois do texto.
pub(in crate::app) fn tool_row(ui: &mut Ui, p: &Palette, step: StepRow) -> StepRowOut {
    let StepRow {
        glyph,
        verb,
        target,
        prose,
        error,
        recovered,
        running,
        took,
        stats,
        enter,
        flash,
        indent,
        note,
        share,
        slow,
        row_h,
        chevron,
        open_file,
    } = step;
    let row_h = if row_h > 0.0 { row_h } else { 24.0 };
    let (slot, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h), Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{verb} {target}"))
    });
    // Navegando com o teclado (↑ ↓), o passo em foco fica à vista.
    if resp.gained_focus() {
        resp.scroll_to_me(None);
    }
    if !ui.is_rect_visible(slot) {
        return StepRowOut {
            resp,
            opened_file: false,
        };
    }
    let dy = if motion(ui.ctx(), 1.0) > 0.0 {
        (1.0 - enter) * 4.0
    } else {
        0.0
    };
    let mut r = slot.translate(Vec2::new(0.0, dy));
    r.min.x += indent;
    let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(slot.union(r)));
    ui.multiply_opacity(enter);
    let mut hovered = resp.hovered();
    let h = anim(ui, resp.id.with("hover"), hovered);
    if h > 0.0 {
        ui.painter().rect_filled(
            r,
            CornerRadius::same(theme::RADIUS_S),
            p.hover.gamma_multiply(h),
        );
    }
    // Colunas fixas (seta → ícone → verbo): respiro limpo mesmo com `<>` (Code Mode).
    if let Some(open) = chevron {
        let chev_c = p.text3.lerp_to_gamma(p.ink, h);
        paint_chevron(
            ui.painter(),
            egui::pos2(r.left() + STEP_CHEVRON_X, r.center().y),
            open,
            chev_c,
        );
    }
    let color = p.text2.lerp_to_gamma(p.ink, h);
    let icon = egui::pos2(r.left() + STEP_ICON_X, r.center().y);
    if running {
        // Na cor do texto, como o resto dos passos.
        spinner(ui, icon, 5.0, p.text2);
    } else if error {
        if recovered {
            paint_icon(ui.painter(), icon, "alert", 13.5, p.warning);
        } else {
            paint_icon(ui.painter(), icon, "fail", 14.0, p.danger);
        }
    } else {
        let ir = egui::Rect::from_center_size(icon, Vec2::splat(16.0));
        paint_glyph(ui.painter(), ir, glyph, color.gamma_multiply(1.0 - flash));
        if flash > 0.0 {
            paint_icon(
                ui.painter(),
                icon,
                "ok",
                14.0,
                p.success.gamma_multiply(flash),
            );
        }
    }
    let verb_c = p.text3.lerp_to_gamma(p.text2, h);
    let mut at = r.left() + STEP_TEXT_X;
    let room = r.right() - 10.0 - at;
    let vr = paint_elided(
        ui.painter(),
        egui::pos2(at, r.center().y),
        verb,
        FontId::proportional(theme::FS_SMALL),
        verb_c,
        room,
    );
    at = vr.right() + 5.0;
    // O tempo e o que mudou ficam reservados no fim; o alvo corta antes deles.
    let font = FontId::proportional(theme::FS_CAPTION);
    let took_w = match (took.is_empty(), running) {
        (true, _) => 0.0,
        (false, true) => tabular_width(ui.painter(), took, &font),
        (false, false) => {
            ui.painter()
                .layout_no_wrap(took.to_owned(), font.clone(), Color32::PLACEHOLDER)
                .size()
                .x
        }
    };
    let stats_text = stats
        .filter(|(a, d)| *a > 0 || *d > 0)
        .map(|(a, d)| (format!("+{a}"), format!("−{d}")));
    let stats_w = stats_text.as_ref().map_or(0.0, |(a, d)| {
        ui.painter()
            .layout_no_wrap(format!("{a} {d}"), font.clone(), Color32::PLACEHOLDER)
            .size()
            .x
            + 10.0
    });
    // A régua dos tempos: uma barra numa coluna fixa antes da coluna dos tempos (alinha de cima a baixo).
    const BAR_W: f32 = 28.0;
    const TIME_COL: f32 = 36.0;
    let ruler = share > 0.0 && !running && took_w > 0.0;
    const RULER_MIN: f32 = 0.34;
    let took_room = if took_w > 0.0 {
        took_w.max(if ruler { TIME_COL } else { 0.0 })
            + 10.0
            + if ruler { BAR_W + 8.0 } else { 0.0 }
    } else {
        0.0
    };
    let note_g = note.map(|n| {
        ui.painter()
            .layout_no_wrap(format!("· {n}"), font.clone(), p.text3)
    });
    let note_w = note_g.as_ref().map_or(0.0, |g| g.size().x + 8.0);
    let open_room = if open_file.is_some() && h > 0.05 {
        24.0
    } else {
        0.0
    };
    if !target.is_empty() {
        let room = r.right() - 10.0 - took_room - stats_w - note_w - open_room - at;
        let font = if prose {
            FontId::proportional(theme::FS_SMALL)
        } else {
            FontId::monospace(theme::MONO_SMALL)
        };
        let tr = paint_elided(
            ui.painter(),
            egui::pos2(at, r.center().y),
            target,
            font,
            color,
            room,
        );
        at = tr.right();
    }
    if let Some((a, d)) = stats_text {
        let ar = ui.painter().text(
            egui::pos2(at + 10.0, r.center().y),
            egui::Align2::LEFT_CENTER,
            a,
            font.clone(),
            p.success,
        );
        let dr = ui.painter().text(
            egui::pos2(ar.right() + 4.0, r.center().y),
            egui::Align2::LEFT_CENTER,
            d,
            font.clone(),
            p.danger,
        );
        at = dr.right();
    }
    if let Some(g) = note_g {
        let x = at + 8.0;
        at = x + g.size().x;
        ui.painter()
            .galley(egui::pos2(x, r.center().y - g.size().y / 2.0), g, p.text3);
    }
    let mut opened_file = false;
    if let Some(path) = open_file
        && h > 0.05
    {
        let right_lim = r.right() - 10.0 - took_room;
        if at + 22.0 <= right_lim {
            let btn_r = egui::Rect::from_center_size(
                egui::pos2(at + 14.0, r.center().y),
                Vec2::splat(18.0),
            );
            let bresp = ui
                .interact(btn_r, resp.id.with("abrir-arq"), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!("Abrir {path} no painel"));
            hovered |= bresp.hovered();
            let bh = anim(ui, bresp.id.with("h"), bresp.hovered());
            if bh > 0.0 {
                ui.painter().rect_filled(
                    btn_r,
                    CornerRadius::same(theme::RADIUS_S),
                    p.border
                        .lerp_to_gamma(p.border_strong, 0.5)
                        .gamma_multiply(bh),
                );
            }
            let ic = p.text3.lerp_to_gamma(p.ink, bh).gamma_multiply(h.max(bh));
            paint_glyph(ui.painter(), btn_r, "↗", ic);
            if bresp.clicked() {
                ui.data_mut(|d| d.insert_temp(file_request_id(), path.to_string()));
                opened_file = true;
            }
            at = btn_r.right();
        }
    }
    let _ = hovered;
    if took_w > 0.0 {
        // Numa coluna encostada à direita (a mesma do raciocínio): os tempos alinham de cima a baixo.
        let pos = egui::pos2((r.right() - 10.0 - took_w).max(at + 10.0), r.center().y);
        if running {
            paint_tabular(ui.painter(), pos, took, &font, p.text3);
        } else {
            // O mais demorado do bloco se destaca um tom acima dos outros.
            let c = if slow {
                p.text2
            } else {
                p.text3.gamma_multiply(0.8)
            };
            ui.painter()
                .text(pos, egui::Align2::LEFT_CENTER, took, font, c);
        }
        // Antes do tempo, uma barra do tamanho do passo perto do mais demorado. Abaixo de um terço dele
        // ela viraria um tracinho que lê como hífen: a coluna fica vazia.
        if ruler && (slow || share >= RULER_MIN) {
            let right = r.right() - 10.0 - TIME_COL - 8.0;
            let w = BAR_W * share.min(1.0);
            let bar = egui::Rect::from_min_max(
                egui::pos2(right - w, r.center().y - 1.5),
                egui::pos2(right, r.center().y + 1.5),
            );
            ui.painter().rect_filled(
                bar,
                CornerRadius::same(theme::RADIUS_XXS),
                if slow { p.text3 } else { p.border_strong },
            );
        }
    }
    focus_ring(ui, &resp, r, theme::RADIUS_S, p);
    StepRowOut { resp, opened_file }
}

/// A resposta `i` é narração: depois dela, ainda no mesmo turno, o agente deu outro passo ou
/// escreveu de novo. Para no próximo pedido da pessoa (e quase sempre na mensagem seguinte).
pub(in crate::app) fn is_narration(msgs: &[Msg], i: usize) -> bool {
    msgs.iter()
        .skip(i + 1)
        .take_while(|m| !matches!(m, Msg::User { .. }))
        .any(|m| {
            matches!(
                m,
                Msg::Tool { .. } | Msg::Thinking { .. } | Msg::Assistant { .. }
            )
        })
}

/// Guarda uma linha do comando que roda (até 3, sem repetir a anterior).
pub(in crate::app) fn push_tail(tail: &mut Vec<String>, line: &str) {
    let line = line.trim();
    if line.is_empty() || tail.last().is_some_and(|l| l == line) {
        return;
    }
    if tail.len() == 3 {
        tail.remove(0);
    }
    tail.push(elide_chars(line, 200));
}

/// O que um grupo de passos iguais fez, contado ("6 arquivos", "3 comandos").
#[cfg(test)]
pub(in crate::app) fn run_noun(verb: &str, n: usize) -> String {
    match verb {
        "Leu" | "Editou" => plural(n, "arquivo", "arquivos"),
        "Rodou" => plural(n, "comando", "comandos"),
        "Buscou" => plural(n, "busca", "buscas"),
        "Executou programa" => plural(n, "programa", "programas"),
        "Analisou" => plural(n, "análise", "análises"),
        "Chamou" => plural(n, "ferramenta", "ferramentas"),
        _ => plural(n, "vez", "vezes"),
    }
}

/// Ferramenta de lista de tarefas (`TodoWrite`, `update_plan`, …).
pub(in crate::app) fn is_todo_tool(name: &str) -> bool {
    ToolKind::from_name(name) == ToolKind::Todo
}

/// Erro de ferramenta recuperado no mesmo turno (se o turno chegou à resposta final ou outro passo
/// subsequente completou sem erro).
pub(in crate::app) fn step_is_recovered(steps: &[Msg], k: usize, turn_recovered: bool) -> bool {
    turn_recovered
        || steps.get(k + 1..).unwrap_or(&[]).iter().any(|m| {
            matches!(
                m,
                Msg::Tool {
                    output: Some(_),
                    is_error: false,
                    ..
                }
            )
        })
}

/// Reconhece se `child_id` pertence à célula `codemode` de `parent_id`, tanto no formato real
/// emitido pelo `slim-core` (`"{batch_id}:{parent_id}:{seq}"`) quanto em mocks (`"{parent_id}:{seq}"`).
pub(in crate::app) fn is_codemode_child_id(parent_id: &str, child_id: &str) -> bool {
    let Some((head, _seq)) = child_id.rsplit_once(':') else {
        return false;
    };
    head == parent_id
        || head
            .strip_suffix(parent_id)
            .is_some_and(|prefix| prefix.ends_with(':'))
}

/// Quantos passos filhos imediatos pertencem a uma célula `codemode`.
pub(in crate::app) fn codemode_children(steps: &[Msg], parent_idx: usize) -> usize {
    let Some(Msg::Tool { id, name, .. }) = steps.get(parent_idx) else {
        return 0;
    };
    if !(name.eq_ignore_ascii_case("codemode") || name.eq_ignore_ascii_case("batch_code"))
        || id.is_empty()
    {
        return 0;
    }
    steps[parent_idx + 1..]
        .iter()
        .take_while(|m| matches!(m, Msg::Tool { id: cid, .. } if is_codemode_child_id(id, cid)))
        .count()
}

pub(in crate::app) fn short_path_leaf(path: &str) -> &str {
    path.rsplit('/').find(|p| !p.is_empty()).unwrap_or(path)
}

/// Rótulo humano curto para uma célula `codemode` sem filhos (ex.: erro de sintaxe ao tentar editar).
pub(in crate::app) fn codemode_script_label(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    let quote_after = |needle: &str| -> Option<String> {
        let idx = trimmed.find(needle)?;
        let rest = trimmed[idx + needle.len()..].trim_start();
        let q = rest.chars().next()?;
        if q != '"' && q != '\'' {
            return None;
        }
        let inner = &rest[q.len_utf8()..];
        let end = inner.find(q)?;
        let val = inner[..end].trim();
        (!val.is_empty()).then(|| val.to_string())
    };
    if (trimmed.contains("slim.patch") || trimmed.contains("slim.edit"))
        && let Some(p) = quote_after("path:")
    {
        return Some(format!("patch em {}", short_path_leaf(&p)));
    }
    if trimmed.contains("slim.shell")
        && let Some(c) = quote_after("command:")
    {
        return Some(elide_chars(&c, 48));
    }
    None
}

/// Resumo legível dos filhos de uma célula `codemode` (ex.: "3 chamadas (leu, buscou, MCP)" ou
/// "editou app.rs, rodou cargo test theme").
pub(in crate::app) fn codemode_summary(
    children: &[Msg],
    summary_of: impl Fn(usize, &str, &str) -> String,
) -> String {
    if children.len() <= 2 {
        let mut parts = Vec::new();
        for (j, m) in children.iter().enumerate() {
            let Msg::Tool { name, input, .. } = m else {
                continue;
            };
            let kind = ToolKind::from_name(name);
            let sum = summary_of(j, name, input);
            let piece = match kind {
                ToolKind::Read if !sum.is_empty() => format!("leu {}", short_path_leaf(&sum)),
                ToolKind::Read => "leu arquivo".to_string(),
                ToolKind::Edit if !sum.is_empty() => format!("editou {}", short_path_leaf(&sum)),
                ToolKind::Edit => "editou arquivo".to_string(),
                ToolKind::Shell if !sum.is_empty() => format!("rodou {}", elide_chars(&sum, 28)),
                ToolKind::Shell => "rodou comando".to_string(),
                ToolKind::Search => "buscou".to_string(),
                ToolKind::CodeIntel => "analisou".to_string(),
                ToolKind::Mcp => "chamou MCP".to_string(),
                ToolKind::Web => "consultou a web".to_string(),
                _ => kind.verb().unwrap_or(name).to_lowercase(),
            };
            parts.push(piece);
        }
        if !parts.is_empty() {
            return parts.join(", ");
        }
    }
    let mut tags: Vec<&'static str> = Vec::new();
    for m in children {
        let Msg::Tool { name, .. } = m else { continue };
        let tag = match ToolKind::from_name(name) {
            ToolKind::Read => "leu",
            ToolKind::Search => "buscou",
            ToolKind::CodeIntel => "analisou",
            ToolKind::Edit => "editou",
            ToolKind::Shell => "rodou",
            ToolKind::Mcp => "MCP",
            ToolKind::Web => "web",
            _ => "outro",
        };
        if !tags.contains(&tag) {
            tags.push(tag);
        }
    }
    let head = plural(children.len(), "chamada", "chamadas");
    if tags.is_empty() {
        head
    } else {
        format!("{head} ({})", tags.join(", "))
    }
}

/// Grupos semânticos na timeline de passos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app) enum SmartGroup {
    /// Célula `codemode` seguida de seus filhos (`parent_id:*`).
    CodeMode { children: usize },
    /// 2+ edições seguidas sem erro no mesmo arquivo.
    SameFileEdit { len: usize, file: String },
    /// 2+ passos de exploração seguidos (leitura, busca, análise) sem erro.
    Explore {
        len: usize,
        reads: usize,
        searches: usize,
        analyses: usize,
    },
    /// 2+ passos homogêneos seguidos de outro tipo.
    Homogeneous { len: usize },
}

/// Agrupa passos semânticos preservando a ordem cronológica e o aninhamento de `codemode`.
pub(in crate::app) fn smart_step_groups(
    steps: &[Msg],
    hidden_mask: &[bool],
    single_file_of: impl Fn(usize, &str, &str) -> Option<String>,
) -> Vec<(usize, SmartGroup)> {
    let is_hidden = |idx: usize| hidden_mask.get(idx).copied().unwrap_or(false);
    let finished_ok = |idx: usize| -> Option<(&str, &str, ToolKind)> {
        if is_hidden(idx) {
            return None;
        }
        match steps.get(idx)? {
            Msg::Tool {
                name,
                input,
                output: Some(_),
                is_error: false,
                ..
            } if !is_todo_tool(name) => {
                Some((name.as_str(), input.as_str(), ToolKind::from_name(name)))
            }
            _ => None,
        }
    };
    let run_len =
        |start: usize, take: &mut dyn FnMut(usize, &str, &str, ToolKind) -> bool| -> usize {
            let mut len = 0;
            while start + len < steps.len() {
                let idx = start + len;
                if codemode_children(steps, idx) > 0 {
                    break;
                }
                let Some((n2, i2, k2)) = finished_ok(idx) else {
                    break;
                };
                if !take(idx, n2, i2, k2) {
                    break;
                }
                len += 1;
            }
            len
        };
    let mut out = Vec::new();
    let mut k = 0;
    while k < steps.len() {
        if is_hidden(k) {
            k += 1;
            continue;
        }
        let cm = codemode_children(steps, k);
        if cm > 0 {
            out.push((k, SmartGroup::CodeMode { children: cm }));
            k += 1 + cm;
            continue;
        }
        let Some((name, input, kind)) = finished_ok(k) else {
            k += 1;
            continue;
        };
        if kind == ToolKind::CodeMode {
            k += 1;
            continue;
        }
        // 1. Edições seguidas no mesmo arquivo (≥2).
        if kind == ToolKind::Edit
            && let Some(file) = single_file_of(k, name, input)
        {
            let len = 1 + run_len(k + 1, &mut |idx, n2, i2, k2| {
                k2 == ToolKind::Edit
                    && single_file_of(idx, n2, i2).as_deref() == Some(file.as_str())
            });
            if len >= 2 {
                out.push((k, SmartGroup::SameFileEdit { len, file }));
                k += len;
                continue;
            }
        }
        // 2. Sequência mista ou homogênea de exploração (≥2 leituras/buscas/análises).
        if kind.is_explore() {
            let (mut reads, mut searches, mut analyses) = (0, 0, 0);
            let len = run_len(k, &mut |_, _, _, k2| {
                if !k2.is_explore() {
                    return false;
                }
                match k2 {
                    ToolKind::Read => reads += 1,
                    ToolKind::Search => searches += 1,
                    ToolKind::CodeIntel => analyses += 1,
                    _ => {}
                }
                true
            });
            if len >= 2 {
                out.push((
                    k,
                    SmartGroup::Explore {
                        len,
                        reads,
                        searches,
                        analyses,
                    },
                ));
                k += len;
                continue;
            }
        }
        // 3. Sequência homogênea de outros passos (≥2).
        let len = 1 + run_len(k + 1, &mut |_, n2, _, k2| {
            k2 != ToolKind::CodeMode && k2 == kind && (kind != ToolKind::Other || n2 == name)
        });
        if len >= 2 {
            out.push((k, SmartGroup::Homogeneous { len }));
            k += len;
            continue;
        }
        k += 1;
    }
    out
}

/// Resumo curto dos passos ocultos no topo de um trabalho longo (ex.: "3 leituras, 2 buscas").
pub(in crate::app) fn hidden_steps_summary(steps: &[Msg]) -> String {
    let (mut reads, mut searches, mut edits, mut shells) = (0usize, 0usize, 0usize, 0usize);
    for m in steps {
        let Msg::Tool { name, .. } = m else { continue };
        match ToolKind::from_name(name) {
            ToolKind::Read => reads += 1,
            ToolKind::Search | ToolKind::CodeIntel => searches += 1,
            ToolKind::Edit => edits += 1,
            ToolKind::Shell => shells += 1,
            _ => {}
        }
    }
    let mut parts = Vec::new();
    if reads > 0 {
        parts.push(plural(reads, "leitura", "leituras"));
    }
    if searches > 0 {
        parts.push(plural(searches, "busca", "buscas"));
    }
    if edits > 0 {
        parts.push(plural(edits, "edição", "edições"));
    }
    if shells > 0 {
        parts.push(plural(shells, "comando", "comandos"));
    }
    parts.join(", ")
}

/// Quantos resultados uma busca do Slim achou: as linhas de acerto ("12: texto", com ou sem
/// "[padrão N] " antes) ou, numa lista de arquivos, as linhas da lista. `None`: não deu para ler.
pub(in crate::app) fn search_hits(output: &str) -> Option<usize> {
    if output.contains("[no matches") {
        return Some(0);
    }
    let hit = |l: &str| {
        let l = if l.starts_with('[') {
            l.split_once("] ").map_or(l, |(_, r)| r)
        } else {
            l
        };
        let digits = l.bytes().take_while(u8::is_ascii_digit).count();
        digits > 0 && l[digits..].starts_with(':')
    };
    let lines: Vec<&str> = output
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let hits = lines.iter().filter(|l| hit(l)).count();
    if hits > 0 {
        return Some(hits);
    }
    // Lista de arquivos (glob, list): as linhas que não são aviso entre colchetes.
    let listed = lines.iter().filter(|l| !l.starts_with('[')).count();
    (listed > 0).then_some(listed)
}

/// Pedido de correção de um passo que falhou: o comando e o fim da saída (até 40 linhas).
pub(in crate::app) fn fix_request_text(target: &str, output: &str) -> String {
    let lines: Vec<&str> = output.trim_end().lines().collect();
    let tail = lines[lines.len().saturating_sub(40)..].join("\n");
    let what = target.trim_end_matches('…');
    format!("O passo `{what}` falhou:\n```\n{tail}\n```\nVeja o que deu errado e corrija.")
}

/// Pedido de "Pedir para corrigir" (o passo que falhou); quem desenha a conversa manda.
pub(in crate::app) fn fix_request_id() -> Id {
    Id::unique("pedir-para-corrigir")
}

/// Que tipo de erro é, pelo texto: muda a ação que o cartão oferece.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app) enum ErrorKind {
    /// Sem login ou chave recusada: conectar o provedor.
    Login,
    /// Limite de uso (429): tentar de novo depois de tantos segundos.
    Limit(u64),
    /// A conversa passou da janela do modelo: resumir.
    Context,
    Other,
}

pub(in crate::app) fn error_kind(text: &str) -> ErrorKind {
    let low = text.to_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| low.contains(w));
    // Um código HTTP solto ("401"), não dentro de outro número ("1401").
    let code = |c: &str| {
        low.match_indices(c).any(|(at, _)| {
            let before = low[..at]
                .chars()
                .next_back()
                .is_none_or(|ch| !ch.is_ascii_digit());
            let after = low[at + c.len()..]
                .chars()
                .next()
                .is_none_or(|ch| !ch.is_ascii_digit());
            before && after
        })
    };
    if code("401")
        || any(&[
            "unauthorized",
            "invalid api key",
            "invalid_api_key",
            "invalid x-api-key",
            "authentication",
            "não está conectado",
            "sem login",
            "not logged in",
            "faça login",
            "token expirado",
            "expired token",
        ])
    {
        return ErrorKind::Login;
    }
    if code("429")
        || code("529")
        || any(&[
            "rate limit",
            "rate_limit",
            "too many requests",
            "quota",
            "limite de uso",
            "overloaded",
        ])
    {
        return ErrorKind::Limit(retry_after_secs(&low).unwrap_or(20));
    }
    if any(&[
        "context length",
        "context window",
        "context_length",
        "maximum context",
        "too many tokens",
        "prompt is too long",
        "janela de contexto",
    ]) {
        return ErrorKind::Context;
    }
    ErrorKind::Other
}

/// O tempo de espera que o provedor pediu ("retry after 30", "try again in 12s"), até 5 min.
pub(in crate::app) fn retry_after_secs(low: &str) -> Option<u64> {
    [
        "retry after ",
        "retry-after: ",
        "retry-after ",
        "try again in ",
        "tente de novo em ",
        "tente novamente em ",
    ]
    .iter()
    .find_map(|cue| {
        let rest = &low[low.find(cue)? + cue.len()..];
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        let n: u64 = digits.parse().ok()?;
        // "500ms" não é segundo.
        (!rest[digits.len()..].trim_start().starts_with("ms")).then_some(n.clamp(1, 300))
    })
}

/// O erro para colar numa issue: o texto inteiro, o modelo, quando e a versão do app.
pub(in crate::app) fn error_report(
    text: &str,
    model: &str,
    at_ms: u64,
    now: u64,
    offset: i64,
) -> String {
    let mut out = format!(
        "Erro no Slim Desktop {}\n\n{}\n",
        env!("CARGO_PKG_VERSION"),
        text.trim()
    );
    if !model.is_empty() {
        out.push_str(&format!("\nModelo: {model}"));
    }
    if at_ms > 0 {
        out.push_str(&format!(
            "\nQuando: {}, {}",
            store::day_label(at_ms, now, offset),
            store::clock(at_ms, offset)
        ));
    }
    out
}

/// A mensagem `i` é onde entra o "Novas mensagens" (que começa em `f`): já passou de `f` ou
/// abre o bloco de passos onde `f` cai.
pub(in crate::app) fn starts_new(msgs: &[Msg], i: usize, f: usize) -> bool {
    f <= i
        || msgs.get(i..=f).is_some_and(|run| {
            run.iter()
                .all(|m| matches!(m, Msg::Tool { .. } | Msg::Thinking { .. }))
        })
}

/// "Novas mensagens": um divisor na cor de destaque, no lugar onde a pessoa parou de ler.
pub(in crate::app) fn new_separator(ui: &mut Ui, p: &Palette) {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 18.0), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, "Novas mensagens"));
    let g = ui.painter().layout_no_wrap(
        "Novas mensagens".into(),
        theme::medium(theme::FS_CAPTION),
        p.accent,
    );
    let y = r.center().y;
    let line = Stroke::new(1.0, p.accent.gamma_multiply(0.5));
    ui.painter()
        .hline(r.left()..=r.right() - g.size().x - 12.0, y, line);
    ui.painter().galley(
        egui::pos2(r.right() - g.size().x, y - g.size().y / 2.0),
        g,
        p.accent,
    );
}

/// Resposta longa o bastante para ganhar índice e "Recolher": mais de 60 linhas ou 24 blocos.
pub(in crate::app) fn long_reply(text: &str, blocks: &[MdBlock]) -> bool {
    blocks.len() > 24 || text.lines().count() > 60
}

/// Até onde vai uma resposta recolhida: antes do segundo título ou nos 6 primeiros blocos.
pub(in crate::app) fn fold_cut(blocks: &[MdBlock]) -> usize {
    let second_head = blocks
        .iter()
        .enumerate()
        .filter(|(_, b)| matches!(b, MdBlock::Heading { .. }))
        .nth(1)
        .map(|(k, _)| k);
    second_head.unwrap_or(6).clamp(1, 6).min(blocks.len())
}

/// Onde `markdown_lite_blocks` anota a altura de cada título, quando alguém pediu.
pub(in crate::app) fn heading_sink_id() -> Id {
    Id::unique("titulos-anotados")
}

/// Quando a resposta `i` terminou de chegar: a hora do que veio logo depois dela no mesmo turno
/// (um passo, o raciocínio, a linha do fim). A resposta não guarda a própria hora.
pub(in crate::app) fn reply_time(msgs: &[Msg], i: usize) -> Option<u64> {
    msgs.iter()
        .skip(i + 1)
        .take_while(|m| !matches!(m, Msg::User { .. }))
        .find_map(|m| match m {
            Msg::Tool { started_ms: at, .. }
            | Msg::Thinking { at_ms: at, .. }
            | Msg::Status { at_ms: at, .. }
                if *at > 0 =>
            {
                Some(*at)
            }
            _ => None,
        })
}

/// "às 14:32" no mesmo dia; "ontem, 14:32" (ou a data) antes.
pub(in crate::app) fn when_label(at: u64, now: u64, offset: i64) -> String {
    let clock = store::clock(at, offset);
    if store::local_day(at, offset) == store::local_day(now, offset) {
        format!("às {clock}")
    } else {
        format!(
            "{}, {clock}",
            store::day_label(at, now, offset).to_lowercase()
        )
    }
}

/// Rótulo de quem respondeu a um turno: "Slim" quando foi o modelo de agora (já visível no
/// seletor do campo), "Slim · Modelo" quando foi outro.
pub(in crate::app) fn answer_label(model: &str, current: &str) -> String {
    if model == current {
        "Slim".to_string()
    } else {
        format!("Slim · {model}")
    }
}

/// O pedido `i` foi com outro modelo que o pedido anterior (os dois com modelo): o nome do novo.
pub(in crate::app) fn model_switch(msgs: &[Msg], i: usize) -> Option<&str> {
    let Msg::User { model, .. } = msgs.get(i)? else {
        return None;
    };
    if model.is_empty() {
        return None;
    }
    let before = msgs[..i].iter().rev().find_map(|m| match m {
        Msg::User { model, .. } if !model.is_empty() => Some(model.as_str()),
        _ => None,
    })?;
    (before != model).then_some(model.as_str())
}

/// Começo de uma mensagem longa da pessoa (10 linhas ou 700 letras, cortando num espaço), ou
/// `None` se ela cabe inteira: só recolhe quando sobra bastante para esconder.
pub(in crate::app) fn user_preview(text: &str) -> Option<&str> {
    const LINES: usize = 10;
    const CHARS: usize = 700;
    if text.lines().count() <= LINES + 4 && text.chars().count() <= CHARS + 300 {
        return None;
    }
    let mut end = text
        .match_indices('\n')
        .nth(LINES - 1)
        .map_or(text.len(), |(b, _)| b);
    if let Some((b, _)) = text.char_indices().nth(CHARS)
        && b < end
    {
        // Sem partir uma palavra, se houver um espaço perto.
        end = text[..b]
            .rfind(char::is_whitespace)
            .filter(|&w| b - w < 60)
            .unwrap_or(b);
    }
    Some(text[..end].trim_end())
}

/// O que foi junto com a mensagem (o aviso "Foi junto com a mensagem:"), item por item: o nome
/// curto, a linha inteira (para a dica) e se é a saída de um comando.
pub(in crate::app) fn attachment_items(text: &str) -> Option<Vec<(String, String, bool)>> {
    let mut lines = text.lines();
    if lines.next()?.trim() != "Foi junto com a mensagem:" {
        return None;
    }
    let items: Vec<(String, String, bool)> = lines
        .filter_map(|l| l.trim().strip_prefix("• "))
        .map(|item| match item.strip_prefix("a saída de ") {
            Some(cmd) => (elide_chars(cmd, 40), item.to_string(), true),
            None => {
                let path = item.split(" (").next().unwrap_or(item);
                (
                    path.rsplit('/').next().unwrap_or(path).to_string(),
                    item.to_string(),
                    false,
                )
            }
        })
        .collect();
    (!items.is_empty()).then_some(items)
}

/// Etiqueta de um anexo: ícone e nome, numa borda leve.
pub(in crate::app) fn attachment_chip(
    ui: &mut Ui,
    p: &Palette,
    glyph: &str,
    name: &str,
) -> egui::Response {
    let g = ui.painter().layout_no_wrap(
        name.to_owned(),
        FontId::proportional(theme::FS_SMALL),
        p.text2,
    );
    let (r, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 32.0, 24.0), Sense::hover());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Label, true, format!("Anexo: {name}"))
    });
    ui.painter().rect_stroke(
        r,
        CornerRadius::same(theme::RADIUS_S),
        Stroke::new(1.0, p.border),
        egui::StrokeKind::Inside,
    );
    paint_icon(
        ui.painter(),
        egui::pos2(r.left() + 14.0, r.center().y),
        glyph,
        12.0,
        p.text3,
    );
    ui.painter().galley(
        egui::pos2(r.left() + 24.0, r.center().y - g.size().y / 2.0),
        g,
        p.text2,
    );
    resp
}

/// Prefixo interno de um divisor discreto de troca de modo registrado na timeline.
pub(in crate::app) const MODE_SWITCH_PREFIX: &str = "\u{0}modo:";

pub(in crate::app) fn mode_switch_label(text: &str) -> Option<&str> {
    text.strip_prefix(MODE_SWITCH_PREFIX)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Linha que não é o fim do turno: o que foi junto com a mensagem ou o aviso de um job.
pub(in crate::app) fn is_aside(text: &str) -> bool {
    job_notice(text).is_some()
        || attachment_items(text).is_some()
        || mode_switch_label(text).is_some()
}

/// Indica se a troca entre `from` e `to` merece sugerir uma conversa nova com contexto herdado:
/// só ao cruzar a fronteira `Code Mode ↔ outro modo` numa conversa que já tem ferramentas ou jobs.
pub(in crate::app) fn should_suggest_mode_handoff(
    from: Autonomy,
    to: Autonomy,
    has_tools: bool,
    jobs: usize,
) -> bool {
    (from == Autonomy::Code) != (to == Autonomy::Code) && (has_tools || jobs > 0)
}

/// Torna os rótulos vivos de fase do provedor mais humanos e remove o " · 0 B" inicial enquanto
/// os primeiros bytes da ferramenta ainda estão chegando.
pub(in crate::app) fn friendly_live_activity(raw: &str) -> String {
    let trimmed = raw.trim();
    let stripped = trimmed.strip_suffix(" · 0 B").unwrap_or(trimmed);
    if let Some(rest) = stripped.strip_prefix("Preparando ferramenta · write") {
        return format!("Escrevendo arquivo{rest}");
    }
    if let Some(rest) = stripped.strip_prefix("Preparando ferramenta · patch") {
        return format!("Editando arquivo{rest}");
    }
    if let Some(rest) = stripped.strip_prefix("Preparando ferramenta · shell") {
        return format!("Preparando comando{rest}");
    }
    stripped.to_string()
}

/// Fase viva que deve aparecer logo abaixo de uma narração `Msg::Assistant` enquanto o agente já
/// partiu para escrever um arquivo, preparar um programa/ferramenta ou pensar.
pub(in crate::app) fn live_post_assistant_phase(activity: Option<&String>) -> Option<String> {
    let a = activity?.trim();
    if a.is_empty() || a == "O provedor está respondendo" {
        return None;
    }
    if a.starts_with("Preparando")
        || a.starts_with("Pensando")
        || a.starts_with("Resumindo")
        || a.starts_with("Aguardando")
    {
        return Some(friendly_live_activity(a));
    }
    None
}

/// Marca, no endereço de um link do texto, um arquivo do projeto (não sai de dentro do app).
pub(in crate::app) const FILE_LINK: &str = "\u{0}arquivo:";

/// Pedido para abrir um arquivo no painel (de um `caminho` no texto ou de um bloco de código);
/// quem desenha a conversa atende.
pub(in crate::app) fn file_request_id() -> Id {
    Id::unique("abrir-arquivo-do-texto")
}

/// O `código` é um caminho de arquivo ("src/app.rs", "Cargo.toml", "src/a.rs:42",
/// "/Users/…/file.md#L10-L20"): devolve o caminho sem a linha/âncora. Precisa de uma barra ou de
/// uma extensão conhecida ("self.store" não é).
pub(in crate::app) fn file_ref(code: &str) -> Option<&str> {
    let s = code.trim();
    if s.is_empty() || s.len() > 512 || s.contains("://") {
        return None;
    }
    let abs_like = s.starts_with('/') || s.starts_with("~/");
    if !s.chars().all(|c| {
        c.is_alphanumeric() || "/._-@+:#~".contains(c) || (abs_like && c == ' ')
    }) {
        return None;
    }
    // Sem o "#L42" / "#L10-L20" do fim.
    let mut path = s.split_once('#').map_or(s, |(head, _)| head);
    // Sem o ":42" (ou ":42:7") do fim.
    for _ in 0..2 {
        if let Some((head, n)) = path.rsplit_once(':')
            && !n.is_empty()
            && n.bytes().all(|b| b.is_ascii_digit())
        {
            path = head;
        }
    }
    if path.contains(':') || path.ends_with('/') || path.starts_with('@') {
        return None;
    }
    let name = path.rsplit('/').next()?;
    let (stem, ext) = name.rsplit_once('.')?;
    let ext_ok = ext_meta(&ext.to_ascii_lowercase()).3;
    let looks = !stem.is_empty()
        && (ext_ok
            || (path.contains('/')
                && (1..=6).contains(&ext.len())
                && ext.chars().all(|c| c.is_ascii_alphanumeric())));
    looks.then_some(path)
}

/// Converte o destino de um link Markdown (`file:///…` ou caminho de arquivo) em `FILE_LINK`.
fn file_link_url(target: &str) -> Option<String> {
    let raw = target.trim();
    let decoded = if let Some(rest) = raw.strip_prefix("file://") {
        rest.replace("%20", " ")
    } else {
        raw.to_string()
    };
    file_ref(&decoded).map(|p| format!("{FILE_LINK}{p}"))
}

/// A linha de informação de um bloco de código ("rust", "rust:src/app.rs", "src/app.rs"): a
/// linguagem e o arquivo, se vier um.
pub(in crate::app) fn code_info(info: &str) -> (&str, Option<&str>) {
    let info = info.trim();
    if let Some((lang, path)) = info.split_once(':')
        && let Some(f) = file_ref(path)
    {
        return (lang, Some(f));
    }
    match file_ref(info) {
        Some(f) => (f.rsplit('.').next().unwrap_or(""), Some(f)),
        None => (info, None),
    }
}

/// O que dizer embaixo de um passo que falhou, sem abri-lo: o código de saída do shell
/// ("exit 1") e a linha que explica. Procura primeiro uma linha de erro (no stderr, depois no
/// resto); sem nenhuma, fica a última do stderr ou a primeira de uma mensagem solta.
/// `failure_line` de um passo. O programa do modo Code que falhou abre com um recado para o
/// modelo ("codemode failed after N tool call(s); …"): a linha que explica é o erro depois dele,
/// como o terminal mostra.
pub(in crate::app) fn step_failure(name: &str, output: &str) -> (Option<String>, Option<String>) {
    if matches!(name, "codemode" | "batch_code") {
        let why = slim_tui::api::tool_output_preview(name, output);
        let why = why.trim();
        return (None, (!why.is_empty()).then(|| elide_chars(why, 200)));
    }
    failure_line(output)
}

/// O que o programa do modo Code devolveu, curto, para a linha dele: o `return` ou, se ele não
/// devolveu nada, a primeira linha do console (a prévia do terminal). Nada com "null" ou vazio.
pub(in crate::app) fn program_note(output: &str) -> Option<String> {
    let preview = slim_tui::api::tool_output_preview("codemode", output);
    let preview = preview.trim();
    (!matches!(preview, "" | "null" | "undefined")).then(|| elide_chars(preview, 60))
}

pub(in crate::app) fn failure_line(output: &str) -> (Option<String>, Option<String>) {
    #[derive(PartialEq)]
    enum Part {
        Loose,
        Out,
        Err,
    }
    let mut lines = output
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .peekable();
    let code = lines
        .next_if(|l| {
            l.strip_prefix("exit ")
                .is_some_and(|n| n.trim_start_matches('-').parse::<u32>().is_ok())
        })
        .map(str::to_string);
    let mut part = Part::Loose;
    let (mut loose, mut out, mut err) = (Vec::new(), Vec::new(), Vec::new());
    for line in lines {
        // "stderr:" pode vir colado na última linha do stdout.
        let (body, next) = match line {
            "stdout:" => ("", Some(Part::Out)),
            "stderr:" => ("", Some(Part::Err)),
            l if l.ends_with("stderr:") => {
                (l.trim_end_matches("stderr:").trim_end(), Some(Part::Err))
            }
            l => (l, None),
        };
        if !body.is_empty() && !body.starts_with("capture_complete=") {
            match part {
                Part::Loose => loose.push(body),
                Part::Out => out.push(body),
                Part::Err => err.push(body),
            }
        }
        if let Some(n) = next {
            part = n;
        }
    }
    // "erro" pega "error" também.
    const MARKS: [&str; 8] = [
        "erro",
        "fatal",
        "panic",
        "failed",
        "falhou",
        "denied",
        "not found",
        "err!",
    ];
    let is_error = |l: &str| {
        let low = l.to_lowercase();
        MARKS.iter().any(|m| low.contains(m))
    };
    let why = err
        .iter()
        .find(|l| is_error(l))
        .or_else(|| loose.iter().find(|l| is_error(l)))
        .or_else(|| out.iter().find(|l| is_error(l)))
        .or_else(|| err.last())
        .or_else(|| loose.first())
        .or_else(|| out.last())
        .map(|l| elide_chars(l, 200));
    (code, why)
}

/// Aviso de um comando que o agente deixou em segundo plano, como o Slim manda ("shell-183 ·
/// falhou · exit 1 · 4s").
pub(in crate::app) struct JobNotice<'a> {
    pub(in crate::app) id: &'a str,
    /// Como terminou, com o código se não foi zero ("falhou · exit 1").
    pub(in crate::app) outcome: String,
    pub(in crate::app) secs: Option<u64>,
    pub(in crate::app) failed: bool,
}

pub(in crate::app) fn job_notice(text: &str) -> Option<JobNotice<'_>> {
    let text = text.trim();
    if text.contains('\n') {
        return None;
    }
    let mut parts: Vec<&str> = text.split(" · ").collect();
    let id = parts.first().copied().filter(|id| {
        id.strip_prefix("shell-")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })?;
    let secs = parts
        .last()
        .and_then(|t| t.strip_suffix('s'))
        .and_then(|n| n.parse::<u64>().ok());
    if secs.is_some() {
        parts.pop();
    }
    let outcome = parts.get(1..).filter(|rest| !rest.is_empty())?.join(" · ");
    let failed = ["falhou", "perdido", "interrompido"]
        .iter()
        .any(|s| outcome.starts_with(s));
    Some(JobNotice {
        id,
        outcome,
        secs,
        failed,
    })
}

/// O status `i` leva o cartão de mudanças do turno: ele está no bloco de status que fecha o
/// turno (só status até o próximo pedido) e é o "Concluído" desse bloco ou, sem um, o primeiro
/// que não é erro nem aviso (e, sem nenhum desses, o primeiro erro). Com o agente ainda rodando, só o "Concluído" leva: um aviso no
/// meio do turno não vira o cabeçalho do cartão.
pub(in crate::app) fn hosts_changes_card(msgs: &[Msg], i: usize, running: bool) -> bool {
    let fits = |m: &Msg| matches!(m, Msg::Status { text, is_error: false, .. } if !is_aside(text));
    let err = |m: &Msg| matches!(m, Msg::Status { is_error: true, .. });
    if !msgs.get(i).is_some_and(|m| fits(m) || err(m)) {
        return false;
    }
    let is_status = |m: &&Msg| matches!(m, Msg::Status { .. });
    let end = i + msgs[i..].iter().take_while(is_status).count();
    if msgs
        .get(end)
        .is_some_and(|m| !matches!(m, Msg::User { .. }))
    {
        return false;
    }
    let begin = i - msgs[..i].iter().rev().take_while(is_status).count();
    let run = &msgs[begin..end];
    let done = run.iter().position(|m| {
        fits(m) && matches!(m, Msg::Status { text, .. } if text.starts_with("Concluído"))
    });
    match done {
        Some(k) => begin + k == i,
        None if running && end == msgs.len() => false,
        // Sem um fim que não seja erro, o erro leva: os arquivos mudados não somem.
        None => run
            .iter()
            .position(fits)
            .or_else(|| run.iter().position(err))
            .is_some_and(|k| begin + k == i),
    }
}

/// Título do bloco de passos. Sem tempo para dizer (menos de 1 s), só a contagem; sem passo de
/// ferramenta, o bloco foi só raciocínio.
pub(in crate::app) fn work_title(
    active: bool,
    secs: Option<u64>,
    tools: usize,
    doing: Option<&str>,
) -> String {
    let secs = secs.filter(|s| *s > 0);
    match (active, secs, doing) {
        (true, Some(s), Some(a)) => format!("Trabalhando há {}: {a}", fmt_secs(s)),
        (true, Some(s), None) => format!("Trabalhando há {}", fmt_secs(s)),
        (true, None, Some(a)) => format!("Trabalhando: {a}"),
        (true, None, None) => "Trabalhando…".to_string(),
        (false, Some(s), _) if tools == 0 => format!("Pensou por {}", fmt_secs(s)),
        (false, None, _) if tools == 0 => "Pensou".to_string(),
        (false, Some(s), _) => format!(
            "Trabalhou por {}, {}",
            fmt_secs(s),
            plural(tools, "passo", "passos")
        ),
        (false, None, _) => plural(tools, "passo", "passos"),
    }
}

pub(in crate::app) fn text_link(ui: &mut Ui, text: &str, size: f32, p: &Palette) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(
        text.to_owned(),
        FontId::proportional(size),
        Color32::PLACEHOLDER,
    );
    let (r, resp) = ui.allocate_exact_size(galley.size(), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    ui.painter()
        .galley(r.min, galley, p.text3.lerp_to_gamma(p.ink, h));
    focus_ring(ui, &resp, r, theme::RADIUS_S, p);
    resp
}

/// O que vem antes do nome numa linha de lista: um ícone, a seta da pasta ou o código do git colorido.
pub(in crate::app) enum Lead<'a> {
    Icon(&'a str),
    /// Pasta: a seta, que gira ao abrir. Ocupa a coluna do ícone dos arquivos.
    Folder {
        open: bool,
    },
    /// Ícone na cor do tipo de arquivo.
    Tinted(&'a str, Color32),
    Code(&'a str, Color32),
}

/// Ícone do arquivo no painel do projeto, conforme a extensão.
pub(in crate::app) fn ws_file_icon(name: &str) -> &'static str {
    ext_meta(&lower_ext(Path::new(name))).1
}

/// O tom do tipo de arquivo (um dos oito da paleta), para o ícone dele no painel. None nos tipos
/// sem tom próprio, que ficam na cor do texto.
pub(in crate::app) fn ws_file_tone(name: &str, p: &Palette) -> Option<Color32> {
    ext_meta(&lower_ext(Path::new(name)))
        .2
        .map(|n| theme::hue(n, p))
}

/// O que vem antes do nome de um arquivo no painel: o ícone, na cor do tipo quando ele tem uma.
pub(in crate::app) fn ws_file_lead<'a>(name: &str, p: &Palette) -> Lead<'a> {
    let icon = ws_file_icon(name);
    match ws_file_tone(name, p) {
        Some(c) => Lead::Tinted(icon, c),
        None => Lead::Icon(icon),
    }
}

/// Caixa de filtro compacto compartilhada entre as abas Arquivos e Mudanças.
pub(in crate::app) fn ws_filter_box(
    ui: &mut Ui,
    p: &Palette,
    id: Id,
    query: &mut String,
    hint: &str,
    focus: bool,
) {
    let focused = ui.memory(|m| m.has_focus(id));
    egui::Frame::new()
        .fill(p.raised)
        .corner_radius(CornerRadius::same(theme::ROW_RADIUS))
        .stroke(Stroke::new(
            1.0,
            if focused { p.border_strong } else { p.border },
        ))
        .inner_margin(Margin {
            left: 8,
            right: 4,
            top: 0,
            bottom: 0,
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (ir, _) = ui.allocate_exact_size(Vec2::new(13.0, 26.0), Sense::hover());
                paint_icon(
                    ui.painter(),
                    ir.center(),
                    "⌕",
                    13.0,
                    if focused { p.ink } else { p.text3 },
                );
                let clear_w = if query.is_empty() { 4.0 } else { 26.0 };
                let resp = ui.add(
                    TextEdit::singleline(query)
                        .id(id)
                        .hint_text(
                            RichText::new(hint)
                                .font(FontId::proportional(theme::FS_SMALL))
                                .color(p.text3),
                        )
                        .frame(egui::Frame::NONE)
                        .desired_width((ui.available_width() - clear_w).max(40.0))
                        .min_size(Vec2::new(0.0, 26.0))
                        .font(FontId::proportional(theme::FS_SMALL))
                        .align(egui::Align2::LEFT_CENTER),
                );
                if focus {
                    resp.request_focus();
                }
                if !query.is_empty() && icon_button(ui, "✕", "Limpar filtro", p).clicked() {
                    query.clear();
                }
            });
        });
}

/// Divisória arrastável do painel dividido do projeto (duplo clique restaura 36%).
pub(in crate::app) fn ws_split_handle(
    ui: &mut Ui,
    p: &Palette,
    h: f32,
    left_w: f32,
    total: f32,
    frac: &mut f32,
) {
    let (sep, drag) = ui.allocate_exact_size(Vec2::new(7.0, h), Sense::click_and_drag());
    let active = drag.hovered() || drag.dragged();
    let line_c = if active { p.border_strong } else { p.border };
    ui.painter().vline(
        sep.center().x,
        sep.y_range(),
        Stroke::new(if active { 2.0 } else { 1.0 }, line_c),
    );
    if drag.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if drag.dragged() {
        *frac = ((left_w + drag.drag_delta().x) / total).clamp(0.22, 0.60);
    }
    if drag.double_clicked() {
        *frac = 0.36;
    }
}

/// Linha que abre e fecha um detalhe: a seta e o rótulo. O estado mora na memória do egui e
/// começa fechado. Devolve se está aberto.
pub(in crate::app) fn details_toggle(ui: &mut Ui, p: &Palette, id: Id, label: &str) -> bool {
    const TEXT_X: f32 = 18.0;
    let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let galley = ui.painter().layout_no_wrap(
        label.to_owned(),
        FontId::proportional(theme::FS_CAPTION),
        Color32::PLACEHOLDER,
    );
    let (r, resp) = ui.allocate_exact_size(
        Vec2::new(TEXT_X + galley.size().x + theme::SPACE_S, 20.0),
        Sense::click(),
    );
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, label));
    if resp.clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_temp(id, open));
    }
    let c = p
        .text3
        .lerp_to_gamma(p.ink, anim(ui, id.with("hover"), resp.hovered()));
    paint_chevron(
        ui.painter(),
        r.left_center() + Vec2::new(7.0, 0.0),
        anim(ui, id.with("seta"), open),
        c,
    );
    ui.painter().galley(
        egui::pos2(r.left() + TEXT_X, r.center().y - galley.size().y / 2.0),
        galley,
        c,
    );
    focus_ring(ui, &resp, r, theme::RADIUS_XS, p);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    open
}

/// O que o cabeçalho do terminal pede ao shell da aba ativa.
#[derive(Clone, Copy, PartialEq)]
pub(in crate::app) enum TermHead {
    Send,
    Copy,
    Clear,
    Restart,
}

/// Uma aba de terminal: o ponto do estado do shell, o nome e, havendo mais de uma, o × de fechar.
/// Devolve (escolhida, fechada).
pub(in crate::app) fn term_tab(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    alive: bool,
    selected: bool,
    closable: bool,
) -> (bool, bool) {
    const H: f32 = 24.0;
    const DOT: f32 = 6.0;
    const CLOSE: f32 = 18.0;
    let galley = ui.painter().layout_no_wrap(
        label.to_owned(),
        FontId::proportional(theme::FS_SMALL),
        Color32::PLACEHOLDER,
    );
    let close_w = if closable { CLOSE } else { theme::SPACE_XS };
    let text_x = theme::SPACE_M + DOT + theme::SPACE_S;
    let (r, resp) = ui.allocate_exact_size(
        Vec2::new(text_x + galley.size().x + theme::SPACE_XS + close_w, H),
        Sense::click(),
    );
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, label));
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    ui.painter().rect_filled(
        r,
        CornerRadius::same(theme::RADIUS_S),
        if selected {
            p.highlight
        } else {
            p.hover.gamma_multiply(h)
        },
    );
    ui.painter().circle_filled(
        egui::pos2(r.left() + theme::SPACE_M + DOT / 2.0, r.center().y),
        DOT / 2.0,
        if alive { p.success } else { p.text3 },
    );
    ui.painter().galley(
        egui::pos2(r.left() + text_x, r.center().y - galley.size().y / 2.0),
        galley,
        if selected {
            p.ink
        } else {
            p.text2.lerp_to_gamma(p.ink, h)
        },
    );
    focus_ring(ui, &resp, r, theme::RADIUS_S, p);
    let x = egui::Rect::from_center_size(
        egui::pos2(r.right() - theme::SPACE_XXS - CLOSE / 2.0, r.center().y),
        Vec2::splat(CLOSE),
    );
    let closed = closable
        && row_action(
            ui,
            p,
            x,
            resp.id.with("fechar"),
            "✕",
            "Fechar este terminal",
            true,
        )
        .clicked();
    let tip = if alive {
        "Shell em execução"
    } else {
        "Shell encerrado"
    };
    (
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tip)
            .clicked(),
        closed,
    )
}

/// Ação pintada sobre a linha de uma lista, à direita. Só aparece com a linha em uso (`shown`),
/// mas existe sempre: o teclado chega nela e, com o foco, ela se mostra.
pub(in crate::app) fn row_action(
    ui: &mut Ui,
    p: &Palette,
    r: egui::Rect,
    id: Id,
    glyph: &str,
    tip: &str,
    shown: bool,
) -> egui::Response {
    let resp = ui.interact(r, id, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    if shown || resp.has_focus() {
        let h = anim(ui, id.with("hover"), resp.hovered());
        ui.painter().rect_filled(
            pressed(ui, &resp, r),
            CornerRadius::same(theme::RADIUS_XS),
            p.border.gamma_multiply(h),
        );
        paint_glyph(ui.painter(), r, glyph, p.text2.lerp_to_gamma(p.ink, h));
        focus_ring(ui, &resp, r, theme::RADIUS_XS, p);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip)
}

/// O segundo clique de uma ação destrutiva da linha: a pergunta, em vermelho, no lugar do ícone.
pub(in crate::app) fn row_confirm(
    ui: &mut Ui,
    p: &Palette,
    r: egui::Rect,
    id: Id,
    label: &str,
    tip: &str,
) -> egui::Response {
    let resp = ui.interact(r, id, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let r = r.shrink2(Vec2::new(0.0, 2.0));
    ui.painter().rect(
        r,
        CornerRadius::same(theme::RADIUS_XS),
        p.danger
            .gamma_multiply(if resp.hovered() { 0.24 } else { 0.14 }),
        Stroke::new(1.0, p.danger.gamma_multiply(0.5)),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        r.center(),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::proportional(theme::FS_CAPTION),
        p.danger,
    );
    focus_ring(ui, &resp, r, theme::RADIUS_XS, p);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip)
}

pub(in crate::app) const DISCARD_ASK: &str = "Reverter?";
/// A barra do commit: o botão pequeno, a margem de 4 e a borda.
pub(in crate::app) const COMMIT_BAR_H: f32 = theme::BUTTON_HEIGHT_SM + 10.0;
pub(in crate::app) const WS_ROW_H: f32 = theme::ROW_DENSE;
/// Onde o nome começa, depois do ícone de 16.
pub(in crate::app) const WS_ROW_TEXT_X: f32 = 16.0 + theme::SPACE_S;

/// Linha das listas do painel do projeto (arquivos, mudanças): reserva margem opcional à direita
/// (`trail`) para marcadores git, opcionalmente destaca a busca (`query`) e corta caminhos no meio.
/// `tint` pinta o nome (o arquivo mudado, na cor da letra do git).
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn list_row_with(
    ui: &mut Ui,
    p: &Palette,
    indent: f32,
    lead: Lead,
    text: &str,
    query: Option<&str>,
    middle_path: bool,
    trail: f32,
    selected: bool,
    tint: Option<Color32>,
) -> egui::Response {
    let (r, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), WS_ROW_H), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, text));
    if !ui.is_rect_visible(r) {
        return resp;
    }
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    let bg = if selected {
        p.highlight
    } else {
        p.hover.gamma_multiply(h)
    };
    if bg.a() > 0 {
        ui.painter()
            .rect_filled(r, CornerRadius::same(theme::RADIUS_S), bg);
    }
    let x = r.left() + theme::SPACE_M + indent;
    let color = match tint {
        Some(c) => c,
        None if selected => p.ink,
        None => p.text2.lerp_to_gamma(p.ink, h),
    };
    let lead_at = egui::pos2(x + 8.0, r.center().y);
    match lead {
        Lead::Icon(g) => paint_glyph(
            ui.painter(),
            egui::Rect::from_center_size(lead_at, Vec2::splat(16.0)),
            g,
            color,
        ),
        Lead::Tinted(g, c) => paint_glyph(
            ui.painter(),
            egui::Rect::from_center_size(lead_at, Vec2::splat(16.0)),
            g,
            c,
        ),
        Lead::Folder { open } => paint_chevron(
            ui.painter(),
            lead_at,
            anim(ui, resp.id.with("aberta"), open),
            p.text3,
        ),
        Lead::Code(code, c) => {
            ui.painter().text(
                lead_at,
                egui::Align2::CENTER_CENTER,
                code,
                FontId::monospace(theme::MONO),
                c,
            );
        }
    }
    let font = FontId::proportional(theme::FS_SMALL);
    let max_w = (r.right() - theme::SPACE_M - trail - (x + WS_ROW_TEXT_X)).max(24.0);
    let pos = egui::pos2(x + WS_ROW_TEXT_X, r.center().y);
    if let Some(q) = query.filter(|s| !s.is_empty()) {
        let shown = if middle_path {
            elide_path(text, |t| {
                ui.painter()
                    .layout_no_wrap(t.to_owned(), font.clone(), Color32::PLACEHOLDER)
                    .size()
                    .x
                    <= max_w
            })
        } else {
            text.to_string()
        };
        paint_match(
            ui.painter(),
            pos,
            &shown,
            q,
            font,
            color,
            search_mark(p),
            max_w,
        );
    } else if middle_path {
        let shown = elide_path(text, |t| {
            ui.painter()
                .layout_no_wrap(t.to_owned(), font.clone(), Color32::PLACEHOLDER)
                .size()
                .x
                <= max_w
        });
        paint_elided(ui.painter(), pos, &shown, font, color, max_w);
    } else {
        paint_elided(ui.painter(), pos, text, font, color, max_w);
    }
    focus_ring(ui, &resp, r, theme::RADIUS_S, p);
    resp
}

/// Texto de uma linha, cortado com "…" na largura dada (medida real, não estimada).
/// `left_center` é o meio da borda esquerda; devolve o retângulo ocupado.
pub(in crate::app) fn paint_elided(
    painter: &egui::Painter,
    left_center: egui::Pos2,
    text: &str,
    font: FontId,
    color: Color32,
    max_w: f32,
) -> egui::Rect {
    // A cor vai na hora de pintar: o mesmo texto com outra cor (passar o mouse, tema) reaproveita
    // a galley guardada em vez de montar outra a cada quadro.
    paint_line(
        painter,
        left_center,
        egui::text::LayoutJob::simple_singleline(text.to_owned(), font, Color32::PLACEHOLDER),
        color,
        max_w,
    )
    .0
}

/// Pinta `job` numa linha só, cortada em `max_w`. Devolve onde ficou e se foi cortada.
pub(in crate::app) fn paint_line(
    painter: &egui::Painter,
    left_center: egui::Pos2,
    mut job: egui::text::LayoutJob,
    color: Color32,
    max_w: f32,
) -> (egui::Rect, bool) {
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(0.0));
    let galley = painter.layout_job(job);
    let rect = egui::Rect::from_min_size(
        left_center - Vec2::new(0.0, galley.size().y / 2.0),
        galley.size(),
    );
    let cut = galley.elided;
    painter.galley(rect.min, galley, color);
    (rect, cut)
}

/// A conversa em Markdown, para colar em outro lugar: título, mensagens da pessoa e do agente
/// e as linhas de status. Os passos do agente (ferramentas, raciocínio) ficam de fora.
pub(in crate::app) fn conversation_markdown(s: &store::Session) -> String {
    let mut out = format!("# {}\n", s.title.trim());
    for m in &s.messages {
        match m {
            Msg::User { text, .. } => out.push_str(&format!("\n## Você\n\n{}\n", text.trim())),
            Msg::Assistant { text } => out.push_str(&format!("\n## Agente\n\n{}\n", text.trim())),
            Msg::Status { text, .. } => out.push_str(&format!("\n_{}_\n", text.trim())),
            Msg::Tool { .. } | Msg::Thinking { .. } => {}
        }
    }
    out
}

/// Onde `q` aparece em `text`, sem diferenciar maiúsculas (posições em bytes de `text`).
/// Só procura quando a versão minúscula tem o mesmo tamanho; senão as posições não batem.
pub(in crate::app) fn match_range(text: &str, q: &str) -> Option<std::ops::Range<usize>> {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    let lower = text.to_lowercase();
    if lower.len() != text.len() {
        return None;
    }
    let start = lower.find(&q)?;
    let end = start + q.len();
    (text.is_char_boundary(start) && text.is_char_boundary(end)).then_some(start..end)
}

/// Principal (ou de apagar) desligado: a forma cheia do principal, só apagada e sem contorno
/// (com borda ele virava um botão secundário comum). Fundo, contorno e texto.
pub(in crate::app) fn disabled_solid(p: &Palette) -> (Color32, Color32, Color32) {
    (
        p.ink.gamma_multiply(if p.dark { 0.10 } else { 0.07 }),
        Color32::TRANSPARENT,
        p.text3,
    )
}

/// Fundo do trecho que bate com a busca: um cinza da própria tinta, sem cor de destaque.
pub(in crate::app) fn search_mark(p: &Palette) -> Color32 {
    p.ink.gamma_multiply(if p.dark { 0.18 } else { 0.11 })
}

/// Como `paint_elided`, com o trecho buscado (`q`) com fundo marcado. Diz se o texto foi cortado.
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn paint_match(
    painter: &egui::Painter,
    left_center: egui::Pos2,
    text: &str,
    q: &str,
    font: FontId,
    color: Color32,
    mark: Color32,
    max_w: f32,
) -> bool {
    let plain = egui::TextFormat {
        font_id: font,
        color: Color32::PLACEHOLDER,
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob::default();
    match match_range(text, q) {
        Some(m) => {
            job.append(&text[..m.start], 0.0, plain.clone());
            job.append(
                &text[m.clone()],
                0.0,
                egui::TextFormat {
                    background: mark,
                    ..plain.clone()
                },
            );
            job.append(&text[m.end..], 0.0, plain);
        }
        None => job.append(text, 0.0, plain),
    }
    paint_line(painter, left_center, job, color, max_w).1
}

/// Nome curto para a sidebar: primeiro e último nome ("Ana Maria Souza Lima" → "Ana Lima").
pub(in crate::app) fn short_name(full: &str) -> String {
    let words: Vec<&str> = full.split_whitespace().collect();
    match words.as_slice() {
        [] => String::new(),
        [first, .., last] if words.len() > 2 => format!("{first} {last}"),
        _ => words.join(" "),
    }
}

/// Linha de informação no alto de um menu (de quem é, quanto gastou): cinza, sem clique.
pub(in crate::app) fn menu_caption(ui: &mut Ui, p: &Palette, text: &str) {
    ui.horizontal(|ui| {
        ui.add_space(MENU_PAD);
        ui.add(
            egui::Label::new(RichText::new(text).size(theme::FS_SMALL).color(p.text3)).truncate(),
        );
    });
    ui.add_space(theme::SPACE_XXS);
}

/// Item de menu com ícone à esquerda e atalho (ou nada) à direita.
pub(in crate::app) fn menu_item(
    ui: &mut Ui,
    p: &Palette,
    glyph: &str,
    label: &str,
    keys: &str,
) -> egui::Response {
    let keys = fmt_keys(keys);
    MenuRow {
        lead: Some((glyph, p.text2)),
        title: label,
        trailing: &keys,
        ..MenuRow::default()
    }
    .show(ui, p)
}

/// Item de menu que apaga algo: ícone e texto em vermelho.
pub(in crate::app) fn menu_danger(
    ui: &mut Ui,
    p: &Palette,
    glyph: &str,
    label: &str,
) -> egui::Response {
    MenuRow {
        lead: Some((glyph, p.danger)),
        title: label,
        danger: true,
        ..MenuRow::default()
    }
    .show(ui, p)
}

/// Seta "›" que gira até "⌄" conforme `open` vai de 0 a 1 (mesmo desenho do chevron Lucide a 14 px).
pub(in crate::app) fn paint_chevron(
    painter: &egui::Painter,
    c: egui::Pos2,
    open: f32,
    color: Color32,
) {
    painter.line(chevron_points(c, open).to_vec(), Stroke::new(1.3, color));
}

pub(in crate::app) fn chevron_points(c: egui::Pos2, open: f32) -> [egui::Pos2; 3] {
    let rot = egui::emath::Rot2::from_angle(open.clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2);
    [
        Vec2::new(-1.75, -3.5),
        Vec2::new(1.75, 0.0),
        Vec2::new(-1.75, 3.5),
    ]
    .map(|v| c + rot * v)
}

/// Botão redondo do campo de mensagem (enviar / parar). Apagado quando não há o que enviar;
/// cresce um pouco ao passar o mouse e encolhe ao pressionar.
pub(in crate::app) fn round_button(
    ui: &mut Ui,
    glyph: &str,
    tip: &str,
    p: &Palette,
    enabled: bool,
) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(theme::CONTROL_H), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
    let on = anim(ui, resp.id.with("on"), enabled);
    let h = anim(ui, resp.id.with("hover"), enabled && resp.hovered());
    let down = enabled && resp.is_pointer_button_down_on();
    let radius = theme::CONTROL_H / 2.0 - if down { 1.0 } else { 0.0 };
    // Apagado: um disco discreto com a seta fraca, claramente "ainda não". Pronto: cheio na cor do texto.
    let off = p.ink.gamma_multiply(if p.dark { 0.09 } else { 0.07 });
    let ready = p.ink.lerp_to_gamma(p.page, 0.14 * h);
    ui.painter()
        .circle_filled(r.center(), radius, off.lerp_to_gamma(ready, on));
    paint_glyph(ui.painter(), r, glyph, p.text3.lerp_to_gamma(p.page, on));
    if resp.has_focus() {
        ui.painter()
            .circle_stroke(r.center(), radius + 3.0, Stroke::new(1.5, p.accent));
    }
    resp.on_hover_text(tip)
}

pub(in crate::app) fn spinner(ui: &mut Ui, center: egui::Pos2, radius: f32, color: Color32) {
    use std::f32::consts::TAU;
    const CYCLE_S: f64 = 1.4;
    const REACH: f32 = 0.75;
    let width = 1.6;
    let at = |a: f32| center + Vec2::new(a.cos(), a.sin()) * radius;
    // Com "Reduzir animações": arco parado e discreto, sem pedir repaints contínuos.
    if motion(ui.ctx(), 1.0) <= 0.0 {
        let (tail, head) = (-0.25 * TAU, 0.35 * TAU);
        let steps = 16;
        let pts: Vec<egui::Pos2> = (0..=steps)
            .map(|k| at(tail + (head - tail) * k as f32 / steps as f32))
            .collect();
        ui.painter().add(egui::Shape::line(
            pts,
            Stroke::new(width, color.gamma_multiply(0.85)),
        ));
        ui.painter()
            .circle_filled(at(tail), width / 2.0, color.gamma_multiply(0.85));
        ui.painter()
            .circle_filled(at(head), width / 2.0, color.gamma_multiply(0.85));
        return;
    }
    // Arco que estica e encolhe enquanto gira: a ponta corre na primeira metade do ciclo, a cauda
    // alcança na segunda; cada ciclo começa onde o outro parou (o giro não salta).
    let t = ui.input(|i| i.time);
    let (laps, cycle) = ((t / CYCLE_S).floor() as f32, (t / CYCLE_S).fract() as f32);
    let ease = egui::emath::easing::cubic_in_out;
    let base = t as f32 * 2.2 + laps * REACH * TAU;
    let (tail, head) = (
        base + ease((cycle * 2.0 - 1.0).max(0.0)) * REACH * TAU,
        base + (0.06 + ease((cycle * 2.0).min(1.0)) * REACH) * TAU,
    );
    let steps = 20;
    let pts: Vec<egui::Pos2> = (0..=steps)
        .map(|k| at(tail + (head - tail) * k as f32 / steps as f32))
        .collect();
    ui.painter()
        .add(egui::Shape::line(pts, Stroke::new(width, color)));
    // Pontas redondas.
    ui.painter().circle_filled(at(tail), width / 2.0, color);
    ui.painter().circle_filled(at(head), width / 2.0, color);
    // 30 Hz alinhado ao `shimmer`, `paint_logo_arc` e `paint_pulse` do painel Swarm.
    ui.ctx().request_repaint_after(anim_tick(ui.ctx()));
}

pub(in crate::app) fn spinner_inline(ui: &mut Ui, p: &Palette) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
    spinner(ui, r.center(), 5.0, p.accent);
}

/// Bloco de código. Com `copy: Some(lang)` ganha uma faixa no alto com o arquivo/linguagem e
/// botões; `None` desenha só o código (onde já há outro botão de copiar, como na saída das
/// ferramentas). Linhas longas rolam na horizontal em vez de quebrar; blocos longos recolhem após
/// o fim do streaming.
pub(in crate::app) fn code_block(ui: &mut Ui, text: &str, copy: Option<&str>, p: &Palette) {
    code_block_with_id(ui, text, copy, p, ui.next_auto_id(), false);
}

fn paint_code_label(
    ui: &mut Ui,
    job: egui::text::LayoutJob,
    wrap: bool,
    p: &Palette,
    streaming: bool,
) -> egui::Response {
    let galley = ui.painter().layout_job(job);
    let slot = ui.painter().add(egui::Shape::Noop);
    let label = if wrap {
        egui::Label::new(galley.clone()).wrap().selectable(true)
    } else {
        egui::Label::new(galley.clone()).extend().selectable(true)
    };
    let resp = ui.add(label);
    let at = resp.rect.min.to_vec2();
    if streaming && ui.data(|d| d.get_temp::<Option<egui::Rect>>(caret_sink_id()).is_some()) {
        let end_cursor = galley.end();
        let caret_local = galley.pos_from_cursor(end_cursor);
        ui.data_mut(|d| d.insert_temp(caret_sink_id(), Some(caret_local.translate(at))));
    }
    if let Some(q) = ui.data(|d| d.get_temp::<String>(find_highlight_id())) {
        let mark = search_mark(p);
        let shapes: Vec<egui::Shape> = find_match_rects(&galley, &q)
            .into_iter()
            .map(|r| {
                egui::Shape::rect_filled(r.translate(at), CornerRadius::same(theme::RADIUS_XS), mark)
            })
            .collect();
        if !shapes.is_empty() {
            ui.painter().set(slot, egui::Shape::Vec(shapes));
        }
    }
    resp
}

pub(in crate::app) fn code_block_with_id(
    ui: &mut Ui,
    text: &str,
    copy: Option<&str>,
    p: &Palette,
    base_id: Id,
    streaming: bool,
) {
    const COLLAPSE_AT: usize = 28;
    const PREVIEW_LINES: usize = 20;
    // "```rust:src/app.rs" (ou só "```src/app.rs"): a linguagem e o arquivo de onde o trecho veio.
    let (lang, file) = code_info(copy.unwrap_or(""));
    let wrap_id = base_id.with("quebra-linhas");
    let exp_id = base_id.with("expandido");
    let wrap = ui.data(|d| d.get_temp::<bool>(wrap_id)).unwrap_or(false);
    let total_lines = text.lines().count();
    let can_fold = !streaming && total_lines > COLLAPSE_AT;
    let mut expanded = ui.data(|d| d.get_temp::<bool>(exp_id)).unwrap_or(false);
    let shown_text: std::borrow::Cow<'_, str> = if can_fold && !expanded {
        let mut end = 0usize;
        for (idx, line) in text.split_inclusive('\n').enumerate() {
            end += line.len();
            if idx + 1 >= PREVIEW_LINES {
                break;
            }
        }
        std::borrow::Cow::Borrowed(text[..end].trim_end_matches('\n'))
    } else {
        std::borrow::Cow::Borrowed(text)
    };
    // Trecho curto concluído: sem barra; os mesmos botões flutuam no canto ao passar o mouse.
    // Durante o streaming, mostra barra logo para evitar salto de 28px na linha 3.
    let bare = !streaming && copy.is_some() && total_lines <= CODE_BARE_LINES;
    let actions = |slot: &mut Ui, room: f32| {
        if bar_icon(slot, "⧉", "Copiar", p).clicked() {
            slot.ctx().copy_text(text.to_owned());
        }
        let longest = shown_text
            .lines()
            .map(|l| l.chars().count())
            .max()
            .unwrap_or(0);
        let cell = cached_mono_cell(
            slot.painter(),
            FontId::monospace(theme::MONO),
            slot.ctx().pixels_per_point().to_bits(),
            slot.ctx().zoom_factor().to_bits(),
        );
        if (wrap || longest as f32 * cell + 2.0 * BLOCK_PAD > room)
            && bar_icon(
                slot,
                "☰",
                if wrap {
                    "Rolar linhas longas de lado"
                } else {
                    "Quebrar linhas longas"
                },
                p,
            )
            .clicked()
        {
            slot.data_mut(|d| d.insert_temp(wrap_id, !wrap));
        }
        if let Some(cmd) = shell_command(lang, text)
            && bar_icon(slot, ">_", "Levar ao terminal do projeto (Enter roda)", p).clicked()
        {
            slot.data_mut(|d| d.insert_temp(terminal_request_id(), cmd));
        }
        if let Some(f) = file
            && bar_icon(slot, "↗", &format!("Abrir {f} no painel"), p).clicked()
        {
            slot.data_mut(|d| d.insert_temp(file_request_id(), f.to_string()));
        }
    };
    let bar_fill = p.surface.lerp_to_gamma(p.raised, 0.35);
    let block = block_frame(ui, p, |ui| {
        if copy.is_some() && !bare {
            let (bar, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), CODE_BAR_H), Sense::hover());
            ui.painter().rect_filled(
                bar,
                CornerRadius {
                    nw: theme::BLOCK_RADIUS.saturating_sub(1),
                    ne: theme::BLOCK_RADIUS.saturating_sub(1),
                    sw: 0,
                    se: 0,
                },
                bar_fill,
            );
            ui.painter().hline(
                bar.x_range(),
                bar.bottom() - 0.5,
                Stroke::new(1.0, p.border),
            );
            let name = if lang.is_empty() { "código" } else { lang };
            let title = match file {
                Some(f) if !lang.is_empty() => format!("{f} · {name} · {total_lines} linhas"),
                Some(f) => format!("{f} · {total_lines} linhas"),
                None => format!("{name} · {total_lines} linhas"),
            };
            ui.painter().text(
                bar.left_center() + Vec2::new(BLOCK_PAD, 0.0),
                egui::Align2::LEFT_CENTER,
                title,
                FontId::proportional(theme::FS_CAPTION),
                p.text2,
            );
            let mut slot = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(bar.shrink2(Vec2::new(theme::SPACE_XS, 0.0)))
                    .layout(Layout::right_to_left(Align::Center)),
            );
            slot.spacing_mut().item_spacing.x = theme::SPACE_XXS;
            actions(&mut slot, bar.width());
        }
        let mut job = code_job(&shown_text, lang, p);
        let rows = shown_text.lines().count();
        let body_top = ui.cursor().top();
        if wrap {
            egui::Frame::new()
                .inner_margin(BLOCK_MARGIN)
                .show(ui, |ui| {
                    job.wrap.max_width = ui.available_width();
                    paint_code_label(ui, job, true, p, streaming);
                });
        } else if copy.is_some() && rows >= CODE_NUMBERS_FROM {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let gutter_r = egui::Frame::new()
                    .inner_margin(Margin {
                        right: 10,
                        ..BLOCK_MARGIN
                    })
                    .show(ui, |ui| {
                        let num_fmt = egui::TextFormat {
                            font_id: FontId::monospace(theme::MONO),
                            color: p.text3.gamma_multiply(0.7),
                            line_height: Some(theme::MONO * 1.48),
                            ..Default::default()
                        };
                        let num_job =
                            egui::text::LayoutJob::single_section(line_numbers(rows), num_fmt);
                        ui.add(egui::Label::new(num_job).selectable(false));
                    })
                    .response
                    .rect;
                ui.painter().vline(
                    gutter_r.right() - 0.5,
                    gutter_r.y_range(),
                    Stroke::new(1.0, p.border.gamma_multiply(0.7)),
                );
                let out = egui::ScrollArea::horizontal()
                    .id_salt(base_id.with("h"))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        egui::Frame::new()
                            .inner_margin(BLOCK_MARGIN)
                            .show(ui, |ui| {
                                paint_code_label(ui, job, false, p, streaming);
                            });
                    });
                scroll_fades_x(ui, &out, p.code_bg);
            });
        } else {
            let out = egui::ScrollArea::horizontal()
                .id_salt(base_id.with("h"))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(BLOCK_MARGIN)
                        .show(ui, |ui| {
                            paint_code_label(ui, job, false, p, streaming);
                        });
                });
            scroll_fades_x(ui, &out, p.code_bg);
        }
        let body_bottom = ui.cursor().top();
        if can_fold && !expanded && body_bottom - body_top > 36.0 {
            let fade_r = egui::Rect::from_min_max(
                egui::pos2(ui.min_rect().left() + 1.0, body_bottom - 28.0),
                egui::pos2(ui.min_rect().right() - 1.0, body_bottom),
            );
            paint_fade(ui.painter(), fade_r, p.code_bg, false);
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
            let mut inner = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(foot.shrink2(Vec2::new(BLOCK_PAD, 0.0)))
                    .layout(Layout::left_to_right(Align::Center)),
            );
            if text_link(&mut inner, &label, theme::FS_CAPTION, p)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                expanded = !expanded;
                ui.data_mut(|d| d.insert_temp(exp_id, expanded));
            }
        }
    });
    if bare {
        floating_actions(ui, block, base_id.with("ações"), p.code_bg, |slot| {
            actions(slot, block.width())
        });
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
            let end = pos + line.len();
            let tok = if line.starts_with("@@") || line.starts_with("diff ") {
                Some(Tok::Hunk)
            } else if line.starts_with("+++") || line.starts_with("---") || line.starts_with("index ") {
                Some(Tok::Comment)
            } else if line.starts_with('+') {
                Some(Tok::Add)
            } else if line.starts_with('-') {
                Some(Tok::Del)
            } else {
                None
            };
            if let Some(t) = tok
                && end > pos
            {
                out.push((pos..end, t));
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
        let entry = old.remove(&key).filter(|(s, l, _)| s == text && l == lang)?;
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

/// Por quanto tempo (s) um botão de copiar mostra o ✓ depois do clique, e quanto leva para o ✓
/// se desenhar.
pub(in crate::app) const COPIED_S: f64 = 1.5;
pub(in crate::app) const CHECK_DRAW_S: f32 = 0.25;

/// Progresso (0→1) do ✓ que um botão de copiar (ícone ⧉) mostra por um instante depois do clique.
pub(in crate::app) fn copy_check(ui: &Ui, resp: &egui::Response, glyph: &str) -> Option<f32> {
    if glyph != "⧉" {
        return None;
    }
    let id = resp.id.with("copiado");
    let now = ui.input(|i| i.time);
    if resp.clicked() {
        ui.data_mut(|d| d.insert_temp(id, now));
    }
    let age = now - ui.data(|d| d.get_temp::<f64>(id))?;
    if age >= COPIED_S {
        return None;
    }
    let draw = motion(ui.ctx(), CHECK_DRAW_S) as f64;
    if age < draw {
        ui.ctx().request_repaint();
    } else {
        ui.ctx()
            .request_repaint_after(Duration::from_secs_f64(COPIED_S - age));
    }
    Some(if age < draw {
        egui::emath::easing::cubic_out((age / draw) as f32)
    } else {
        1.0
    })
}

/// ✓ que se desenha até `t` (0→1): a perna curta primeiro, depois a longa.
pub(in crate::app) fn paint_check(
    painter: &egui::Painter,
    c: egui::Pos2,
    size: f32,
    t: f32,
    color: Color32,
) {
    let [a, b, d] = [
        Vec2::new(-0.34, 0.02),
        Vec2::new(-0.1, 0.26),
        Vec2::new(0.36, -0.24),
    ]
    .map(|v| c + v * size);
    let short = (t / 0.35).min(1.0);
    let mut pts = vec![a, a.lerp(b, short)];
    if t > 0.35 {
        pts.push(b.lerp(d, (t - 0.35) / 0.65));
    }
    painter.add(egui::Shape::line(
        pts,
        Stroke::new((size * 0.12).max(1.5), color),
    ));
}

/// Fundo de um botão sob o clique: encolhe 2% (o conteúdo fica no lugar).
pub(in crate::app) fn pressed(ui: &Ui, resp: &egui::Response, r: egui::Rect) -> egui::Rect {
    let t = anim(ui, resp.id.with("press"), resp.is_pointer_button_down_on());
    r.shrink2(r.size() * 0.01 * t)
}

pub(in crate::app) fn empty_note(ui: &mut Ui, p: &Palette, glyph: &str, text: &str) {
    empty_state(ui, p, glyph, text, None);
}

/// Aviso de painel vazio: ícone e frase (em linhas curtas, centradas) no centro do espaço que
/// sobra; com `action`, um botão logo abaixo. Diz se o botão foi clicado.
pub(in crate::app) fn empty_state(
    ui: &mut Ui,
    p: &Palette,
    glyph: &str,
    text: &str,
    action: Option<&str>,
) -> bool {
    let r = ui.available_rect_before_wrap();
    let c = egui::pos2(r.center().x, r.top() + (r.height() * 0.4).min(220.0));
    paint_icon(
        ui.painter(),
        c - Vec2::new(0.0, 16.0),
        glyph,
        22.0,
        p.text3.gamma_multiply(0.7),
    );
    let mut job = egui::text::LayoutJob::simple(
        text.to_owned(),
        FontId::proportional(theme::FS_UI),
        p.text2,
        (r.width() - 48.0).clamp(120.0, 320.0),
    );
    job.halign = Align::Center;
    let g = ui.painter().layout_job(job);
    let bottom = c.y + 3.0 + g.size().y;
    ui.painter().galley(egui::pos2(c.x, c.y + 3.0), g, p.text3);
    let Some(label) = action else { return false };
    let b = Btn::new(label, Kind::Secondary).small();
    let at = egui::Rect::from_min_size(
        egui::pos2(c.x - b.width(ui, p) / 2.0, bottom + 14.0),
        Vec2::new(b.width(ui, p), theme::BUTTON_HEIGHT_SM),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(at), |ui| {
        b.show(ui, p).clicked()
    })
    .inner
}

/// Uma notificação para os avisos de um quadro: um só vira "título da sessão / o que houve";
/// vários viram uma contagem.
pub(in crate::app) fn notice_text(notices: &[(String, String)]) -> Option<(String, String)> {
    match notices {
        [] => None,
        [(title, body)] => Some((title.clone(), body.clone())),
        many => {
            let names: Vec<&str> = many.iter().map(|(t, _)| t.as_str()).collect();
            Some((
                format!("{} sessões pedem atenção", many.len()),
                elide_chars(&names.join(", "), 120),
            ))
        }
    }
}

/// Notificação do sistema. No macOS vai pelo `osascript` (o texto entra como argumento, sem
/// virar código AppleScript); clicar nela não abre o app, que não é um pacote .app.
pub(in crate::app) fn notify_system(title: &str, body: &str) {
    // Nos testes nada aparece na tela de quem está usando o computador.
    #[cfg(all(target_os = "macos", not(test)))]
    {
        if let Ok(mut child) = std::process::Command::new("osascript")
            .args([
                "-e",
                "on run argv",
                "-e",
                "display notification (item 2 of argv) with title (item 1 of argv)",
                "-e",
                "end run",
                title,
                body,
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            let _ = std::thread::Builder::new()
                .name("slim-reap".into())
                .spawn(move || {
                    let _ = child.wait();
                });
        }
    }
    #[cfg(any(not(target_os = "macos"), test))]
    let _ = (title, body);
}

/// Alinhamento de coluna em tabela Markdown (`:---`, `:---:`, `---:`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) enum TableAlign {
    Left,
    Center,
    Right,
}

/// Tipo de destaque GFM em citação (`> [!NOTE]`, `> [!WARNING]`, etc.).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) enum CalloutKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl CalloutKind {
    fn parse(line: &str) -> Option<(Self, &str)> {
        let t = line.trim();
        for (tag, kind) in [
            ("[!NOTE]", Self::Note),
            ("[!TIP]", Self::Tip),
            ("[!IMPORTANT]", Self::Important),
            ("[!WARNING]", Self::Warning),
            ("[!CAUTION]", Self::Caution),
        ] {
            if let Some(rest) = t.strip_prefix(tag)
                && (rest.is_empty() || rest.starts_with(char::is_whitespace))
            {
                return Some((kind, rest.trim()));
            }
        }
        None
    }

    fn meta(self, p: &Palette) -> (&'static str, &'static str, Color32) {
        match self {
            Self::Note => ("i", "Nota", p.info),
            Self::Tip => ("✦", "Dica", p.success),
            Self::Important => ("!", "Importante", p.accent),
            Self::Warning => ("⚠", "Atenção", p.warning),
            Self::Caution => ("✕", "Cuidado", p.danger),
        }
    }
}

/// Bloco de Markdown que o app sabe mostrar.
#[derive(Debug, PartialEq, Hash)]
pub(in crate::app) enum MdBlock {
    Para(String),
    Heading {
        level: u8,
        text: String,
    },
    /// Item de lista: nível (recuo), marcador ("•" ou "3.") e texto, com as linhas de continuação.
    Item {
        level: usize,
        marker: String,
        text: String,
    },
    /// Caixa de tarefa (`- [ ]` ou `- [x]`).
    Check {
        level: usize,
        done: bool,
        text: String,
    },
    Quote {
        callout: Option<CalloutKind>,
        text: String,
    },
    Code {
        lang: String,
        text: String,
    },
    /// Linha divisória (`---`, `***`, `- - -`).
    Rule,
    /// Tabela em Markdown (`| a | b |`).
    Table {
        rows: Vec<Vec<String>>,
        header: bool,
        align: Vec<TableAlign>,
    },
}

pub(in crate::app) fn is_md_rule(t: &str) -> bool {
    let t = t.trim();
    let Some(first) = t.chars().next() else {
        return false;
    };
    if !matches!(first, '-' | '*' | '_') {
        return false;
    }
    let mut count = 0usize;
    for ch in t.chars() {
        if ch == first {
            count += 1;
        } else if ch != ' ' && ch != '\t' {
            return false;
        }
    }
    count >= 3
}

pub(in crate::app) fn check_marker(t: &str) -> Option<(bool, &str)> {
    for prefix in ["- [ ] ", "* [ ] ", "+ [ ] "] {
        if let Some(rest) = t.strip_prefix(prefix) {
            return Some((false, rest));
        }
    }
    for prefix in [
        "- [x] ", "- [X] ", "* [x] ", "* [X] ", "+ [x] ", "+ [X] ",
    ] {
        if let Some(rest) = t.strip_prefix(prefix) {
            return Some((true, rest));
        }
    }
    None
}

/// Divide uma linha de tabela respeitando `\|` escapado e `|` dentro de código inline (`` `a | b` ``).
fn split_table_cells(t: &str, require_outer_pipes: bool) -> Option<Vec<String>> {
    let t = t.trim();
    if require_outer_pipes && !(t.starts_with('|') && t.ends_with('|') && t.len() >= 3) {
        return None;
    }
    if !t.contains('|') {
        return None;
    }
    let inner = t
        .strip_prefix('|')
        .unwrap_or(t)
        .strip_suffix('|')
        .unwrap_or_else(|| t.strip_prefix('|').unwrap_or(t));
    // Se terminou com `\|` escapado, o `|` pertence à última célula (não era pipe externo).
    let inner = if t.ends_with("\\|") {
        t.strip_prefix('|').unwrap_or(t)
    } else {
        inner
    };
    let mut cells = Vec::new();
    let mut cur = String::new();
    let bytes = inner.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'|') {
            cur.push('|');
            i += 2;
            continue;
        }
        if bytes[i] == b'`' {
            let mut n = 0usize;
            while i + n < bytes.len() && bytes[i + n] == b'`' {
                n += 1;
            }
            if let Some(close) = find_backtick_close(&inner[i + n..], n) {
                cur.push_str(&inner[i..i + n + close + n]);
                i += n + close + n;
                continue;
            }
            cur.push_str(&inner[i..i + n]);
            i += n;
            continue;
        }
        if bytes[i] == b'|' {
            cells.push(cur.trim().to_string());
            cur.clear();
            i += 1;
            continue;
        }
        let ch = inner[i..].chars().next().unwrap_or(' ');
        cur.push(ch);
        i += ch.len_utf8();
    }
    cells.push(cur.trim().to_string());
    if cells.len() < 2 && !require_outer_pipes {
        return None;
    }
    Some(cells)
}

pub(in crate::app) fn parse_table_row(t: &str) -> Option<Vec<String>> {
    split_table_cells(t, true)
}

pub(in crate::app) fn parse_table_sep(cells: &[String]) -> Option<Vec<TableAlign>> {
    if cells.is_empty() {
        return None;
    }
    let mut aligns = Vec::with_capacity(cells.len());
    for c in cells {
        let s = c.trim();
        if s.is_empty()
            || !s.contains('-')
            || !s.chars().all(|ch| matches!(ch, '-' | ':'))
        {
            return None;
        }
        let left = s.starts_with(':');
        let right = s.ends_with(':');
        let align = match (left, right) {
            (true, true) => TableAlign::Center,
            (false, true) => TableAlign::Right,
            _ => TableAlign::Left,
        };
        aligns.push(align);
    }
    Some(aligns)
}

/// Detecta cerca de código (3+ crases ou 3+ tils). Retorna `(caractere, quantidade, info)`.
fn parse_fence(t: &str) -> Option<(u8, usize, &str)> {
    let b = t.as_bytes();
    let ch = *b.first()?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let count = b.iter().take_while(|&&x| x == ch).count();
    if count < 3 {
        return None;
    }
    Some((ch, count, &t[count..]))
}

/// Calcula o nível de recuo de uma lista expandindo `\t` para 4 colunas.
fn indent_level(line: &str) -> usize {
    let mut cols = 0usize;
    for b in line.bytes() {
        match b {
            b' ' => cols += 1,
            b'\t' => cols += 4,
            _ => break,
        }
    }
    (cols / 2).min(3)
}

/// Detecta títulos `# ` até `###### ` (removendo `#` opcionais de fechamento no fim).
fn parse_heading(t: &str) -> Option<(u8, &str)> {
    let level = t.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = t[level..].strip_prefix(' ')?;
    let cleaned = rest.trim_end();
    let cleaned = cleaned
        .strip_suffix(|c: char| c == '#')
        .map(|s| s.trim_end_matches('#'))
        .filter(|s| s.ends_with(' ') || s.is_empty())
        .map_or(cleaned, str::trim_end);
    Some((level as u8, cleaned))
}

/// Marcador de lista no começo da linha (sem o recuo): "- ", "* ", "+ ", "1. " ou "1) ".
pub(in crate::app) fn list_marker(t: &str) -> Option<(String, &str)> {
    for b in ["- ", "* ", "+ "] {
        if let Some(rest) = t.strip_prefix(b) {
            return Some(("•".to_string(), rest));
        }
    }
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if (1..=3).contains(&digits) {
        let rest = &t[digits..];
        if let Some(r) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some((format!("{}.", &t[..digits]), r));
        }
    }
    None
}

/// Separa o texto em blocos: parágrafos, títulos (H1–H6), itens de lista, checkboxes, citações
/// (com callouts GFM), tabelas (com alinhamento), divisores e código (cercas N-árias e `~~~`).
pub(in crate::app) fn md_blocks(text: &str) -> Vec<MdBlock> {
    let mut out = Vec::new();
    let mut cur: Option<MdBlock> = None;
    // (caractere da cerca, largura da cerca, linguagem/arquivo, corpo)
    let mut code: Option<(u8, usize, String, String)> = None;
    let lines: Vec<&str> = text.lines().collect();
    for (idx, &line) in lines.iter().enumerate() {
        let t = line.trim_start();
        if let Some((fch, flen, finfo)) = parse_fence(t) {
            match &mut code {
                Some((open_ch, open_len, _, _)) => {
                    if fch == *open_ch && flen >= *open_len && finfo.trim().is_empty() {
                        let (_, _, lang, body) = code.take().unwrap();
                        out.push(MdBlock::Code {
                            lang,
                            text: body.trim_end().to_string(),
                        });
                        continue;
                    }
                    // Cerca interna (ex.: ``` dentro de ````): segue como conteúdo do código.
                }
                None => {
                    // Cerca com backticks não pode ter backtick no info string (CommonMark).
                    if fch != b'`' || !finfo.contains('`') {
                        out.extend(cur.take());
                        code = Some((
                            fch,
                            flen,
                            finfo.trim().chars().take(48).collect(),
                            String::new(),
                        ));
                        continue;
                    }
                }
            }
        }
        if let Some((_, _, _, body)) = &mut code {
            body.push_str(line);
            body.push('\n');
            continue;
        }
        if t.is_empty() {
            out.extend(cur.take());
            continue;
        }
        if is_md_rule(t) {
            out.extend(cur.take());
            out.push(MdBlock::Rule);
            continue;
        }
        let in_table = matches!(cur, Some(MdBlock::Table { .. }));
        let table_cells = parse_table_row(t).or_else(|| {
            if in_table {
                split_table_cells(t, false)
            } else {
                // Tabela sem pipes externos (`Col A | Col B` seguido por `--- | ---`).
                let next_t = lines.get(idx + 1).map(|l| l.trim_start())?;
                let next_cells = split_table_cells(next_t, false)?;
                parse_table_sep(&next_cells)?;
                split_table_cells(t, false)
            }
        });
        if let Some(cells) = table_cells {
            match &mut cur {
                Some(MdBlock::Table {
                    rows,
                    header,
                    align,
                }) => {
                    if rows.len() == 1 && !*header {
                        if let Some(al) = parse_table_sep(&cells) {
                            *header = true;
                            *align = al;
                        } else {
                            rows.push(cells);
                        }
                    } else {
                        rows.push(cells);
                    }
                }
                _ => {
                    out.extend(cur.take());
                    cur = Some(MdBlock::Table {
                        rows: vec![cells],
                        header: false,
                        align: Vec::new(),
                    });
                }
            }
            continue;
        }
        if let Some((level, h)) = parse_heading(t) {
            out.extend(cur.take());
            out.push(MdBlock::Heading {
                level,
                text: h.to_string(),
            });
            continue;
        }
        if let Some(q) = t.strip_prefix('>') {
            let q = q.strip_prefix(' ').unwrap_or(q);
            match &mut cur {
                Some(MdBlock::Quote { text: acc, .. }) => {
                    if !acc.is_empty() {
                        acc.push('\n');
                    }
                    acc.push_str(q);
                }
                _ => {
                    out.extend(cur.take());
                    if let Some((kind, rest)) = CalloutKind::parse(q) {
                        cur = Some(MdBlock::Quote {
                            callout: Some(kind),
                            text: rest.to_string(),
                        });
                    } else {
                        cur = Some(MdBlock::Quote {
                            callout: None,
                            text: q.to_string(),
                        });
                    }
                }
            }
            continue;
        }
        if let Some((done, rest)) = check_marker(t) {
            out.extend(cur.take());
            let level = indent_level(line);
            cur = Some(MdBlock::Check {
                level,
                done,
                text: rest.to_string(),
            });
            continue;
        }
        if let Some((marker, rest)) = list_marker(t) {
            out.extend(cur.take());
            let level = indent_level(line);
            cur = Some(MdBlock::Item {
                level,
                marker,
                text: rest.to_string(),
            });
            continue;
        }
        // Linha comum: continua o bloco aberto (no item e na citação, como continuação do texto).
        match &mut cur {
            Some(MdBlock::Item { text, .. }) | Some(MdBlock::Check { text, .. }) => {
                text.push(' ');
                text.push_str(t);
            }
            Some(MdBlock::Quote { text: acc, .. }) => {
                if !acc.is_empty() {
                    acc.push(' ');
                }
                acc.push_str(t);
            }
            Some(MdBlock::Para(acc)) => {
                acc.push('\n');
                acc.push_str(line);
            }
            _ => {
                out.extend(cur.take());
                cur = Some(MdBlock::Para(line.to_string()));
            }
        }
    }
    // Bloco aberto e ainda sem fecho (a resposta está chegando): já é código, mesmo vazio, para
    // não aparecer como texto e pular para bloco quando o fecho chegar.
    if let Some((_, _, lang, body)) = code {
        out.push(MdBlock::Code {
            lang,
            text: body.trim_end().to_string(),
        });
    }
    out.extend(cur);
    out
}

pub(in crate::app) const MD_CACHE_MAX: usize = 512;

pub(in crate::app) fn md_blocks_cached(
    cache: &mut HashMap<u64, (String, std::sync::Arc<[MdBlock]>)>,
    text: &str,
) -> std::sync::Arc<[MdBlock]> {
    let key = text_sig(text);
    if let Some((cached_text, blocks)) = cache.get(&key)
        && cached_text == text
    {
        return std::sync::Arc::clone(blocks);
    }
    if cache.len() >= MD_CACHE_MAX {
        cache.clear();
    }
    let blocks: std::sync::Arc<[MdBlock]> = md_blocks(text).into();
    cache.insert(key, (text.to_string(), std::sync::Arc::clone(&blocks)));
    blocks
}

/// Encontra o maior prefixo de `body` encerrado em linha em branco fora de cerca de código,
/// seguro para parse incremental durante o streaming sem alterar os blocos seguintes.
pub(in crate::app) fn find_stable_md_split(body: &str) -> usize {
    let mut open_fence: Option<(u8, usize)> = None;
    let mut pos = 0usize;
    let mut last_split = 0usize;
    for chunk in body.split_inclusive('\n') {
        pos += chunk.len();
        let line = chunk.trim_end_matches(['\r', '\n']);
        let t = line.trim_start();
        if let Some((fch, flen, finfo)) = parse_fence(t) {
            match open_fence {
                Some((och, olen)) => {
                    if fch == och && flen >= olen && finfo.trim().is_empty() {
                        open_fence = None;
                    }
                }
                None => {
                    if fch != b'`' || !finfo.contains('`') {
                        open_fence = Some((fch, flen));
                    }
                }
            }
        } else if open_fence.is_none() && t.is_empty() && chunk.ends_with('\n') {
            last_split = pos;
        }
    }
    last_split
}

/// Igual a `find_stable_md_split(body)`, mas só relê a partir de `stable`, um corte já devolvido
/// para um prefixo idêntico de `body`: ele fica no começo de linha e fora de cerca de código,
/// então a varredura do resto começa com `open_fence = None`. O custo por frame passa a ser O(Δ).
pub(in crate::app) fn find_stable_md_split_from(body: &str, stable: usize) -> usize {
    stable + find_stable_md_split(&body[stable..])
}

pub(in crate::app) fn block_sig(b: &MdBlock) -> u64 {
    crate::util::hash_of(b)
}

/// Texto do agente com Markdown: títulos (H1–H6), listas alinhadas, checkboxes, citações e
/// callouts GFM, tabelas com Markdown inline, divisores, blocos de código, `código`, **negrito**,
/// *itálico*, ~~tachado~~ e links.
pub(in crate::app) fn markdown_lite_cached_styled(
    ui: &mut Ui,
    text: &str,
    p: &Palette,
    cache: &mut HashMap<u64, (String, std::sync::Arc<[MdBlock]>)>,
    style: MdStyle,
) {
    let blocks = md_blocks_cached(cache, text);
    markdown_lite_blocks_styled(ui, &blocks, p, 0, None, style);
}

#[cfg(test)]
pub(in crate::app) fn markdown_lite_blocks(ui: &mut Ui, blocks: &[MdBlock], p: &Palette) {
    markdown_lite_blocks_styled(
        ui,
        blocks,
        p,
        0,
        None,
        MdStyle::of(
            &theme::CHAT_COMFY,
            theme::FS_READ,
            theme::CHAT_COMFY.line_height,
        ),
    );
}

/// Corpo, entrelinha e ritmo vertical de um texto em Markdown.
#[derive(Clone, Copy)]
pub(in crate::app) struct MdStyle {
    pub(in crate::app) size: f32,
    pub(in crate::app) line_h: f32,
    pub(in crate::app) block_gap: f32,
    pub(in crate::app) intro_list_gap: f32,
    pub(in crate::app) list_gap: f32,
    pub(in crate::app) heading_before: f32,
    pub(in crate::app) streaming: bool,
}

impl MdStyle {
    pub(in crate::app) fn of(den: &theme::ChatDensity, size: f32, line_h: f32) -> Self {
        MdStyle {
            size,
            line_h,
            block_gap: den.md_block_gap,
            intro_list_gap: den.md_intro_list_gap,
            list_gap: den.md_list_gap,
            heading_before: den.md_heading_before,
            streaming: false,
        }
    }
}

/// Reconstrói em Markdown uma seção começando no título `start` até o próximo título de nível
/// igual ou mais alto, para o botão rápido de copiar seção.
fn section_markdown(blocks: &[MdBlock], start: usize) -> String {
    let Some(MdBlock::Heading { level, .. }) = blocks.get(start) else {
        return String::new();
    };
    let mut out = String::new();
    for (idx, b) in blocks.iter().enumerate().skip(start) {
        if idx > start
            && let MdBlock::Heading { level: next_lv, .. } = b
            && next_lv <= level
        {
            break;
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        match b {
            MdBlock::Para(t) => out.push_str(t),
            MdBlock::Heading { level: lv, text } => {
                for _ in 0..*lv {
                    out.push('#');
                }
                out.push(' ');
                out.push_str(text);
            }
            MdBlock::Item {
                level: lv,
                marker,
                text,
            } => {
                for _ in 0..(*lv * 2) {
                    out.push(' ');
                }
                if marker == "•" {
                    out.push_str("- ");
                } else {
                    out.push_str(marker);
                    out.push(' ');
                }
                out.push_str(text);
            }
            MdBlock::Check {
                level: lv,
                done,
                text,
            } => {
                for _ in 0..(*lv * 2) {
                    out.push(' ');
                }
                out.push_str(if *done { "- [x] " } else { "- [ ] " });
                out.push_str(text);
            }
            MdBlock::Quote { callout, text } => {
                if let Some(c) = callout {
                    let tag = match c {
                        CalloutKind::Note => "[!NOTE]",
                        CalloutKind::Tip => "[!TIP]",
                        CalloutKind::Important => "[!IMPORTANT]",
                        CalloutKind::Warning => "[!WARNING]",
                        CalloutKind::Caution => "[!CAUTION]",
                    };
                    out.push_str("> ");
                    out.push_str(tag);
                    if !text.is_empty() {
                        out.push('\n');
                    }
                }
                for (li, l) in text.lines().enumerate() {
                    if li > 0 {
                        out.push('\n');
                    }
                    out.push_str("> ");
                    out.push_str(l);
                }
            }
            MdBlock::Code { lang, text } => {
                out.push_str("```");
                out.push_str(lang);
                out.push('\n');
                out.push_str(text);
                out.push_str("\n```");
            }
            MdBlock::Rule => out.push_str("---"),
            MdBlock::Table {
                rows,
                header,
                align,
            } => {
                for (ri, row) in rows.iter().enumerate() {
                    if ri > 0 {
                        out.push('\n');
                    }
                    out.push_str("| ");
                    out.push_str(&row.join(" | "));
                    out.push_str(" |");
                    if *header && ri == 0 {
                        out.push('\n');
                        out.push('|');
                        for ci in 0..row.len() {
                            let sep = match align.get(ci).copied().unwrap_or(TableAlign::Left) {
                                TableAlign::Left => " --- |",
                                TableAlign::Center => " :---: |",
                                TableAlign::Right => " ---: |",
                            };
                            out.push_str(sep);
                        }
                    }
                }
            }
        }
    }
    out
}

/// Calcula uma largura uniforme para a coluna do marcador numa sequência contígua de itens
/// numerados no mesmo nível (evita que o texto pule para a direita ao passar de `9.` para `10.`).
fn ordered_marker_width(
    blocks: &[MdBlock],
    k: usize,
    level: usize,
    ui: &Ui,
    font: &FontId,
) -> f32 {
    let mut max_digits = 0usize;
    // Olha para trás e para frente na sequência contígua de itens.
    let mut lo = k;
    while lo > 0 && matches!(blocks[lo - 1], MdBlock::Item { .. } | MdBlock::Check { .. }) {
        lo -= 1;
    }
    let mut hi = k + 1;
    while hi < blocks.len() && matches!(blocks[hi], MdBlock::Item { .. } | MdBlock::Check { .. }) {
        hi += 1;
    }
    for b in &blocks[lo..hi] {
        if let MdBlock::Item {
            level: lv, marker, ..
        } = b
            && *lv == level
            && marker != "•"
        {
            max_digits = max_digits.max(marker.len());
        }
    }
    let sample = match max_digits {
        0..=2 => "8.",
        3 => "88.",
        _ => "888.",
    };
    ui.painter()
        .layout_no_wrap(sample.to_owned(), font.clone(), Color32::PLACEHOLDER)
        .size()
        .x
        .max(14.0)
        + 8.0
}

pub(in crate::app) fn markdown_lite_blocks_styled(
    ui: &mut Ui,
    blocks: &[MdBlock],
    p: &Palette,
    k_offset: usize,
    next_block: Option<&MdBlock>,
    style: MdStyle,
) {
    // Depois do último bloco, nada: quem desenha a mensagem decide o que vem embaixo.
    let MdStyle { size, line_h, .. } = style;
    type BlockHeightsKey = (u64, u32, u32, u32, u32, u32, u32, u8);
    std::thread_local! {
        static BLOCK_HEIGHTS: std::cell::RefCell<HashMap<BlockHeightsKey, f32>> = std::cell::RefCell::new(HashMap::new());
    }
    let large = blocks.len() > 24 && !style.streaming;
    let ppp_bits = ui.ctx().pixels_per_point().to_bits();
    let zoom_bits = ui.ctx().zoom_factor().to_bits();
    let spacing_y = ui.spacing().item_spacing.y;
    let spacing_bits = spacing_y.to_bits();
    let size_bits = size.to_bits();
    let lh_bits = line_h.to_bits();
    let clip = ui.clip_rect().expand(240.0);
    for (k, b) in blocks.iter().enumerate() {
        let k_global = k_offset + k;
        let next = blocks.get(k + 1).or(if k + 1 == blocks.len() {
            next_block
        } else {
            None
        });
        let next_is_item = matches!(next, Some(MdBlock::Item { .. } | MdBlock::Check { .. }));
        let is_last = k + 1 == blocks.len() && next_block.is_none();
        let gap = if is_last { 0.0 } else { style.block_gap };
        let trailing_space = match b {
            MdBlock::Heading { .. } => 0.0,
            MdBlock::Check { .. } | MdBlock::Item { .. } => {
                if next_is_item {
                    style.list_gap - spacing_y
                } else {
                    gap
                }
            }
            // Parágrafo logo antes de lista: aproxima a lista que ele introduz (evita vão invertido).
            MdBlock::Para(_) if next_is_item => style.intro_list_gap,
            _ => gap,
        };
        let avail_w = ui.available_width();
        let prose_w = if size >= theme::FS_READ {
            avail_w.min(theme::PROSE_MAX)
        } else {
            avail_w
        };
        let avail_bits = avail_w.to_bits();
        let code_id = ui.scope_id().with(("md-code", k_global));
        let code_flags = if matches!(b, MdBlock::Code { .. }) {
            let w = ui
                .data(|d| d.get_temp::<bool>(code_id.with("quebra-linhas")))
                .unwrap_or(false);
            let e = ui
                .data(|d| d.get_temp::<bool>(code_id.with("expandido")))
                .unwrap_or(false);
            u8::from(w) | (u8::from(e) << 1)
        } else {
            0
        };
        let block_key = large
            .then(|| {
                if matches!(b, MdBlock::Heading { .. }) {
                    return None;
                }
                Some((
                    block_sig(b),
                    avail_bits,
                    ppp_bits,
                    zoom_bits,
                    spacing_bits,
                    size_bits,
                    lh_bits,
                    code_flags,
                ))
            })
            .flatten();
        if let Some(key) = block_key
            && let Some(ch) = BLOCK_HEIGHTS.with(|c| c.borrow().get(&key).copied())
        {
            let top = ui.cursor().top();
            if top > clip.bottom() || top + ch < clip.top() {
                if ch > 0.0 {
                    ui.allocate_exact_size(Vec2::new(avail_w, ch), Sense::hover());
                }
                if trailing_space != 0.0 {
                    ui.add_space(trailing_space);
                }
                continue;
            }
        }
        let y0 = ui.cursor().top();
        match b {
            MdBlock::Para(t) => {
                ui.allocate_ui_with_layout(
                    Vec2::new(prose_w, 0.0),
                    Layout::top_down(Align::LEFT),
                    |ui| {
                        md_text_sized(ui, t.trim_end(), p, p.ink, size, line_h);
                    },
                );
            }
            MdBlock::Heading { level, text } => {
                if k_global > 0 {
                    let mult = match level {
                        1 => 1.6,
                        2 => 1.2,
                        3 => 0.85,
                        _ => 0.65,
                    };
                    ui.add_space(style.heading_before * mult);
                }
                let h_size = if size >= theme::FS_READ {
                    match level {
                        1 => theme::FS_PAGE,
                        2 => 17.5,
                        3 => 15.5,
                        _ => theme::FS_READ,
                    }
                } else {
                    match level {
                        1 => size + 2.5,
                        2 => size + 1.5,
                        _ => size + 0.5,
                    }
                };
                let h_color = if *level >= 4 {
                    p.ink
                } else {
                    theme::strong_ink(p)
                };
                let can_copy_sec = !style.streaming && *level <= 2 && blocks.len() > 1;
                let text_w = if can_copy_sec {
                    (prose_w - 28.0).max(80.0)
                } else {
                    prose_w
                };
                let r = ui
                    .allocate_ui_with_layout(
                        Vec2::new(text_w, 0.0),
                        Layout::top_down(Align::LEFT),
                        |ui| md_text_styled_ext(ui, text, p, h_color, h_size, 1.3, true),
                    )
                    .inner;
                if can_copy_sec {
                    let row_band = egui::Rect::from_min_max(
                        egui::pos2(r.left(), r.top()),
                        egui::pos2(r.left() + prose_w, r.bottom()),
                    );
                    if ui.rect_contains_pointer(row_band.expand(4.0)) {
                        let btn_r = egui::Rect::from_min_size(
                            egui::pos2(r.left() + prose_w - 22.0, r.center().y - 11.0),
                            Vec2::splat(22.0),
                        );
                        let mut slot = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(btn_r)
                                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
                        );
                        if bar_icon(&mut slot, "⧉", "Copiar esta seção", p).clicked() {
                            slot.ctx().copy_text(section_markdown(blocks, k));
                        }
                    }
                }
                if *level == 1 && size >= theme::FS_READ {
                    ui.add_space(3.0);
                    let (hr, _) = ui.allocate_exact_size(Vec2::new(prose_w, 1.0), Sense::hover());
                    ui.painter().hline(
                        hr.x_range(),
                        hr.center().y,
                        Stroke::new(1.0, p.border.gamma_multiply(0.85)),
                    );
                }
                // Quem desenha uma resposta longa recolhe onde fica cada título (o índice no alto).
                ui.data_mut(|d| {
                    if let Some(mut tops) = d.get_temp::<Vec<f32>>(heading_sink_id()) {
                        tops.push(r.top());
                        d.insert_temp(heading_sink_id(), tops);
                    }
                });
            }
            MdBlock::Code { lang, text } => {
                code_block_with_id(ui, text, Some(lang), p, code_id, style.streaming && is_last);
            }
            MdBlock::Rule => {
                ui.add_space(theme::SPACE_S);
                let (r, _) =
                    ui.allocate_exact_size(Vec2::new(prose_w, 1.0), Sense::hover());
                ui.painter().hline(
                    r.x_range(),
                    r.center().y,
                    Stroke::new(1.0, p.border_strong.gamma_multiply(0.55)),
                );
                ui.add_space(theme::SPACE_XS);
            }
            MdBlock::Check { level, done, text } => {
                ui.allocate_ui_with_layout(
                    Vec2::new(prose_w, 0.0),
                    Layout::top_down(Align::LEFT),
                    |ui| {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.add_space(*level as f32 * 20.0 + 4.0);
                            let (r, _) = ui.allocate_exact_size(
                                Vec2::new(22.0, size * line_h),
                                Sense::hover(),
                            );
                            let box_r = egui::Rect::from_center_size(
                                r.left_center() + Vec2::new(7.0, 0.0),
                                Vec2::splat(13.0),
                            );
                            if *done {
                                ui.painter().rect_filled(
                                    box_r,
                                    CornerRadius::same(theme::RADIUS_XS),
                                    p.success,
                                );
                                paint_icon(
                                    ui.painter(),
                                    box_r.center(),
                                    "✓",
                                    10.0,
                                    if p.dark { p.page } else { Color32::WHITE },
                                );
                            } else {
                                ui.painter().rect_stroke(
                                    box_r,
                                    CornerRadius::same(theme::RADIUS_XS),
                                    Stroke::new(1.2, p.border_strong),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            ui.vertical(|ui| {
                                ui.set_width(ui.available_width());
                                md_text_sized(
                                    ui,
                                    text,
                                    p,
                                    if *done { p.text2 } else { p.ink },
                                    size,
                                    line_h,
                                );
                            });
                        });
                    },
                );
            }
            MdBlock::Item {
                level,
                marker,
                text,
            } => {
                // O marcador fica numa coluna própria: as linhas que quebram alinham com o texto.
                let is_bullet = marker == "•";
                let font = FontId::proportional(size);
                let mark_w = if is_bullet {
                    16.0
                } else {
                    ordered_marker_width(blocks, k, *level, ui, &font)
                };
                let shown_marker = if is_bullet {
                    match level {
                        0 => "•",
                        1 => "◦",
                        _ => "▪",
                    }
                } else {
                    marker.as_str()
                };
                ui.allocate_ui_with_layout(
                    Vec2::new(prose_w, 0.0),
                    Layout::top_down(Align::LEFT),
                    |ui| {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.add_space(*level as f32 * 20.0 + 4.0);
                            let (r, _) = ui.allocate_exact_size(
                                Vec2::new(mark_w, size * line_h),
                                Sense::hover(),
                            );
                            if is_bullet {
                                ui.painter().text(
                                    r.left_center(),
                                    egui::Align2::LEFT_CENTER,
                                    shown_marker,
                                    font,
                                    p.text3,
                                );
                            } else {
                                ui.painter().text(
                                    egui::pos2(r.right() - 8.0, r.center().y),
                                    egui::Align2::RIGHT_CENTER,
                                    shown_marker,
                                    font,
                                    p.text2,
                                );
                            }
                            ui.vertical(|ui| {
                                ui.set_width(ui.available_width());
                                md_text_sized(ui, text, p, p.ink, size, line_h);
                            });
                        });
                    },
                );
            }
            MdBlock::Quote { callout, text } => {
                let (bar_c, fill_c, border_c, header) = match callout {
                    Some(kind) => {
                        let (icon, label, accent) = kind.meta(p);
                        (
                            accent,
                            p.page.lerp_to_gamma(accent, if p.dark { 0.09 } else { 0.06 }),
                            accent.gamma_multiply(0.24),
                            Some((icon, label, accent)),
                        )
                    }
                    None => (p.border_strong, p.surface, p.border.gamma_multiply(0.6), None),
                };
                let r = ui
                    .allocate_ui_with_layout(
                        Vec2::new(prose_w, 0.0),
                        Layout::top_down(Align::LEFT),
                        |ui| {
                            egui::Frame::new()
                                .fill(fill_c)
                                .stroke(Stroke::new(1.0, border_c))
                                .corner_radius(CornerRadius::same(theme::RADIUS_S))
                                .inner_margin(Margin {
                                    left: 15,
                                    right: 12,
                                    top: 8,
                                    bottom: 8,
                                })
                                .show(ui, |ui| {
                                    ui.set_width((prose_w - 27.0).max(80.0));
                                    if let Some((icon, label, accent)) = header {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            ui.label(
                                                RichText::new(icon)
                                                    .font(theme::semibold(theme::FS_SMALL))
                                                    .color(accent),
                                            );
                                            ui.label(
                                                RichText::new(label)
                                                    .font(theme::semibold(theme::FS_SMALL))
                                                    .color(accent),
                                            );
                                        });
                                        if !text.is_empty() {
                                            ui.add_space(3.0);
                                        }
                                    }
                                    if !text.is_empty() {
                                        let body_c = if callout.is_some() { p.ink } else { p.text2 };
                                        md_text_sized(ui, text, p, body_c, size, line_h);
                                    }
                                })
                                .response
                                .rect
                        },
                    )
                    .inner;
                ui.painter().rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(r.left() + 1.0, r.top() + 3.0),
                        egui::pos2(r.left() + 4.0, r.bottom() - 3.0),
                    ),
                    CornerRadius::same(theme::RADIUS_XXS),
                    bar_c,
                );
            }
            MdBlock::Table {
                rows,
                header,
                align,
            } => {
                let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
                if cols > 0 {
                    let col_max_w =
                        ((avail_w - 24.0) / cols.min(4) as f32).clamp(110.0, 320.0);
                    let head_bg = p.surface.lerp_to_gamma(p.raised, 0.45);
                    let stripe_bg = p.code_bg.lerp_to_gamma(p.surface, 0.55);
                    egui::Frame::new()
                        .fill(p.code_bg)
                        .stroke(Stroke::new(1.0, p.border))
                        .corner_radius(CornerRadius::same(theme::BLOCK_RADIUS))
                        .show(ui, |ui| {
                            let scroll_out = egui::ScrollArea::horizontal()
                                .id_salt(("md-table", k_global))
                                .auto_shrink([true, true])
                                .show(ui, |ui| {
                                    let mut row_bottoms: Vec<(f32, bool)> =
                                        Vec::with_capacity(rows.len());
                                    let grid_r = egui::Grid::new(("md-grid", k_global))
                                        .num_columns(cols)
                                        .spacing(Vec2::ZERO)
                                        .show(ui, |ui| {
                                            for (ri, row) in rows.iter().enumerate() {
                                                let is_head = *header && ri == 0;
                                                let row_fill = if is_head {
                                                    head_bg
                                                } else if ri % 2 == 0 {
                                                    stripe_bg
                                                } else {
                                                    Color32::TRANSPARENT
                                                };
                                                let mut max_bottom = ui.cursor().top();
                                                for ci in 0..cols {
                                                    let cell = row
                                                        .get(ci)
                                                        .map(String::as_str)
                                                        .unwrap_or("");
                                                    let col_align = align
                                                        .get(ci)
                                                        .copied()
                                                        .unwrap_or(TableAlign::Left);
                                                    let cell_layout = match col_align {
                                                        TableAlign::Left => {
                                                            Layout::top_down(Align::LEFT)
                                                        }
                                                        TableAlign::Center => {
                                                            Layout::top_down(Align::Center)
                                                        }
                                                        TableAlign::Right => {
                                                            Layout::top_down(Align::RIGHT)
                                                        }
                                                    };
                                                    let cell_r = egui::Frame::new()
                                                        .fill(row_fill)
                                                        .inner_margin(Margin::symmetric(
                                                            12,
                                                            if is_head { 7 } else { 6 },
                                                        ))
                                                        .show(ui, |ui| {
                                                            ui.set_max_width(col_max_w);
                                                            ui.with_layout(cell_layout, |ui| {
                                                                if is_head {
                                                                    md_text_styled_ext(
                                                                        ui,
                                                                        cell,
                                                                        p,
                                                                        theme::strong_ink(p),
                                                                        theme::FS_SMALL,
                                                                        1.35,
                                                                        true,
                                                                    );
                                                                } else {
                                                                    md_text_sized(
                                                                        ui,
                                                                        cell,
                                                                        p,
                                                                        p.ink,
                                                                        theme::FS_SMALL,
                                                                        1.4,
                                                                    );
                                                                }
                                                            });
                                                        })
                                                        .response
                                                        .rect;
                                                    max_bottom = max_bottom.max(cell_r.bottom());
                                                }
                                                if ri + 1 < rows.len() {
                                                    row_bottoms.push((max_bottom, is_head));
                                                }
                                                ui.end_row();
                                            }
                                        })
                                        .response
                                        .rect;
                                    for (y, is_head) in row_bottoms {
                                        let stroke = if is_head {
                                            Stroke::new(1.0, p.border_strong.gamma_multiply(0.65))
                                        } else {
                                            Stroke::new(1.0, p.border.gamma_multiply(0.55))
                                        };
                                        ui.painter().hline(grid_r.x_range(), y, stroke);
                                    }
                                });
                            scroll_fades_x(ui, &scroll_out, p.code_bg);
                        });
                }
            }
        }
        if let Some(key) = block_key {
            let advanced = ui.cursor().top() - y0;
            let bh = if advanced > 0.0 {
                (advanced - spacing_y).max(0.0)
            } else {
                0.0
            };
            BLOCK_HEIGHTS.with(|c| {
                let mut map = c.borrow_mut();
                if map.len() >= 1024 {
                    map.clear();
                }
                map.insert(key, bh);
            });
        }
        if trailing_space != 0.0 {
            ui.add_space(trailing_space);
        }
    }
}

pub(in crate::app) fn find_highlight_id() -> Id {
    ids::find_highlight()
}

/// Posição do último glifo desenhado por `md_text_sized` durante o streaming, para pintar o cursor
/// via `Painter` sem concatenar caracteres no Markdown (evita invalidar o cache de layout).
pub(in crate::app) fn caret_sink_id() -> Id {
    ids::caret_sink()
}

/// Um parágrafo com marcação no meio do texto. Os links abrem no navegador (só http, https e mailto).
pub(in crate::app) fn md_text(ui: &mut Ui, text: &str, p: &Palette, color: Color32) {
    md_text_sized(
        ui,
        text,
        p,
        color,
        theme::FS_READ,
        theme::CHAT_COMFY.line_height,
    );
}

pub(in crate::app) fn md_text_sized(
    ui: &mut Ui,
    text: &str,
    p: &Palette,
    color: Color32,
    size: f32,
    line_h: f32,
) {
    md_text_styled_ext(ui, text, p, color, size, line_h, false);
}

pub(in crate::app) fn md_text_styled_ext(
    ui: &mut Ui,
    text: &str,
    p: &Palette,
    color: Color32,
    size: f32,
    line_h: f32,
    semibold_base: bool,
) -> egui::Rect {
    // Nunca cachear Arc<Galley> entre quadros: o atlas de fontes pode realocar texturas e invalidar UVs.
    // Cacheamos o LayoutJob (o egui memoiza a Galley) e revalidamos code_rects via Weak<Galley>.
    type Entry = (
        String,
        egui::text::LayoutJob,
        Vec<(std::ops::Range<usize>, String)>,
        std::sync::Weak<egui::Galley>,
        Vec<egui::Rect>,
    );
    type Cache = HashMap<(u64, usize, u32, [u8; 4], u64, u32, u32, u32, u32, bool), Entry>;
    std::thread_local! {
        static CACHE: std::cell::RefCell<Cache> = std::cell::RefCell::new(HashMap::new());
    }
    let avail_w = ui.available_width();
    let key = (
        text_sig(text),
        text.len(),
        avail_w.to_bits(),
        color.to_array(),
        palette_key(p),
        ui.ctx().pixels_per_point().to_bits(),
        ui.ctx().zoom_factor().to_bits(),
        size.to_bits(),
        line_h.to_bits(),
        semibold_base,
    );
    let cached = CACHE.with(|c| {
        c.borrow()
            .get(&key)
            .and_then(|(s, job, links, weak, rects)| {
                (s == text).then(|| (job.clone(), links.clone(), weak.clone(), rects.clone()))
            })
    });
    let (galley, links, code_rects) = match cached {
        Some((job, links, weak, cached_rects)) => {
            let galley = ui.painter().layout_job(job);
            let code_rects = if weak
                .upgrade()
                .is_some_and(|prev| std::sync::Arc::ptr_eq(&prev, &galley))
            {
                cached_rects
            } else {
                let fresh = inline_code_rects(&galley);
                CACHE.with(|c| {
                    if let Some(entry) = c.borrow_mut().get_mut(&key) {
                        entry.3 = std::sync::Arc::downgrade(&galley);
                        entry.4 = fresh.clone();
                    }
                });
                fresh
            };
            (galley, links, code_rects)
        }
        None => {
            let (mut job, links) =
                inline_job_styled_ext(text, p, size, line_h, color, semibold_base);
            job.wrap.max_width = avail_w;
            let galley = ui.painter().layout_job(job.clone());
            let code_rects = inline_code_rects(&galley);
            CACHE.with(|c| {
                let mut map = c.borrow_mut();
                if map.len() >= 256 {
                    // Fica o que ainda tem galley viva (desenhado há pouco); saem as versões
                    // antigas do texto em streaming.
                    map.retain(|_, e| e.3.strong_count() > 0);
                    if map.len() >= 256 {
                        map.clear();
                    }
                }
                map.insert(
                    key,
                    (
                        text.to_string(),
                        job,
                        links.clone(),
                        std::sync::Arc::downgrade(&galley),
                        code_rects.clone(),
                    ),
                );
            });
            (galley, links, code_rects)
        }
    };
    // O fundo do `código` e dos trechos buscados vão por baixo do texto, com cantos arredondados.
    let slot = ui.painter().add(egui::Shape::Noop);
    let resp = ui.add(egui::Label::new(galley.clone()).selectable(true));
    let rect = resp.rect;
    let at = rect.min.to_vec2();
    // Se o streaming pediu a posição do cursor, anota a extremidade do último glifo desta galley.
    if ui.data(|d| d.get_temp::<Option<egui::Rect>>(caret_sink_id()).is_some()) {
        let end_cursor = galley.end();
        let caret_local = galley.pos_from_cursor(end_cursor);
        ui.data_mut(|d| d.insert_temp(caret_sink_id(), Some(caret_local.translate(at))));
    }
    let fill = if p.dark {
        p.surface.lerp_to_gamma(p.raised, 0.48)
    } else {
        p.code_bg
    };
    let pill_stroke = Stroke::new(1.0, p.border.gamma_multiply(0.85));
    let mut shapes: Vec<egui::Shape> = code_rects
        .into_iter()
        .map(|r| {
            egui::Shape::Rect(egui::epaint::RectShape::new(
                r.translate(at),
                CornerRadius::same(theme::RADIUS_XS),
                fill,
                pill_stroke,
                egui::StrokeKind::Inside,
            ))
        })
        .collect();
    if let Some(q) = ui.data(|d| d.get_temp::<String>(find_highlight_id())) {
        let mark = search_mark(p);
        shapes.extend(find_match_rects(&galley, &q).into_iter().map(|r| {
            egui::Shape::rect_filled(r.translate(at), CornerRadius::same(theme::RADIUS_XS), mark)
        }));
    }
    ui.painter().set(slot, egui::Shape::Vec(shapes));
    if links.is_empty() {
        return rect;
    }
    let Some(pos) = resp.hover_pos() else {
        return rect;
    };
    let local = pos - at;
    if !galley.rect.expand(4.0).contains(local) {
        return rect;
    }
    let ci = galley.cursor_from_pos(local.to_vec2()).index.0;
    if let Some((range, url)) = links
        .iter()
        .find(|(r, _)| r.contains(&ci) || (ci == r.end && ci > r.start))
    {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        let clicked = resp.clicked();
        let mono_sz = if size < theme::FS_READ {
            theme::MONO_SMALL
        } else {
            theme::MONO
        };
        let a = galley.pos_from_cursor(egui::text::CCursor::new(range.start));
        let b = galley.pos_from_cursor(egui::text::CCursor::new(range.end));
        // Caminho de arquivo no `código`: abre no painel do projeto (quem desenha a conversa atende).
        if let Some(file) = url.strip_prefix(FILE_LINK) {
            if (a.center().y - b.center().y).abs() < 1.0 {
                let y = at.y + a.center().y + mono_sz * 0.56;
                ui.painter().hline(
                    at.x + a.left()..=at.x + b.left(),
                    y,
                    Stroke::new(1.0, p.info),
                );
            }
            resp.on_hover_text(format!("Abrir {file} no painel"));
            if clicked {
                ui.data_mut(|d| d.insert_temp(file_request_id(), file.to_string()));
            }
            return rect;
        }
        if (a.center().y - b.center().y).abs() < 1.0 {
            let y = at.y + a.bottom() - 1.5;
            ui.painter().hline(
                at.x + a.left()..=at.x + b.left(),
                y,
                Stroke::new(1.2, p.info),
            );
        }
        resp.on_hover_text(url);
        if clicked {
            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
        }
    }
    rect
}

/// Estilo de um trecho do texto: negrito, itálico, tachado, código inline e, nos links, o endereço.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct Span {
    pub(in crate::app) text: String,
    pub(in crate::app) bold: bool,
    pub(in crate::app) italic: bool,
    pub(in crate::app) strike: bool,
    pub(in crate::app) code: bool,
    pub(in crate::app) link: Option<String>,
}

/// Endereço que pode virar link: só http, https e mailto, sem espaços.
pub(in crate::app) fn safe_url(u: &str) -> Option<String> {
    let ok = ["http://", "https://", "mailto:"]
        .iter()
        .any(|s| u.starts_with(s))
        && !u.contains(char::is_whitespace);
    ok.then(|| u.to_string())
}

#[derive(Clone)]
struct InlineState {
    bold: bool,
    italic: bool,
    strike: bool,
    link: Option<String>,
}

/// Verifica se existe delimitador duplo (`**`, `__`, `~~`) de fechamento à frente fora de crases.
fn has_double_closer(after: &str, delim: &str, word_bound: bool) -> bool {
    let bytes = after.as_bytes();
    let d0 = delim.as_bytes()[0];
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 1 + after[i + 1..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if bytes[i] == b'`' {
            let mut n = 0;
            while i + n < bytes.len() && bytes[i + n] == b'`' {
                n += 1;
            }
            i += n;
            if let Some(close) = find_backtick_close(&after[i..], n) {
                i += close + n;
            }
            continue;
        }
        if after[i..].starts_with(delim) {
            let prev_ws = after[..i]
                .chars()
                .next_back()
                .is_none_or(char::is_whitespace);
            let next_alnum = after[i + delim.len()..]
                .chars()
                .next()
                .is_some_and(char::is_alphanumeric);
            if !prev_ws && (!word_bound || !next_alnum) {
                return true;
            }
            i += delim.len();
            continue;
        }
        if bytes[i] == d0 {
            i += 1;
            continue;
        }
        i += after[i..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

/// Verifica se existe delimitador simples (`*` ou `_`) de fechamento à frente fora de crases e duplos.
fn has_single_closer(after: &str, ch: char, word_bound: bool) -> bool {
    let bytes = after.as_bytes();
    let bch = ch as u8;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 1 + after[i + 1..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if bytes[i] == b'`' {
            let mut n = 0;
            while i + n < bytes.len() && bytes[i + n] == b'`' {
                n += 1;
            }
            i += n;
            if let Some(close) = find_backtick_close(&after[i..], n) {
                i += close + n;
            }
            continue;
        }
        if bytes[i] == bch {
            let mut run = 0;
            while i + run < bytes.len() && bytes[i + run] == bch {
                run += 1;
            }
            // Um par `**` puro abre/fecha negrito; já `***` fecha negrito + itálico (run == 1 ou 3).
            if run == 1 || run == 3 {
                let prev_ws = after[..i]
                    .chars()
                    .next_back()
                    .is_none_or(char::is_whitespace);
                let next_alnum = after[i + run..]
                    .chars()
                    .next()
                    .is_some_and(char::is_alphanumeric);
                if !prev_ws && (!word_bound || !next_alnum) {
                    return true;
                }
            }
            i += run;
            continue;
        }
        i += after[i..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

/// Localiza a próxima sequência exata de `n` crases em `s` (não precedida nem seguida de crase).
fn find_backtick_close(s: &str, n: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let start = i;
            while i < bytes.len() && bytes[i] == b'`' {
                i += 1;
            }
            if i - start == n {
                return Some(start);
            }
        } else {
            i += 1;
        }
    }
    None
}

/// Faz o parse de `[rótulo](url)` (ou `![alt](url)`) aceitando crases no rótulo e parênteses balanceados na URL.
/// Retorna `(rótulo, url, bytes_consumidos)`.
fn parse_md_link(rest: &str) -> Option<(&str, &str, usize)> {
    let bytes = rest.as_bytes();
    if bytes.first() != Some(&b'[') {
        return None;
    }
    // Encontra o `]` correspondente respeitando escapes, crases e colchetes aninhados.
    let mut i = 1usize;
    let mut bracket_depth = 0usize;
    let mut close_bracket = None;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 1 + rest[i + 1..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if bytes[i] == b'`' {
            let mut n = 0;
            while i + n < bytes.len() && bytes[i + n] == b'`' {
                n += 1;
            }
            i += n;
            if let Some(c) = find_backtick_close(&rest[i..], n) {
                i += c + n;
            }
            continue;
        }
        if bytes[i] == b'[' {
            bracket_depth += 1;
        } else if bytes[i] == b']' {
            if bracket_depth == 0 {
                close_bracket = Some(i);
                break;
            }
            bracket_depth -= 1;
        }
        i += 1;
    }
    let mid = close_bracket?;
    if rest.get(mid..mid + 2) != Some("](") {
        return None;
    }
    // Encontra o `)` de fecho da URL balanceando parênteses internos (ex.: Wikipedia).
    let url_start = mid + 2;
    let mut j = url_start;
    let mut paren_depth = 0usize;
    let mut close_paren = None;
    while j < bytes.len() {
        let b = bytes[j];
        if b == b'\\' && j + 1 < bytes.len() {
            j += 1 + rest[j + 1..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if b == b'(' {
            paren_depth += 1;
        } else if b == b')' {
            if paren_depth == 0 {
                close_paren = Some(j);
                break;
            }
            paren_depth -= 1;
        } else if b.is_ascii_whitespace() {
            break;
        }
        j += 1;
    }
    let end = close_paren?;
    let label = &rest[1..mid];
    let url = &rest[url_start..end];
    if url.is_empty() {
        return None;
    }
    Some((label, url, end + 1))
}

fn decode_html_inline(rest: &str) -> Option<(&'static str, usize)> {
    if let Some(len) = [4usize, 5, 6].into_iter().find(|&l| {
        rest.get(..l).is_some_and(|s| {
            s.eq_ignore_ascii_case("<br>")
                || s.eq_ignore_ascii_case("<br/>")
                || s.eq_ignore_ascii_case("<br />")
        })
    }) {
        return Some(("\n", len));
    }
    for (ent, rep) in [
        ("&amp;", "&"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&nbsp;", " "),
    ] {
        if rest.starts_with(ent) {
            return Some((rep, ent.len()));
        }
    }
    None
}

fn parse_inline_into(seg: &str, mut state: InlineState, depth: u8, out: &mut Vec<Span>) {
    let mut buf = String::new();
    let flush = |out: &mut Vec<Span>, buf: &mut String, st: &InlineState| {
        if !buf.is_empty() {
            out.push(Span {
                text: std::mem::take(buf),
                bold: st.bold,
                italic: st.italic,
                strike: st.strike,
                code: false,
                link: st.link.clone(),
            });
        }
    };
    // Máscaras de lookahead negativo: quando um delimitador varre até o fim de `seg` sem encontrar
    // fechamento, nenhuma ocorrência posterior na mesma string encontrará fechamento (evita O(N²)).
    const NO_DBL_STAR: u8 = 1 << 0;
    const NO_DBL_UNDER: u8 = 1 << 1;
    const NO_DBL_TILDE: u8 = 1 << 2;
    const NO_SGL_STAR: u8 = 1 << 3;
    const NO_SGL_UNDER: u8 = 1 << 4;
    let mut no_closer: u8 = 0;
    let mut no_backtick_mask: u32 = 0;
    let bytes = seg.as_bytes();
    let mut i = 0usize;
    while i < seg.len() {
        let rest = &seg[i..];
        let b0 = bytes[i];
        // Escape com barra invertida antes de pontuação ASCII de Markdown.
        if b0 == b'\\'
            && let Some(&next_b) = bytes.get(i + 1)
            && matches!(
                next_b,
                b'*' | b'_' | b'`' | b'~' | b'[' | b']' | b'(' | b')' | b'\\' | b'|' | b'!' | b'<' | b'>'
            )
        {
            buf.push(next_b as char);
            i += 2;
            continue;
        }
        // Código inline com 1 ou mais crases (`foo`, ``a ` b``).
        if b0 == b'`' {
            let mut n = 0usize;
            while i + n < bytes.len() && bytes[i + n] == b'`' {
                n += 1;
            }
            let after = &seg[i + n..];
            let bt_bit = (n > 0 && n <= 32).then(|| 1u32 << (n - 1));
            let known_missing = bt_bit.is_some_and(|bit| (no_backtick_mask & bit) != 0);
            if !known_missing
                && let Some(close) = find_backtick_close(after, n)
            {
                flush(out, &mut buf, &state);
                let mut raw = &after[..close];
                if raw.len() >= 2
                    && raw.starts_with(' ')
                    && raw.ends_with(' ')
                    && raw.bytes().any(|b| b != b' ')
                {
                    raw = &raw[1..raw.len() - 1];
                }
                if !raw.is_empty() {
                    out.push(Span {
                        text: raw.to_string(),
                        bold: state.bold,
                        italic: state.italic,
                        strike: state.strike,
                        code: true,
                        link: state.link.clone(),
                    });
                }
                i += n + close + n;
                continue;
            }
            if let Some(bit) = bt_bit {
                no_backtick_mask |= bit;
            }
            for _ in 0..n {
                buf.push('`');
            }
            i += n;
            continue;
        }
        // HTML leve: `<br>`, `&amp;`, `&lt;`, `&gt;`, `&quot;`.
        if (b0 == b'<' || b0 == b'&')
            && let Some((rep, len)) = decode_html_inline(rest)
        {
            buf.push_str(rep);
            i += len;
            continue;
        }
        // Negrito `**`
        if let Some(after) = rest.strip_prefix("**") {
            let prev_ws = seg[..i]
                .chars()
                .next_back()
                .is_none_or(char::is_whitespace);
            let opens = if !state.bold
                && (no_closer & NO_DBL_STAR) == 0
                && after.starts_with(|c: char| !c.is_whitespace())
            {
                if has_double_closer(after, "**", false) {
                    true
                } else {
                    no_closer |= NO_DBL_STAR;
                    false
                }
            } else {
                false
            };
            let closes = state.bold && !prev_ws;
            if closes || opens {
                flush(out, &mut buf, &state);
                state.bold = !state.bold;
                i += 2;
                continue;
            }
            buf.push_str("**");
            i += 2;
            continue;
        }
        // Negrito `__` (com proteção de palavra para não quebrar `__init__`).
        if let Some(after) = rest.strip_prefix("__") {
            let prev_ch = seg[..i].chars().next_back();
            let next_ch = after.chars().next();
            let opens = if !state.bold
                && (no_closer & NO_DBL_UNDER) == 0
                && !prev_ch.is_some_and(char::is_alphanumeric)
                && next_ch.is_some_and(|c| !c.is_whitespace() && c != '_')
            {
                if has_double_closer(after, "__", true) {
                    true
                } else {
                    no_closer |= NO_DBL_UNDER;
                    false
                }
            } else {
                false
            };
            let closes = state.bold
                && !prev_ch.is_none_or(char::is_whitespace)
                && !next_ch.is_some_and(char::is_alphanumeric);
            if closes || opens {
                flush(out, &mut buf, &state);
                state.bold = !state.bold;
                i += 2;
                continue;
            }
            buf.push_str("__");
            i += 2;
            continue;
        }
        // Tachado `~~`
        if let Some(after) = rest.strip_prefix("~~") {
            let prev_ws = seg[..i]
                .chars()
                .next_back()
                .is_none_or(char::is_whitespace);
            let opens = if !state.strike
                && (no_closer & NO_DBL_TILDE) == 0
                && after.starts_with(|c: char| !c.is_whitespace() && c != '~')
            {
                if has_double_closer(after, "~~", false) {
                    true
                } else {
                    no_closer |= NO_DBL_TILDE;
                    false
                }
            } else {
                false
            };
            let closes = state.strike && !prev_ws;
            if closes || opens {
                flush(out, &mut buf, &state);
                state.strike = !state.strike;
                i += 2;
                continue;
            }
            buf.push_str("~~");
            i += 2;
            continue;
        }
        // Itálico `*`
        if let Some(after) = rest.strip_prefix('*') {
            let prev_ws = seg[..i]
                .chars()
                .next_back()
                .is_none_or(char::is_whitespace);
            let opens = if !state.italic
                && (no_closer & NO_SGL_STAR) == 0
                && after.starts_with(|c: char| !c.is_whitespace() && c != '*')
            {
                if has_single_closer(after, '*', false) {
                    true
                } else {
                    no_closer |= NO_SGL_STAR;
                    false
                }
            } else {
                false
            };
            let closes = state.italic && !prev_ws;
            if closes || opens {
                flush(out, &mut buf, &state);
                state.italic = !state.italic;
                i += 1;
                continue;
            }
        }
        // Itálico `_` (protege identificadores `snake_case`).
        if let Some(after) = rest.strip_prefix('_') {
            let prev_ch = seg[..i].chars().next_back();
            let next_ch = after.chars().next();
            let opens = if !state.italic
                && (no_closer & NO_SGL_UNDER) == 0
                && !prev_ch.is_some_and(char::is_alphanumeric)
                && next_ch.is_some_and(|c| !c.is_whitespace() && c != '_')
            {
                if has_single_closer(after, '_', true) {
                    true
                } else {
                    no_closer |= NO_SGL_UNDER;
                    false
                }
            } else {
                false
            };
            let closes = state.italic
                && !prev_ch.is_none_or(char::is_whitespace)
                && !next_ch.is_some_and(char::is_alphanumeric);
            if closes || opens {
                flush(out, &mut buf, &state);
                state.italic = !state.italic;
                i += 1;
                continue;
            }
        }
        // Imagem `![alt](url)` ou Link `[rótulo](url)` com sub-parse do rótulo.
        if depth == 0 && state.link.is_none() && (b0 == b'[' || rest.starts_with("![")) {
            let is_img = b0 == b'!';
            let link_slice = if is_img { &rest[1..] } else { rest };
            if let Some((label, raw_url, consumed)) = parse_md_link(link_slice)
                && let Some(url) = safe_url(raw_url).or_else(|| file_link_url(raw_url))
                && (!label.is_empty() || is_img)
            {
                flush(out, &mut buf, &state);
                let inner_label = if label.is_empty() { "imagem" } else { label };
                let child = InlineState {
                    link: Some(url),
                    ..state.clone()
                };
                parse_inline_into(inner_label, child, depth + 1, out);
                i += consumed + usize::from(is_img);
                continue;
            }
        }
        // Autolink `https://...` / `http://...` com preservação de parênteses balanceados.
        if state.link.is_none()
            && (rest.starts_with("https://") || rest.starts_with("http://"))
            && (i == 0 || seg[..i].ends_with(|c: char| c.is_whitespace() || c == '('))
        {
            let len = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let mut url = rest[..len].trim_end_matches(['.', ',', ';', ':', '!', '?']);
            while url.ends_with(')') {
                let opens = url.bytes().filter(|&b| b == b'(').count();
                let closes = url.bytes().filter(|&b| b == b')').count();
                if closes > opens {
                    url = &url[..url.len() - 1];
                    url = url.trim_end_matches(['.', ',', ';', ':', '!', '?']);
                } else {
                    break;
                }
            }
            if let Some(u) = safe_url(url) {
                flush(out, &mut buf, &state);
                out.push(Span {
                    text: url.to_string(),
                    bold: state.bold,
                    italic: state.italic,
                    strike: state.strike,
                    code: false,
                    link: Some(u),
                });
                i += url.len();
                continue;
            }
        }
        let ch = rest.chars().next().unwrap_or(' ');
        buf.push(ch);
        i += ch.len_utf8();
    }
    flush(out, &mut buf, &state);
}

/// Lê `código`, **negrito**, __negrito__, *itálico*, _itálico_, ~~tachado~~, [texto](url),
/// escapes e endereços soltos (https://…) numa única passagem.
pub(in crate::app) fn inline_spans(seg: &str) -> Vec<Span> {
    let mut out = Vec::new();
    parse_inline_into(
        seg,
        InlineState {
            bold: false,
            italic: false,
            strike: false,
            link: None,
        },
        0,
        &mut out,
    );
    out
}

/// Monta o texto com `código` em fonte fixa (o fundo vem de `inline_code_rects`), **negrito**,
/// *itálico*, ~~tachado~~ e links. Devolve também onde está cada link, em índices de letra.
#[cfg(test)]
pub(in crate::app) fn inline_job(
    text: &str,
    p: &Palette,
    size: f32,
    color: Color32,
) -> (egui::text::LayoutJob, Vec<(std::ops::Range<usize>, String)>) {
    inline_job_styled_ext(text, p, size, theme::CHAT_COMFY.line_height, color, false)
}

pub(in crate::app) fn inline_job_styled_ext(
    text: &str,
    p: &Palette,
    size: f32,
    line_h: f32,
    color: Color32,
    semibold_base: bool,
) -> (egui::text::LayoutJob, Vec<(std::ops::Range<usize>, String)>) {
    use egui::text::{LayoutJob, TextFormat};
    let mut job = LayoutJob::default();
    let mut links = Vec::new();
    let mut chars = 0usize;
    let base_font = if semibold_base {
        theme::semibold(size)
    } else {
        FontId::proportional(size)
    };
    let normal = TextFormat {
        font_id: base_font,
        color,
        line_height: Some(size * line_h),
        ..Default::default()
    };
    let strong = if color == p.ink {
        theme::strong_ink(p)
    } else {
        color
    };
    let bold_font = if size <= theme::FS_SMALL {
        theme::medium(size)
    } else {
        theme::semibold(size)
    };
    let mono_sz = if size < theme::FS_READ {
        theme::MONO_SMALL
    } else {
        theme::MONO
    };
    let code_base = TextFormat {
        font_id: FontId::monospace(mono_sz),
        color: theme::strong_ink(p),
        line_height: Some(size * line_h),
        valign: Align::Center,
        ..Default::default()
    };
    let spans = inline_spans(text);
    let mut prev_code = false;
    let mut prev_last_char: Option<char> = None;
    for sp in spans {
        let first_char = sp.text.chars().next();
        let pad = if sp.code {
            match prev_last_char {
                None => CODE_PAD_X,
                Some(c) if c.is_whitespace() => CODE_PAD_X * 0.5,
                Some('(' | '[' | '{' | '"' | '\'') => CODE_PAD_X + 0.5,
                Some(_) => CODE_PAD_X + 1.0,
            }
        } else if prev_code {
            match first_char {
                None => 0.0,
                Some(c) if c.is_whitespace() => CODE_PAD_X * 0.5,
                Some(')' | ']' | '}' | ',' | '.' | ':' | ';' | '!' | '?') => CODE_PAD_X + 0.5,
                Some(_) => CODE_PAD_X + 1.0,
            }
        } else {
            0.0
        };
        let n = sp.text.chars().count();
        if sp.code {
            let mut f = code_base.clone();
            if sp.strike {
                f.strikethrough = Stroke::new(1.0, f.color.gamma_multiply(0.75));
            }
            if let Some(url) = sp.link {
                f.color = p.info;
                f.underline = Stroke::new(1.0, p.info.gamma_multiply(0.45));
                links.push((chars..chars + n, url));
            } else if let Some(path) = file_ref(&sp.text) {
                f.underline = Stroke::new(1.0, p.info.gamma_multiply(0.35));
                links.push((chars..chars + n, format!("{FILE_LINK}{path}")));
            }
            job.append(&sp.text, pad, f);
        } else {
            let mut f = normal.clone();
            if sp.bold {
                f.font_id = bold_font.clone();
                f.color = strong;
            }
            f.italics = sp.italic;
            if sp.strike {
                f.strikethrough = Stroke::new(1.0, f.color.gamma_multiply(0.75));
            }
            if let Some(url) = sp.link {
                f.color = p.info;
                f.underline = Stroke::new(1.0, p.info.gamma_multiply(0.45));
                links.push((chars..chars + n, url));
            }
            job.append(&sp.text, pad, f);
        }
        prev_code = sp.code;
        prev_last_char = sp.text.chars().next_back();
        chars += n;
    }
    (job, links)
}

/// Folga horizontal do fundo do código no meio do texto.
pub(in crate::app) const CODE_PAD_X: f32 = 3.0;

/// Retângulos (relativos à galley) do fundo de cada trecho de código, linha a linha.
pub(in crate::app) fn inline_code_rects(galley: &egui::Galley) -> Vec<egui::Rect> {
    // Trechos mono do texto, em índices de letra (a galley numera as letras, não os bytes).
    let sections = &galley.job.sections;
    let is_mono =
        |s: &egui::text::LayoutSection| s.format.font_id.family == egui::FontFamily::Monospace;
    if !sections.iter().any(is_mono) {
        return Vec::new();
    }
    // Uma passada só: os trechos vêm em ordem, então a contagem de letras anda junto com eles.
    let text = &galley.job.text;
    let mut mono: Vec<std::ops::Range<usize>> = Vec::new();
    let (mut byte, mut chars) = (0, 0);
    for s in sections.iter() {
        let (a, b) = (s.byte_range.start.0, s.byte_range.end.0);
        chars += text[byte..a].chars().count();
        let len = text[a..b].chars().count();
        if is_mono(s) {
            mono.push(chars..chars + len);
        }
        chars += len;
        byte = b;
    }
    galley_span_rects(galley, &mono, Vec2::new(CODE_PAD_X, 1.5))
}

pub(in crate::app) fn find_match_rects(galley: &egui::Galley, q: &str) -> Vec<egui::Rect> {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let text = &galley.job.text;
    let lower = text.to_lowercase();
    let mut spans = Vec::new();
    if lower.len() == text.len() {
        let (mut from, mut chars, mut last_b) = (0, 0, 0);
        while let Some(rel) = lower[from..].find(&q) {
            let start_b = from + rel;
            let end_b = start_b + q.len();
            if text.is_char_boundary(start_b) && text.is_char_boundary(end_b) {
                chars += text[last_b..start_b].chars().count();
                let len = text[start_b..end_b].chars().count();
                spans.push(chars..chars + len);
                chars += len;
                last_b = end_b;
            }
            from = end_b;
        }
    } else {
        // Fallback seguro para Unicode onde `.to_lowercase()` altera o tamanho em bytes (ex.: `İ`, `ẞ`).
        let mut lower_buf = String::with_capacity(lower.len());
        let mut byte_to_char: Vec<(usize, usize)> = Vec::new();
        for (ci, ch) in text.chars().enumerate() {
            byte_to_char.push((lower_buf.len(), ci));
            for lc in ch.to_lowercase() {
                lower_buf.push(lc);
            }
        }
        let total_chars = byte_to_char.len();
        byte_to_char.push((lower_buf.len(), total_chars));
        let mut from = 0usize;
        while let Some(rel) = lower_buf[from..].find(&q) {
            let start_b = from + rel;
            let end_b = start_b + q.len();
            let s_idx = byte_to_char.partition_point(|&(b, _)| b < start_b);
            let e_idx = byte_to_char.partition_point(|&(b, _)| b < end_b);
            if let (Some(&(_, sc)), Some(&(_, ec))) =
                (byte_to_char.get(s_idx), byte_to_char.get(e_idx))
                && ec > sc
            {
                spans.push(sc..ec);
            }
            from = end_b;
        }
    }
    if spans.is_empty() {
        return Vec::new();
    }
    galley_span_rects(galley, &spans, Vec2::new(1.5, 1.0))
}

pub(in crate::app) fn galley_span_rects(
    galley: &egui::Galley,
    spans: &[std::ops::Range<usize>],
    pad: Vec2,
) -> Vec<egui::Rect> {
    let mut out = Vec::new();
    let mut ci = 0;
    let mut at = 0;
    for placed in &galley.rows {
        let mut run: Option<egui::Rect> = None;
        for g in &placed.row.glyphs {
            while at < spans.len() && spans[at].end <= ci {
                at += 1;
            }
            let hit = spans.get(at).is_some_and(|r| r.contains(&ci));
            ci += 1;
            if hit {
                let top = g.pos.y - g.font_ascent;
                let r = egui::Rect::from_min_max(
                    egui::pos2(g.pos.x, top),
                    egui::pos2(g.pos.x + g.advance_width, top + g.font_height),
                )
                .translate(placed.pos.to_vec2());
                run = Some(run.map_or(r, |a| a.union(r)));
            } else if let Some(r) = run.take() {
                out.push(r.expand2(pad));
            }
        }
        if let Some(r) = run {
            out.push(r.expand2(pad));
        }
        ci += usize::from(placed.ends_with_newline);
    }
    out
}

pub(in crate::app) fn tool_summary(input: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(input) {
        Ok(v) => agent::tool_input_summary(&v),
        Err(_) => input.lines().next().unwrap_or("").to_string(),
    }
}

/// `elide_middle` na largura dada, medindo o texto de verdade (busca binária no número de letras).
pub(in crate::app) fn fit_middle(
    painter: &egui::Painter,
    s: &str,
    font: &FontId,
    max_w: f32,
) -> String {
    let fits = |t: &str| {
        painter
            .layout_no_wrap(t.to_owned(), font.clone(), Color32::PLACEHOLDER)
            .size()
            .x
            <= max_w
    };
    if fits(s) {
        return s.to_string();
    }
    let (mut lo, mut hi) = (5, s.chars().count());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(&elide_middle(s, mid)) {
            lo = mid
        } else {
            hi = mid - 1
        }
    }
    elide_middle(s, lo)
}
