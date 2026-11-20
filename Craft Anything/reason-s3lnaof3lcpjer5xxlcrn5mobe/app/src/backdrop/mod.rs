//! Sistema escalável de planos de fundo (shaders procedurais em OpenGL via `egui_glow`, imagens
//! embutidas e papéis de parede importados pela pessoa).

pub mod catalog;
pub mod image;
pub mod shader;
pub mod user_store;

use crate::store::{BackdropScope, BackdropSettings, DEFAULT_BACKDROP_ID};
use crate::theme::{self, Palette};
use catalog::{BackdropCategory, BackdropKind, BackdropSpec, BackdropTone};
use eframe::egui::{self, Color32, CornerRadius, Rect, Stroke, TextureHandle, TextureOptions, Ui, Vec2};
use image::{ImageEngine, ImageSource, paint_textured_rect};
use shader::{ShaderEngine, ShaderUniforms, ThumbJob, paint_shader_callback, render_thumbs_callback};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use user_store::{USER_PREFIX, UserWallpaper, UserWallpapers};

/// Intervalo entre quadros dos fundos animados (~30 fps: fluido para névoas e ondas lentas, leve na bateria).
const ANIM_FRAME: Duration = Duration::from_millis(33);

#[derive(Clone, Debug)]
pub enum ResolvedBackdrop {
    Solid,
    MeshGlow,
    Shader {
        id: &'static str,
        frag: &'static str,
        preview_time: f32,
    },
    Image {
        id: &'static str,
        dark: &'static [u8],
        light: Option<&'static [u8]>,
        focal_point: [f32; 2],
        tone: BackdropTone,
    },
    UserImage {
        id: String,
        path: PathBuf,
    },
}

impl ResolvedBackdrop {
    pub fn is_animated(&self) -> bool {
        matches!(self, ResolvedBackdrop::Shader { .. })
    }

    pub fn is_image(&self) -> bool {
        matches!(self, ResolvedBackdrop::Image { .. } | ResolvedBackdrop::UserImage { .. })
    }

    pub fn is_rich(&self) -> bool {
        matches!(self, ResolvedBackdrop::Shader { .. } | ResolvedBackdrop::Image { .. } | ResolvedBackdrop::UserImage { .. })
    }
}

pub struct BackdropState {
    gl: Arc<Mutex<ShaderEngine>>,
    images: ImageEngine,
    user: UserWallpapers,
    /// Tempo acumulado dos shaders (pausa sem pular quando a janela perde foco ou pausa animação).
    clock_s: f32,
    last_tick: Option<Instant>,
    /// Quando definido (modos `--screenshot` e `--self-test`), congela o tempo para determinismo.
    fixed_time: Option<f32>,
    window_focused: bool,
    window_visible: bool,
    /// Crossfade suave ao trocar de fundo.
    last_id: Option<String>,
    fade_since: Option<f64>,
    /// Miniaturas geradas por FBO para cada `(shader_id, dark)`.
    shader_thumbs: HashMap<(&'static str, bool), TextureHandle>,
    pending_thumbs: Arc<Mutex<HashMap<(&'static str, bool), egui::ColorImage>>>,
    thumbs_inflight: bool,
    /// Diálogo nativo de importação de imagem aberto em segundo plano.
    import_rx: Option<Receiver<Option<PathBuf>>>,
    /// Filtro ativo na galeria de Configurações (só aparece quando o catálogo cresce).
    pub filter: Option<BackdropCategory>,
    /// Verdadeiro enquanto a pessoa está olhando a seção Fundo nas Configurações (suaviza o scrim do modal).
    pub preview_active: bool,
}

impl BackdropState {
    pub fn new(wallpapers_dir: PathBuf, fixed_time: Option<f32>) -> Self {
        Self {
            gl: Arc::new(Mutex::new(ShaderEngine::new())),
            images: ImageEngine::new(),
            user: UserWallpapers::load(wallpapers_dir),
            clock_s: 4.2,
            last_tick: None,
            fixed_time,
            window_focused: true,
            window_visible: true,
            last_id: None,
            fade_since: None,
            shader_thumbs: HashMap::new(),
            pending_thumbs: Arc::new(Mutex::new(HashMap::new())),
            thumbs_inflight: false,
            import_rx: None,
            filter: None,
            preview_active: false,
        }
    }

    pub fn set_fixed_time(&mut self, fixed_time: Option<f32>) {
        self.fixed_time = fixed_time;
    }

    pub fn set_window_state(&mut self, focused: bool, visible: bool) {
        self.window_focused = focused;
        self.window_visible = visible;
        if !focused || !visible {
            self.last_tick = None;
        }
    }

    pub fn user_wallpapers(&self) -> &[UserWallpaper] {
        self.user.list()
    }

    pub fn is_importing(&self) -> bool {
        self.import_rx.is_some()
    }

    /// Resolve o `id` salvo nas Configurações para um fundo concreto, caindo no padrão com segurança.
    pub fn resolve(&self, id: &str) -> ResolvedBackdrop {
        if id.starts_with(USER_PREFIX)
            && let Some((item, path)) = self.user.find(id)
        {
            return ResolvedBackdrop::UserImage { id: item.id.clone(), path };
        }
        let spec = catalog::find_builtin(id).unwrap_or_else(catalog::default_spec);
        match spec.kind {
            BackdropKind::Solid => ResolvedBackdrop::Solid,
            BackdropKind::MeshGlow => ResolvedBackdrop::MeshGlow,
            BackdropKind::Shader { frag, preview_time } => ResolvedBackdrop::Shader { id: spec.id, frag, preview_time },
            BackdropKind::Image { dark, light, focal_point } => ResolvedBackdrop::Image { id: spec.id, dark, light, focal_point, tone: spec.tone },
        }
    }

    /// Verdadeiro quando a tela atual exibe um fundo rico (shader ou imagem) atrás do conteúdo.
    pub fn is_rich_on(&self, settings: &BackdropSettings, in_session: bool) -> bool {
        if in_session && settings.scope == BackdropScope::NewSessionOnly {
            return false;
        }
        self.resolve(&settings.id).is_rich()
    }

    /// Recebe imagens decodificadas, miniaturas de FBO prontas e arquivos escolhidos no diálogo.
    pub fn poll(&mut self, ctx: &egui::Context, settings: &mut BackdropSettings) -> Option<Result<String, String>> {
        self.images.poll(ctx);

        // Miniaturas geradas pelo callback OpenGL na passagem anterior.
        if let Ok(mut pending) = self.pending_thumbs.lock()
            && !pending.is_empty()
        {
            self.thumbs_inflight = false;
            for ((id, dark), img) in pending.drain() {
                let name = format!("backdrop-thumb:{id}:{}", dark as u8);
                let tex = ctx.load_texture(name, img, TextureOptions::LINEAR);
                self.shader_thumbs.insert((id, dark), tex);
            }
        }

        // Resultado do seletor nativo "+ Adicionar imagem…".
        let rx = self.import_rx.as_ref()?;
        let choice = match rx.try_recv() {
            Ok(c) => c,
            Err(std::sync::mpsc::TryRecvError::Empty) => return None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.import_rx = None;
                return None;
            }
        };
        self.import_rx = None;
        let path = choice?;
        match self.user.import(&path) {
            Ok(added) => {
                settings.id = added.id;
                Some(Ok(format!("Fundo adicionado: {}", added.name)))
            }
            Err(e) => Some(Err(e)),
        }
    }

    pub fn start_import(&mut self, ctx: &egui::Context) {
        if self.import_rx.is_some() {
            return;
        }
        let dlg = rfd::AsyncFileDialog::new()
            .set_title("Escolher imagem de fundo")
            .add_filter("Imagens", &["png", "jpg", "jpeg", "webp"]);
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let picked = block_on_simple(dlg.pick_file()).map(|h| h.path().to_path_buf());
            let _ = tx.send(picked);
            ctx.request_repaint();
        });
        self.import_rx = Some(rx);
    }

    pub fn remove_user(&mut self, id: &str, settings: &mut BackdropSettings) -> bool {
        if !self.user.remove(id) {
            return false;
        }
        self.images.invalidate_prefix(id);
        if settings.id == id {
            settings.id = DEFAULT_BACKDROP_ID.to_string();
        }
        true
    }

    /// Pinta o fundo ativo na área da coluna central (`ui.max_rect()`).
    pub fn paint(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        settings: &BackdropSettings,
        in_session: bool,
        reduce_motion: bool,
        dark_t: f32,
    ) {
        let now = ui.ctx().input(|i| i.time);
        if self.last_id.as_deref() != Some(settings.id.as_str()) {
            let first = self.last_id.is_none();
            self.last_id = Some(settings.id.clone());
            self.fade_since = (!first && !reduce_motion).then_some(now);
        }

        let resolved = self.resolve(&settings.id);
        let rect = ui.max_rect();
        if !rect.is_positive() {
            return;
        }

        // Escopo "Só na tela inicial": conversas ficam limpas em `p.page`.
        if in_session && settings.scope == BackdropScope::NewSessionOnly {
            self.last_tick = None;
            return;
        }

        let intensity = settings.intensity.clamp(0.15, 1.0);
        match resolved {
            ResolvedBackdrop::Solid => {
                self.last_tick = None;
            }
            ResolvedBackdrop::MeshGlow => {
                self.last_tick = None;
                if !in_session {
                    paint_classic_glow(ui, p, 0.42);
                }
            }
            ResolvedBackdrop::Shader { id, frag, preview_time } => {
                let animating = settings.animate && !reduce_motion && self.fixed_time.is_none() && self.window_visible && self.window_focused;
                let time = if let Some(ft) = self.fixed_time {
                    ft
                } else if !settings.animate || reduce_motion {
                    self.last_tick = None;
                    preview_time
                } else if animating {
                    let instant = Instant::now();
                    if let Some(prev) = self.last_tick {
                        let dt = instant.duration_since(prev).as_secs_f32().min(0.1);
                        self.clock_s += dt * settings.speed.clamp(0.25, 2.0);
                    }
                    self.last_tick = Some(instant);
                    ui.ctx().request_repaint_after(ANIM_FRAME);
                    self.clock_s
                } else {
                    self.last_tick = None;
                    self.clock_s
                };

                let failed = self.gl.lock().is_ok_and(|g| g.has_failed(id));
                if failed {
                    if !in_session {
                        paint_classic_glow(ui, p, 0.42);
                    }
                } else {
                    let uniforms = ShaderUniforms {
                        time,
                        dark: dark_t,
                        intensity,
                        page_color: [p.page.r() as f32 / 255.0, p.page.g() as f32 / 255.0, p.page.b() as f32 / 255.0],
                        in_session: if in_session { 1.0 } else { 0.0 },
                    };
                    let cb = paint_shader_callback(Arc::clone(&self.gl), rect, id, frag, uniforms);
                    ui.painter().add(egui::Shape::Callback(cb));
                }
            }
            ResolvedBackdrop::Image { id, dark, light, focal_point, tone } => {
                self.last_tick = None;
                let (key_suffix, bytes) = if !p.dark
                    && let Some(l) = light
                {
                    ("light", l)
                } else {
                    ("dark", dark)
                };
                let src_id = format!("{id}:{key_suffix}");
                if let Some((tex, size)) = self.images.get_full(ui.ctx(), &src_id, ImageSource::StaticBytes { key: id, bytes }, settings.blur) {
                    paint_textured_rect(ui.painter(), rect, 0, &tex, size, focal_point, Color32::WHITE);
                    paint_image_veil(ui.painter(), rect, p, intensity, in_session, tone);
                }
            }
            ResolvedBackdrop::UserImage { id, path } => {
                self.last_tick = None;
                if let Some((tex, size)) = self.images.get_full(ui.ctx(), &id, ImageSource::File(path), settings.blur) {
                    paint_textured_rect(ui.painter(), rect, 0, &tex, size, [0.5, 0.5], Color32::WHITE);
                    paint_image_veil(ui.painter(), rect, p, intensity, in_session, BackdropTone::DarkFirst);
                }
            }
        }

        // Crossfade suave ao trocar de fundo.
        if let Some(since) = self.fade_since {
            let t = ((now - since) / f64::from(theme::MOTION_PAGE)).clamp(0.0, 1.0) as f32;
            if t < 1.0 {
                let eased = 1.0 - t * t * (3.0 - 2.0 * t);
                ui.painter().rect_filled(rect, CornerRadius::ZERO, p.page.gamma_multiply(eased * 0.72));
                ui.ctx().request_repaint();
            } else {
                self.fade_since = None;
            }
        }
    }

    /// Garante que todos os shaders do catálogo tenham miniatura renderizada para o tema atual.
    pub fn ensure_shader_thumbs(&mut self, ui: &Ui, p: &Palette) {
        if self.thumbs_inflight {
            return;
        }
        let mut jobs = Vec::new();
        for spec in catalog::BUILTINS {
            if let BackdropKind::Shader { frag, preview_time } = spec.kind
                && !self.shader_thumbs.contains_key(&(spec.id, p.dark))
                && !self.gl.lock().is_ok_and(|g| g.has_failed(spec.id))
            {
                jobs.push(ThumbJob {
                    id: spec.id,
                    frag,
                    dark: p.dark,
                    uniforms: ShaderUniforms {
                        time: preview_time,
                        dark: if p.dark { 1.0 } else { 0.0 },
                        intensity: 1.0,
                        page_color: [p.page.r() as f32 / 255.0, p.page.g() as f32 / 255.0, p.page.b() as f32 / 255.0],
                        in_session: 0.0,
                    },
                });
            }
        }
        if jobs.is_empty() {
            return;
        }
        self.thumbs_inflight = true;
        // Posiciona no centro da janela (nunca é cortado pelo clip do ScrollArea).
        let anchor = ui.ctx().content_rect().center();
        let cb = render_thumbs_callback(Arc::clone(&self.gl), Arc::clone(&self.pending_thumbs), ui.ctx().clone(), anchor, jobs);
        ui.ctx()
            .layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::unique("backdrop-thumb-bake")))
            .add(egui::Shape::Callback(cb));
    }

    /// Pinta a prévia (miniatura) de um fundo embutido dentro de `rect` com cantos arredondados.
    pub fn paint_builtin_thumb(&mut self, ui: &Ui, rect: Rect, radius: u8, p: &Palette, spec: &BackdropSpec) {
        let painter = ui.painter();
        match spec.kind {
            BackdropKind::Solid => {
                painter.rect_filled(rect, CornerRadius::same(radius), p.page);
                // Desenho minimalista de uma "página limpa" para diferenciar do Clássico.
                let inner = rect.shrink2(Vec2::new(rect.width() * 0.22, rect.height() * 0.34));
                painter.rect(inner, CornerRadius::same(4), p.raised.gamma_multiply(0.55), Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
            }
            BackdropKind::MeshGlow => {
                painter.rect_filled(rect, CornerRadius::same(radius), p.page);
                // Brilho radial suave recortado estritamente dentro do retângulo da miniatura.
                let clipped = ui.painter_at(rect.shrink(1.0));
                let (glow, strength) = if p.dark { ((0x8a, 0x90, 0xa8), 0.14) } else { ((0xff, 0xff, 0xff), 0.75) };
                let center = egui::pos2(rect.center().x, rect.top() + rect.height() * 0.44);
                clipped.add(egui::Shape::mesh(radial_glow(center, Vec2::new(rect.width() * 0.56, rect.height() * 0.48), glow, strength)));
                let inner = rect.shrink2(Vec2::new(rect.width() * 0.22, rect.height() * 0.36));
                painter.rect(inner, CornerRadius::same(4), p.raised.gamma_multiply(0.85), Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
            }
            BackdropKind::Shader { .. } => {
                if let Some(tex) = self.shader_thumbs.get(&(spec.id, p.dark)) {
                    let shape = egui::epaint::RectShape::filled(rect, CornerRadius::same(radius), Color32::WHITE)
                        .with_texture(tex.id(), Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)));
                    painter.add(shape);
                } else {
                    // Placeholder estilizado no primeiro quadro antes do FBO responder.
                    let bg = if p.dark { Color32::from_rgb(0x0c, 0x13, 0x1e) } else { Color32::from_rgb(0xe8, 0xef, 0xf6) };
                    painter.rect_filled(rect, CornerRadius::same(radius), bg);
                }
            }
            BackdropKind::Image { dark, light, focal_point } => {
                let (suffix, bytes) = if !p.dark
                    && let Some(l) = light
                {
                    ("light", l)
                } else {
                    ("dark", dark)
                };
                let src_id = format!("{}:{suffix}", spec.id);
                if let Some((tex, size)) = self.images.get_thumb(ui.ctx(), &src_id, ImageSource::StaticBytes { key: spec.id, bytes }) {
                    paint_textured_rect(painter, rect, radius, &tex, size, focal_point, Color32::WHITE);
                } else {
                    painter.rect_filled(rect, CornerRadius::same(radius), p.highlight);
                }
            }
        }
    }

    /// Pinta a prévia de um papel de parede importado pela pessoa.
    pub fn paint_user_thumb(&mut self, ui: &Ui, rect: Rect, radius: u8, p: &Palette, item: &UserWallpaper) {
        let path = self.user.path_of(item);
        if let Some((tex, size)) = self.images.get_thumb(ui.ctx(), &item.id, ImageSource::File(path)) {
            paint_textured_rect(ui.painter(), rect, radius, &tex, size, [0.5, 0.5], Color32::WHITE);
        } else {
            ui.painter().rect_filled(rect, CornerRadius::same(radius), p.highlight);
        }
    }

    pub fn destroy(&mut self, gl: &eframe::glow::Context) {
        if let Ok(mut eng) = self.gl.lock() {
            eng.destroy(gl);
        }
    }
}

/// Véu adaptativo de contraste sobre imagens raster: preserva leitura confortável na conversa e
/// respeita a intensidade escolhida.
fn paint_image_veil(painter: &egui::Painter, rect: Rect, p: &Palette, intensity: f32, in_session: bool, tone: BackdropTone) {
    let base_veil = 1.0 - intensity.clamp(0.15, 1.0);
    let session_extra = if in_session { 0.34 } else { 0.08 };
    let mismatch_extra = match (p.dark, tone) {
        (false, BackdropTone::DarkFirst) => 0.16,
        (true, BackdropTone::LightFirst) => 0.20,
        _ => 0.0,
    };
    let alpha = (base_veil * 0.85 + session_extra + mismatch_extra).clamp(0.0, 0.92);
    if alpha > 0.01 {
        let c = p.page;
        let veil = Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (alpha * 255.0).round() as u8);
        painter.rect_filled(rect, CornerRadius::ZERO, veil);
    }
}

/// Fundo clássico da tela de nova sessão: degradê vertical leve e brilho radial atrás do composer.
pub fn paint_classic_glow(ui: &mut Ui, p: &Palette, glow_y: f32) {
    let rect = ui.max_rect();
    let (top, bottom, glow, strength) = if p.dark {
        (Color32::from_rgb(0x15, 0x15, 0x1c), Color32::from_rgb(0x11, 0x11, 0x17), (0x8a, 0x90, 0xa8), 0.06)
    } else {
        (Color32::from_rgb(0xf3, 0xf4, 0xf7), Color32::from_rgb(0xfb, 0xfb, 0xfc), (0xff, 0xff, 0xff), 0.65)
    };
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    ui.painter().add(egui::Shape::mesh(mesh));
    ui.painter().add(egui::Shape::mesh(radial_glow(
        egui::pos2(rect.center().x, rect.top() + rect.height() * glow_y),
        Vec2::new(rect.width() * 0.65, rect.height() * 0.55),
        glow,
        strength,
    )));
}

/// Elipse que some do centro para a borda (queda suave, sem degraus): anéis concêntricos com a
/// opacidade `(1 − r²)²`, cada um ligado ao seguinte por triângulos.
pub fn radial_glow(c: egui::Pos2, radius: Vec2, (r, g, b): (u8, u8, u8), strength: f32) -> egui::Mesh {
    const RINGS: u32 = 14;
    const SEG: u32 = 64;
    let mut mesh = egui::Mesh::default();
    let color = |t: f32| {
        let a = (1.0 - t * t).max(0.0).powi(2) * strength;
        Color32::from_rgba_unmultiplied(r, g, b, (a * 255.0).round() as u8)
    };
    mesh.colored_vertex(c, color(0.0));
    for k in 1..=RINGS {
        let t = k as f32 / RINGS as f32;
        for j in 0..SEG {
            let a = j as f32 / SEG as f32 * std::f32::consts::TAU;
            mesh.colored_vertex(c + Vec2::new(a.cos() * radius.x * t, a.sin() * radius.y * t), color(t));
        }
    }
    let at = |k: u32, j: u32| 1 + (k - 1) * SEG + j % SEG;
    for j in 0..SEG {
        mesh.add_triangle(0, at(1, j), at(1, j + 1));
    }
    for k in 1..RINGS {
        for j in 0..SEG {
            mesh.add_triangle(at(k, j), at(k + 1, j), at(k + 1, j + 1));
            mesh.add_triangle(at(k, j), at(k + 1, j + 1), at(k, j + 1));
        }
    }
    mesh
}

/// Executa um `Future` curto (`rfd::AsyncFileDialog`) numa thread própria sem criar runtime Tokio.
fn block_on_simple<F: std::future::Future>(f: F) -> F::Output {
    use std::task::{Context, Poll, Wake, Waker};
    struct ThreadWaker(std::thread::Thread);
    impl Wake for ThreadWaker {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(ThreadWaker(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut fut = std::pin::pin!(f);
    loop {
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(out) => return out,
            Poll::Pending => std::thread::park(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_contains_antigravity_and_prisma_and_falls_back_safely() {
        let dir = std::env::temp_dir().join(format!("slim-desktop-test-bd-{}", crate::store::now_ms()));
        let state = BackdropState::new(dir, Some(4.0));
        assert!(matches!(state.resolve("classic"), ResolvedBackdrop::MeshGlow));
        assert!(matches!(state.resolve("none"), ResolvedBackdrop::Solid));
        assert!(matches!(state.resolve("antigravity"), ResolvedBackdrop::Shader { id: "antigravity", .. }));
        assert!(matches!(state.resolve("prisma"), ResolvedBackdrop::Shader { id: "prisma", .. }));
        for id in ["vortice", "espectro", "lavanda", "halftone", "ambar", "nebula"] {
            assert!(matches!(state.resolve(id), ResolvedBackdrop::Shader { id: got, .. } if got == id), "esperava shader '{id}'");
        }
        assert!(matches!(state.resolve("id-que-nao-existe"), ResolvedBackdrop::MeshGlow));
    }

    #[test]
    fn scope_controls_whether_rich_backdrop_shows_in_session() {
        let dir = std::env::temp_dir().join(format!("slim-desktop-test-bd-scope-{}", crate::store::now_ms()));
        let state = BackdropState::new(dir, Some(4.0));
        let mut s = BackdropSettings { id: "antigravity".into(), scope: BackdropScope::NewSessionOnly, ..Default::default() };
        assert!(state.is_rich_on(&s, false));
        assert!(!state.is_rich_on(&s, true));
        s.scope = BackdropScope::Everywhere;
        assert!(state.is_rich_on(&s, true));
        s.id = "classic".into();
        assert!(!state.is_rich_on(&s, false));
        assert!(!state.is_rich_on(&s, true));
    }
}
