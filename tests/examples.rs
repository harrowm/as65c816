//! The example programs: the same 3D cube in ca65's syntax and in asar's must assemble, with no
//! warnings, to the same bytes. (The real `ca65`, `ld65` and `asar` give these same bytes too: that
//! was checked by hand; this keeps our assembler from drifting.)

use as65c816::diag::{Diagnostics, Severity};
use as65c816::layout::{Area, Layout};
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};

fn read(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/examples/3dcube/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

/// Assemble `text`; the bytes from `$2000`, and the messages that were not notes.
fn build(name: &str, text: &str, options: &Options) -> (Vec<u8>, Vec<String>) {
    let mut loader = MemoryLoader::new();
    loader.insert(name, text.as_bytes());
    let mut sink = Diagnostics::new();
    let assembly = assemble(name, &loader, &mut sink, options);
    let messages: Vec<String> = sink
        .iter()
        .filter(|d| d.severity != Severity::Note)
        .map(|d| d.message.clone())
        .collect();
    assert!(assembly.succeeded(), "{name}: {messages:?}");
    if options.asar {
        return (assembly.rom.unwrap()[0x2000..].to_vec(), messages);
    }
    let mut out = Vec::new();
    RawBinary { fill: 0 }
        .write(&assembly.image, &mut out)
        .unwrap();
    (out[0x2000..].to_vec(), messages)
}

#[test]
fn the_3d_cube_is_the_same_program_in_both_dialects() {
    // The layout `3dcube.cfg` gives ld65: direct page at $00, the program at $2000, and the
    // uninitialised buffers after it.
    let mut ca65 = Options::default();
    ca65.width_hints = false;
    ca65.layout = Some(Layout {
        areas: vec![
            Area {
                name: "ZP".into(),
                start: 0,
                size: 0x100,
                ..Default::default()
            },
            Area {
                name: "MAIN".into(),
                start: 0x2000,
                size: 0x8000,
                ..Default::default()
            },
        ],
        segments: vec![
            ("ZEROPAGE".into(), "ZP".into()),
            ("CODE".into(), "MAIN".into()),
            ("RODATA".into(), "MAIN".into()),
            ("BSS".into(), "MAIN".into()),
        ],
        ..Default::default()
    });
    ca65.bank_relative_labels = true;
    let (from_ca65, warnings) = build("3dcube-ca65.s", &read("3dcube-ca65.s"), &ca65);
    assert!(warnings.is_empty(), "{warnings:?}");

    let mut asar = Options::default();
    asar.asar = true;
    asar.rom = Some(Vec::new());
    let (from_asar, warnings) = build("3dcube-asar.asm", &read("3dcube-asar.asm"), &asar);
    assert!(warnings.is_empty(), "{warnings:?}");

    // The ca65 image also holds the 32 zero bytes of the BSS (ld65 leaves them out of the file).
    assert_eq!(from_ca65.len(), from_asar.len() + 32);
    assert_eq!(from_ca65[..from_asar.len()], from_asar[..]);
    assert_eq!(from_asar.len(), 1443);
}
