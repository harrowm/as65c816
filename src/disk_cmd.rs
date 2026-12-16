//! `as65c816 disk`: make a ProDOS disk image and put programs, folders and Finder icons on it.

use std::path::PathBuf;
use std::process::ExitCode;

use as65c816::icon::{ICON_FILE_TYPE, icon_file};
use as65c816::prodos::{DiskError, Volume};
use clap::{Args, Subcommand};

#[derive(Args)]
pub struct DiskArgs {
    #[command(subcommand)]
    command: DiskCommand,
}

#[derive(Subcommand)]
enum DiskCommand {
    /// Make a new disk image (or a copy of one, to add to).
    New {
        image: PathBuf,
        /// How many 512-byte blocks the disk has.
        #[arg(long, default_value_t = 1600, conflicts_with = "from")]
        blocks: usize,
        /// The name of the volume.
        #[arg(long, default_value = "DISK", conflicts_with = "from")]
        name: String,
        /// Start from a copy of this disk (a bootable system disk, say).
        #[arg(long)]
        from: Option<PathBuf>,
    },
    /// Put files on a disk: `NAME:FILE[:TYPE[:AUX]]` (`DIR/NAME` for a folder).
    ///
    /// TYPE and AUX are `$B3`, `0xB3`, `B3` (a letter makes it hexadecimal) or decimal. The default type is `$B3` (a GS/OS program) for a
    /// file that ends in `.s16`, else `$06` with the address `$2000`. A program of type `$B3` gets
    /// an icon in the folder `ICONS` (made if need be) unless `--no-icon`.
    Add {
        image: PathBuf,
        #[arg(required = true)]
        files: Vec<String>,
        /// The icon file (type `$CA`) to use for a program, instead of the built-in one.
        #[arg(long, conflicts_with = "no_icon")]
        icon: Option<PathBuf>,
        /// Do not add an icon for a program.
        #[arg(long)]
        no_icon: bool,
    },
    /// Make a folder (`ICONS`, or `A/B`).
    Mkdir { image: PathBuf, path: String },
    /// List the root folder, or the folder at PATH.
    Ls {
        image: PathBuf,
        #[arg(default_value = "")]
        path: String,
    },
}

fn number(text: &str) -> Result<u32, String> {
    let (digits, radix) = match text.strip_prefix('$') {
        Some(hex) => (hex, 16),
        None => match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
            Some(hex) => (hex, 16),
            // (`B3` is hexadecimal, `10` is decimal: a letter a to f settles it.)
            None if text.bytes().any(|b| matches!(b, b'a'..=b'f' | b'A'..=b'F')) => (text, 16),
            None => (text, 10),
        },
    };
    u32::from_str_radix(digits, radix).map_err(|_| {
        format!("`{text}` is not a number (write `$B3` or `0xB3` for hexadecimal, else decimal)")
    })
}

fn open(image: &PathBuf) -> Result<Volume, String> {
    let bytes =
        std::fs::read(image).map_err(|e| format!("cannot read `{}`: {e}", image.display()))?;
    Volume::open(bytes).map_err(|e| format!("`{}`: {e}", image.display()))
}

fn save(image: &PathBuf, volume: &Volume) -> Result<(), String> {
    std::fs::write(image, volume.bytes())
        .map_err(|e| format!("cannot write `{}`: {e}", image.display()))
}

fn split_spec(spec: &str) -> Result<Vec<&str>, String> {
    let bad = || format!("`{spec}`: write NAME:FILE[:TYPE[:AUX]]");
    let (name, rest) = spec.split_once(':').ok_or_else(bad)?;
    // (A Windows path such as `C:\game.s16` has a colon of its own.)
    let drive = {
        let b = rest.as_bytes();
        b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/')
    };
    let split_at = rest[if drive { 2 } else { 0 }..]
        .find(':')
        .map(|i| i + if drive { 2 } else { 0 });
    let (file, tail) = match split_at {
        Some(i) => (&rest[..i], rest[i + 1..].split(':').collect::<Vec<_>>()),
        None => (rest, Vec::new()),
    };
    if name.is_empty() || file.is_empty() || tail.len() > 2 {
        return Err(bad());
    }
    Ok([name, file].into_iter().chain(tail).collect())
}

fn add_one(
    volume: &mut Volume,
    spec: &str,
    icon: Option<&PathBuf>,
    no_icon: bool,
) -> Result<(), String> {
    let parts = split_spec(spec)?;
    let (name, file) = (parts[0], parts[1]);
    let program = file.to_ascii_lowercase().ends_with(".s16");
    let field = |at: usize| parts.get(at).filter(|t| !t.is_empty());
    let file_type = match field(2) {
        Some(t) => number(t)?,
        None if program => 0xB3,
        None => 0x06,
    };
    let aux = match field(3) {
        Some(t) => number(t)?,
        None if file_type == 0xB3 => 0,
        None => 0x2000,
    };
    let (file_type, aux) = (
        u8::try_from(file_type).map_err(|_| format!("`{spec}`: the file type is one byte"))?,
        u16::try_from(aux).map_err(|_| format!("`{spec}`: the aux type is two bytes"))?,
    );
    let content = std::fs::read(file).map_err(|e| format!("cannot read `{file}`: {e}"))?;
    let show = |e: DiskError| format!("`{name}`: {e}");
    volume.add(name, &content, file_type, aux).map_err(show)?;
    if file_type == 0xB3 && !no_icon {
        let last = name.rsplit('/').next().unwrap_or(name);
        let last = as65c816::prodos::prodos_name(last).map_err(show)?;
        let bytes = match icon {
            Some(path) => {
                std::fs::read(path).map_err(|e| format!("cannot read `{}`: {e}", path.display()))?
            }
            None => icon_file(&last, file_type, aux),
        };
        volume.mkdir_all("ICONS").map_err(show)?;
        volume
            .add(&format!("ICONS/{last}"), &bytes, ICON_FILE_TYPE, 0)
            .map_err(|e| format!("the icon of `{name}`: {e}"))?;
    }
    Ok(())
}

fn run(args: DiskArgs) -> Result<(), String> {
    match args.command {
        DiskCommand::New {
            image,
            blocks,
            name,
            from,
        } => {
            let volume = match from {
                Some(from) => open(&from)?,
                None => Volume::blank(blocks, &name).map_err(|e| e.to_string())?,
            };
            save(&image, &volume)
        }
        DiskCommand::Add {
            image,
            files,
            icon,
            no_icon,
        } => {
            let mut volume = open(&image)?;
            for spec in &files {
                add_one(&mut volume, spec, icon.as_ref(), no_icon)?;
            }
            save(&image, &volume)
        }
        DiskCommand::Mkdir { image, path } => {
            let mut volume = open(&image)?;
            volume.mkdir(&path).map_err(|e| format!("`{path}`: {e}"))?;
            save(&image, &volume)
        }
        DiskCommand::Ls { image, path } => {
            let volume = open(&image)?;
            let list = volume.list(&path).map_err(|e| format!("`{path}`: {e}"))?;
            for e in list {
                let kind = if e.directory { "DIR" } else { "   " };
                println!(
                    "{:<16} {kind} ${:02X} ${:04X} {:>7} bytes {:>4} blocks",
                    e.name, e.file_type, e.aux, e.size, e.blocks
                );
            }
            Ok(())
        }
    }
}

pub fn disk(args: DiskArgs) -> ExitCode {
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spec_is_name_file_type_aux_and_a_drive_letter_is_part_of_the_file() {
        assert_eq!(split_spec("A:f.s16").unwrap(), ["A", "f.s16"]);
        assert_eq!(split_spec("A:f:$B3:0").unwrap(), ["A", "f", "$B3", "0"]);
        assert_eq!(split_spec("A:C:\\x\\f.s16").unwrap(), ["A", "C:\\x\\f.s16"]);
        assert_eq!(split_spec("A:C:/x/f:B3").unwrap(), ["A", "C:/x/f", "B3"]);
        for bad in ["A", ":f", "A:", "A:f:1:2:3"] {
            assert!(split_spec(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn numbers_are_hexadecimal_with_a_sign_or_a_letter() {
        assert_eq!(number("$B3"), Ok(0xB3));
        assert_eq!(number("0xb3"), Ok(0xB3));
        assert_eq!(number("B3"), Ok(0xB3));
        assert_eq!(number("10"), Ok(10));
        assert!(number("zz").is_err());
    }
}
