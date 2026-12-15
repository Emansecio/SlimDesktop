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

    #[test]
    fn traversal_filenames_and_symlinks_are_rejected_and_never_deleted() {
        assert!(valid_filename("1234.png"));
        for bad in [
            "",
            ".",
            "..",
            "../outside.txt",
            "/tmp/outside.txt",
            "sub/file.png",
            "sub\\file.png",
        ] {
            assert!(!valid_filename(bad), "deveria rejeitar {bad:?}");
        }

        let dir = crate::util::TestDir::new("wp-traversal");
        let outside = dir.join("outside.txt");
        std::fs::write(&outside, b"nao-apagar").unwrap();

        let wp_dir = dir.join("wallpapers");
        std::fs::create_dir_all(&wp_dir).unwrap();
        let seeded = Index {
            items: vec![
                UserWallpaper {
                    id: "user:rel".into(),
                    name: "rel".into(),
                    file: "../outside.txt".into(),
                },
                UserWallpaper {
                    id: "user:abs".into(),
                    name: "abs".into(),
                    file: "/tmp/outside.txt".into(),
                },
                UserWallpaper {
                    id: "user:abs_local".into(),
                    name: "abs_local".into(),
                    file: outside.to_string_lossy().into_owned(),
                },
            ],
        };
        std::fs::write(
            wp_dir.join("index.json"),
            serde_json::to_vec(&seeded).unwrap(),
        )
        .unwrap();

        let loaded = UserWallpapers::load(wp_dir.clone());
        assert!(loaded.list().is_empty(), "load() deve descartar traversal");
        assert!(outside.exists());

        // Mesmo com entradas inválidas em memória, find/path_of/remove nunca atingem arquivos externos.
        let mut store = UserWallpapers {
            dir: wp_dir.clone(),
            items: seeded.items,
        };
        assert!(store.find("user:rel").is_none());
        assert!(store.path_of(&store.items[0]).as_os_str().is_empty());
        assert!(store.remove("user:rel"));
        assert!(store.remove("user:abs"));
        assert!(store.remove("user:abs_local"));
        assert!(outside.exists(), "remove() não pode apagar arquivo externo");

        #[cfg(unix)]
        {
            let link = wp_dir.join("link.png");
            std::os::unix::fs::symlink(&outside, &link).unwrap();
            store.items.push(UserWallpaper {
                id: "user:sym".into(),
                name: "sym".into(),
                file: "link.png".into(),
            });
            assert!(store.remove("user:sym"));
            assert!(
                link.symlink_metadata().is_ok(),
                "symlink não deve ser removido"
            );
            assert!(outside.exists());
        }
    }

    #[test]
    fn import_rolls_back_image_file_when_index_save_fails() {
        let dir = crate::util::TestDir::new("wp-rollback");
        let src = dir.join("origem.png");
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([10, 20, 30, 255]));
        img.save(&src).unwrap();

        let wp_dir = dir.join("wallpapers");
        std::fs::create_dir_all(wp_dir.join("index.json")).unwrap();
        let mut store = UserWallpapers::load(wp_dir.clone());
        assert!(store.import(&src).is_err());
        assert!(store.list().is_empty());
        let leftovers: Vec<_> = std::fs::read_dir(&wp_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name() != "index.json")
            .collect();
        assert!(leftovers.is_empty(), "imagem deve ser removida no rollback");
    }
}
