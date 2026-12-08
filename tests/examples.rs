//! The example programs: each is written twice, in ca65's syntax and in asar's, and the two must
//! assemble, with no warnings, to the same bytes. (The real `ca65`, `ld65` and `asar` give these
//! same bytes too: that was checked by hand; this keeps our assembler from drifting.) The solid
//! cube is also run on the emulator, to see that the right faces get drawn.

use as65c816::diag::{Diagnostics, Severity};
use as65c816::layout::{Area, Layout};
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};
use m65c816::{Bus, Cpu, RamBus};

fn read(dir: &str, name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/examples/{dir}/{name}",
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

/// The layout the `.cfg` file gives ld65: direct page at $00, the program at $2000, and the
/// uninitialised buffers after it.
fn ca65_options() -> Options {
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
    ca65
}

fn asar_options() -> Options {
    let mut asar = Options::default();
    asar.asar = true;
    asar.rom = Some(Vec::new());
    asar
}

/// Both dialects of one example, built: (ca65 image from $2000, asar image from $2000).
fn both(dir: &str, ca65_file: &str, asar_file: &str) -> (Vec<u8>, Vec<u8>) {
    let (from_ca65, warnings) = build(ca65_file, &read(dir, ca65_file), &ca65_options());
    assert!(warnings.is_empty(), "{warnings:?}");
    let (from_asar, warnings) = build(asar_file, &read(dir, asar_file), &asar_options());
    assert!(warnings.is_empty(), "{warnings:?}");
    (from_ca65, from_asar)
}

#[test]
fn the_3d_cube_is_the_same_program_in_both_dialects() {
    let (from_ca65, from_asar) = both("3dcube", "3dcube-ca65.s", "3dcube-asar.asm");
    // The ca65 image also holds the 32 zero bytes of the BSS (ld65 leaves them out of the file).
    assert_eq!(from_ca65.len(), from_asar.len() + 32);
    assert_eq!(from_ca65[..from_asar.len()], from_asar[..]);
    assert_eq!(from_asar.len(), 1444);
}

#[test]
fn the_solid_cube_is_the_same_program_in_both_dialects() {
    let (from_ca65, from_asar) = both("3dsolid", "3dsolid-ca65.s", "3dsolid-asar.asm");
    // The ca65 image also holds the BSS: 16 + 16 bytes of projected corners, 2 * 400 of spans.
    assert_eq!(from_ca65.len(), from_asar.len() + 832);
    assert_eq!(from_ca65[..from_asar.len()], from_asar[..]);
    assert_eq!(from_asar.len(), 1781);
}

/// An Apple IIgs, as far as the demo cares: RAM, a vertical-blank flag that flips every few
/// reads, and a keyboard with no key pressed.
struct Iigs {
    ram: RamBus,
    vbl_reads: u32,
    frames: u32,
}

impl Bus for Iigs {
    fn read(&mut self, addr: u32) -> u8 {
        match addr {
            0xE0_C019 => {
                // Three reads of "not in the blank", then three of "in the blank": each time the
                // blank begins, the demo has finished drawing a frame.
                self.vbl_reads += 1;
                if self.vbl_reads % 6 == 3 {
                    self.frames += 1;
                }
                if self.vbl_reads % 6 >= 3 { 0x80 } else { 0x00 }
            }
            0xE0_C000 => 0x00,
            _ => self.ram.read(addr),
        }
    }
    fn write(&mut self, addr: u32, value: u8) {
        self.ram.write(addr, value);
    }
}

/// The colours (palette indexes) on the Super Hi-Res screen after `frames` frames, one set per frame.
fn colours_per_frame(program: &[u8], frames: u32) -> Vec<Vec<u8>> {
    let mut bus = Iigs {
        ram: RamBus::new(),
        vbl_reads: 0,
        frames: 0,
    };
    bus.ram.memory[0x2000..0x2000 + program.len()].copy_from_slice(program);
    bus.ram.memory[0xFFFC] = 0x00;
    bus.ram.memory[0xFFFD] = 0x20;
    let mut cpu = Cpu::new();
    cpu.reset(&mut bus);
    let mut seen = Vec::new();
    let mut done = 0;
    for _ in 0..200_000_000u64 {
        cpu.step(&mut bus);
        if bus.frames > done {
            done = bus.frames;
            let screen = &bus.ram.memory[0xE1_2000..0xE1_2000 + 32_000];
            let mut present = [false; 16];
            for byte in screen {
                present[usize::from(byte >> 4)] = true;
                present[usize::from(byte & 15)] = true;
            }
            seen.push((1..16).filter(|c| present[usize::from(*c)]).collect());
            if done == frames {
                return seen;
            }
        }
    }
    panic!("the demo drew only {done} frames");
}

#[test]
fn the_solid_cube_shows_only_the_faces_that_face_us() {
    let (from_ca65, _) = build(
        "3dsolid-ca65.s",
        &read("3dsolid", "3dsolid-ca65.s"),
        &ca65_options(),
    );
    // The screen is snapshot as each blank begins, which is before the demo draws that frame's
    // picture: the first snapshot is blank, and each later one shows the frame before it.
    let frames = colours_per_frame(&from_ca65, 121).split_off(1);
    for (n, colours) in frames.iter().enumerate() {
        // A cube shows one, two or three faces, never both of an opposite pair: colours 1/2,
        // 3/4 and 5/6 are the opposite faces.
        assert!((1..=3).contains(&colours.len()), "frame {n}: {colours:?}");
        for pair in [(1, 2), (3, 4), (5, 6)] {
            assert!(
                !(colours.contains(&pair.0) && colours.contains(&pair.1)),
                "frame {n}: opposite faces {pair:?} both drawn: {colours:?}"
            );
        }
    }
    // All six faces come into view as it turns.
    let mut all: Vec<u8> = frames.concat();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all, [1, 2, 3, 4, 5, 6]);
}

#[test]
fn the_wireframe_cube_stays_on_screen_and_is_drawn_in_one_colour() {
    let (from_ca65, _) = build(
        "3dcube-ca65.s",
        &read("3dcube", "3dcube-ca65.s"),
        &ca65_options(),
    );
    let frames = colours_per_frame(&from_ca65, 60).split_off(1);
    assert!(frames.iter().all(|colours| colours == &[1]), "{frames:?}");
}

#[test]
fn the_native_versions_build_to_the_same_bytes_as_the_ca65_ones() {
    for (dir, name) in [("3dcube", "3dcube"), ("3dsolid", "3dsolid")] {
        let ca65 = format!("{name}-ca65.s");
        let native = format!("{name}-as65c816.s");
        let (expected, _) = build(&ca65, &read(dir, &ca65), &ca65_options());
        let (actual, warnings) = build(&native, &read(dir, &native), &ca65_options());
        assert!(warnings.is_empty(), "{native}: {warnings:?}");
        assert_eq!(actual, expected, "{native}");
    }
}
