//! Papéis de parede importados pela pessoa: copiados para
//! `~/Library/Application Support/Slim Desktop/wallpapers/` (ou `SLIM_DESKTOP_HOME/wallpapers`)
//! para não quebrarem se o arquivo original for movido ou apagado.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const USER_PREFIX: &str = "user:";
/// Imagens maiores que 24 MB são recusadas na importação.
const MAX_IMPORT_BYTES: u64 = 24 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct UserWallpaper {
    /// Identificador completo com prefixo `"user:<slug>"`.
    pub id: String,
    pub name: String,
    /// Nome do arquivo dentro de `wallpapers/`.
    pub file: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Index {
    #[serde(default)]
    items: Vec<UserWallpaper>,
}

pub struct UserWallpapers {
    dir: PathBuf,
    items: Vec<UserWallpaper>,
}

impl UserWallpapers {
    pub fn load(dir: PathBuf) -> Self {
        let index_path = dir.join("index.json");
        let mut items = std::fs::read(&index_path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Index>(&b).ok())
            .map(|idx| idx.items)
            .unwrap_or_default();
        // Descarta entradas cujo arquivo sumiu do disco.
        items.retain(|it| dir.join(&it.file).is_file());
        Self { dir, items }
    }

    pub fn list(&self) -> &[UserWallpaper] {
        &self.items
    }

    pub fn find(&self, id: &str) -> Option<(&UserWallpaper, PathBuf)> {
        self.items
            .iter()
            .find(|it| it.id == id)
            .map(|it| (it, self.dir.join(&it.file)))
    }

    pub fn path_of(&self, item: &UserWallpaper) -> PathBuf {
        self.dir.join(&item.file)
    }

    /// Valida e importa uma imagem (PNG, JPG ou WebP) para a pasta do app.
    pub fn import(&mut self, src: &Path) -> Result<UserWallpaper, String> {
        let meta = std::fs::metadata(src)
            .map_err(|_| "Não consegui abrir a imagem escolhida.".to_string())?;
        if meta.len() > MAX_IMPORT_BYTES {
            return Err("A imagem é grande demais (limite de 24 MB).".into());
        }
        // Valida o cabeçalho/dimensões sem alocar o framebuffer inteiro de imagens grandes.
        image::ImageReader::open(src)
            .ok()
            .and_then(|r| r.with_guessed_format().ok())
            .and_then(|r| r.into_dimensions().ok())
            .filter(|&(w, h)| w > 0 && h > 0)
            .ok_or_else(|| "Formato não suportado. Use PNG, JPG ou WebP.".to_string())?;
        std::fs::create_dir_all(&self.dir)
            .map_err(|e| format!("Não consegui criar a pasta de fundos: {e}"))?;

        let ext = src
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_lowercase())
            .filter(|e| matches!(e.as_str(), "png" | "jpg" | "jpeg" | "webp"))
            .unwrap_or_else(|| "png".into());
        let stem = src
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Meu fundo");
        let name: String = stem.chars().take(28).collect();

        let stamp = crate::store::now_ms();
        let mut slug = format!("{stamp}");
        let mut suffix = 0u32;
        while self
            .items
            .iter()
            .any(|it| it.id == format!("{USER_PREFIX}{slug}"))
        {
            suffix += 1;
            slug = format!("{stamp}-{suffix}");
        }
        let file = format!("{slug}.{ext}");
        let dst = self.dir.join(&file);
        std::fs::copy(src, &dst).map_err(|e| format!("Não consegui copiar a imagem: {e}"))?;

        let item = UserWallpaper {
            id: format!("{USER_PREFIX}{slug}"),
            name,
            file,
        };
        self.items.push(item.clone());
        self.save_index();
        Ok(item)
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let Some(pos) = self.items.iter().position(|it| it.id == id) else {
            return false;
        };
        let item = self.items.remove(pos);
        let _ = std::fs::remove_file(self.dir.join(&item.file));
        self.save_index();
        true
    }

    fn save_index(&self) {
        let idx = Index {
            items: self.items.clone(),
        };
        if let Ok(bytes) = serde_json::to_vec_pretty(&idx) {
            let _ = crate::store::write_atomic(&self.dir.join("index.json"), &bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_list_and_remove_user_wallpaper() {
        let dir = crate::util::TestDir::new("wp");
        let src = dir.join("origem-paisagem.png");
        // Gera um PNG 4x4 válido.
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([20, 60, 120, 255]));
        img.save(&src).unwrap();

        let wp_dir = dir.join("wallpapers");
        let mut store = UserWallpapers::load(wp_dir.clone());
        assert!(store.list().is_empty());

        let added = store.import(&src).unwrap();
        assert!(added.id.starts_with(USER_PREFIX));
        assert_eq!(added.name, "origem-paisagem");
        assert!(wp_dir.join(&added.file).is_file());

        // Recarrega do disco para garantir persistência do index.json.
        let reloaded = UserWallpapers::load(wp_dir.clone());
        assert_eq!(reloaded.list().len(), 1);
        assert_eq!(reloaded.list()[0], added);

        assert!(store.remove(&added.id));
        assert!(store.list().is_empty());
        assert!(!wp_dir.join(&added.file).exists());
    }

    #[test]
    fn load_tolerates_empty_and_future_index_fields() {
        let dir = crate::util::TestDir::new("wp-compat");
        let wp_dir = dir.join("wallpapers");
        std::fs::create_dir_all(&wp_dir).unwrap();

        std::fs::write(wp_dir.join("index.json"), b"{}").unwrap();
        let empty = UserWallpapers::load(wp_dir.clone());
        assert!(empty.list().is_empty());

        std::fs::write(
            wp_dir.join("index.json"),
            br#"{"items":[],"future_field":true}"#,
        )
        .unwrap();
        let future = UserWallpapers::load(wp_dir);
        assert!(future.list().is_empty());
    }
}
