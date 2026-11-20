//! Catálogo declarativo de fundos embutidos. Para adicionar um novo papel de parede animado ou
//! estático, basta acrescentar o shader (`.frag`) ou a imagem (`assets/wallpapers/`) e registrar
//! uma entrada em `BUILTINS` — sem mexer na lógica das telas ou das Configurações.

use crate::store::DEFAULT_BACKDROP_ID;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackdropCategory {
    Minimal,
    Animated,
    Static,
    Custom,
}

impl BackdropCategory {
    pub fn label(self) -> &'static str {
        match self {
            BackdropCategory::Minimal => "Simples",
            BackdropCategory::Animated => "Animados",
            BackdropCategory::Static => "Estáticos",
            BackdropCategory::Custom => "Meus",
        }
    }
}

/// Dica de luminosidade para ajustar o véu de contraste quando o tema (claro/escuro) muda.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub enum BackdropTone {
    /// Já se adapta nativamente aos temas claro e escuro.
    Adaptive,
    /// Arte pensada primeiro para o tema escuro.
    DarkFirst,
    /// Arte pensada primeiro para o tema claro.
    LightFirst,
}

#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
pub enum BackdropKind {
    /// Cor sólida `p.page` em todas as telas.
    Solid,
    /// Brilho radial sutil do Slim Desktop na tela de nova sessão (cor sólida na conversa).
    MeshGlow,
    /// Fragment shader OpenGL (`egui_glow`) usando o contrato de `shaders/common.glsl`.
    Shader {
        frag: &'static str,
        /// Instante (s) usado para miniatura e capturas determinísticas.
        preview_time: f32,
    },
    /// Imagem embutida (WebP/PNG/JPG) com ponto focal `[fx, fy]` (0..1) para crop `cover`.
    Image {
        dark: &'static [u8],
        light: Option<&'static [u8]>,
        focal_point: [f32; 2],
    },
}

#[derive(Clone, Copy, Debug)]
pub struct BackdropSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub category: BackdropCategory,
    pub tone: BackdropTone,
    pub kind: BackdropKind,
}

impl BackdropSpec {
    pub fn is_animated(&self) -> bool {
        matches!(self.kind, BackdropKind::Shader { .. })
    }
}

pub const BUILTINS: &[BackdropSpec] = &[
    BackdropSpec {
        id: DEFAULT_BACKDROP_ID,
        name: "Clássico",
        category: BackdropCategory::Minimal,
        tone: BackdropTone::Adaptive,
        kind: BackdropKind::MeshGlow,
    },
    BackdropSpec {
        id: "none",
        name: "Sólido",
        category: BackdropCategory::Minimal,
        tone: BackdropTone::Adaptive,
        kind: BackdropKind::Solid,
    },
    BackdropSpec {
        id: "antigravity",
        name: "Antigravity",
        category: BackdropCategory::Animated,
        tone: BackdropTone::Adaptive,
        kind: BackdropKind::Shader {
            frag: include_str!("shaders/antigravity.frag"),
            preview_time: 6.5,
        },
    },
    BackdropSpec {
        id: "prisma",
        name: "Prisma",
        category: BackdropCategory::Animated,
        tone: BackdropTone::Adaptive,
        kind: BackdropKind::Shader {
            frag: include_str!("shaders/prisma.frag"),
            preview_time: 4.2,
        },
    },
    BackdropSpec {
        id: "vortice",
        name: "Vórtice",
        category: BackdropCategory::Animated,
        tone: BackdropTone::Adaptive,
        kind: BackdropKind::Shader {
            frag: include_str!("shaders/vortice.frag"),
            preview_time: 3.0,
        },
    },
    BackdropSpec {
        id: "espectro",
        name: "Espectro",
        category: BackdropCategory::Animated,
        tone: BackdropTone::Adaptive,
        kind: BackdropKind::Shader {
            frag: include_str!("shaders/espectro.frag"),
            preview_time: 2.5,
        },
    },
    BackdropSpec {
        id: "lavanda",
        name: "Lavanda",
        category: BackdropCategory::Animated,
        tone: BackdropTone::Adaptive,
        kind: BackdropKind::Shader {
            frag: include_str!("shaders/lavanda.frag"),
            preview_time: 3.8,
        },
    },
    BackdropSpec {
        id: "halftone",
        name: "Matriz Prata",
        category: BackdropCategory::Animated,
        tone: BackdropTone::Adaptive,
        kind: BackdropKind::Shader {
            frag: include_str!("shaders/halftone.frag"),
            preview_time: 4.5,
        },
    },
    BackdropSpec {
        id: "ambar",
        name: "Matriz Laranja",
        category: BackdropCategory::Animated,
        tone: BackdropTone::Adaptive,
        kind: BackdropKind::Shader {
            frag: include_str!("shaders/ambar.frag"),
            preview_time: 4.5,
        },
    },
    BackdropSpec {
        id: "nebula",
        name: "Nebula",
        category: BackdropCategory::Animated,
        tone: BackdropTone::Adaptive,
        kind: BackdropKind::Shader {
            frag: include_str!("shaders/nebula.frag"),
            preview_time: 5.2,
        },
    },
];

pub fn find_builtin(id: &str) -> Option<&'static BackdropSpec> {
    BUILTINS.iter().find(|s| s.id == id)
}

pub fn default_spec() -> &'static BackdropSpec {
    &BUILTINS[0]
}
