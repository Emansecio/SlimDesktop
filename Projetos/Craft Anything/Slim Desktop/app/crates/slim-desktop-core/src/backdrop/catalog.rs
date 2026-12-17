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
pub enum BackdropTone {
    /// Já se adapta nativamente aos temas claro e escuro.
    Adaptive,
    /// Arte pensada primeiro para o tema escuro.
    DarkFirst,
    /// Arte pensada primeiro para o tema claro.
    LightFirst,
}

#[derive(Clone, Copy, Debug)]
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
        bytes: &'static [u8],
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
        id: "ascii-espectro",
        name: "ASCII Espectro",
        category: BackdropCategory::Animated,
        tone: BackdropTone::Adaptive,
        kind: BackdropKind::Shader {
            frag: include_str!("shaders/ascii_espectro.frag"),
            preview_time: 5.4,
        },
    },
    BackdropSpec {
        id: "ascii-aurora",
        name: "ASCII Aurora",
        category: BackdropCategory::Animated,
        tone: BackdropTone::Adaptive,
        kind: BackdropKind::Shader {
            frag: include_str!("shaders/ascii_aurora.frag"),
            preview_time: 4.6,
        },
    },
    BackdropSpec {
        id: "ascii-solar",
        name: "ASCII Solar",
        category: BackdropCategory::Animated,
        tone: BackdropTone::Adaptive,
        kind: BackdropKind::Shader {
            frag: include_str!("shaders/ascii_solar.frag"),
            preview_time: 5.0,
        },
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
    BackdropSpec {
        id: "cobalto",
        name: "Matriz Azul",
        category: BackdropCategory::Animated,
        tone: BackdropTone::Adaptive,
        kind: BackdropKind::Shader {
            frag: include_str!("shaders/cobalto.frag"),
            preview_time: 4.5,
        },
    },
    BackdropSpec {
        id: "brasa",
        name: "Brasa",
        category: BackdropCategory::Animated,
        tone: BackdropTone::Adaptive,
        kind: BackdropKind::Shader {
            frag: include_str!("shaders/brasa.frag"),
            preview_time: 3.6,
        },
    },
    BackdropSpec {
        id: "orbita-rgb",
        name: "Órbita RGB",
        category: BackdropCategory::Animated,
        tone: BackdropTone::Adaptive,
        kind: BackdropKind::Shader {
            frag: include_str!("shaders/orbita_rgb.frag"),
            preview_time: 4.0,
        },
    },
    BackdropSpec {
        id: "glacial",
        name: "Glacial",
        category: BackdropCategory::Animated,
        tone: BackdropTone::Adaptive,
        kind: BackdropKind::Shader {
            frag: include_str!("shaders/glacial.frag"),
            preview_time: 4.4,
        },
    },
    BackdropSpec {
        id: "citrico",
        name: "Cítrico",
        category: BackdropCategory::Animated,
        tone: BackdropTone::Adaptive,
        kind: BackdropKind::Shader {
            frag: include_str!("shaders/citrico.frag"),
            preview_time: 3.5,
        },
    },
    BackdropSpec {
        id: "refracao",
        name: "Refração",
        category: BackdropCategory::Animated,
        tone: BackdropTone::Adaptive,
        kind: BackdropKind::Shader {
            frag: include_str!("shaders/refracao.frag"),
            preview_time: 3.2,
        },
    },
    BackdropSpec {
        id: "ondas-rubras",
        name: "Ondas Rubras",
        category: BackdropCategory::Animated,
        tone: BackdropTone::Adaptive,
        kind: BackdropKind::Shader {
            frag: include_str!("shaders/ondas_rubras.frag"),
            preview_time: 4.1,
        },
    },
    BackdropSpec {
        id: "terreno-menta",
        name: "Terreno Menta",
        category: BackdropCategory::Animated,
        tone: BackdropTone::Adaptive,
        kind: BackdropKind::Shader {
            frag: include_str!("shaders/terreno_menta.frag"),
            preview_time: 3.9,
        },
    },
    BackdropSpec {
        id: "crepusculo",
        name: "Crepúsculo",
        category: BackdropCategory::Animated,
        tone: BackdropTone::Adaptive,
        kind: BackdropKind::Shader {
            frag: include_str!("shaders/crepusculo.frag"),
            preview_time: 4.8,
        },
    },
    BackdropSpec {
        id: "ciano-estriado",
        name: "Ciano Estriado",
        category: BackdropCategory::Animated,
        tone: BackdropTone::Adaptive,
        kind: BackdropKind::Shader {
            frag: include_str!("shaders/ciano_estriado.frag"),
            preview_time: 3.4,
        },
    },
    BackdropSpec {
        id: "ceu-halftone",
        name: "Nuvens Reticuladas",
        category: BackdropCategory::Static,
        tone: BackdropTone::LightFirst,
        kind: BackdropKind::Image {
            bytes: include_bytes!("../../../../assets/wallpapers/ceu-halftone.jpg"),
            focal_point: [0.5, 0.45],
        },
    },
    BackdropSpec {
        id: "alvorada-orbital",
        name: "Alvorada Orbital",
        category: BackdropCategory::Static,
        tone: BackdropTone::DarkFirst,
        kind: BackdropKind::Image {
            bytes: include_bytes!("../../../../assets/wallpapers/alvorada-orbital.jpg"),
            focal_point: [0.5, 0.58],
        },
    },
    BackdropSpec {
        id: "ceu-vermelhao",
        name: "Céu Vermelhão",
        category: BackdropCategory::Static,
        tone: BackdropTone::LightFirst,
        kind: BackdropKind::Image {
            bytes: include_bytes!("../../../../assets/wallpapers/ceu-vermelhao.jpg"),
            focal_point: [0.55, 0.52],
        },
    },
    BackdropSpec {
        id: "nuvem-dourada",
        name: "Nuvem Dourada",
        category: BackdropCategory::Static,
        tone: BackdropTone::DarkFirst,
        kind: BackdropKind::Image {
            bytes: include_bytes!("../../../../assets/wallpapers/nuvem-dourada.jpg"),
            focal_point: [0.5, 0.50],
        },
    },
    BackdropSpec {
        id: "gravura-dolar",
        name: "Gravura Dólar",
        category: BackdropCategory::Static,
        tone: BackdropTone::LightFirst,
        kind: BackdropKind::Image {
            bytes: include_bytes!("../../../../assets/wallpapers/gravura-dolar.jpg"),
            focal_point: [0.5, 0.48],
        },
    },
    BackdropSpec {
        id: "mirante-solar",
        name: "Mirante Solar",
        category: BackdropCategory::Static,
        tone: BackdropTone::LightFirst,
        kind: BackdropKind::Image {
            bytes: include_bytes!("../../../../assets/wallpapers/mirante-solar.jpg"),
            focal_point: [0.46, 0.52],
        },
    },
    BackdropSpec {
        id: "enseada-serena",
        name: "Enseada Serena",
        category: BackdropCategory::Static,
        tone: BackdropTone::DarkFirst,
        kind: BackdropKind::Image {
            bytes: include_bytes!("../../../../assets/wallpapers/enseada-serena.jpg"),
            focal_point: [0.5, 0.54],
        },
    },
    BackdropSpec {
        id: "luz-eterea",
        name: "Luz Etérea",
        category: BackdropCategory::Static,
        tone: BackdropTone::DarkFirst,
        kind: BackdropKind::Image {
            bytes: include_bytes!("../../../../assets/wallpapers/luz-eterea.jpg"),
            focal_point: [0.5, 0.58],
        },
    },
    BackdropSpec {
        id: "pulso-cobalto",
        name: "Pulso Cobalto",
        category: BackdropCategory::Static,
        tone: BackdropTone::DarkFirst,
        kind: BackdropKind::Image {
            bytes: include_bytes!("../../../../assets/wallpapers/pulso-cobalto.jpg"),
            focal_point: [0.5, 0.68],
        },
    },
    BackdropSpec {
        id: "crepusculo-violeta",
        name: "Crepúsculo Violeta",
        category: BackdropCategory::Static,
        tone: BackdropTone::DarkFirst,
        kind: BackdropKind::Image {
            bytes: include_bytes!("../../../../assets/wallpapers/crepusculo-violeta.jpg"),
            focal_point: [0.52, 0.54],
        },
    },
];

pub fn find_builtin(id: &str) -> Option<&'static BackdropSpec> {
    BUILTINS.iter().find(|s| s.id == id)
}

pub fn default_spec() -> &'static BackdropSpec {
    &BUILTINS[0]
}
