//! The project file, `as65c816.toml`: the settings that belong to a program rather than to one
//! run of the assembler, so that the command line and the editor assemble it the same way.
//!
//! ```toml
//! entry = "src/main.s"     # the file that includes the others (what the editor assembles)
//! cpu = "65c816"           # 6502, 65c02 or 65c816
//! arch = "65816"           # or "spc700" or "superfx": the CPU the code is for
//! include = ["inc", "lib"] # where .include and .incbin look, relative to this file
//! ca65_sizing = false      # size operands the way ca65 does
//! warn_unused = false      # warn about every unused label and write-only variable (W0043, W0044)
//! dotless = true           # `if` and `strlen(s)` as well as `.if` and `.strlen(s)` (false: only dotted)
//!
//! [defines]                # like -D NAME=VALUE
//! DEBUG = 1
//!
//! [[area]]                 # a memory layout, as for --config
//! name = "ROM"
//! start = 0x8000
//! size = 0x8000
//!
//! [[segment]]
//! name = "CODE"
//! area = "ROM"
//! ```

use std::path::{Path, PathBuf};

use m65c816_isa::level::CpuLevel;
use serde::Deserialize;

use crate::Options;
use crate::config::layout_from_table;
use crate::layout::Layout;

/// The file name looked for, in the source's directory and each one above it.
pub const FILE_NAME: &str = "as65c816.toml";

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    entry: Option<String>,
    cpu: Option<String>,
    arch: Option<String>,
    #[serde(default)]
    include: Vec<String>,
    #[serde(default)]
    ca65_sizing: bool,
    #[serde(default)]
    warn_unused: bool,
    /// `16`: every routine starts with 16-bit registers and 8-bit ones are errors.
    width: Option<u8>,
    #[serde(default = "yes")]
    dotless: bool,
    #[serde(default)]
    defines: std::collections::BTreeMap<String, i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    /// The directory the file is in: what its relative paths are relative to.
    pub root: PathBuf,
    pub entry: Option<PathBuf>,
    pub cpu: Option<CpuLevel>,
    pub arch: Option<crate::arch::Arch>,
    pub include: Vec<String>,
    pub ca65_sizing: bool,
    pub warn_unused: bool,
    /// `width = 16` in the file: see `Checks::wide`.
    pub wide: bool,
    pub dotless: bool,
    pub defines: Vec<(String, i64)>,
    pub layout: Option<Layout>,
}

/// A CPU as written in a project file or on the command line.
pub fn parse_cpu(name: &str) -> Option<CpuLevel> {
    match name.to_ascii_lowercase().as_str() {
        "6502" => Some(CpuLevel::Nmos6502),
        "65c02" => Some(CpuLevel::Cmos65C02),
        "65c816" => Some(CpuLevel::W65C816),
        _ => None,
    }
}

impl Project {
    /// Read a project file's text. The error says what is wrong.
    pub fn parse(text: &str, root: &Path) -> Result<Project, String> {
        let mut table: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
        let layout = layout_from_table(&mut table)?;
        let settings: Settings = table
            .try_into()
            .map_err(|e: toml::de::Error| e.to_string())?;
        let cpu = match settings.cpu {
            None => None,
            Some(name) => Some(parse_cpu(&name).ok_or_else(|| {
                format!("`cpu = \"{name}\"` is not one of \"6502\", \"65c02\", \"65c816\"")
            })?),
        };
        let arch = match settings.arch {
            None => None,
            Some(name) => Some(crate::arch::Arch::parse(&name).ok_or_else(|| {
                format!("`arch = \"{name}\"` is not one of \"65816\", \"spc700\", \"superfx\"")
            })?),
        };
        let relative = |path: &str| root.join(path);
        Ok(Project {
            root: root.to_path_buf(),
            entry: settings.entry.as_deref().map(relative),
            cpu,
            arch,
            include: settings
                .include
                .iter()
                .map(|d| relative(d).to_string_lossy().into_owned())
                .collect(),
            ca65_sizing: settings.ca65_sizing,
            warn_unused: settings.warn_unused,
            wide: match settings.width {
                None | Some(8) => false,
                Some(16) => true,
                Some(other) => {
                    return Err(format!("`width = {other}` is not 8 or 16"));
                }
            },
            dotless: settings.dotless,
            defines: settings.defines.into_iter().collect(),
            layout: (!layout.areas.is_empty() || !layout.segments.is_empty()).then_some(layout),
        })
    }

    /// The project that `source` belongs to: the nearest `as65c816.toml` in its directory or above.
    /// `Ok(None)` if there is none; an error (naming the file) if there is one that is wrong.
    pub fn find(source: &Path) -> Result<Option<Project>, String> {
        let start = if source.is_dir() {
            Some(source)
        } else {
            source.parent()
        };
        let mut dir = start.filter(|d| !d.as_os_str().is_empty());
        let current;
        if dir.is_none() {
            current = std::env::current_dir().ok();
            dir = current.as_deref();
        }
        while let Some(d) = dir {
            let file = d.join(FILE_NAME);
            if file.is_file() {
                let text = std::fs::read_to_string(&file)
                    .map_err(|e| format!("{}: {e}", file.display()))?;
                return Project::parse(&text, d)
                    .map(Some)
                    .map_err(|e| format!("{}: {e}", file.display()));
            }
            dir = d.parent();
        }
        Ok(None)
    }

    /// These settings as assembler options.
    pub fn options(&self) -> Options {
        let mut options = Options::default();
        if let Some(cpu) = self.cpu {
            options.language.cpu = cpu;
        }
        if let Some(arch) = self.arch {
            options.language.arch = arch;
        }
        options.inputs.defines = self.defines.clone();
        options.linking.layout = self.layout.clone();
        options.checks.width_hints = !self.ca65_sizing;
        options.linking.bank_relative_labels = self.ca65_sizing;
        options.checks.linear_widths = self.ca65_sizing;
        options.language.dotless = self.dotless;
        options.checks.warn_unused = self.warn_unused;
        options.checks.wide = self.wide;
        options
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<Project, String> {
        Project::parse(text, Path::new("/p"))
    }

    #[test]
    fn the_width_is_a_setting() {
        assert!(parse("width = 16\n").unwrap().options().checks.wide);
        assert!(!parse("width = 8\n").unwrap().options().checks.wide);
        assert!(!parse("").unwrap().options().checks.wide);
        assert!(parse("width = 12\n").unwrap_err().contains("not 8 or 16"));
    }

    #[test]
    fn everything_in_a_project_file() {
        let project = parse(
            "entry='src/main.s'\ncpu='65C02'\ninclude=['inc','lib']\nca65_sizing=true\n\
             [defines]\nB=2\nA=1\n\
             [[area]]\nname='ROM'\nstart=0x8000\nsize=0x100\n\
             [[segment]]\nname='CODE'\narea='ROM'\n",
        )
        .unwrap();
        assert_eq!(project.entry, Some(PathBuf::from("/p/src/main.s")));
        assert_eq!(project.cpu, Some(CpuLevel::Cmos65C02));
        let in_p = |name: &str| Path::new("/p").join(name).to_string_lossy().into_owned();
        assert_eq!(project.include, [in_p("inc"), in_p("lib")]);
        assert_eq!(project.defines, [("A".into(), 1), ("B".into(), 2)]);
        let options = project.options();
        assert_eq!(options.language.cpu, CpuLevel::Cmos65C02);
        assert!(!options.checks.width_hints && options.linking.bank_relative_labels);
        let layout = options.linking.layout.unwrap();
        assert_eq!(layout.areas[0].name, "ROM");
        assert_eq!(layout.segments, [("CODE".into(), "ROM".into())]);
    }

    #[test]
    fn an_empty_file_changes_nothing() {
        let project = parse("").unwrap();
        assert_eq!(project.options(), Options::default());
        assert_eq!(project.entry, None);
    }

    #[test]
    fn the_nearest_project_file_above_a_source_is_found() {
        let root = std::env::temp_dir().join(format!("as65c816-project-{}", std::process::id()));
        let deep = root.join("src/deeper");
        std::fs::create_dir_all(&deep).unwrap();
        let source = deep.join("a.s");
        std::fs::write(&source, "nop\n").unwrap();
        // None: no project file anywhere between here and the temp directory's own parents.
        assert_eq!(
            Project::find(&source)
                .unwrap()
                .filter(|p| p.root.starts_with(&root)),
            None
        );
        std::fs::write(root.join(FILE_NAME), "cpu='6502'\n").unwrap();
        let found = Project::find(&source).unwrap().unwrap();
        assert_eq!(
            (found.root.as_path(), found.cpu),
            (root.as_path(), Some(CpuLevel::Nmos6502))
        );
        // A nearer one wins, and a directory can be given instead of a file.
        std::fs::write(root.join("src").join(FILE_NAME), "cpu='65c02'\n").unwrap();
        assert_eq!(
            Project::find(&source).unwrap().unwrap().cpu,
            Some(CpuLevel::Cmos65C02)
        );
        assert_eq!(
            Project::find(&deep).unwrap().unwrap().cpu,
            Some(CpuLevel::Cmos65C02)
        );
        // A broken one is an error that names the file.
        std::fs::write(root.join("src").join(FILE_NAME), "cpu='z80'\n").unwrap();
        let error = Project::find(&source).unwrap_err();
        assert!(
            error.contains("as65c816.toml") && error.contains("z80"),
            "{error}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_arch_is_a_setting() {
        let project = parse("arch='spc700'\n").unwrap();
        assert_eq!(project.options().language.arch, crate::arch::Arch::Spc700);
        assert_eq!(
            parse("").unwrap().options().language.arch,
            crate::arch::Arch::W65816
        );
        assert!(parse("arch='z80'\n").unwrap_err().contains("superfx"));
    }

    #[test]
    fn mistakes_are_explained() {
        assert!(parse("cpu='z80'\n").unwrap_err().contains("65c816"));
        assert!(parse("colour='red'\n").unwrap_err().contains("colour"));
        assert!(
            parse("[[area]]\nname='A'\nstart=0\n")
                .unwrap_err()
                .contains("size")
        );
        assert!(parse("include='not a list'\n").is_err());
        assert!(parse("[defines]\nA='text'\n").is_err());
        assert!(parse("not toml [").is_err());
    }
}
