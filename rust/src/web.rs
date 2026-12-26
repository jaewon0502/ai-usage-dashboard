//! The page's files. They are part of the program, so one file is all it needs; with
//! `--root` they come from its `web` folder, which is handy while working on them.

use std::path::{Path, PathBuf};

macro_rules! built_in {
    ($($name:literal),* $(,)?) => {
        [$(($name, include_bytes!(concat!("../../web/", $name)).as_slice())),*]
    };
}

static BUILT_IN: [(&str, &[u8]); 7] = built_in![
    "index.html",
    "nuri.css",
    "nuri.svg",
    "nuri.js",
    "nuri-0.js",
    "nuri-1.js",
    "nuri_bg.wasm",
];

pub struct Web(Option<PathBuf>);

impl Web {
    pub fn new(root: Option<&Path>) -> Self {
        Self(root.map(|r| r.join("web")))
    }

    pub fn file(&self, name: &str) -> Option<(&'static str, Vec<u8>)> {
        let mime = match Path::new(name).extension().and_then(|e| e.to_str()) {
            Some("html") => "text/html; charset=utf-8",
            Some("css") => "text/css; charset=utf-8",
            Some("js") => "text/javascript; charset=utf-8",
            Some("svg") => "image/svg+xml",
            Some("wasm") => "application/wasm",
            _ => "application/octet-stream",
        };
        let body = match &self.0 {
            Some(folder) if plain(name) => std::fs::read(folder.join(name)).ok()?,
            Some(_) => return None,
            None => BUILT_IN.iter().find(|(n, _)| *n == name)?.1.to_vec(),
        };
        Some((mime, body))
    }
}

/// Static files are a flat folder: a plain name, never a path.
fn plain(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_file_names() {
        assert!(plain("nuri.css"));
        for bad in ["", ".DS_Store", "../server.py", "a/b", "%2e%2e"] {
            assert!(!plain(bad), "{bad}");
            assert!(Web::new(None).file(bad).is_none());
        }
    }

    #[test]
    fn every_page_file_is_built_in() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../web");
        for entry in std::fs::read_dir(folder).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            if !name.starts_with('.') {
                assert!(Web::new(None).file(&name).is_some(), "{name}");
            }
        }
    }
}
