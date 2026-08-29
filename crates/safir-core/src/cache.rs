//! Local offline cache for conversion fingerprints.
use crate::error::Result;
use crate::pack::PackContext;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Cache {
    root: PathBuf,
}
impl Cache {
    pub fn default_location() -> Option<Self> {
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(|p| Self {
                root: PathBuf::from(p).join(".safir").join("cache"),
            })
    }
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }
    pub fn key(ctx: &PackContext, settings: &str) -> String {
        let mut data = settings.as_bytes().to_vec();
        for f in ctx.iter() {
            data.extend_from_slice(f.path.as_bytes());
            data.extend_from_slice(&f.bytes)
        }
        crate::util::sha256_hex(&data)
    }
    pub fn has(&self, key: &str) -> bool {
        self.root.join(key).is_file()
    }
    pub fn store(&self, key: &str, bytes: &[u8]) -> Result<PathBuf> {
        std::fs::create_dir_all(&self.root)?;
        let p = self.root.join(format!("{key}.mcpack"));
        std::fs::write(&p, bytes)?;
        Ok(p)
    }
    pub fn clear(&self) -> Result<()> {
        if self.root.is_dir() {
            std::fs::remove_dir_all(&self.root)?;
        }
        Ok(())
    }
    pub fn root(&self) -> &PathBuf {
        &self.root
    }
}
