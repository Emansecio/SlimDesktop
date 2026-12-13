//! Motor de imagens raster (PNG, JPEG e WebP) para papéis de parede estáticos embutidos ou
//! importados pelo usuário. Decodifica e aplica desfoque em thread separada para nunca travar a UI,
//! e desenha com `object-fit: cover` respeitando o ponto focal da arte.

use crate::store::BackdropBlur;
use eframe::egui::{self, Color32, CornerRadius, Rect, TextureHandle, TextureOptions, pos2};
use image::imageops::FilterType;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};

/// Lado máximo ao carregar um papel de parede para exibição em tela cheia.
const FULL_MAX_SIDE: u32 = 2560;
/// Tamanho máximo das miniaturas na grade de Configurações (16:10 Retina).
const THUMB_MAX_W: u32 = 320;
const THUMB_MAX_H: u32 = 200;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ImageSource {
    StaticBytes(&'static [u8]),
    File(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CacheKey {
    source_id: String,
    blur: u8,
    thumb: bool,
}

struct LoadedImage {
    key: CacheKey,
    image: Option<egui::ColorImage>,
}

const MAX_FULL_TEXTURES: usize = 1;

pub struct ImageEngine {
    textures: HashMap<CacheKey, Option<(TextureHandle, [usize; 2])>>,
    full_order: std::collections::VecDeque<CacheKey>,
    inflight: HashSet<CacheKey>,
    tx: Sender<LoadedImage>,
    rx: Receiver<LoadedImage>,
}

impl ImageEngine {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            textures: HashMap::new(),
            full_order: std::collections::VecDeque::new(),
            inflight: HashSet::new(),
            tx,
            rx,
        }
    }

    /// Recebe imagens recém-decodificadas pela thread de fundo e envia para a GPU (`TextureHandle`).
    pub fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(done) = self.rx.try_recv() {
            // Se `invalidate_prefix` removeu a chave enquanto decodificava, descarta o resultado
            // sem subir textura órfã para a GPU.
            if !self.inflight.remove(&done.key) {
                continue;
            }
            let is_full = !done.key.thumb;
            let entry = done.image.map(|img| {
                let size = img.size;
                let name = format!(
                    "backdrop:{}:{}:{}",
                    done.key.source_id, done.key.blur, done.key.thumb as u8
                );
                let tex = ctx.load_texture(name, img, TextureOptions::LINEAR);
                (tex, size)
            });
            let key = done.key;
            self.textures.insert(key.clone(), entry);
            if is_full {
                self.full_order.retain(|k| k != &key);
                self.full_order.push_back(key);
                while self.full_order.len() > MAX_FULL_TEXTURES {
                    if let Some(old) = self.full_order.pop_front() {
                        self.textures.remove(&old);
                    }
                }
            }
        }
    }

    pub fn invalidate_prefix(&mut self, prefix: &str) {
        let matches =
            |s: &str| s == prefix || s.strip_prefix(prefix).is_some_and(|r| r.starts_with(':'));
        self.textures.retain(|k, _| !matches(&k.source_id));
        self.full_order.retain(|k| !matches(&k.source_id));
        self.inflight.retain(|k| !matches(&k.source_id));
    }

    pub fn get_full(
        &mut self,
        ctx: &egui::Context,
        source_id: &str,
        source: ImageSource,
        blur: BackdropBlur,
    ) -> Option<(TextureHandle, [usize; 2])> {
        self.get_or_load(ctx, source_id, source, blur, false)
    }

    pub fn get_thumb(
        &mut self,
        ctx: &egui::Context,
        source_id: &str,
        source: ImageSource,
    ) -> Option<(TextureHandle, [usize; 2])> {
        self.get_or_load(ctx, source_id, source, BackdropBlur::None, true)
    }

    fn get_or_load(
        &mut self,
        ctx: &egui::Context,
        source_id: &str,
        source: ImageSource,
        blur: BackdropBlur,
        thumb: bool,
    ) -> Option<(TextureHandle, [usize; 2])> {
        let key = CacheKey {
            source_id: source_id.to_string(),
            blur: blur as u8,
            thumb,
        };
        if let Some(cached) = self.textures.get(&key) {
            return cached.clone();
        }
        #[cfg(test)]
        if matches!(source, ImageSource::StaticBytes(_)) {
            type StaticCache = std::sync::Mutex<HashMap<CacheKey, Option<egui::ColorImage>>>;
            static STATIC_DECODED: std::sync::OnceLock<StaticCache> = std::sync::OnceLock::new();
            let cache = STATIC_DECODED.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
            let img = {
                let guard = crate::util::lock_unpoisoned(cache);
                guard.get(&key).cloned()
            };
            let img = match img {
                Some(cached) => cached,
                None => {
                    let decoded = decode_and_prepare(&source, blur, thumb);
                    crate::util::lock_unpoisoned(cache).insert(key.clone(), decoded.clone());
                    decoded
                }
            };
            let entry = img.map(|image| {
                let size = image.size;
                let name = format!(
                    "backdrop:{}:{}:{}",
                    key.source_id, key.blur, key.thumb as u8
                );
                let tex = ctx.load_texture(name, image, TextureOptions::LINEAR);
                (tex, size)
            });
            self.textures.insert(key.clone(), entry.clone());
            if !thumb {
                self.full_order.retain(|k| k != &key);
                self.full_order.push_back(key);
                while self.full_order.len() > MAX_FULL_TEXTURES {
                    if let Some(old) = self.full_order.pop_front() {
                        self.textures.remove(&old);
                    }
                }
            }
            return entry;
        }
        if self.inflight.insert(key.clone()) {
            let tx = self.tx.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let image = decode_and_prepare(&source, blur, thumb);
                let _ = tx.send(LoadedImage { key, image });
                ctx.request_repaint();
            });
        }
        None
    }
}

fn decode_and_prepare(
    source: &ImageSource,
    blur: BackdropBlur,
    thumb: bool,
) -> Option<egui::ColorImage> {
    let dyn_img = match source {
        ImageSource::StaticBytes(bytes) => image::load_from_memory(bytes).ok()?,
        ImageSource::File(path) => image::ImageReader::open(path)
            .ok()?
            .with_guessed_format()
            .ok()?
            .decode()
            .ok()?,
    };
    let (w, h) = (dyn_img.width(), dyn_img.height());
    if w == 0 || h == 0 {
        return None;
    }
    let (max_side, blur_radius) = match blur {
        BackdropBlur::None => (FULL_MAX_SIDE, 0),
        BackdropBlur::Soft => (960, 10),
        BackdropBlur::Strong => (480, 18),
    };
    let resized = if thumb {
        dyn_img.resize_to_fill(THUMB_MAX_W, THUMB_MAX_H, FilterType::Triangle)
    } else if w.max(h) > max_side {
        dyn_img.resize(max_side, max_side, FilterType::Triangle)
    } else {
        dyn_img
    };
    let mut rgba = resized.to_rgba8();
    if !thumb && blur_radius > 0 {
        box_blur_rgba(&mut rgba, blur_radius, 3);
    }
    let size = [rgba.width() as usize, rgba.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(
        size,
        rgba.as_raw(),
    ))
}

/// Uma passada 1D (horizontal ou vertical conforme `idx`) do box-blur separável.
fn blur_line(src: &[u8], dst: &mut [u8], len: usize, radius: usize, idx: impl Fn(usize) -> usize) {
    let span = (radius * 2 + 1) as u32;
    let mut acc = [0u32; 4];
    for d in -(radius as isize)..=(radius as isize) {
        let s = d.clamp(0, (len - 1) as isize) as usize;
        let p = idx(s);
        for c in 0..4 {
            acc[c] += u32::from(src[p + c]);
        }
    }
    for i in 0..len {
        let dst_p = idx(i);
        for c in 0..4 {
            dst[dst_p + c] = (acc[c] / span) as u8;
        }
        let out_i = (i as isize - radius as isize).clamp(0, (len - 1) as isize) as usize;
        let in_i = (i as isize + radius as isize + 1).clamp(0, (len - 1) as isize) as usize;
        let oi = idx(out_i);
        let ii = idx(in_i);
        for c in 0..4 {
            acc[c] = acc[c] + u32::from(src[ii + c]) - u32::from(src[oi + c]);
        }
    }
}

/// Desfoque separável (horizontal + vertical, `passes` vezes): 3 passadas aproximam bem um blur
/// gaussiano com custo O(pixels) independente do raio.
fn box_blur_rgba(img: &mut image::RgbaImage, radius: usize, passes: usize) {
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w == 0 || h == 0 || radius == 0 {
        return;
    }
    let raw: &mut [u8] = img.as_mut();
    let mut tmp = vec![0u8; raw.len()];
    for _ in 0..passes {
        for y in 0..h {
            blur_line(raw, &mut tmp, w, radius, |x| (y * w + x) * 4);
        }
        for x in 0..w {
            blur_line(&tmp, raw, h, radius, |y| (y * w + x) * 4);
        }
    }
}

/// UV para `object-fit: cover` respeitando o ponto focal `[fx, fy]` em 0..1.
fn cover_uv(rect: Rect, tex_size: [usize; 2], focal: [f32; 2]) -> Rect {
    let rw = rect.width().max(1.0);
    let rh = rect.height().max(1.0);
    let tw = tex_size[0].max(1) as f32;
    let th = tex_size[1].max(1) as f32;
    let rect_aspect = rw / rh;
    let tex_aspect = tw / th;
    let fx = focal[0].clamp(0.0, 1.0);
    let fy = focal[1].clamp(0.0, 1.0);
    if tex_aspect > rect_aspect {
        // Imagem mais larga que a área: recorta nas laterais.
        let keep = (rect_aspect / tex_aspect).clamp(0.0, 1.0);
        let pad = 1.0 - keep;
        let x0 = pad * fx;
        Rect::from_min_max(pos2(x0, 0.0), pos2(x0 + keep, 1.0))
    } else {
        // Imagem mais alta que a área: recorta em cima/embaixo.
        let keep = (tex_aspect / rect_aspect).clamp(0.0, 1.0);
        let pad = 1.0 - keep;
        let y0 = pad * fy;
        Rect::from_min_max(pos2(0.0, y0), pos2(1.0, y0 + keep))
    }
}

/// Desenha uma textura com recorte `cover` e cantos arredondados reais.
pub fn paint_textured_rect(
    painter: &egui::Painter,
    rect: Rect,
    radius: u8,
    tex: &TextureHandle,
    tex_size: [usize; 2],
    focal: [f32; 2],
) {
    let uv = cover_uv(rect, tex_size, focal);
    let shape = egui::epaint::RectShape::filled(rect, CornerRadius::same(radius), Color32::WHITE)
        .with_texture(tex.id(), uv);
    painter.add(shape);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalidate_prefix_does_not_evict_sibling_user_ids() {
        let mut eng = ImageEngine::new();
        eng.textures.insert(
            CacheKey {
                source_id: "user:123".into(),
                blur: 0,
                thumb: false,
            },
            None,
        );
        eng.textures.insert(
            CacheKey {
                source_id: "user:123:dark".into(),
                blur: 0,
                thumb: true,
            },
            None,
        );
        eng.textures.insert(
            CacheKey {
                source_id: "user:123-1".into(),
                blur: 0,
                thumb: false,
            },
            None,
        );
        eng.inflight.insert(CacheKey {
            source_id: "user:123".into(),
            blur: 0,
            thumb: false,
        });
        eng.inflight.insert(CacheKey {
            source_id: "user:123-1".into(),
            blur: 0,
            thumb: false,
        });

        eng.invalidate_prefix("user:123");

        assert!(!eng.textures.contains_key(&CacheKey {
            source_id: "user:123".into(),
            blur: 0,
            thumb: false
        }));
        assert!(!eng.textures.contains_key(&CacheKey {
            source_id: "user:123:dark".into(),
            blur: 0,
            thumb: true
        }));
        assert!(eng.textures.contains_key(&CacheKey {
            source_id: "user:123-1".into(),
            blur: 0,
            thumb: false
        }));
        assert!(eng.inflight.contains(&CacheKey {
            source_id: "user:123-1".into(),
            blur: 0,
            thumb: false
        }));
        assert_eq!(eng.inflight.len(), 1);
    }

    #[test]
    fn cover_uv_preserves_aspect_and_honors_focal_point() {
        let wide = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(1600.0, 800.0));
        // Imagem quadrada em viewport 2:1 -> mantém 100% da largura e 50% da altura.
        let center = cover_uv(wide, [1000, 1000], [0.5, 0.5]);
        assert!((center.width() - 1.0).abs() < 1e-4);
        assert!((center.height() - 0.5).abs() < 1e-4);
        assert!((center.top() - 0.25).abs() < 1e-4);

        // Ponto focal na base (0.5, 1.0) -> mostra a metade inferior.
        let bottom = cover_uv(wide, [1000, 1000], [0.5, 1.0]);
        assert!((bottom.top() - 0.5).abs() < 1e-4);
        assert!((bottom.bottom() - 1.0).abs() < 1e-4);
    }

    #[test]
    fn decode_and_prepare_handles_mismatched_extension_and_extensionless_files() {
        let dir = crate::util::TestDir::new("img-mismatch");
        let img = image::RgbImage::from_pixel(16, 12, image::Rgb([40, 120, 200]));

        let mismatched = dir.join("mismatched.png");
        img.save_with_format(&mismatched, image::ImageFormat::Jpeg)
            .unwrap();

        let extensionless = dir.join("sem_extensao");
        img.save_with_format(&extensionless, image::ImageFormat::WebP)
            .unwrap();

        let wp_dir = dir.join("wallpapers");
        let mut store = super::super::user_store::UserWallpapers::load(wp_dir);

        for src in [&mismatched, &extensionless] {
            let added = store.import(src).unwrap();
            let path = store.path_of(&added);

            let full =
                decode_and_prepare(&ImageSource::File(path.clone()), BackdropBlur::None, false)
                    .expect("decodificação completa deve usar magic bytes");
            assert_eq!(full.size, [16, 12]);

            let thumb = decode_and_prepare(&ImageSource::File(path), BackdropBlur::None, true)
                .expect("decodificação de miniatura deve usar magic bytes");
            assert_eq!(thumb.size, [THUMB_MAX_W as usize, THUMB_MAX_H as usize]);
        }
    }

    #[test]
    fn prop_r3_z6_3_decode_and_prepare_matches_magic_bytes_across_formats_and_extensions() {
        const FORMATS: [image::ImageFormat; 3] = [
            image::ImageFormat::Png,
            image::ImageFormat::Jpeg,
            image::ImageFormat::WebP,
        ];
        const EXTS: [&str; 5] = ["", ".png", ".jpg", ".webp", ".bin"];

        crate::prop_harness::check_no_shrink(
            "prop_r3_z6_3_decode_magic_bytes",
            32,
            |r| {
                let w = r.range(4, 32) as u32;
                let h = r.range(4, 32) as u32;
                let rgb = [r.usize(256) as u8, r.usize(256) as u8, r.usize(256) as u8];
                let fmt_idx = r.usize(FORMATS.len());
                let ext = (*r.pick(&EXTS)).to_string();
                let blur = *r.pick(&[BackdropBlur::None, BackdropBlur::Soft, BackdropBlur::Strong]);
                let stem = r.ident(8);
                (w, h, rgb, fmt_idx, ext, blur, stem)
            },
            |(w, h, rgb, fmt_idx, ext, blur, stem)| {
                let dir = crate::util::TestDir::new("prop-r3-z6-3");
                let img = image::RgbImage::from_pixel(*w, *h, image::Rgb(*rgb));
                let src = dir.join(format!("{stem}{ext}"));
                img.save_with_format(&src, FORMATS[*fmt_idx])
                    .map_err(|e| format!("save_with_format failed: {e}"))?;

                let wp_dir = dir.join("wallpapers");
                let mut store = super::super::user_store::UserWallpapers::load(wp_dir);
                let added = store
                    .import(&src)
                    .map_err(|e| format!("UserWallpapers::import rejected valid image: {e}"))?;
                let path = store.path_of(&added);

                let full = decode_and_prepare(&ImageSource::File(path.clone()), *blur, false)
                    .ok_or_else(|| "decode_and_prepare(full) returned None".to_string())?;
                if full.size != [*w as usize, *h as usize] {
                    return Err(format!(
                        "unexpected full size {:?}, expected [{w}, {h}]",
                        full.size
                    ));
                }

                let thumb = decode_and_prepare(&ImageSource::File(path), *blur, true)
                    .ok_or_else(|| "decode_and_prepare(thumb) returned None".to_string())?;
                if thumb.size != [THUMB_MAX_W as usize, THUMB_MAX_H as usize] {
                    return Err(format!("unexpected thumb size {:?}", thumb.size));
                }
                Ok(())
            },
        );
    }
}
