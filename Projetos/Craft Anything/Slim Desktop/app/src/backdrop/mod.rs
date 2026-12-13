//! Sistema escalável de planos de fundo (shaders procedurais em OpenGL via `egui_glow`, imagens
//! embutidas e papéis de parede importados pela pessoa).

pub mod catalog;
pub mod image;
pub mod shader;
pub mod user_store;

use crate::store::{BackdropScope, BackdropSettings, DEFAULT_BACKDROP_ID};
use crate::theme::{self, Palette};
use catalog::{BackdropCategory, BackdropKind, BackdropSpec, BackdropTone};
use eframe::egui::{
    self, Color32, CornerRadius, Rect, Stroke, TextureHandle, TextureOptions, Ui, Vec2,
};
use image::{ImageEngine, ImageSource, paint_textured_rect};
use shader::{
    PendingThumbsMap, ShaderEngine, ShaderUniforms, ThumbJob, paint_shader_callback,
    render_thumbs_callback,
};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use user_store::{USER_PREFIX, UserWallpaper, UserWallpapers};

/// Intervalo entre quadros dos fundos animados (~30 fps: fluido para névoas e ondas lentas, leve na bateria).
const ANIM_FRAME: Duration = Duration::from_millis(33);
/// Intervalo mais leve (~15 fps) enquanto o agente trabalha, reduzindo pressão de GPU durante streaming.
const ANIM_FRAME_WORKING: Duration = Duration::from_millis(66);
/// Tempo ocioso antes de iniciar a desaceleração suave até 0% de GPU (tela inicial).
const IDLE_REST_DELAY: Duration = Duration::from_secs(20);
/// Tempo ocioso reduzido em conversa ativa, onde o fundo fica velado atrás do chat.
const IDLE_REST_DELAY_IN_SESSION: Duration = Duration::from_secs(10);
/// Deslocamento mínimo ao quadrado (px²) para acordar um shader já em repouso.
const POINTER_WAKE_MIN_SQ: f32 = 16.0;
/// Duração da rampa de desaceleração do relógio dos shaders até o repouso total.
const IDLE_REST_RAMP_S: f32 = 2.0;
/// Aceleração discreta da deriva dos shaders enquanto o agente está trabalhando.
const WORKING_SPEED_BOOST: f32 = 1.3;

/// Pulso momentâneo transmitido aos shaders em marcos da conversa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackdropBeat {
    Send,
    Done,
    Fail,
}

impl BackdropBeat {
    fn uniform_kind(self) -> f32 {
        match self {
            BackdropBeat::Send => 1.0,
            BackdropBeat::Done => 2.0,
            BackdropBeat::Fail => 3.0,
        }
    }

    fn duration_s(self) -> f32 {
        match self {
            BackdropBeat::Send => 1.35,
            BackdropBeat::Done => 1.50,
            BackdropBeat::Fail => 0.85,
        }
    }
}

/// Estado do agente refletido sutilmente no plano de fundo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AgentBackdropState {
    #[default]
    Idle,
    Working,
    Waiting,
}

impl AgentBackdropState {
    fn as_uniform(self) -> f32 {
        match self {
            AgentBackdropState::Idle => 0.0,
            AgentBackdropState::Working => 1.0,
            AgentBackdropState::Waiting => 2.0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct ActiveBeat {
    kind: BackdropBeat,
    started_at: Instant,
    origin_uv: [f32; 2],
}

#[derive(Clone, Copy, Debug)]
struct ShaderFrame {
    time: f32,
    agent_state: f32,
    beat: [f32; 4],
    should_repaint: bool,
}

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
        bytes: &'static [u8],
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
        matches!(
            self,
            ResolvedBackdrop::Image { .. } | ResolvedBackdrop::UserImage { .. }
        )
    }

    pub fn is_rich(&self) -> bool {
        matches!(
            self,
            ResolvedBackdrop::Shader { .. }
                | ResolvedBackdrop::Image { .. }
                | ResolvedBackdrop::UserImage { .. }
        )
    }
}

struct MotionClock {
    /// Tempo acumulado dos shaders (pausa sem pular quando a janela perde foco ou pausa animação).
    clock_s: f32,
    last_tick: Option<Instant>,
    /// Instante da última atividade (entrada da pessoa, pulso ou agente trabalhando) para o repouso automático.
    last_activity: Instant,
    /// Fator de movimento (`1.0` ativo até `0.0` em repouso total, sem novos quadros).
    rest_factor: f32,
    agent_state: AgentBackdropState,
    active_beat: Option<ActiveBeat>,
    /// Quando definido (modos `--screenshot` e `--self-test`), congela o tempo para determinismo.
    fixed_time: Option<f32>,
    window_focused: bool,
    window_visible: bool,
}

impl MotionClock {
    fn new(fixed_time: Option<f32>) -> Self {
        Self {
            clock_s: 4.2,
            last_tick: None,
            last_activity: Instant::now(),
            rest_factor: 1.0,
            agent_state: AgentBackdropState::Idle,
            active_beat: None,
            fixed_time,
            window_focused: true,
            window_visible: true,
        }
    }
}

#[derive(Default)]
struct Crossfade {
    /// Crossfade suave ao trocar de fundo.
    last_id: Option<String>,
    fade_since: Option<f64>,
}

struct ShaderThumbs {
    /// Miniaturas geradas por FBO para cada `(shader_id, dark)`.
    ready: HashMap<(&'static str, bool), TextureHandle>,
    failed: HashSet<(&'static str, bool)>,
    pending: PendingThumbsMap,
    inflight: Arc<AtomicBool>,
}

impl Default for ShaderThumbs {
    fn default() -> Self {
        Self {
            ready: HashMap::new(),
            failed: HashSet::new(),
            pending: Arc::new(Mutex::new(HashMap::new())),
            inflight: Arc::new(AtomicBool::new(false)),
        }
    }
}

pub struct BackdropState {
    gl: Arc<Mutex<ShaderEngine>>,
    images: ImageEngine,
    user: UserWallpapers,
    motion: MotionClock,
    fade: Crossfade,
    thumbs: ShaderThumbs,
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
            motion: MotionClock::new(fixed_time),
            fade: Crossfade::default(),
            thumbs: ShaderThumbs::default(),
            import_rx: None,
            filter: None,
            preview_active: false,
        }
    }

    pub fn set_fixed_time(&mut self, fixed_time: Option<f32>) {
        self.motion.fixed_time = fixed_time;
    }

    pub fn set_window_state(&mut self, focused: bool, visible: bool) {
        let became_focused = focused && !self.motion.window_focused;
        self.motion.window_focused = focused;
        self.motion.window_visible = visible;
        if !focused || !visible {
            self.motion.last_tick = None;
        } else if became_focused {
            self.note_activity();
        }
    }

    /// Registra interação ou atividade recente, acordando imediatamente um fundo em repouso.
    fn note_activity(&mut self) {
        self.note_activity_at(Instant::now());
    }

    fn note_activity_at(&mut self, now: Instant) {
        self.motion.last_activity = now;
        self.motion.rest_factor = 1.0;
    }

    /// Dispara um pulso visual sutil nos shaders a partir de `origin_uv` em `[0, 1]²`.
    pub fn beat(&mut self, kind: BackdropBeat, origin_uv: [f32; 2]) {
        self.beat_at(kind, origin_uv, Instant::now());
    }

    fn beat_at(&mut self, kind: BackdropBeat, origin_uv: [f32; 2], now: Instant) {
        self.motion.active_beat = Some(ActiveBeat {
            kind,
            started_at: now,
            origin_uv,
        });
        self.note_activity_at(now);
    }

    /// Atualiza o estado atual do agente refletido nos uniforms e no ritmo da animação.
    pub fn set_agent_state(&mut self, state: AgentBackdropState) {
        self.set_agent_state_at(state, Instant::now());
    }

    fn set_agent_state_at(&mut self, state: AgentBackdropState, now: Instant) {
        let changed = self.motion.agent_state != state;
        self.motion.agent_state = state;
        if changed || state == AgentBackdropState::Working {
            self.note_activity_at(now);
        }
    }

    fn paused_frame(
        &mut self,
        time: f32,
        agent_state: f32,
        beat: [f32; 4],
        should_repaint: bool,
    ) -> ShaderFrame {
        self.motion.last_tick = None;
        ShaderFrame {
            time,
            agent_state,
            beat,
            should_repaint,
        }
    }

    #[cfg(test)]
    fn step_shader_frame(
        &mut self,
        now: Instant,
        settings: &BackdropSettings,
        preview_time: f32,
        reduce_motion: bool,
    ) -> ShaderFrame {
        self.step_shader_frame_scoped(now, settings, preview_time, reduce_motion, false)
    }

    fn step_shader_frame_scoped(
        &mut self,
        now: Instant,
        settings: &BackdropSettings,
        preview_time: f32,
        reduce_motion: bool,
        in_session: bool,
    ) -> ShaderFrame {
        if let Some(ft) = self.motion.fixed_time {
            return self.paused_frame(ft, 0.0, [0.0; 4], false);
        }
        if reduce_motion {
            self.motion.active_beat = None;
            return self.paused_frame(preview_time, 0.0, [0.0; 4], false);
        }

        let beat = if let Some(b) = self.motion.active_beat {
            let age_s = now.saturating_duration_since(b.started_at).as_secs_f32();
            if age_s >= b.kind.duration_s() {
                self.motion.active_beat = None;
                [0.0; 4]
            } else {
                [
                    b.kind.uniform_kind(),
                    age_s,
                    b.origin_uv[0].clamp(0.0, 1.0),
                    b.origin_uv[1].clamp(0.0, 1.0),
                ]
            }
        } else {
            [0.0; 4]
        };
        let beat_active = beat[0] > 0.0;
        let agent_state = self.motion.agent_state.as_uniform();

        if !self.motion.window_visible || !self.motion.window_focused {
            let time = if settings.animate {
                self.motion.clock_s
            } else {
                preview_time
            };
            return self.paused_frame(time, agent_state, beat, false);
        }
        if !settings.animate {
            return self.paused_frame(preview_time, agent_state, beat, beat_active);
        }

        if self.motion.agent_state == AgentBackdropState::Working {
            self.note_activity_at(now);
        }
        let rest_delay = if in_session {
            IDLE_REST_DELAY_IN_SESSION
        } else {
            IDLE_REST_DELAY
        };
        let idle = now.saturating_duration_since(self.motion.last_activity);
        if idle >= rest_delay {
            let over_s = (idle - rest_delay).as_secs_f32();
            self.motion.rest_factor = (1.0 - over_s / IDLE_REST_RAMP_S).clamp(0.0, 1.0);
        } else {
            self.motion.rest_factor = 1.0;
        }

        if self.motion.rest_factor <= 0.0 {
            return self.paused_frame(self.motion.clock_s, agent_state, beat, beat_active);
        }

        if let Some(prev) = self.motion.last_tick {
            let dt = now.saturating_duration_since(prev).as_secs_f32().min(0.1);
            let boost = if self.motion.agent_state == AgentBackdropState::Working {
                WORKING_SPEED_BOOST
            } else {
                1.0
            };
            self.motion.clock_s +=
                dt * settings.speed.clamp(0.25, 2.0) * boost * self.motion.rest_factor;
        }
        self.motion.last_tick = Some(now);
        ShaderFrame {
            time: self.motion.clock_s,
            agent_state,
            beat,
            should_repaint: true,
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
            return ResolvedBackdrop::UserImage {
                id: item.id.clone(),
                path,
            };
        }
        let spec = catalog::find_builtin(id).unwrap_or_else(catalog::default_spec);
        match spec.kind {
            BackdropKind::Solid => ResolvedBackdrop::Solid,
            BackdropKind::MeshGlow => ResolvedBackdrop::MeshGlow,
            BackdropKind::Shader { frag, preview_time } => ResolvedBackdrop::Shader {
                id: spec.id,
                frag,
                preview_time,
            },
            BackdropKind::Image { bytes, focal_point } => ResolvedBackdrop::Image {
                id: spec.id,
                bytes,
                focal_point,
                tone: spec.tone,
            },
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
    pub fn poll(
        &mut self,
        ctx: &egui::Context,
        settings: &mut BackdropSettings,
    ) -> Option<Result<String, String>> {
        self.images.poll(ctx);

        // Miniaturas geradas pelo callback OpenGL na passagem anterior.
        if let Ok(mut pending) = self.thumbs.pending.lock()
            && !pending.is_empty()
        {
            self.thumbs.inflight.store(false, Ordering::Release);
            for ((id, dark), maybe_img) in pending.drain() {
                if let Some(img) = maybe_img {
                    let name = format!("backdrop-thumb:{id}:{}", dark as u8);
                    let tex = ctx.load_texture(name, img, TextureOptions::LINEAR);
                    self.thumbs.ready.insert((id, dark), tex);
                } else {
                    self.thumbs.failed.insert((id, dark));
                }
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
            let picked = crate::util::block_on(dlg.pick_file()).map(|h| h.path().to_path_buf());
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
        let has_input = ui.input(|i| {
            let resting = self.motion.rest_factor <= 0.0;
            let moved_enough = if resting {
                i.pointer.delta().length_sq() >= POINTER_WAKE_MIN_SQ
            } else {
                i.pointer.delta() != Vec2::ZERO
            };
            moved_enough
                || i.pointer.any_pressed()
                || i.pointer.any_released()
                || i.smooth_scroll_delta != Vec2::ZERO
                || i.events.iter().any(|e| {
                    matches!(
                        e,
                        egui::Event::PointerButton { .. }
                            | egui::Event::MouseWheel { .. }
                            | egui::Event::Key { .. }
                            | egui::Event::Text(_)
                            | egui::Event::Paste(_)
                            | egui::Event::Touch { .. }
                            | egui::Event::Zoom(_)
                    ) || (!resting && matches!(e, egui::Event::PointerMoved(_)))
                })
        });
        if has_input {
            self.note_activity();
        }
        if self.fade.last_id.as_deref() != Some(settings.id.as_str()) {
            let first = self.fade.last_id.is_none();
            self.fade.last_id = Some(settings.id.clone());
            self.fade.fade_since = (!first && !reduce_motion).then_some(now);
            self.note_activity();
        }

        let resolved = self.resolve(&settings.id);
        let rect = ui.max_rect();
        if !rect.is_positive() {
            return;
        }

        // Escopo "Só na tela inicial": conversas ficam limpas em `p.page`.
        if in_session && settings.scope == BackdropScope::NewSessionOnly {
            self.motion.last_tick = None;
            return;
        }

        if !matches!(resolved, ResolvedBackdrop::Shader { .. }) {
            self.motion.last_tick = None;
        }
        let intensity = settings.intensity.clamp(0.15, 1.0);
        match resolved {
            ResolvedBackdrop::Solid => {}
            ResolvedBackdrop::MeshGlow => {
                if !in_session {
                    paint_classic_glow(ui, p, 0.42);
                }
            }
            ResolvedBackdrop::Shader {
                id,
                frag,
                preview_time,
            } => {
                let frame = self.step_shader_frame_scoped(
                    Instant::now(),
                    settings,
                    preview_time,
                    reduce_motion,
                    in_session,
                );
                if frame.should_repaint {
                    let interval = if self.motion.agent_state == AgentBackdropState::Working {
                        ANIM_FRAME_WORKING
                    } else {
                        ANIM_FRAME
                    };
                    ui.ctx().request_repaint_after(interval);
                }

                let failed = self.gl.lock().is_ok_and(|g| g.has_failed(id));
                if failed {
                    if !in_session {
                        paint_classic_glow(ui, p, 0.42);
                    }
                } else {
                    let uniforms = ShaderUniforms {
                        time: frame.time,
                        dark: dark_t,
                        intensity,
                        page_color: rgb_f32(p.page),
                        in_session: if in_session { 1.0 } else { 0.0 },
                        agent_state: frame.agent_state,
                        beat: frame.beat,
                    };
                    let cb = paint_shader_callback(Arc::clone(&self.gl), rect, id, frag, uniforms);
                    ui.painter().add(egui::Shape::Callback(cb));
                }
            }
            ResolvedBackdrop::Image {
                id,
                bytes,
                focal_point,
                tone,
            } => {
                if let Some((tex, size)) = self.images.get_full(
                    ui.ctx(),
                    &format!("{id}:dark"),
                    ImageSource::StaticBytes(bytes),
                    settings.blur,
                ) {
                    paint_textured_rect(ui.painter(), rect, 0, &tex, size, focal_point);
                    paint_image_veil(ui.painter(), rect, p, intensity, in_session, tone);
                }
            }
            ResolvedBackdrop::UserImage { id, path } => {
                if let Some((tex, size)) =
                    self.images
                        .get_full(ui.ctx(), &id, ImageSource::File(path), settings.blur)
                {
                    paint_textured_rect(ui.painter(), rect, 0, &tex, size, [0.5, 0.5]);
                    paint_image_veil(
                        ui.painter(),
                        rect,
                        p,
                        intensity,
                        in_session,
                        BackdropTone::DarkFirst,
                    );
                }
            }
        }

        // Crossfade suave ao trocar de fundo.
        if let Some(since) = self.fade.fade_since {
            let t = ((now - since) / f64::from(theme::MOTION_PAGE)).clamp(0.0, 1.0) as f32;
            if t < 1.0 {
                let eased = 1.0 - t * t * (3.0 - 2.0 * t);
                ui.painter().rect_filled(
                    rect,
                    CornerRadius::ZERO,
                    p.page.gamma_multiply(eased * 0.72),
                );
                ui.ctx().request_repaint();
            } else {
                self.fade.fade_since = None;
            }
        }
    }

    /// Garante que todos os shaders do catálogo tenham miniatura renderizada para o tema atual.
    pub fn ensure_shader_thumbs(&mut self, ui: &Ui, p: &Palette) {
        if self.thumbs.inflight.load(Ordering::Acquire) {
            return;
        }
        let mut jobs = Vec::new();
        // Renderiza no máximo 2 miniaturas de shader por quadro para evitar compilar 18 programas
        // GLSL e fazer 18 gl.read_pixels síncronos no mesmo frame.
        const THUMBS_PER_FRAME: usize = 2;
        for spec in catalog::BUILTINS {
            if jobs.len() >= THUMBS_PER_FRAME {
                break;
            }
            if let BackdropKind::Shader { frag, preview_time } = spec.kind
                && !self.thumbs.ready.contains_key(&(spec.id, p.dark))
                && !self.thumbs.failed.contains(&(spec.id, p.dark))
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
                        page_color: rgb_f32(p.page),
                        in_session: 0.0,
                        agent_state: 0.0,
                        beat: [0.0; 4],
                    },
                });
            }
        }
        if jobs.is_empty() {
            return;
        }
        self.thumbs.inflight.store(true, Ordering::Release);
        // Posiciona no centro da janela (nunca é cortado pelo clip do ScrollArea).
        let anchor = ui.ctx().content_rect().center();
        let cb = render_thumbs_callback(
            Arc::clone(&self.gl),
            Arc::clone(&self.thumbs.pending),
            Arc::clone(&self.thumbs.inflight),
            ui.ctx().clone(),
            anchor,
            jobs,
        );
        ui.ctx()
            .layer_painter(egui::LayerId::new(
                egui::Order::Background,
                egui::Id::unique("backdrop-thumb-bake"),
            ))
            .add(egui::Shape::Callback(cb));
    }

    /// Pinta a prévia (miniatura) de um fundo embutido dentro de `rect` com cantos arredondados.
    pub fn paint_builtin_thumb(
        &mut self,
        ui: &Ui,
        rect: Rect,
        radius: u8,
        p: &Palette,
        spec: &BackdropSpec,
    ) {
        let painter = ui.painter();
        match spec.kind {
            BackdropKind::Solid => {
                painter.rect_filled(rect, CornerRadius::same(radius), p.page);
                paint_thumb_card(painter, rect, p, 0.34, 0.55);
            }
            BackdropKind::MeshGlow => {
                painter.rect_filled(rect, CornerRadius::same(radius), p.page);
                // Brilho radial suave recortado estritamente dentro do retângulo da miniatura.
                let clipped = ui.painter_at(rect.shrink(1.0));
                let (glow, strength) = if p.dark {
                    ((0x8a, 0x90, 0xa8), 0.14)
                } else {
                    ((0xff, 0xff, 0xff), 0.75)
                };
                let center = egui::pos2(rect.center().x, rect.top() + rect.height() * 0.44);
                clipped.add(egui::Shape::mesh(radial_glow(
                    center,
                    Vec2::new(rect.width() * 0.56, rect.height() * 0.48),
                    glow,
                    strength,
                )));
                paint_thumb_card(painter, rect, p, 0.36, 0.85);
            }
            BackdropKind::Shader { .. } => {
                if let Some(tex) = self.thumbs.ready.get(&(spec.id, p.dark)) {
                    let shape = egui::epaint::RectShape::filled(
                        rect,
                        CornerRadius::same(radius),
                        Color32::WHITE,
                    )
                    .with_texture(
                        tex.id(),
                        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    );
                    painter.add(shape);
                } else {
                    // Placeholder estilizado no primeiro quadro antes do FBO responder.
                    let bg = if p.dark {
                        Color32::from_rgb(0x0c, 0x13, 0x1e)
                    } else {
                        Color32::from_rgb(0xe8, 0xef, 0xf6)
                    };
                    painter.rect_filled(rect, CornerRadius::same(radius), bg);
                }
            }
            BackdropKind::Image { bytes, focal_point } => {
                let src_id = format!("{}:dark", spec.id);
                if let Some((tex, size)) =
                    self.images
                        .get_thumb(ui.ctx(), &src_id, ImageSource::StaticBytes(bytes))
                {
                    paint_textured_rect(painter, rect, radius, &tex, size, focal_point);
                } else {
                    painter.rect_filled(rect, CornerRadius::same(radius), p.highlight);
                }
            }
        }
    }

    /// Pinta a prévia de um papel de parede importado pela pessoa.
    pub fn paint_user_thumb(
        &mut self,
        ui: &Ui,
        rect: Rect,
        radius: u8,
        p: &Palette,
        item: &UserWallpaper,
    ) {
        let path = self.user.path_of(item);
        if let Some((tex, size)) =
            self.images
                .get_thumb(ui.ctx(), &item.id, ImageSource::File(path))
        {
            paint_textured_rect(ui.painter(), rect, radius, &tex, size, [0.5, 0.5]);
        } else {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(radius), p.highlight);
        }
    }

    pub fn destroy(&mut self, gl: &eframe::glow::Context) {
        if let Ok(mut eng) = self.gl.lock() {
            eng.destroy(gl);
        }
    }
}

fn paint_thumb_card(
    painter: &egui::Painter,
    rect: Rect,
    p: &Palette,
    h_frac: f32,
    fill_alpha: f32,
) {
    let inner = rect.shrink2(Vec2::new(rect.width() * 0.22, rect.height() * h_frac));
    painter.rect(
        inner,
        CornerRadius::same(4),
        p.raised.gamma_multiply(fill_alpha),
        Stroke::new(1.0, p.border),
        egui::StrokeKind::Inside,
    );
}

fn rgb_f32(c: Color32) -> [f32; 3] {
    [
        c.r() as f32 / 255.0,
        c.g() as f32 / 255.0,
        c.b() as f32 / 255.0,
    ]
}

/// Véu adaptativo de contraste sobre imagens raster: mantém a arte viva nas margens e cria um
/// canal de leitura suave sobre a coluna do chat (contraste WCAG AA sem escurecer tudo de forma
/// chapada).
fn paint_image_veil(
    painter: &egui::Painter,
    rect: Rect,
    p: &Palette,
    intensity: f32,
    in_session: bool,
    tone: BackdropTone,
) {
    let base_veil = 1.0 - intensity.clamp(0.15, 1.0);
    let mismatch_extra = match (p.dark, tone) {
        (false, BackdropTone::DarkFirst) => 0.18,
        (true, BackdropTone::LightFirst) => 0.22,
        _ => 0.0,
    };
    let c = p.page;
    let rgba = |a: f32| {
        Color32::from_rgba_unmultiplied(
            c.r(),
            c.g(),
            c.b(),
            (a.clamp(0.0, 1.0) * 255.0).round() as u8,
        )
    };

    if !in_session {
        let outer = (base_veil * 0.78 + 0.06 + mismatch_extra * 0.65).clamp(0.0, 0.88);
        if outer > 0.01 {
            painter.rect_filled(rect, CornerRadius::ZERO, rgba(outer));
        }
        // Clareira radial suave atrás do título, composer e atalhos na tela de nova sessão.
        let clearing = ((0.48 + mismatch_extra * 0.45) * (1.0 - outer)).clamp(0.0, 0.64);
        if clearing > 0.01 {
            painter.add(egui::Shape::mesh(radial_glow(
                egui::pos2(rect.center().x, rect.top() + rect.height() * 0.46),
                Vec2::new(
                    (rect.width() * 0.48).min(480.0),
                    (rect.height() * 0.40).min(290.0),
                ),
                (c.r(), c.g(), c.b()),
                clearing,
            )));
        }
        // Ancoragem discreta da barra superior.
        let top_a = (0.42 * (1.0 - outer)).clamp(0.0, 0.45);
        if top_a > 0.01 {
            paint_vertical_scrim(
                painter,
                rect.top(),
                rect.top() + 56.0,
                rect.x_range(),
                rgba(top_a),
                Color32::TRANSPARENT,
            );
        }
        return;
    }

    // Na conversa: margens mantêm a atmosfera da arte; coluna central suaviza em curva smoothstep
    // (sem vinco linear / Mach banding) até contraste confortável de leitura.
    let outer = (base_veil * 0.72 + 0.16 + mismatch_extra * 0.65).clamp(0.0, 0.88);
    if outer > 0.01 {
        painter.rect_filled(rect, CornerRadius::ZERO, rgba(outer));
    }
    let target_center = (0.82 + mismatch_extra * 0.32 + base_veil * 0.14).clamp(0.76, 0.94);
    let center_extra = ((target_center - outer) / (1.0 - outer).max(0.05)).clamp(0.0, 0.92);
    if center_extra > 0.01 {
        let core_w = (theme::TRANSCRIPT_MAX + 24.0).min(rect.width());
        let wing_w = ((rect.width() - core_w) * 0.5).clamp(0.0, 220.0);
        let cx = rect.center().x;
        let x_left_core = (cx - core_w * 0.5).max(rect.left());
        let x_right_core = (cx + core_w * 0.5).min(rect.right());
        let x_left_out = (x_left_core - wing_w).max(rect.left());
        let x_right_out = (x_right_core + wing_w).min(rect.right());
        let top = rect.top();
        let bot = rect.bottom();
        let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
        const STEPS: usize = 4;
        let mut stops: Vec<(f32, f32)> = Vec::with_capacity(STEPS * 2 + 2);
        for i in 0..=STEPS {
            let t = i as f32 / STEPS as f32;
            let x = x_left_out + (x_left_core - x_left_out) * t;
            stops.push((x, smooth(t) * center_extra));
        }
        for i in 0..=STEPS {
            let t = i as f32 / STEPS as f32;
            let x = x_right_core + (x_right_out - x_right_core) * t;
            stops.push((x, smooth(1.0 - t) * center_extra));
        }
        let mut mesh = egui::Mesh::default();
        for &(x, a) in &stops {
            let col = rgba(a);
            mesh.colored_vertex(egui::pos2(x, top), col);
            mesh.colored_vertex(egui::pos2(x, bot), col);
        }
        for i in 0..(stops.len() - 1) as u32 {
            let b = i * 2;
            mesh.add_triangle(b, b + 2, b + 1);
            mesh.add_triangle(b + 2, b + 3, b + 1);
        }
        painter.add(egui::Shape::mesh(mesh));
    }

    // Ancoragem suave no topo (cabeçalho da conversa) e na base (campo de mensagem).
    let edge_a = (0.50 * (1.0 - outer)).clamp(0.0, 0.52);
    if edge_a > 0.01 {
        paint_vertical_scrim(
            painter,
            rect.top(),
            (rect.top() + 60.0).min(rect.bottom()),
            rect.x_range(),
            rgba(edge_a),
            Color32::TRANSPARENT,
        );
        paint_vertical_scrim(
            painter,
            (rect.bottom() - 96.0).max(rect.top()),
            rect.bottom(),
            rect.x_range(),
            Color32::TRANSPARENT,
            rgba(edge_a),
        );
    }
}

fn paint_vertical_scrim(
    painter: &egui::Painter,
    y_top: f32,
    y_bot: f32,
    x: egui::Rangef,
    top_col: Color32,
    bot_col: Color32,
) {
    if y_bot <= y_top {
        return;
    }
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(egui::pos2(x.min, y_top), top_col);
    mesh.colored_vertex(egui::pos2(x.max, y_top), top_col);
    mesh.colored_vertex(egui::pos2(x.max, y_bot), bot_col);
    mesh.colored_vertex(egui::pos2(x.min, y_bot), bot_col);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(egui::Shape::mesh(mesh));
}

/// Fundo clássico da tela de nova sessão: degradê vertical leve e brilho radial atrás do composer.
fn paint_classic_glow(ui: &mut Ui, p: &Palette, glow_y: f32) {
    let rect = ui.max_rect();
    let (top, bottom, glow, strength) = if p.dark {
        (
            Color32::from_rgb(0x15, 0x15, 0x1c),
            Color32::from_rgb(0x11, 0x11, 0x17),
            (0x8a, 0x90, 0xa8),
            0.06,
        )
    } else {
        (
            Color32::from_rgb(0xf3, 0xf4, 0xf7),
            Color32::from_rgb(0xfb, 0xfb, 0xfc),
            (0xff, 0xff, 0xff),
            0.65,
        )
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
pub fn radial_glow(
    c: egui::Pos2,
    radius: Vec2,
    (r, g, b): (u8, u8, u8),
    strength: f32,
) -> egui::Mesh {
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
            mesh.colored_vertex(
                c + Vec2::new(a.cos() * radius.x * t, a.sin() * radius.y * t),
                color(t),
            );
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_contains_antigravity_and_prisma_and_falls_back_safely() {
        let dir = crate::util::TestDir::new("bd-cat");
        let state = BackdropState::new(dir.path().to_path_buf(), Some(4.0));
        for spec in catalog::BUILTINS {
            match spec.kind {
                BackdropKind::MeshGlow => {
                    assert!(matches!(state.resolve(spec.id), ResolvedBackdrop::MeshGlow))
                }
                BackdropKind::Solid => {
                    assert!(matches!(state.resolve(spec.id), ResolvedBackdrop::Solid))
                }
                BackdropKind::Shader { .. } => {
                    assert!(
                        matches!(state.resolve(spec.id), ResolvedBackdrop::Shader { id: got, .. } if got == spec.id),
                        "esperava shader '{}'",
                        spec.id
                    );
                }
                BackdropKind::Image { .. } => match state.resolve(spec.id) {
                    ResolvedBackdrop::Image { id: got, bytes, .. } => {
                        assert_eq!(got, spec.id);
                        assert!(
                            ::image::load_from_memory(bytes).is_ok(),
                            "imagem embutida inválida para '{}'",
                            spec.id
                        );
                    }
                    other => panic!("esperava imagem estática '{}', veio {other:?}", spec.id),
                },
            }
        }
        for id in [
            "gravura-dolar",
            "mirante-solar",
            "enseada-serena",
            "luz-eterea",
            "pulso-cobalto",
            "crepusculo-violeta",
        ] {
            assert!(
                catalog::find_builtin(id).is_some(),
                "wallpaper embutido ausente: {id}"
            );
        }
        assert!(matches!(
            state.resolve("id-que-nao-existe"),
            ResolvedBackdrop::MeshGlow
        ));
    }

    #[test]
    fn catalog_includes_three_animated_ascii_matrix_backdrops() {
        let dir = crate::util::TestDir::new("bd-ascii");
        let state = BackdropState::new(dir.path().to_path_buf(), Some(5.0));
        let common = include_str!("shaders/common.glsl");
        assert!(common.contains("bd_ascii_glyph("));
        assert!(common.contains("bd_ascii_bits("));

        for id in ["ascii-espectro", "ascii-aurora", "ascii-solar"] {
            let spec = catalog::find_builtin(id)
                .unwrap_or_else(|| panic!("esperava preset animado '{id}' no catálogo"));
            assert_eq!(spec.category, BackdropCategory::Animated);
            assert!(spec.is_animated());
            match state.resolve(id) {
                ResolvedBackdrop::Shader {
                    id: resolved_id,
                    frag,
                    ..
                } => {
                    assert_eq!(resolved_id, id);
                    assert!(
                        frag.contains("bd_ascii_glyph("),
                        "shader '{id}' deve renderizar glifos ASCII"
                    );
                    assert!(
                        frag.contains("bd_finalize("),
                        "shader '{id}' deve chamar bd_finalize"
                    );
                }
                other => panic!("esperava shader para '{id}', veio {other:?}"),
            }
        }
    }

    #[test]
    fn scope_controls_whether_rich_backdrop_shows_in_session() {
        let dir = crate::util::TestDir::new("bd-scope");
        let state = BackdropState::new(dir.path().to_path_buf(), Some(4.0));
        let mut s = BackdropSettings {
            id: "antigravity".into(),
            scope: BackdropScope::NewSessionOnly,
            ..Default::default()
        };
        assert!(state.is_rich_on(&s, false));
        assert!(!state.is_rich_on(&s, true));
        s.scope = BackdropScope::Everywhere;
        assert!(state.is_rich_on(&s, true));
        s.id = "classic".into();
        assert!(!state.is_rich_on(&s, false));
        assert!(!state.is_rich_on(&s, true));
    }

    #[test]
    fn idle_auto_rest_ramps_after_20s_and_stops_repainting() {
        let dir = crate::util::TestDir::new("bd-rest");
        let mut state = BackdropState::new(dir.path().to_path_buf(), None);
        let settings = BackdropSettings {
            id: "antigravity".into(),
            animate: true,
            speed: 1.0,
            ..Default::default()
        };
        let t0 = Instant::now();
        state.note_activity_at(t0);

        // Antes de 20s o fundo continua ativo em ritmo normal.
        let f0 = state.step_shader_frame(t0, &settings, 4.0, false);
        assert!(f0.should_repaint);
        assert_eq!(state.motion.rest_factor, 1.0);

        let t19 = t0 + Duration::from_secs(19);
        let f19 = state.step_shader_frame(t19, &settings, 4.0, false);
        assert!(f19.should_repaint);
        assert_eq!(state.motion.rest_factor, 1.0);

        // Aos 20s inicia a rampa; em 21s está na metade (`rest_factor == 0.5`).
        let t20 = t0 + IDLE_REST_DELAY;
        let _ = state.step_shader_frame(t20, &settings, 4.0, false);
        let before_mid = state.motion.clock_s;
        let t21 = t20 + Duration::from_secs(1);
        let f21 = state.step_shader_frame(t21, &settings, 4.0, false);
        assert!(f21.should_repaint);
        assert!((state.motion.rest_factor - 0.5).abs() < 1e-4);
        // `dt` foi limitado a 0.1s e multiplicado por `rest_factor` (0.5).
        assert!(((state.motion.clock_s - before_mid) - 0.05).abs() < 1e-4);

        // Após 20s + 2s de rampa, entra em repouso total e para de pedir repintura.
        let t22 = t20 + Duration::from_secs(2);
        let frozen_before = state.motion.clock_s;
        let f22 = state.step_shader_frame(t22, &settings, 4.0, false);
        assert_eq!(state.motion.rest_factor, 0.0);
        assert!(!f22.should_repaint);
        assert_eq!(f22.time, frozen_before);
    }

    #[test]
    fn activity_beat_and_working_wake_from_rest_and_boost_drift() {
        let dir = crate::util::TestDir::new("bd-wake");
        let mut state = BackdropState::new(dir.path().to_path_buf(), None);
        let settings = BackdropSettings {
            id: "antigravity".into(),
            animate: true,
            speed: 1.0,
            ..Default::default()
        };
        let t0 = Instant::now();
        state.note_activity_at(t0);

        // Dorme após 25s de ociosidade.
        let t_sleep = t0 + Duration::from_secs(25);
        assert!(
            !state
                .step_shader_frame(t_sleep, &settings, 4.0, false)
                .should_repaint
        );
        assert_eq!(state.motion.rest_factor, 0.0);

        // Interação acorda imediatamente.
        state.note_activity_at(t_sleep + Duration::from_secs(1));
        let f_wake =
            state.step_shader_frame(t_sleep + Duration::from_secs(1), &settings, 4.0, false);
        assert!(f_wake.should_repaint);
        assert_eq!(state.motion.rest_factor, 1.0);

        // Dorme de novo e acorda com um pulso (`BackdropBeat::Send`).
        let t_sleep2 = t_sleep + Duration::from_secs(30);
        assert!(
            !state
                .step_shader_frame(t_sleep2, &settings, 4.0, false)
                .should_repaint
        );
        let t_beat = t_sleep2 + Duration::from_secs(1);
        state.beat_at(BackdropBeat::Send, [0.5, 0.85], t_beat);
        let f_beat =
            state.step_shader_frame(t_beat + Duration::from_millis(200), &settings, 4.0, false);
        assert!(f_beat.should_repaint);
        assert_eq!(f_beat.beat[0], 1.0);
        assert!((f_beat.beat[1] - 0.2).abs() < 1e-3);
        assert_eq!([f_beat.beat[2], f_beat.beat[3]], [0.5, 0.85]);

        // Após a duração do pulso, `u_beat` zera.
        let f_after =
            state.step_shader_frame(t_beat + Duration::from_secs(2), &settings, 4.0, false);
        assert_eq!(f_after.beat, [0.0; 4]);

        // Estado `Working` mantém acordado mesmo depois de 30s e acelera a deriva (~1.3x).
        let t_work = t_beat + Duration::from_secs(30);
        state.set_agent_state_at(AgentBackdropState::Working, t_work);
        let f_w0 = state.step_shader_frame(t_work, &settings, 4.0, false);
        let f_w1 =
            state.step_shader_frame(t_work + Duration::from_millis(50), &settings, 4.0, false);
        assert!(f_w1.should_repaint);
        assert_eq!(f_w1.agent_state, 1.0);
        assert!(((f_w1.time - f_w0.time) - 0.05 * WORKING_SPEED_BOOST).abs() < 1e-4);

        // Estado `Waiting` envia `2.0` nos uniforms.
        let t_wait = t_work + Duration::from_secs(1);
        state.set_agent_state_at(AgentBackdropState::Waiting, t_wait);
        let f_wait = state.step_shader_frame(t_wait, &settings, 4.0, false);
        assert_eq!(f_wait.agent_state, 2.0);
    }

    #[test]
    fn reduce_motion_and_fixed_time_suppress_beats_and_motion() {
        let dir = crate::util::TestDir::new("bd-rm");
        let mut state = BackdropState::new(dir.path().to_path_buf(), None);
        let settings = BackdropSettings {
            id: "antigravity".into(),
            animate: true,
            speed: 1.0,
            ..Default::default()
        };
        let t0 = Instant::now();

        state.set_agent_state_at(AgentBackdropState::Waiting, t0);
        state.beat_at(BackdropBeat::Done, [0.5, 0.5], t0);

        let f_rm = state.step_shader_frame(t0 + Duration::from_millis(100), &settings, 6.2, true);
        assert!(!f_rm.should_repaint);
        assert_eq!(f_rm.time, 6.2);
        assert_eq!(f_rm.agent_state, 0.0);
        assert_eq!(f_rm.beat, [0.0; 4]);

        // Modo determinístico (`fixed_time`) também zera estado e pulsos.
        state.set_fixed_time(Some(9.5));
        state.beat_at(BackdropBeat::Fail, [0.5, 0.5], t0);
        let f_ft = state.step_shader_frame(t0 + Duration::from_millis(100), &settings, 6.2, false);
        assert!(!f_ft.should_repaint);
        assert_eq!(f_ft.time, 9.5);
        assert_eq!(f_ft.agent_state, 0.0);
        assert_eq!(f_ft.beat, [0.0; 4]);
    }

    #[test]
    fn failed_thumbs_reset_inflight_flag_and_do_not_spin() {
        let dir = crate::util::TestDir::new("bd-thumb");
        let mut state = BackdropState::new(dir.path().to_path_buf(), None);
        let mut settings = BackdropSettings::default();
        let ctx = egui::Context::default();

        state.thumbs.inflight.store(true, Ordering::Release);
        state
            .thumbs
            .pending
            .lock()
            .unwrap()
            .insert(("antigravity", true), None);
        state.poll(&ctx, &mut settings);

        assert!(!state.thumbs.inflight.load(Ordering::Acquire));
        assert!(state.thumbs.failed.contains(&("antigravity", true)));
    }

    fn extract_pow_args(src: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let bytes = src.as_bytes();
        let mut i = 0;
        while let Some(rel) = src[i..].find("pow(") {
            let start = i + rel;
            let prev_ok = start == 0
                || !matches!(bytes[start - 1], b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_');
            if !prev_ok {
                i = start + 4;
                continue;
            }
            let args_start = start + 4;
            let mut depth = 1usize;
            let mut comma_at = None;
            let mut pos = args_start;
            while pos < bytes.len() && depth > 0 {
                match bytes[pos] {
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    b',' if depth == 1 && comma_at.is_none() => {
                        comma_at = Some(pos);
                    }
                    _ => {}
                }
                pos += 1;
            }
            assert_eq!(depth, 0, "parênteses desbalanceados em pow(...)");
            let comma = comma_at.expect("pow(...) deve ter dois argumentos");
            let base = src[args_start..comma].trim().to_string();
            let exp = src[comma + 1..pos].trim().to_string();
            out.push((base, exp));
            i = pos + 1;
        }
        out
    }

    fn is_guarded_non_negative(frag: &str, base: &str) -> bool {
        if ["max(", "clamp(", "smoothstep(", "exp("]
            .iter()
            .any(|prefix| base.starts_with(prefix))
        {
            return true;
        }
        // Variável local cujo valor vem de clamp/smoothstep/exp.
        let is_ident = !base.is_empty()
            && base
                .bytes()
                .all(|b| matches!(b, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_'));
        if !is_ident {
            return false;
        }
        frag.lines().any(|line| {
            let trimmed = line.trim();
            let Some(rest) = trimmed.strip_prefix(&format!("float {base}")) else {
                return false;
            };
            let rhs = rest.trim_start().strip_prefix('=').map(str::trim_start);
            rhs.is_some_and(|expr| {
                ["clamp(", "smoothstep(", "exp("]
                    .iter()
                    .any(|prefix| expr.starts_with(prefix))
            })
        })
    }

    #[test]
    fn backdrop_shaders_avoid_pow_squaring_and_guard_all_pow_bases() {
        let common = include_str!("shaders/common.glsl");
        assert!(
            common.contains("bd_sq("),
            "common.glsl deve expor bd_sq(float)"
        );
        assert!(
            extract_pow_args(common).is_empty(),
            "common.glsl não deve chamar pow()"
        );

        let mut shader_count = 0usize;
        for spec in catalog::BUILTINS {
            let BackdropKind::Shader { frag, .. } = spec.kind else {
                continue;
            };
            shader_count += 1;
            for (base, exp) in extract_pow_args(frag) {
                assert!(
                    exp != "2.0" && exp != "2",
                    "shader '{}' usa pow({base}, {exp}); substitua por bd_sq(...) para evitar NaN em GLSL quando base < 0",
                    spec.id
                );
                assert!(
                    is_guarded_non_negative(frag, &base),
                    "shader '{}' passa base possivelmente negativa `{base}` para pow(..., {exp})",
                    spec.id
                );
            }
        }
        assert!(
            shader_count >= 10,
            "esperava ao menos 10 shaders no catálogo"
        );
    }

    #[test]
    fn prop_r5_z6_1_backdrop_shaders_and_pow_guard_classifier_reject_unsafe_pow() {
        // 1. Invariante global em todos os shaders embutidos.
        let common = include_str!("shaders/common.glsl");
        assert!(common.contains("bd_sq("));
        assert!(extract_pow_args(common).is_empty());
        for spec in catalog::BUILTINS {
            let BackdropKind::Shader { frag, .. } = spec.kind else {
                continue;
            };
            for (base, exp) in extract_pow_args(frag) {
                assert!(exp != "2.0" && exp != "2", "shader {}", spec.id);
                assert!(is_guarded_non_negative(frag, &base), "shader {}", spec.id);
            }
        }

        // 2. Propriedade sobre trechos GLSL sintéticos: pow(..., 2.0) / base sem guarda devem ser detectados;
        //    bases protegidas por max/clamp/smoothstep/exp ou bd_sq(...) devem passar.
        crate::prop_harness::check_no_shrink(
            "prop_r5_z6_1_shader_pow_guard",
            128,
            |r| {
                let var = format!("v_{}", r.range(100, 999));
                let signed_offset = format!("{var} - 0.5");
                let guard_fn = *r.pick(&["max(", "clamp(", "smoothstep(", "exp("]);
                let exp = *r.pick(&["2.0", "2", "1.5", "3.0"]);
                let mode = r.usize(4);
                (var, signed_offset, guard_fn, exp, mode)
            },
            |(var, signed_offset, guard_fn, exp, mode)| {
                let (frag, expect_safe) = match mode {
                    // Modo 0: pow com expoente 2.0 sobre offset potencialmente negativo (inseguro)
                    0 => (
                        format!("void main() {{ float y = pow({signed_offset}, 2.0); }}"),
                        false,
                    ),
                    // Modo 1: pow sobre base sem guarda (inseguro mesmo com outro expoente)
                    1 => (
                        format!("void main() {{ float y = pow({signed_offset}, {exp}); }}"),
                        false,
                    ),
                    // Modo 2: bd_sq(...) com qualquer offset assinado (seguro, sem pow)
                    2 => (
                        format!("void main() {{ float y = bd_sq({signed_offset}); }}"),
                        true,
                    ),
                    // Modo 3: variável local inicializada por clamp/smoothstep/exp + pow(..., != 2)
                    _ => {
                        let init = if *guard_fn == "max(" {
                            format!("max({signed_offset}, 0.0)")
                        } else if *guard_fn == "clamp(" {
                            format!("clamp({signed_offset}, 0.0, 1.0)")
                        } else if *guard_fn == "smoothstep(" {
                            format!("smoothstep(0.0, 1.0, {var})")
                        } else {
                            format!("exp(-{var})")
                        };
                        let non_sq_exp = if *exp == "2.0" || *exp == "2" {
                            "2.5"
                        } else {
                            *exp
                        };
                        let expr = if *guard_fn == "max(" {
                            format!("void main() {{ float y = pow({init}, {non_sq_exp}); }}")
                        } else {
                            format!(
                                "void main() {{\n    float {var} = {init};\n    float y = pow({var}, {non_sq_exp});\n}}"
                            )
                        };
                        (expr, true)
                    }
                };

                let args = extract_pow_args(&frag);
                let safe = args
                    .iter()
                    .all(|(b, e)| e != "2.0" && e != "2" && is_guarded_non_negative(&frag, b));
                if safe != expect_safe {
                    return Err(format!(
                        "classifier mismatch (expected safe={expect_safe}, got {safe}) for:\n{frag}"
                    ));
                }
                Ok(())
            },
        );
    }
}
