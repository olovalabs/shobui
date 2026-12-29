use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Arc,
};

use rquickjs::{
    Ctx, Error, Module,
    loader::{ImportAttributes, Loader, Resolver},
};
use serde::Deserialize;

pub const MANIFEST: &str = "manifest.json";
pub const ASSET_PREFIX: &str = "asset:/";
const MAX_ASSET_BYTES: u64 = 6 * 1024 * 1024;

#[derive(Clone)]
pub struct Bundle {
    root: Arc<Path>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManifestChunk {
    file: String,
    #[serde(default)]
    is_entry: bool,
}

impl Bundle {
    pub fn open(root: &Path) -> io::Result<Self> {
        let root = root.canonicalize()?;
        if !root.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                "expected the Vite distribution directory",
            ));
        }
        Ok(Self {
            root: Arc::from(root),
        })
    }

    pub fn entry(&self) -> io::Result<(String, Vec<u8>)> {
        let manifest: HashMap<String, ManifestChunk> =
            serde_json::from_reader(File::open(self.path(MANIFEST)?)?)?;
        let mut entries = manifest.into_values().filter(|chunk| chunk.is_entry);
        let entry = entries
            .next()
            .filter(|_| entries.next().is_none())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Vite manifest must contain exactly one app entry",
                )
            })?;
        let name = script_path("", &entry.file)?;
        let source = fs::read(self.path(&name)?)?;
        Ok((name, source))
    }

    pub fn asset(&self, source: &str) -> io::Result<Vec<u8>> {
        let name = source
            .strip_prefix(ASSET_PREFIX)
            .ok_or_else(|| invalid_path("expected an asset:/ URL"))?;
        let mut bytes = Vec::new();
        File::open(self.path(name)?)?
            .take(MAX_ASSET_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_ASSET_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "bundled asset is larger than 6 MiB",
            ));
        }
        Ok(bytes)
    }

    fn path(&self, name: &str) -> io::Result<PathBuf> {
        let normalized = normalize("", name)?;
        let path = self
            .root
            .join(normalized)
            .canonicalize()
            .map_err(|err| io::Error::new(err.kind(), format!("{name}: {err}")))?;
        if !path.starts_with(&*self.root) || !path.is_file() {
            return Err(invalid_path("expected a file inside the app bundle"));
        }
        Ok(path)
    }
}

pub struct RelativeModules;

impl Resolver for RelativeModules {
    fn resolve<'js>(
        &mut self,
        _: &Ctx<'js>,
        base: &str,
        name: &str,
        _: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<String> {
        if !name.starts_with("./") && !name.starts_with("../") {
            return Err(Error::new_resolving_message(
                base,
                name,
                "only relative bundled imports are supported",
            ));
        }
        let parent = base.rsplit_once('/').map_or("", |(parent, _)| parent);
        script_path(parent, name)
            .map_err(|err| Error::new_resolving_message(base, name, err.to_string()))
    }
}

impl Loader for Bundle {
    fn load<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        name: &str,
        _: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<Module<'js>> {
        let source = self
            .path(name)
            .and_then(fs::read)
            .map_err(|err| Error::new_loading_message(name, err.to_string()))?;
        Module::declare(ctx.clone(), name, source)
    }
}

fn script_path(base: &str, name: &str) -> io::Result<String> {
    let path = normalize(base, name)?;
    if !path.ends_with(".js") && !path.ends_with(".mjs") {
        return Err(invalid_path("expected a JavaScript module"));
    }
    Ok(path)
}

fn normalize(base: &str, name: &str) -> io::Result<String> {
    // Manifest paths and ES module specifiers use slash separators on every OS.
    if name.starts_with('/') || name.contains(['\\', ':', '\0', '?', '#']) {
        return Err(invalid_path("expected a relative bundle path"));
    }
    let mut parts: Vec<_> = base.split('/').filter(|part| !part.is_empty()).collect();
    for part in name.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts
                    .pop()
                    .ok_or_else(|| invalid_path("path escapes the app bundle"))?;
            }
            part => parts.push(part),
        }
    }
    if parts.is_empty() {
        return Err(invalid_path("empty bundle path"));
    }
    Ok(parts.join("/"))
}

fn invalid_path(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_split_modules_without_allowing_exit_from_bundle() {
        assert_eq!(
            script_path("assets", "./feature-test.js").unwrap(),
            "assets/feature-test.js"
        );
        assert_eq!(
            script_path("assets/routes", "../shared-test.js").unwrap(),
            "assets/shared-test.js"
        );
        for disallowed in [
            "../../outside.js",
            "/outside.js",
            "C:/outside.js",
            "..\\outside.js",
            "./photo.svg",
        ] {
            assert!(script_path("assets", disallowed).is_err(), "{disallowed}");
        }
    }
}
