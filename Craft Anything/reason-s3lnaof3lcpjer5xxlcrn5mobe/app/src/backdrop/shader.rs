//! Motor OpenGL (`egui_glow`) para fundos procedurais. Compila cada shader sob demanda uma única
//! vez, desenha via triângulo full-screen (sem buffers de vértice) e gera miniaturas offscreen
//! via FBO para o seletor em Configurações.

use eframe::egui;
use eframe::egui_glow::{self, ShaderVersion};
use eframe::glow::{self, HasContext};
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const COMMON_GLSL: &str = include_str!("shaders/common.glsl");

const VERTEX_GLSL_BODY: &str = r#"
#if NEW_SHADER_INTERFACE
    out vec2 v_uv;
#else
    varying vec2 v_uv;
#endif

void main() {
    // Triângulo grande que cobre [-1, 1] sem precisar de VBO.
    vec2 pos = vec2(
        (gl_VertexID == 1) ? 3.0 : -1.0,
        (gl_VertexID == 2) ? 3.0 : -1.0
    );
    gl_Position = vec4(pos, 0.0, 1.0);
    // (0,0) no topo esquerdo e (1,1) embaixo à direita, igual ao sistema do egui.
    v_uv = vec2(pos.x * 0.5 + 0.5, 0.5 - pos.y * 0.5);
}
"#;

#[derive(Clone, Copy, Debug)]
pub struct ShaderUniforms {
    pub time: f32,
    pub dark: f32,
    pub intensity: f32,
    pub page_color: [f32; 3],
    pub in_session: f32,
    pub agent_state: f32,
    pub beat: [f32; 4],
}

struct CompiledProgram {
    program: glow::Program,
    u_resolution: Option<glow::UniformLocation>,
    u_time: Option<glow::UniformLocation>,
    u_dark: Option<glow::UniformLocation>,
    u_intensity: Option<glow::UniformLocation>,
    u_page_color: Option<glow::UniformLocation>,
    u_in_session: Option<glow::UniformLocation>,
    u_agent_state: Option<glow::UniformLocation>,
    u_beat: Option<glow::UniformLocation>,
}

impl CompiledProgram {
    unsafe fn bind_uniforms(
        &self,
        gl: &glow::Context,
        width_px: f32,
        height_px: f32,
        u: ShaderUniforms,
    ) {
        unsafe {
            if let Some(loc) = &self.u_resolution {
                gl.uniform_2_f32(Some(loc), width_px.max(1.0), height_px.max(1.0));
            }
            if let Some(loc) = &self.u_time {
                gl.uniform_1_f32(Some(loc), u.time);
            }
            if let Some(loc) = &self.u_dark {
                gl.uniform_1_f32(Some(loc), u.dark);
            }
            if let Some(loc) = &self.u_intensity {
                gl.uniform_1_f32(Some(loc), u.intensity);
            }
            if let Some(loc) = &self.u_page_color {
                gl.uniform_3_f32(Some(loc), u.page_color[0], u.page_color[1], u.page_color[2]);
            }
            if let Some(loc) = &self.u_in_session {
                gl.uniform_1_f32(Some(loc), u.in_session);
            }
            if let Some(loc) = &self.u_agent_state {
                gl.uniform_1_f32(Some(loc), u.agent_state);
            }
            if let Some(loc) = &self.u_beat {
                gl.uniform_4_f32(Some(loc), u.beat[0], u.beat[1], u.beat[2], u.beat[3]);
            }
        }
    }
}

pub struct ShaderEngine {
    vao: Option<glow::VertexArray>,
    programs: HashMap<&'static str, Result<CompiledProgram, String>>,
}

const THUMB_W: usize = 288;
const THUMB_H: usize = 180;

unsafe fn draw_fullscreen(
    gl: &glow::Context,
    prog: &CompiledProgram,
    vao: Option<glow::VertexArray>,
    w: f32,
    h: f32,
    u: ShaderUniforms,
) {
    unsafe {
        gl.disable(glow::DEPTH_TEST);
        gl.disable(glow::CULL_FACE);
        gl.disable(glow::BLEND);
        gl.use_program(Some(prog.program));
        prog.bind_uniforms(gl, w, h, u);
        gl.bind_vertex_array(vao);
        gl.draw_arrays(glow::TRIANGLES, 0, 3);
        gl.bind_vertex_array(None);
        gl.use_program(None);
    }
}

impl ShaderEngine {
    pub fn new() -> Self {
        Self {
            vao: None,
            programs: HashMap::new(),
        }
    }

    pub fn has_failed(&self, id: &str) -> bool {
        self.programs.get(id).is_some_and(Result::is_err)
    }

    fn ensure_vao(&mut self, gl: &glow::Context) -> Option<glow::VertexArray> {
        if self.vao.is_none() {
            // OpenGL Core Profile exige um VAO vinculado mesmo sem atributos de vértice.
            self.vao = unsafe { gl.create_vertex_array().ok() };
        }
        self.vao
    }

    fn get_or_compile(
        &mut self,
        gl: &glow::Context,
        id: &'static str,
        frag_body: &'static str,
    ) -> Option<&CompiledProgram> {
        if !self.programs.contains_key(id) {
            let res = unsafe { compile_program(gl, frag_body) };
            if let Err(err) = &res {
                eprintln!("backdrop shader '{id}' falhou ao compilar: {err}");
            }
            self.programs.insert(id, res);
        }
        self.programs.get(id).and_then(|r| r.as_ref().ok())
    }

    /// Desenha o shader no viewport atual (o `egui_glow` já configurou viewport e scissor).
    pub fn draw(
        &mut self,
        gl: &glow::Context,
        id: &'static str,
        frag_body: &'static str,
        width_px: f32,
        height_px: f32,
        u: ShaderUniforms,
    ) -> bool {
        let vao = self.ensure_vao(gl);
        let Some(prog) = self.get_or_compile(gl, id, frag_body) else {
            return false;
        };
        unsafe {
            draw_fullscreen(gl, prog, vao, width_px, height_px, u);
        }
        true
    }

    /// Renderiza o shader fora da tela em um FBO `w×h` e devolve a imagem pronta para virar
    /// `TextureHandle` (miniatura com cantos arredondados reais no seletor de Configurações).
    pub fn render_offscreen(
        &mut self,
        gl: &glow::Context,
        id: &'static str,
        frag_body: &'static str,
        w: usize,
        h: usize,
        u: ShaderUniforms,
    ) -> Option<egui::ColorImage> {
        let vao = self.ensure_vao(gl);
        self.get_or_compile(gl, id, frag_body)?;
        unsafe {
            let prev_fbo = gl.get_parameter_i32(glow::DRAW_FRAMEBUFFER_BINDING);
            let prev_scissor = gl.is_enabled(glow::SCISSOR_TEST);
            gl.active_texture(glow::TEXTURE0);
            let fbo = gl.create_framebuffer().ok()?;
            let Ok(tex) = gl.create_texture() else {
                gl.delete_framebuffer(fbo);
                return None;
            };
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                glow::LINEAR as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAG_FILTER,
                glow::LINEAR as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_S,
                glow::CLAMP_TO_EDGE as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_T,
                glow::CLAMP_TO_EDGE as i32,
            );
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                w as i32,
                h as i32,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(tex),
                0,
            );

            let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
            let mut image = None;
            if status == glow::FRAMEBUFFER_COMPLETE {
                gl.draw_buffer(glow::COLOR_ATTACHMENT0);
                gl.read_buffer(glow::COLOR_ATTACHMENT0);
                gl.disable(glow::SCISSOR_TEST);
                gl.viewport(0, 0, w as i32, h as i32);
                if let Some(prog) = self.programs.get(id).and_then(|r| r.as_ref().ok()) {
                    draw_fullscreen(gl, prog, vao, w as f32, h as f32, u);

                    gl.bind_buffer(glow::PIXEL_PACK_BUFFER, None);
                    gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
                    let mut bytes = vec![0u8; w * h * 4];
                    gl.read_pixels(
                        0,
                        0,
                        w as i32,
                        h as i32,
                        glow::RGBA,
                        glow::UNSIGNED_BYTE,
                        glow::PixelPackData::Slice(Some(&mut bytes)),
                    );
                    gl.pixel_store_i32(glow::PACK_ALIGNMENT, 4);
                    // OpenGL lê de baixo para cima; inverte verticalmente para o sistema do egui.
                    let row_bytes = w * 4;
                    let mut flipped = Vec::with_capacity(bytes.len());
                    for row in bytes.chunks_exact(row_bytes).rev() {
                        flipped.extend_from_slice(row);
                    }
                    image = Some(egui::ColorImage::from_rgba_unmultiplied([w, h], &flipped));
                }
            } else {
                eprintln!("backdrop thumb FBO incompleto para '{id}': 0x{status:x}");
            }

            let restore = NonZeroU32::new(prev_fbo.max(0) as u32).map(glow::NativeFramebuffer);
            gl.bind_framebuffer(glow::FRAMEBUFFER, restore);
            if prev_scissor {
                gl.enable(glow::SCISSOR_TEST);
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.delete_texture(tex);
            gl.delete_framebuffer(fbo);
            image
        }
    }

    pub fn destroy(&mut self, gl: &glow::Context) {
        unsafe {
            for (_, prog) in self.programs.drain() {
                if let Ok(p) = prog {
                    gl.delete_program(p.program);
                }
            }
            if let Some(vao) = self.vao.take() {
                gl.delete_vertex_array(vao);
            }
        }
    }
}

unsafe fn compile_program(gl: &glow::Context, frag_body: &str) -> Result<CompiledProgram, String> {
    let ver = ShaderVersion::get(gl);
    let iface = if ver.is_new_shader_interface() {
        "#define NEW_SHADER_INTERFACE 1\n"
    } else {
        "#define NEW_SHADER_INTERFACE 0\n"
    };
    let header = format!("{}{iface}", ver.version_declaration());
    let vert_src = format!("{header}{VERTEX_GLSL_BODY}");
    let frag_src = format!("{header}{COMMON_GLSL}\n{frag_body}");

    unsafe {
        let vert = compile_stage(gl, glow::VERTEX_SHADER, &vert_src)?;
        let frag = match compile_stage(gl, glow::FRAGMENT_SHADER, &frag_src) {
            Ok(s) => s,
            Err(e) => {
                gl.delete_shader(vert);
                return Err(e);
            }
        };
        let program = gl
            .create_program()
            .map_err(|e| format!("create_program: {e}"))?;
        gl.attach_shader(program, vert);
        gl.attach_shader(program, frag);
        gl.link_program(program);
        gl.detach_shader(program, vert);
        gl.detach_shader(program, frag);
        gl.delete_shader(vert);
        gl.delete_shader(frag);

        if !gl.get_program_link_status(program) {
            let log = gl.get_program_info_log(program);
            gl.delete_program(program);
            return Err(format!("link: {log}"));
        }

        let u_resolution = gl.get_uniform_location(program, "u_resolution");
        let u_time = gl.get_uniform_location(program, "u_time");
        let u_dark = gl.get_uniform_location(program, "u_dark");
        let u_intensity = gl.get_uniform_location(program, "u_intensity");
        let u_page_color = gl.get_uniform_location(program, "u_page_color");
        let u_in_session = gl.get_uniform_location(program, "u_in_session");
        let u_agent_state = gl.get_uniform_location(program, "u_agent_state");
        let u_beat = gl.get_uniform_location(program, "u_beat");

        Ok(CompiledProgram {
            program,
            u_resolution,
            u_time,
            u_dark,
            u_intensity,
            u_page_color,
            u_in_session,
            u_agent_state,
            u_beat,
        })
    }
}

unsafe fn compile_stage(gl: &glow::Context, stage: u32, src: &str) -> Result<glow::Shader, String> {
    unsafe {
        let shader = gl
            .create_shader(stage)
            .map_err(|e| format!("create_shader: {e}"))?;
        gl.shader_source(shader, src);
        gl.compile_shader(shader);
        if !gl.get_shader_compile_status(shader) {
            let log = gl.get_shader_info_log(shader);
            gl.delete_shader(shader);
            return Err(log);
        }
        Ok(shader)
    }
}

pub fn paint_shader_callback(
    engine: Arc<Mutex<ShaderEngine>>,
    rect: egui::Rect,
    id: &'static str,
    frag: &'static str,
    uniforms: ShaderUniforms,
) -> egui::PaintCallback {
    egui::PaintCallback {
        rect,
        callback: Arc::new(egui_glow::CallbackFn::new(move |info, painter| {
            let vp = info.viewport_in_pixels();
            if let Ok(mut eng) = engine.lock() {
                eng.draw(
                    painter.gl(),
                    id,
                    frag,
                    vp.width_px as f32,
                    vp.height_px as f32,
                    uniforms,
                );
            }
        })),
    }
}

pub struct ThumbJob {
    pub id: &'static str,
    pub frag: &'static str,
    pub dark: bool,
    pub uniforms: ShaderUniforms,
}

pub type PendingThumbsMap = Arc<Mutex<HashMap<(&'static str, bool), Option<egui::ColorImage>>>>;

/// Callback invisível (1×1 px fora da pintura da tela) que gera miniaturas faltantes via FBO
/// dentro do contexto OpenGL ativo e acorda o egui no quadro seguinte.
pub fn render_thumbs_callback(
    engine: Arc<Mutex<ShaderEngine>>,
    out: PendingThumbsMap,
    inflight: Arc<AtomicBool>,
    ctx: egui::Context,
    anchor: egui::Pos2,
    jobs: Vec<ThumbJob>,
) -> egui::PaintCallback {
    struct ResetInflight(Arc<AtomicBool>);
    impl Drop for ResetInflight {
        fn drop(&mut self) {
            self.0.store(false, Ordering::Release);
        }
    }
    let guard = ResetInflight(Arc::clone(&inflight));
    egui::PaintCallback {
        rect: egui::Rect::from_min_size(anchor, egui::vec2(1.0, 1.0)),
        callback: Arc::new(egui_glow::CallbackFn::new(move |_info, painter| {
            let _keep_guard = &guard;
            if let Ok(mut eng) = engine.lock() {
                for job in &jobs {
                    let img = eng.render_offscreen(
                        painter.gl(),
                        job.id,
                        job.frag,
                        THUMB_W,
                        THUMB_H,
                        job.uniforms,
                    );
                    if let Ok(mut map) = out.lock() {
                        map.insert((job.id, job.dark), img);
                    }
                }
            }
            inflight.store(false, Ordering::Release);
            ctx.request_repaint();
        })),
    }
}
