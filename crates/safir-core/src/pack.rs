//! [`PackContext`] — the normalized, in-memory view of an input pack.
//!
//! Every stage of the pipeline (analyzer, adapters, generators) consumes a
//! `PackContext` instead of touching the filesystem directly. This makes the
//! whole engine testable from fixtures and keeps ZIP/directory handling in
//! exactly one place.

use std::collections::BTreeMap;

use crate::error::SafirError;

/// Where the pack came from. Kept for diagnostics and cache keys.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackOrigin {
    /// A `.zip` archive.
    Zip { path: String },
    /// An unpacked directory on disk.
    Directory { path: String },
}

impl std::fmt::Display for PackOrigin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Zip { path } => write!(f, "zip:{path}"),
            Self::Directory { path } => write!(f, "dir:{path}"),
        }
    }
}

/// One file of the pack, fully loaded in memory.
#[derive(Debug, Clone)]
pub struct PackFile {
    /// Path inside the pack, always `/`-separated, without leading slash.
    pub path: String,
    /// Raw bytes of the file.
    pub bytes: Vec<u8>,
}

impl PackFile {
    /// Decode the file as UTF-8, returning a structured error otherwise.
    pub fn text(&self) -> Result<&str, SafirError> {
        std::str::from_utf8(&self.bytes).map_err(|e| SafirError::Decode {
            path: self.path.clone(),
            reason: e.to_string(),
        })
    }

    /// SHA-256 of the raw bytes (computed with a small built-in hasher to
    /// avoid pulling an extra dependency for now).
    #[must_use]
    pub fn hash(&self) -> String {
        crate::util::sha256_hex(&self.bytes)
    }
}

/// Normalized view over an input pack (ZIP or directory).
#[derive(Debug, Clone)]
pub struct PackContext {
    origin: PackOrigin,
    /// Files sorted by path for deterministic iteration.
    files: BTreeMap<String, Vec<u8>>,
}

impl PackContext {
    /// Load a pack from a ZIP file on disk.
    ///
    /// # Errors
    /// [`SafirError::InputNotReadable`] if the path cannot be opened,
    /// [`SafirError::InvalidZip`] if the archive is malformed.
    pub fn from_zip(path: impl AsRef<std::path::Path>) -> Result<Self, SafirError> {
        let path = path.as_ref();
        let display = path.display().to_string();
        let file = std::fs::File::open(path)
            .map_err(|e| SafirError::InputNotReadable(format!("{display}: {e}")))?;
        let mut archive = zip::ZipArchive::new(std::io::BufReader::new(file))
            .map_err(|e| SafirError::InvalidZip(format!("{display}: {e}")))?;

        let mut files = BTreeMap::new();
        for index in 0..archive.len() {
            let mut entry = archive
                .by_index(index)
                .map_err(|e| SafirError::InvalidZip(format!("entry {index}: {e}")))?;
            if entry.is_dir() {
                continue;
            }
            // `mangled_name` normalizes backslashes and strips unsafe parts.
            let name = entry
                .enclosed_name()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .ok_or_else(|| {
                    SafirError::InvalidZip(format!("unsafe entry path at index {index}"))
                })?;
            let mut bytes = Vec::with_capacity(entry.size() as usize);
            std::io::Read::read_to_end(&mut entry, &mut bytes).map_err(|e| SafirError::Decode {
                path: name.clone(),
                reason: e.to_string(),
            })?;
            files.insert(name, bytes);
        }
        tracing::debug!(
            count = files.len(),
            pack_path = %path.display(),
            "zip loaded"
        );
        Ok(Self {
            origin: PackOrigin::Zip { path: display },
            files,
        })
    }

    /// Load a pack from an unpacked directory.
    ///
    /// # Errors
    /// [`SafirError::InputNotReadable`] if the root is missing, or
    /// [`SafirError::Decode`] if any file cannot be read.
    pub fn from_directory(path: impl AsRef<std::path::Path>) -> Result<Self, SafirError> {
        let path = path.as_ref();
        let display = path.display().to_string();
        if !path.is_dir() {
            return Err(SafirError::InputNotReadable(display));
        }
        let mut files = BTreeMap::new();
        for entry in walkdir::WalkDir::new(path)
            .into_iter()
            .filter_map(Result::ok)
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let rel = entry
                .path()
                .strip_prefix(path)
                .map_err(|e| SafirError::InputNotReadable(format!("{display}: {e}")))?
                .to_string_lossy()
                .replace('\\', "/");
            let bytes = std::fs::read(entry.path()).map_err(|e| SafirError::Decode {
                path: rel.clone(),
                reason: e.to_string(),
            })?;
            files.insert(rel, bytes);
        }
        tracing::debug!(
            count = files.len(),
            pack_path = %path.display(),
            "directory loaded"
        );
        Ok(Self {
            origin: PackOrigin::Directory { path: display },
            files,
        })
    }

    /// Load a pack from either a ZIP or a directory, based on the extension.
    ///
    /// # Errors
    /// Same as the specific constructors.
    pub fn load(path: impl AsRef<std::path::Path>) -> Result<Self, SafirError> {
        let path = path.as_ref();
        if path.is_file() {
            Self::from_zip(path)
        } else {
            Self::from_directory(path)
        }
    }

    /// Where this pack came from.
    #[must_use]
    pub fn origin(&self) -> &PackOrigin {
        &self.origin
    }

    /// Number of files in the pack.
    #[must_use]
    pub fn len(&self) -> usize {
        self.files.len()
    }

    /// True when the pack contains no files.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Iterate all files in deterministic (path-sorted) order.
    pub fn iter(&self) -> impl Iterator<Item = PackFile> + '_ {
        self.files.iter().map(|(path, bytes)| PackFile {
            path: path.clone(),
            bytes: bytes.clone(),
        })
    }

    /// Look up a single file by exact pack-relative path.
    #[must_use]
    pub fn get(&self, path: &str) -> Option<PackFile> {
        self.files.get(path).map(|bytes| PackFile {
            path: path.to_string(),
            bytes: bytes.clone(),
        })
    }

    /// True when a file exists at the given pack-relative path.
    #[must_use]
    pub fn contains(&self, path: &str) -> bool {
        self.files.contains_key(path)
    }

    /// All file paths, sorted.
    #[must_use]
    pub fn paths(&self) -> Vec<String> {
        self.files.keys().cloned().collect()
    }

    /// Files whose path contains `needle` (case-sensitive substring match on
    /// the `/`-separated relative path).
    #[must_use]
    pub fn find(&self, needle: &str) -> Vec<PackFile> {
        self.iter().filter(|f| f.path.contains(needle)).collect()
    }

    /// Files under a given directory prefix, e.g. `assets/minecraft/models/`.
    #[must_use]
    pub fn find_prefix(&self, prefix: &str) -> Vec<PackFile> {
        self.iter().filter(|f| f.path.starts_with(prefix)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_directory_and_finds_files() {
        let tmp = tempfile::tempdir().unwrap();
        let models = tmp.path().join("assets/minecraft/models/item");
        std::fs::create_dir_all(&models).unwrap();
        std::fs::write(models.join("ruby.json"), b"{\"parent\":\"item/generated\"}").unwrap();

        let ctx = PackContext::from_directory(tmp.path()).unwrap();
        assert_eq!(ctx.len(), 1);
        assert!(ctx.contains("assets/minecraft/models/item/ruby.json"));
        assert_eq!(ctx.find_prefix("assets/minecraft/models/").len(), 1);
        assert_eq!(
            ctx.get("assets/minecraft/models/item/ruby.json")
                .unwrap()
                .hash()
                .len(),
            64
        );
    }

    #[test]
    fn missing_directory_is_error() {
        let err = PackContext::from_directory("definitely/missing/path").unwrap_err();
        assert!(matches!(err, SafirError::InputNotReadable(_)));
    }

    #[test]
    fn zip_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let zip_path = tmp.path().join("pack.zip");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            writer
                .start_file("pack.mcmeta", zip::write::SimpleFileOptions::default())
                .unwrap();
            std::io::Write::write_all(&mut writer, b"{\"pack\":{\"pack_format\":34}}").unwrap();
            writer.finish().unwrap();
        }
        let ctx = PackContext::from_zip(&zip_path).unwrap();
        assert_eq!(ctx.len(), 1);
        assert_eq!(
            ctx.get("pack.mcmeta").unwrap().text().unwrap(),
            "{\"pack\":{\"pack_format\":34}}"
        );
    }

    #[test]
    fn invalid_zip_is_reported() {
        let tmp = tempfile::tempdir().unwrap();
        let zip_path = tmp.path().join("bad.zip");
        std::fs::write(&zip_path, b"this is not a zip").unwrap();
        let err = PackContext::from_zip(&zip_path).unwrap_err();
        assert!(matches!(err, SafirError::InvalidZip(_)));
    }
}
