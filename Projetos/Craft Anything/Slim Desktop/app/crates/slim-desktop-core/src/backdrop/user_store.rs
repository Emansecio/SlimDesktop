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

fn valid_filename(name: &str) -> bool {
    if name.is_empty() || name.contains(['/', '\\', '\0']) {
        return false;
    }
    let mut comps = Path::new(name).components();
    matches!(comps.next(), Some(std::path::Component::Normal(_))) && comps.next().is_none()
}

impl UserWallpapers {
    pub fn load(dir: PathBuf) -> Self {
        let index_path = dir.join("index.json");
        let mut items = std::fs::read(&index_path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Index>(&b).ok())
            .map(|idx| idx.items)
            .unwrap_or_default();
        // Descarta entradas inválidas ou cujo arquivo sumiu do disco.
        items.retain(|it| valid_filename(&it.file) && dir.join(&it.file).is_file());
        Self { dir, items }
    }

    pub fn list(&self) -> &[UserWallpaper] {
        &self.items
    }

    pub fn find(&self, id: &str) -> Option<(&UserWallpaper, PathBuf)> {
        self.items
            .iter()
            .find(|it| it.id == id && valid_filename(&it.file))
            .map(|it| (it, self.dir.join(&it.file)))
    }

    pub fn path_of(&self, item: &UserWallpaper) -> PathBuf {
        if valid_filename(&item.file) {
            self.dir.join(&item.file)
        } else {
            PathBuf::new()
        }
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
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let file = format!("{slug}.{ext}");
        let dst = self.dir.join(&file);
        let tmp = self.dir.join(format!(
            ".tmp-{}-{}.{ext}",
            std::process::id(),
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        if let Err(e) = std::fs::copy(src, &tmp) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("Não consegui copiar a imagem: {e}"));
        }
        if let Err(e) = std::fs::rename(&tmp, &dst) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("Não consegui salvar a imagem: {e}"));
        }

        let item = UserWallpaper {
            id: format!("{USER_PREFIX}{slug}"),
            name,
            file,
        };
        self.items.push(item.clone());
        if let Err(e) = self.save_index() {
            self.items.pop();
            let _ = std::fs::remove_file(&dst);
            return Err(e);
        }
        Ok(item)
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let Some(pos) = self.items.iter().position(|it| it.id == id) else {
            return false;
        };
        let item = self.items.remove(pos);
        if valid_filename(&item.file) {
            let path = self.dir.join(&item.file);
            if std::fs::symlink_metadata(&path).is_ok_and(|m| !m.file_type().is_symlink()) {
                let _ = std::fs::remove_file(&path);
            }
        }
        let _ = self.save_index();
        true
    }

    fn save_index(&self) -> Result<(), String> {
        let idx = Index {
            items: self.items.clone(),
        };
        let bytes = serde_json::to_vec_pretty(&idx)
            .map_err(|e| format!("Não consegui serializar o índice de fundos: {e}"))?;
        crate::store::write_atomic(&self.dir.join("index.json"), &bytes)
            .map_err(|e| format!("Não consegui salvar o índice de fundos: {e}"))
    }
}
