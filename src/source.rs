//! Where source text and binary includes come from.
//!
//! The assembler never touches the file system directly: it asks a [`SourceLoader`]. The command
//! line uses [`FsLoader`]; tests, a language server (unsaved editor buffers) and a WASM build use
//! [`MemoryLoader`] or their own implementation.
//!
//! Names are `/`-separated strings (Windows accepts `/` too).

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

/// A file that was found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loaded {
    /// The name it was found under: use it as the `including` file for its own includes, and in
    /// diagnostics.
    pub name: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("file not found: {0}")]
    NotFound(String),
    #[error("cannot read {name}: {source}")]
    Io {
        name: String,
        #[source]
        source: io::Error,
    },
}

/// Finds files by name.
pub trait SourceLoader {
    /// Load `request` (as written in an `.include` or `.incbin`, or the entry file when
    /// `including` is `None`). `including` is the name of the file that asked for it, so relative
    /// requests can be resolved against its directory.
    fn load(&self, request: &str, including: Option<&str>) -> Result<Loaded, LoadError>;
}

/// The directory part of `name` (without the final `/`), if it has one.
fn dir_of(name: &str) -> Option<&str> {
    // (On Windows a path may be written with backslashes, such as `D:\a\proj\main.s`.)
    name.rfind(|c| c == '/' || (cfg!(windows) && c == '\\'))
        .map(|i| &name[..i])
}

/// The names to try for `request`, in order: next to the including file, as written, then in each
/// include directory. An absolute request is tried only as written.
pub fn candidates(request: &str, including: Option<&str>, include_dirs: &[String]) -> Vec<String> {
    if request.starts_with('/') || Path::new(request).is_absolute() {
        return vec![request.to_string()];
    }
    let mut names = Vec::new();
    if let Some(dir) = including.and_then(dir_of) {
        names.push(format!("{dir}/{request}"));
    }
    names.push(request.to_string());
    for dir in include_dirs {
        names.push(format!("{dir}/{request}"));
    }
    names
}

/// Loads from the file system, searching the including file's directory, then the current
/// directory, then each include directory (`-I`).
#[derive(Clone, Debug, Default)]
pub struct FsLoader {
    pub include_dirs: Vec<String>,
}

impl SourceLoader for FsLoader {
    fn load(&self, request: &str, including: Option<&str>) -> Result<Loaded, LoadError> {
        for name in candidates(request, including, &self.include_dirs) {
            match std::fs::read(&name) {
                Ok(bytes) => return Ok(Loaded { name, bytes }),
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(source) => return Err(LoadError::Io { name, source }),
            }
        }
        Err(LoadError::NotFound(request.to_string()))
    }
}

/// Loads from memory: for tests, editors and WASM.
#[derive(Clone, Debug, Default)]
pub struct MemoryLoader {
    files: BTreeMap<String, Vec<u8>>,
    pub include_dirs: Vec<String>,
}

impl MemoryLoader {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add (or replace) a file.
    pub fn insert(&mut self, name: impl Into<String>, bytes: impl Into<Vec<u8>>) -> &mut Self {
        self.files.insert(name.into(), bytes.into());
        self
    }
}

impl SourceLoader for MemoryLoader {
    fn load(&self, request: &str, including: Option<&str>) -> Result<Loaded, LoadError> {
        for name in candidates(request, including, &self.include_dirs) {
            if let Some(bytes) = self.files.get(&name) {
                return Ok(Loaded {
                    name,
                    bytes: bytes.clone(),
                });
            }
        }
        Err(LoadError::NotFound(request.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn candidate_order() {
        assert_eq!(
            candidates("x.inc", Some("src/main.s"), &dirs(&["lib", "inc"])),
            ["src/x.inc", "x.inc", "lib/x.inc", "inc/x.inc"]
        );
        assert_eq!(candidates("x.inc", Some("main.s"), &[]), ["x.inc"]);
        assert_eq!(
            candidates("x.inc", None, &dirs(&["lib"])),
            ["x.inc", "lib/x.inc"]
        );
        assert_eq!(
            candidates("a/b.s", Some("/top.s"), &[]),
            ["/a/b.s", "a/b.s"]
        );
    }

    #[test]
    fn absolute_requests_are_tried_only_as_written() {
        assert_eq!(
            candidates("/abs/x.s", Some("src/main.s"), &dirs(&["lib"])),
            ["/abs/x.s"]
        );
    }

    /// Only meaningful where `C:/...` is an absolute path.
    #[cfg(windows)]
    #[test]
    fn drive_paths_are_absolute() {
        assert_eq!(candidates("C:/x.s", Some("src/main.s"), &[]), ["C:/x.s"]);
    }

    #[test]
    fn memory_loader_finds_next_to_the_includer_first() {
        let mut loader = MemoryLoader::new();
        loader
            .insert("src/x.inc", "near")
            .insert("x.inc", "far")
            .insert("lib/y.inc", "lib");
        loader.include_dirs.push("lib".into());
        let found = loader.load("x.inc", Some("src/main.s")).unwrap();
        assert_eq!(
            (found.name.as_str(), found.bytes.as_slice()),
            ("src/x.inc", &b"near"[..])
        );
        let found = loader.load("x.inc", None).unwrap();
        assert_eq!(found.name, "x.inc");
        let found = loader.load("y.inc", Some("src/main.s")).unwrap();
        assert_eq!(found.name, "lib/y.inc");
    }

    #[test]
    fn memory_loader_reports_missing_files() {
        let err = MemoryLoader::new().load("nope.s", None).unwrap_err();
        assert!(matches!(&err, LoadError::NotFound(n) if n == "nope.s"));
        assert_eq!(err.to_string(), "file not found: nope.s");
    }

    /// A scratch directory under the system temp dir, removed on drop.
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("as65c816-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }

        fn path(&self, name: &str) -> String {
            format!("{}/{name}", self.0.display()).replace('\\', "/")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn fs_loader_reads_files_and_searches_include_dirs() {
        let scratch = Scratch::new("fs");
        std::fs::create_dir_all(scratch.path("lib")).unwrap();
        std::fs::write(scratch.path("main.s"), "main").unwrap();
        std::fs::write(scratch.path("lib/util.s"), "util").unwrap();
        let loader = FsLoader {
            include_dirs: vec![scratch.path("lib")],
        };

        let main = loader.load(&scratch.path("main.s"), None).unwrap();
        assert_eq!(main.bytes, b"main");
        let util = loader.load("util.s", Some(&main.name)).unwrap();
        assert_eq!(util.bytes, b"util");
        assert_eq!(util.name, scratch.path("lib/util.s"));
        assert!(matches!(
            loader.load("missing.s", Some(&main.name)),
            Err(LoadError::NotFound(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn fs_loader_reports_real_io_errors() {
        let scratch = Scratch::new("io");
        std::fs::create_dir_all(scratch.path("a_directory")).unwrap();
        let err = FsLoader::default()
            .load(&scratch.path("a_directory"), None)
            .unwrap_err();
        assert!(matches!(err, LoadError::Io { .. }), "{err}");
        assert!(err.to_string().starts_with("cannot read "));
    }

    #[test]
    fn the_directory_of_a_name_splits_at_a_slash() {
        assert_eq!(dir_of("a/b/c.s"), Some("a/b"));
        assert_eq!(dir_of("c.s"), None);
    }

    #[cfg(windows)]
    #[test]
    fn on_windows_a_backslash_splits_too() {
        assert_eq!(dir_of(r"D:\a\b\c.s"), Some(r"D:\a\b"));
        assert_eq!(
            candidates("t.tbl", Some(r"D:\a\b\c.s"), &[])[0],
            r"D:\a\b/t.tbl"
        );
    }
}
