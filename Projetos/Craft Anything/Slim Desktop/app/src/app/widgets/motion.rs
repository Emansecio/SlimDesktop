use crate::app::*;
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

/// Ritmo mínimo da resposta chegando (letras por segundo) e quanto do atraso some por segundo.
pub(in crate::app) const REVEAL_MIN_CPS: f32 = 180.0;
pub(in crate::app) const REVEAL_CATCH_UP: f32 = 36.0;
/// Piso de opacidade durante a revelação de streaming: evita texto invisível no primeiro quadro.
pub(in crate::app) const STREAM_FADE_FLOOR: f32 = 0.45;

pub(in crate::app) fn stream_fade_opacity(progress: f32) -> f32 {
    STREAM_FADE_FLOOR + (1.0 - STREAM_FADE_FLOOR) * progress.clamp(0.0, 1.0)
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

/// Curva suave entrada e saída (0→1).
#[inline]
pub(in crate::app) fn ease_in_out(t: f32) -> f32 {
    egui::emath::easing::cubic_in_out(t.clamp(0.0, 1.0))
}

/// Progresso 0→1 com desaceleração (cubic-out) de uma animação que começou em `since`
/// (tempo do egui). Enquanto não termina, pede o próximo quadro.
pub(in crate::app) fn anim_progress(ctx: &egui::Context, since: f64, dur: f64) -> f32 {
    if dur <= 0.0
        || ctx
            .data(|d| d.get_temp::<bool>(reduce_motion_id()))
            .unwrap_or(false)
    {
        return 1.0;
    }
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
    set_temp(ui.ctx(), measured, size.y);
    let shown = ease_to(ui.ctx(), id, size.y, theme::MOTION_MOVE);
    ui.allocate_exact_size(Vec2::new(size.x, shown), Sense::hover());
}

/// Indica se `eased_height` com este `id` já assentou (evita gravar alturas intermediárias em cache).
pub(in crate::app) fn eased_height_settled(ctx: &egui::Context, id: Id) -> bool {
    if motion(ctx, 1.0) <= 0.0 {
        return true;
    }
    let Some((_, to, since)) = ctx.data(|d| d.get_temp::<(f32, f32, f64)>(id)) else {
        return true;
    };
    let x = ((ctx.input(|i| i.time) - since) as f32) / theme::MOTION_MOVE;
    let measured = ctx.data(|d| d.get_temp::<f32>(id.with("medida")));
    x >= 1.0 && measured.is_none_or(|m| (m - to).abs() <= 0.25)
}

/// Esquece a altura de `eased_height`: a próxima vez começa na altura do conteúdo.
pub(in crate::app) fn eased_height_forget(ctx: &egui::Context, id: Id) {
    ctx.data_mut(|d| {
        d.remove::<f32>(id.with("medida"));
        d.remove::<(f32, f32, f64)>(id);
    });
}

/// Abre e recolhe um bloco com recorte suave em altura (`cubic-out`) sem executar o layout interno
/// quando está totalmente recolhido. Com "Reduzir animações", alterna imediatamente.
pub(in crate::app) fn eased_collapse(ui: &mut Ui, id: Id, open: bool, add: impl FnOnce(&mut Ui)) {
    let measured = id.with("medida");
    let last_h = ui.data(|d| d.get_temp::<f32>(measured)).unwrap_or(0.0);
    let anim_dur = motion(ui.ctx(), theme::MOTION_MOVE);
    let shown = if !open && last_h <= 0.5 {
        0.0
    } else {
        ease_to(
            ui.ctx(),
            id,
            if open { last_h } else { 0.0 },
            theme::MOTION_MOVE,
        )
    };
    if !open && shown <= 0.5 {
        return;
    }
    let top = ui.cursor().min;
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(egui::Rect::from_min_size(top, ui.available_size()))
            .layout(*ui.layout()),
    );
    let opening_first = open && last_h <= 0.0;
    if anim_dur > 0.0 {
        let clip_h = if opening_first { 0.0 } else { shown };
        child.shrink_clip_rect(egui::Rect::from_min_size(
            top,
            Vec2::new(f32::INFINITY, clip_h),
        ));
        let vis_ratio = if opening_first {
            0.0
        } else if last_h > 0.5 {
            (shown / last_h).clamp(0.0, 1.0)
        } else {
            1.0
        };
        if vis_ratio < 0.999 {
            child.multiply_opacity(vis_ratio.sqrt());
        }
    }
    add(&mut child);
    let size = child.min_rect().size();
    if (size.y - last_h).abs() > 0.25 {
        set_temp(ui.ctx(), measured, size.y);
    }
    let final_shown = if open {
        if opening_first && anim_dur > 0.0 {
            let _ = ease_to(ui.ctx(), id, 0.0, 0.0);
            ease_to(ui.ctx(), id, size.y, theme::MOTION_MOVE)
        } else if (size.y - last_h).abs() > 0.25 {
            ease_to(ui.ctx(), id, size.y, theme::MOTION_MOVE)
        } else {
            shown
        }
    } else {
        shown
    };
    if final_shown > 0.0 {
        ui.allocate_exact_size(Vec2::new(size.x, final_shown), Sense::hover());
    }
}

/// Informa se um bloco controlado por `eased_collapse` ainda está em transição visível.
pub(in crate::app) fn is_collapse_active(ctx: &egui::Context, id: Id) -> bool {
    if motion(ctx, 1.0) <= 0.0 {
        return false;
    }
    let last_h = ctx
        .data(|d| d.get_temp::<f32>(id.with("medida")))
        .unwrap_or(0.0);
    if last_h <= 0.5 {
        return false;
    }
    ctx.data(|d| d.get_temp::<(f32, f32, f64)>(id))
        .is_some_and(|(from, to, since)| {
            let dur = theme::MOTION_MOVE;
            let x = (((ctx.input(|i| i.time) - since) as f32) / dur).clamp(0.0, 1.0);
            let cur = from + (to - from) * egui::emath::easing::cubic_out(x);
            cur > 0.5
        })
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
        set_temp(ctx, id, (target, target, now));
        return target;
    };
    let x = if dur <= 0.0 {
        1.0
    } else {
        (((now - since) as f32) / dur).clamp(0.0, 1.0)
    };
    let current = from + (to - from) * egui::emath::easing::cubic_out(x);
    if (to - target).abs() > 0.01 {
        set_temp(ctx, id, (current, target, now));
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

/// Tempo (s) das respostas ao mouse: fundo, cor do ícone, giro das setas.
pub(in crate::app) const HOVER_ANIM_S: f32 = theme::MOTION_FAST;

/// 0→1 suave para um estado liga/desliga (mouse em cima, escolhido, aberto) em vez de piscar.
pub(in crate::app) fn anim(ui: &Ui, id: Id, on: bool) -> f32 {
    ui.ctx().animate_bool_with_time(id, on, HOVER_ANIM_S)
}

/// O cursor fica aceso enquanto o texto corre e por mais este tempo (s); depois pisca devagar.
pub(in crate::app) const CARET_HOLD_S: f64 = 0.6;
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

/// Monta o `LayoutJob` do brilho correndo pelas letras agrupando trechos consecutivos no mesmo
/// nível de brilho (8 degraus) para reduzir seções e clones de fonte por quadro.
pub(in crate::app) fn shimmer_job(
    text: &str,
    size: f32,
    p: &Palette,
    t: f32,
    alpha: f32,
) -> egui::text::LayoutJob {
    const LEVELS: f32 = 7.0;
    let n = text.chars().count() as f32;
    let x = (t * 8.0) % (n + 10.0) - 5.0;
    let font = FontId::proportional(size);
    let mut job = egui::text::LayoutJob::default();
    let alpha = alpha.clamp(0.0, 1.0);
    let mut run_start: Option<usize> = None;
    let mut run_bucket: u8 = 0;
    let mut push_run = |slice: &str, bucket: u8| {
        let q = f32::from(bucket) / LEVELS;
        let color = p.text3.lerp_to_gamma(p.ink, 0.8 * q).gamma_multiply(alpha);
        job.append(slice, 0.0, egui::TextFormat::simple(font.clone(), color));
    };
    for (i, (byte_idx, _)) in text.char_indices().enumerate() {
        let d = i as f32 - x;
        let bucket = ((-d * d / 5.0).exp() * LEVELS).round() as u8;
        match run_start {
            None => {
                run_start = Some(byte_idx);
                run_bucket = bucket;
            }
            Some(start) if bucket != run_bucket => {
                push_run(&text[start..byte_idx], run_bucket);
                run_start = Some(byte_idx);
                run_bucket = bucket;
            }
            Some(_) => {}
        }
    }
    if let Some(start) = run_start {
        push_run(&text[start..], run_bucket);
    }
    job
}

/// "Pensando…" com um brilho que corre pelas letras e opacidade controlável. Com animações
/// reduzidas, texto parado.
pub(in crate::app) fn shimmer_alpha(
    ui: &mut Ui,
    text: &str,
    size: f32,
    p: &Palette,
    reduced: bool,
    alpha: f32,
) {
    if reduced {
        ui.label(
            RichText::new(text)
                .size(size)
                .color(p.text3.gamma_multiply(alpha.clamp(0.0, 1.0))),
        );
        return;
    }
    let t = ui.input(|i| i.time) as f32;
    let job = shimmer_job(text, size, p, t, alpha);
    ui.label(job);
    ui.ctx().request_repaint_after(anim_tick(ui.ctx()));
}

/// "Pensando…" com um brilho que corre pelas letras. Com animações reduzidas, texto parado.
pub(in crate::app) fn shimmer(ui: &mut Ui, text: &str, size: f32, p: &Palette, reduced: bool) {
    shimmer_alpha(ui, text, size, p, reduced, 1.0);
}

/// Opacidade suave (0.30 -> 1.0 em `MOTION_FAST`) sempre que o texto da fase viva muda.
pub(in crate::app) fn phase_fade_alpha(
    ctx: &egui::Context,
    id: Id,
    phase: &str,
    reduced: bool,
) -> f32 {
    if reduced {
        return 1.0;
    }
    let now = ctx.input(|i| i.time);
    let prev = ctx.data(|d| d.get_temp::<(String, f64)>(id));
    let changed_at = match prev {
        Some((ref last, since)) if last == phase => since,
        _ => {
            set_temp(ctx, id, (phase.to_owned(), now));
            now
        }
    };
    let x = (((now - changed_at) as f32) / theme::MOTION_FAST).clamp(0.0, 1.0);
    if x < 1.0 {
        ctx.request_repaint_after(anim_tick(ctx));
    }
    0.30 + 0.70 * egui::emath::easing::cubic_out(x)
}

/// Ponto central em `p.accent` com anel em pulso suave para cabeçalhos ativos.
pub(in crate::app) fn paint_live_pulse(
    painter: &egui::Painter,
    ctx: &egui::Context,
    center: egui::Pos2,
    p: &Palette,
    reduced: bool,
) {
    painter.circle_filled(center, 2.5, p.accent.gamma_multiply(0.95));
    if reduced {
        painter.circle_stroke(center, 4.5, Stroke::new(1.0, p.accent.gamma_multiply(0.28)));
        return;
    }
    const CYCLE_S: f64 = 1.6;
    let phase = ((ctx.input(|i| i.time) % CYCLE_S) / CYCLE_S) as f32;
    let ring_r = 3.0 + 4.0 * egui::emath::easing::cubic_out(phase);
    let ring_a = 0.50 * (1.0 - phase);
    painter.circle_stroke(
        center,
        ring_r,
        Stroke::new(1.15, p.accent.gamma_multiply(ring_a)),
    );
    ctx.request_repaint_after(anim_tick(ctx));
}

/// Intervalo entre quadros de uma animação decorativa: 60 Hz com a janela em foco, 10 Hz sem.
pub(in crate::app) fn anim_tick(ctx: &egui::Context) -> Duration {
    Duration::from_millis(if ctx.input(|i| i.focused) { 16 } else { 100 })
}

fn paint_arc(
    painter: &egui::Painter,
    center: egui::Pos2,
    radius: f32,
    (tail, head): (f32, f32),
    steps: usize,
    width: f32,
    color: Color32,
) {
    let at = |a: f32| center + Vec2::new(a.cos(), a.sin()) * radius;
    let pts: Vec<egui::Pos2> = (0..=steps)
        .map(|k| at(tail + (head - tail) * k as f32 / steps as f32))
        .collect();
    painter.add(egui::Shape::line(pts, Stroke::new(width, color)));
    painter.circle_filled(at(tail), width / 2.0, color);
    painter.circle_filled(at(head), width / 2.0, color);
}

pub(in crate::app) fn spinner(ui: &mut Ui, center: egui::Pos2, radius: f32, color: Color32) {
    use std::f32::consts::TAU;
    const CYCLE_S: f64 = 1.4;
    const REACH: f32 = 0.75;
    let width = 1.6;
    // Com "Reduzir animações": arco parado e discreto, sem pedir repaints contínuos.
    if motion(ui.ctx(), 1.0) <= 0.0 {
        paint_arc(
            ui.painter(),
            center,
            radius,
            (-0.25 * TAU, 0.35 * TAU),
            16,
            width,
            color.gamma_multiply(0.85),
        );
        return;
    }
    // Arco que estica e encolhe enquanto gira: a ponta corre na primeira metade do ciclo, a cauda
    // alcança na segunda; cada ciclo começa onde o outro parou (o giro não salta).
    let t = ui.input(|i| i.time);
    let (laps, cycle) = ((t / CYCLE_S).floor() as f32, (t / CYCLE_S).fract() as f32);
    let ease = ease_in_out;
    let base = t as f32 * 2.2 + laps * REACH * TAU;
    let tail = base + ease((cycle * 2.0 - 1.0).max(0.0)) * REACH * TAU;
    let head = base + (0.06 + ease((cycle * 2.0).min(1.0)) * REACH) * TAU;
    paint_arc(ui.painter(), center, radius, (tail, head), 20, width, color);
    // 60 Hz em foco (10 Hz sem foco), alinhado ao `shimmer`, `paint_logo_arc` e painel Swarm.
    ui.ctx().request_repaint_after(anim_tick(ui.ctx()));
}

pub(in crate::app) fn spinner_inline(ui: &mut Ui, p: &Palette) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
    spinner(ui, r.center(), 5.0, p.accent);
}
