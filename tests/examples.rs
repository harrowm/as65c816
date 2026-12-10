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
    // (Line ends are made `\n`: a checkout on Windows may have `\r\n`.)
    std::fs::read_to_string(format!(
        "{}/examples/{dir}/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
    .replace("\r\n", "\n")
}

/// Assemble `text`; the bytes from `$2000`, and the messages that were not notes.
fn build(name: &str, text: &str, options: &Options) -> (Vec<u8>, Vec<String>) {
    build_with(name, text, &[], options)
}

/// As [`build`], with other files (an `incsrc`, a `table`) for the source to find.
fn build_with(
    name: &str,
    text: &str,
    files: &[(&str, String)],
    options: &Options,
) -> (Vec<u8>, Vec<String>) {
    let mut loader = MemoryLoader::new();
    loader.insert(name, text.as_bytes());
    for (file, contents) in files {
        loader.insert(*file, contents.as_bytes());
    }
    let mut sink = Diagnostics::new();
    let assembly = assemble(name, &loader, &mut sink, options);
    let messages: Vec<String> = sink
        .iter()
        .filter(|d| d.severity != Severity::Note)
        .map(|d| d.message.clone())
        .collect();
    assert!(assembly.succeeded(), "{name}: {messages:?}");
    if options.language.dialect == as65c816::Dialect::Asar {
        return (assembly.rom.unwrap()[0x2000..].to_vec(), messages);
    }
    let mut out = Vec::new();
    RawBinary { fill: 0 }
        .write(&assembly.image, &mut out)
        .unwrap();
    // (The image starts at its lowest address: $00 with direct-page data, $2000 without.)
    let lowest = assembly
        .image
        .segments()
        .iter()
        .map(|s| s.address)
        .min()
        .unwrap_or(0) as usize;
    (out[0x2000 - lowest..].to_vec(), messages)
}

/// The layout the `.cfg` file gives ld65: direct page at $00, the program at $2000, and the
/// uninitialised buffers after it.
fn ca65_options() -> Options {
    let mut ca65 = Options::default();
    ca65.checks.width_hints = false;
    ca65.linking.layout = Some(Layout {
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
    ca65.linking.bank_relative_labels = true;
    ca65
}

fn asar_options() -> Options {
    let mut asar = Options::default();
    asar.language.dialect = as65c816::Dialect::Asar;
    asar.inputs.rom = Some(Vec::new());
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
    assert_eq!(from_asar.len(), 1459);
}

#[test]
fn the_solid_cube_is_the_same_program_in_both_dialects() {
    let (from_ca65, from_asar) = both("3dsolid", "3dsolid-ca65.s", "3dsolid-asar.asm");
    // The ca65 image also holds the BSS: 16 + 16 bytes of projected corners, 2 * 400 of spans.
    assert_eq!(from_ca65.len(), from_asar.len() + 832);
    assert_eq!(from_ca65[..from_asar.len()], from_asar[..]);
    assert_eq!(from_asar.len(), 1793);
}

/// Fixed pseudo-random bytes (an xorshift), the same every run.
fn fill_with_junk(memory: &mut [u8]) {
    let mut state = 0x2545_F491_u32;
    for byte in memory {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        *byte = (state >> 8) as u8;
    }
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
    let (seen, _) = run_frames(program, frames);
    assert_eq!(seen.len() as u32, frames, "the demo stopped drawing");
    seen
}

/// As `colours_per_frame`, and every address an instruction was fetched from.
fn run_frames(program: &[u8], frames: u32) -> (Vec<Vec<u8>>, std::collections::BTreeSet<u32>) {
    let (seen, fetched, _) = run_frames_and_palettes(program, frames);
    (seen, fetched)
}

/// As `run_frames`, and the 32 bytes of palette 0 as each frame began.
fn run_frames_and_palettes(
    program: &[u8],
    frames: u32,
) -> (Vec<Vec<u8>>, std::collections::BTreeSet<u32>, Vec<Vec<u8>>) {
    let mut bus = Iigs {
        ram: RamBus::new(),
        vbl_reads: 0,
        frames: 0,
    };
    // A real machine's RAM holds whatever was there before: a program that reads a buffer it has not
    // written (the BSS is not in the file) must not get away with zeros.
    fill_with_junk(&mut bus.ram.memory[..0x1_0000]);
    bus.ram.memory[0x2000..0x2000 + program.len()].copy_from_slice(program);
    bus.ram.memory[0xFFFC] = 0x00;
    bus.ram.memory[0xFFFD] = 0x20;
    let mut cpu = Cpu::new();
    cpu.reset(&mut bus);
    let mut seen = Vec::new();
    let mut palettes = Vec::new();
    let mut fetched = std::collections::BTreeSet::new();
    let mut done = 0;
    for _ in 0..200_000_000u64 {
        fetched.insert((u32::from(cpu.regs.pbr) << 16) | u32::from(cpu.regs.pc));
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
            palettes.push(bus.ram.memory[0xE1_9E00..0xE1_9E20].to_vec());
            if done == frames {
                return (seen, fetched, palettes);
            }
        }
    }
    (seen, fetched, palettes)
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

/// Run the wireframe cube and say whether it stays on screen in colour 1 with its palette intact.
fn wireframe_is_fine(source: &str) -> bool {
    let (mut program, _) = build("3dcube-ca65.s", source, &ca65_options());
    // The file ld65 writes has no BSS (32 bytes: ProjX and ProjY): on the machine they are whatever
    // was in memory.
    program.truncate(program.len() - 32);
    let (frames, _, palettes) = run_frames_and_palettes(&program, 60);
    // (The first snapshot is before anything is drawn. A program that hangs gives fewer frames.)
    frames.len() == 60
        && frames.iter().skip(1).all(|colours| colours == &[1])
        && palettes.iter().all(|p| p[..4] == [0x00, 0x00, 0xEF, 0x03])
}

#[test]
fn the_wireframe_cube_stays_on_screen_and_is_drawn_in_one_colour() {
    assert!(wireframe_is_fine(&read("3dcube", "3dcube-ca65.s")));
}

#[test]
fn the_wireframe_check_notices_an_erase_of_a_cube_never_projected() {
    // Without the `jsr ProjectVertices` before the loop, the first erase draws lines between
    // whatever the machine had in ProjX and ProjY: 16-bit Bresenham on arbitrary endpoints never
    // finishes, and the screen stays blank.
    let original = read("3dcube", "3dcube-ca65.s");
    let source = original.replacen("        jsr ProjectVertices\n\n", "\n", 1);
    assert_ne!(source, original);
    assert!(!wireframe_is_fine(&source));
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

/// Addresses the CPU fetched an instruction from that the assembler did not put one at, and how
/// many addresses it fetched from.
fn strays(name: &str, source: &str, options: &Options) -> (Vec<u32>, usize) {
    let mut loader = MemoryLoader::new();
    loader.insert(name, source.as_bytes());
    let mut sink = Diagnostics::new();
    let assembly = assemble(name, &loader, &mut sink, options);
    assert!(assembly.succeeded());
    let mut image = Vec::new();
    RawBinary { fill: 0 }
        .write(&assembly.image, &mut image)
        .unwrap();
    let starts: std::collections::BTreeSet<u32> = as65c816::listing::listing(&assembly)
        .lines()
        .filter_map(|l| u32::from_str_radix(l.split_whitespace().next()?, 16).ok())
        .collect();
    // (The image starts at its lowest address: $00 with direct-page data, $2000 without.)
    let lowest = assembly
        .image
        .segments()
        .iter()
        .map(|s| s.address)
        .min()
        .unwrap_or(0) as usize;
    let (_, fetched) = run_frames(&image[0x2000 - lowest..], 60);
    let strays = fetched.iter().filter(|pc| !starts.contains(pc)).copied();
    (strays.collect(), fetched.len())
}

#[test]
fn the_cpu_only_ever_fetches_from_where_the_analysis_put_an_instruction() {
    // If a width had been got wrong, an immediate would be one byte too long or short, and
    // the CPU, which does know M and X, would land in the middle of an instruction.
    for (dir, name) in [
        ("3dcube", "3dcube-as65c816.s"),
        ("3dsolid", "3dsolid-as65c816.s"),
    ] {
        let (strays, fetched) = strays(name, &read(dir, name), &ca65_options());
        assert!(strays.is_empty(), "{name}: fetched from {strays:06X?}");
        assert!(fetched > 200, "{name}: only {fetched} addresses");
    }
}

#[test]
fn the_fetch_check_notices_a_wrong_width() {
    // Without the `.a8` that ca65 needs, following rep and sep in order gets @OddPixel wrong.
    let original = read("3dcube", "3dcube-ca65.s");
    let source = original.replace(
        "        .a8                 ; reached by a branch while the accumulator is 8 bits
",
        "",
    );
    assert_ne!(source, original, "the `.a8` line was not found");
    let mut linear = ca65_options();
    linear.checks.linear_widths = true;
    let (strays, _) = strays("3dcube-ca65.s", &source, &linear);
    assert!(!strays.is_empty());
}

// ---- the rotozoomer ---------------------------------------------------------------------------

/// The screens (32,000 bytes of bank $E1, as each blank begins) and the final texture.
fn rotozoom_screens(program: &[u8], frames: u32) -> (Vec<Vec<u8>>, Vec<u8>) {
    let mut bus = Iigs {
        ram: RamBus::new(),
        vbl_reads: 0,
        frames: 0,
    };
    // A real machine's RAM holds whatever was there before: a program that reads a buffer it has not
    // written (the BSS is not in the file) must not get away with zeros.
    fill_with_junk(&mut bus.ram.memory[..0x1_0000]);
    bus.ram.memory[0x2000..0x2000 + program.len()].copy_from_slice(program);
    bus.ram.memory[0xFFFC] = 0x00;
    bus.ram.memory[0xFFFD] = 0x20;
    let mut cpu = Cpu::new();
    cpu.reset(&mut bus);
    let mut screens = Vec::new();
    let mut done = 0;
    for _ in 0..400_000_000u64 {
        cpu.step(&mut bus);
        if bus.frames > done {
            done = bus.frames;
            screens.push(bus.ram.memory[0xE1_2000..0xE1_2000 + 32_000].to_vec());
            if done == frames {
                break;
            }
        }
    }
    assert_eq!(screens.len() as u32, frames, "the demo stopped drawing");
    (screens, bus.ram.memory[0x4000..0x5000].to_vec())
}

/// The sine table the programs make: sin(i * 2pi / 256) * 256, to the nearest whole number.
fn sine(i: i64) -> i64 {
    ((i as f64 * std::f64::consts::TAU / 256.0).sin() * 256.0).round() as i64
}

/// What the program should draw in frame `n` (the angle is `n`, the zoom position `2n`), worked out
/// the way the program does, in 16-bit fixed point.
fn rotozoom_model(n: i64, texture: &[u8]) -> Vec<u8> {
    let mul = |a: i64, b: i64| {
        let product = (a.abs() * b) as u64;
        let magnitude = ((product >> 8) & 0xFFFF) as i64;
        if a < 0 { -magnitude } else { magnitude }
    };
    let low = |a: i64, b: i64| (a * b) & 0xFFFF;
    let wrap = |x: i64| x & 0xFFFF;
    let zoom = 256 + (sine((2 * n) & 0xFF) >> 1);
    let (sin, cos) = (sine(n & 0xFF), sine((n + 64) & 0xFF));
    let (du_x, dv_x) = (wrap(mul(cos, zoom)), wrap(mul(sin, zoom)));
    let (du_y, dv_y) = (wrap(-dv_x), du_x);
    let signed = |x: i64| if x >= 0x8000 { x - 0x10000 } else { x };
    let mut row_u = wrap(0x2000 - low(signed(du_x), 160) - low(signed(du_y), 100));
    let mut row_v = wrap(0x2000 - low(signed(dv_x), 160) - low(signed(dv_y), 100));
    let mut screen = Vec::with_capacity(32_000);
    for _ in 0..200 {
        let (mut u, mut v) = (row_u, row_v);
        for _ in 0..160 {
            let mut byte = 0;
            for _ in 0..2 {
                let index = ((v >> 8) & 63) * 64 + ((u >> 8) & 63);
                byte = byte << 4 | texture[index as usize];
                u = wrap(u + du_x);
                v = wrap(v + dv_x);
            }
            screen.push(byte);
        }
        row_u = wrap(row_u + du_y);
        row_v = wrap(row_v + dv_y);
    }
    screen
}

fn rotozoom_checks(program: &[u8]) {
    // The screen is snapshot as each blank begins, before that frame is drawn: snapshot 0 is blank,
    // and each later one shows the frame before it.
    let (screens, texture) = rotozoom_screens(program, 4);
    assert!(screens[0].iter().all(|b| *b == 0));
    // The texture: grid lines in colours 1..14, text in 15, black between.
    assert!(texture.iter().all(|c| *c <= 15));
    assert!(texture[0] == 1 && texture[1] == 1 && texture[64] == 1 && texture[65] == 0);
    // (182 set bits in "as65c816", 39 in "-rs".)
    assert_eq!(texture.iter().filter(|c| **c == 15).count(), 221);
    // Frame 0 is the texture straight, centred on the middle of the screen.
    for (x, y) in [(0usize, 0usize), (160, 100), (319, 199), (37, 151)] {
        let at = |x: usize, y: usize| {
            let byte = screens[1][y * 160 + x / 2];
            if x.is_multiple_of(2) {
                byte >> 4
            } else {
                byte & 15
            }
        };
        let expected = texture[((y + 60) % 64) * 64 + x % 64];
        assert_eq!(at(x, y), expected, "pixel ({x}, {y})");
    }
    for n in 0..3 {
        assert!(
            screens[n as usize + 1] == rotozoom_model(n, &texture),
            "frame {n} differs from the model"
        );
    }
    assert_ne!(screens[1], screens[2], "the picture does not move");
}

#[test]
fn the_rotozoomer_draws_what_the_model_says() {
    let (program, warnings) = build(
        "rotozoom-as65c816.s",
        &read("rotozoom", "rotozoom-as65c816.s"),
        &ca65_options(),
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    rotozoom_checks(&program);
}

#[test]
fn the_asar_rotozoomer_is_the_same_program_and_draws_the_same_picture() {
    let (native, _) = build(
        "rotozoom-as65c816.s",
        &read("rotozoom", "rotozoom-as65c816.s"),
        &ca65_options(),
    );
    let (asar, warnings) = build(
        "rotozoom-asar.asm",
        &read("rotozoom", "rotozoom-asar.asm"),
        &asar_options(),
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    // (asar's image is the ROM, which runs on past the program: compare what the native one has.)
    assert_eq!(asar[..native.len()], native[..]);
    // And the ca65 source, which the real ca65 and ld65 build to these same bytes too.
    let (ca65, warnings) = build(
        "rotozoom-ca65.s",
        &read("rotozoom", "rotozoom-ca65.s"),
        &ca65_options(),
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(ca65, native);
    rotozoom_checks(&asar[..native.len()]);
}

#[test]
fn the_native_programs_with_their_toml_files_are_the_files_ld65_writes() {
    // The `.toml` layouts mark BSS as not part of the file, as the `.cfg` files do: the file is the
    // same bytes and the same length as the ca65 one (the BSS is whatever the machine had there).
    for (dir, name) in [("3dcube", "3dcube"), ("3dsolid", "3dsolid")] {
        let toml = read(dir, &format!("{name}.toml"));
        let layout = as65c816::config::parse_layout(&toml).unwrap();
        let mut options = ca65_options();
        options.linking.layout = Some(layout);
        let native = format!("{name}-as65c816.s");
        let (actual, warnings) = build(&native, &read(dir, &native), &options);
        assert!(warnings.is_empty(), "{native}: {warnings:?}");
        let ca65 = format!("{name}-ca65.s");
        let (with_bss, _) = build(&ca65, &read(dir, &ca65), &ca65_options());
        let (asar, _) = build(
            &format!("{name}-asar.asm"),
            &read(dir, &format!("{name}-asar.asm")),
            &asar_options(),
        );
        assert_eq!(actual.len(), asar.len(), "{native}");
        assert_eq!(actual[..], with_bss[..actual.len()], "{native}");
    }
}

// ---- the banner ---------------------------------------------------------------------------------

/// The layout of the banner (`banner.toml` and `banner.cfg`): the program at $2000, in three segments.
fn banner_options() -> Options {
    let mut options = Options::default();
    options.checks.width_hints = false;
    options.linking.layout = Some(Layout {
        areas: vec![Area {
            name: "MAIN".into(),
            start: 0x2000,
            size: 0x8000,
            ..Default::default()
        }],
        segments: vec![
            ("CODE".into(), "MAIN".into()),
            ("TEXT".into(), "MAIN".into()),
            ("RODATA".into(), "MAIN".into()),
        ],
        ..Default::default()
    });
    options.linking.bank_relative_labels = true;
    options
}

/// What the program sends to COUT before it asks ProDOS to QUIT (after waiting for a key).
fn banner_output(program: &[u8]) -> Vec<u8> {
    let mut bus = RamBus::new();
    bus.memory[0x2000..0x2000 + program.len()].copy_from_slice(program);
    bus.memory[0xFDED] = 0x60; // COUT: rts
    bus.memory[0xFD0C] = 0x60; // RDKEY: rts
    bus.memory[0xFFFC] = 0x00;
    bus.memory[0xFFFD] = 0x20;
    let mut cpu = Cpu::new();
    cpu.reset(&mut bus);
    let mut printed = Vec::new();
    let mut waited = false;
    for _ in 0..100_000 {
        match cpu.regs.pc {
            0xFDED => printed.push(cpu.regs.a as u8),
            0xFD0C => waited = true,
            0xBF00 => {
                // the MLI call: QUIT, which must come after the wait for a key
                assert!(waited, "the banner quit without waiting for a key");
                return printed;
            }
            _ => {}
        }
        cpu.step(&mut bus);
    }
    panic!("the banner did not quit: printed {printed:02X?}");
}

#[test]
fn the_banner_is_the_same_program_in_three_dialects_and_prints_its_messages() {
    let native = read("banner", "banner-as65c816.s");
    let (from_native, warnings) = build("banner-as65c816.s", &native, &banner_options());
    assert!(warnings.is_empty(), "{warnings:?}");
    let (from_ca65, warnings) = build(
        "banner-ca65.s",
        &read("banner", "banner-ca65.s"),
        &banner_options(),
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    let table = read("banner", "apple2.tbl");
    let (from_asar, warnings) = build_with(
        "banner-asar.asm",
        &read("banner", "banner-asar.asm"),
        &[("apple2.tbl", table)],
        &asar_options(),
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    // The native program is written without dots; with them it is the same program.
    let mut dotted = banner_options();
    dotted.language.dotless = false;
    let (from_dotted, warnings) = build(
        "banner-dotted.s",
        &as65c816::dialect::dotless_to_dotted(&native),
        &dotted,
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(from_dotted, from_native);
    assert_eq!(from_native.len(), 104);
    assert_eq!(from_ca65, from_native);
    assert_eq!(from_asar[..from_native.len()], from_native[..]);
    // Each message with the high bit set on every character, and a carriage return after it.
    let expected: Vec<u8> = ["HELLO FROM AS65C816", "VERSION 0.3", "GOODBYE"]
        .iter()
        .flat_map(|m| m.bytes().chain([0x0D]).map(|b| b | 0x80))
        .collect();
    assert_eq!(banner_output(&from_native), expected);
}

// ---- the toolbox skeleton -----------------------------------------------------------------------

#[test]
fn the_toolbox_example_builds_cleanly_and_its_unit_test_passes() {
    let text = read("toolbox", "toolbox-as65c816.s");
    // The program itself: no warnings, and it ends in the GS/OS quit call.
    let mut loader = MemoryLoader::new();
    loader.insert("toolbox-as65c816.s", text.as_bytes());
    let mut sink = Diagnostics::new();
    let plain = assemble(
        "toolbox-as65c816.s",
        &loader,
        &mut sink,
        &Options::default(),
    );
    assert!(plain.succeeded());
    assert!(sink.iter().next().is_none(), "the program warns");
    // With the stand-in toolbox: the test block runs on the CPU model.
    let mut options = Options::default();
    options.inputs.defines.push(("test_only".into(), 1));
    let mut sink = Diagnostics::new();
    let assembly = assemble("toolbox-as65c816.s", &loader, &mut sink, &options);
    assert!(assembly.succeeded());
    let outcomes = as65c816::testrun::run(&assembly);
    assert_eq!(outcomes.len(), 1);
    assert!(
        outcomes[0].failures.is_empty(),
        "{:?}",
        outcomes[0].failures
    );
}

#[test]
fn the_native_examples_have_no_dotted_keywords_left() {
    // Native syntax is dotless: giving every keyword its dot and taking the dots off again must
    // give back the same text. A keyword still written with a dot comes back without it.
    // (What stays dotted on purpose, such as `name .set value`, comes back dotted.)
    for (dir, name) in [
        ("banner", "banner-as65c816.s"),
        ("rotozoom", "rotozoom-as65c816.s"),
        ("3dcube", "3dcube-as65c816.s"),
        ("3dsolid", "3dsolid-as65c816.s"),
        ("toolbox", "toolbox-as65c816.s"),
        ("rainbow", "rainbow-as65c816.s"),
    ] {
        let text = read(dir, name);
        let converted =
            as65c816::dialect::dotted_to_dotless(&as65c816::dialect::dotless_to_dotted(&text));
        if converted != text {
            let line = text
                .lines()
                .zip(converted.lines())
                .position(|(a, b)| a != b)
                .map_or(0, |i| i + 1);
            panic!("{name}:{line} still has a dotted keyword");
        }
    }
}

#[test]
fn the_native_solid_cube_works_its_sine_table_out_with_sin() {
    let source = read("3dsolid", "3dsolid-as65c816.s");
    assert!(
        source.contains("round(sin("),
        "the table is no longer worked out by sin()"
    );
    let (native, warnings) = build("3dsolid-as65c816.s", &source, &ca65_options());
    assert!(warnings.is_empty(), "{warnings:?}");
    let (from_ca65, _) = build(
        "3dsolid-ca65.s",
        &read("3dsolid", "3dsolid-ca65.s"),
        &ca65_options(),
    );
    assert_eq!(native, from_ca65);
}

#[test]
fn the_native_3d_cube_works_its_sine_table_out_with_sin() {
    // The native program computes the table with `round(sin(...) * 256)`; the ca65 and asar
    // versions list a quarter turn by hand. All three must come out byte for byte the same (which
    // `round` makes true: a plain truncation would differ in 130 bytes).
    let source = read("3dcube", "3dcube-as65c816.s");
    assert!(
        source.contains("round(sin("),
        "the table is no longer worked out by sin()"
    );
    let (native, warnings) = build("3dcube-as65c816.s", &source, &ca65_options());
    assert!(warnings.is_empty(), "{warnings:?}");
    let (from_ca65, _) = build(
        "3dcube-ca65.s",
        &read("3dcube", "3dcube-ca65.s"),
        &ca65_options(),
    );
    assert_eq!(native, from_ca65);
}

#[test]
fn the_native_examples_are_as_the_formatter_writes_them() {
    // `as65c816 fmt --dotless --write FILE` fixes a failure here. (CI also runs `fmt --check`.)
    for (dir, name) in [
        ("banner", "banner-as65c816.s"),
        ("rotozoom", "rotozoom-as65c816.s"),
        ("3dcube", "3dcube-as65c816.s"),
        ("3dsolid", "3dsolid-as65c816.s"),
        ("toolbox", "toolbox-as65c816.s"),
        ("rainbow", "rainbow-as65c816.s"),
    ] {
        let text = read(dir, name);
        let formatted = as65c816::dialect::dotted_to_dotless_aligned(
            &as65c816::format::format_source(&as65c816::dialect::dotless_to_dotted(&text)),
            as65c816::format::COMMENT_COLUMN,
        );
        if formatted != text {
            let line = text
                .lines()
                .zip(formatted.lines())
                .position(|(a, b)| a != b)
                .map_or(0, |i| i + 1);
            panic!("{name}:{line} is not as the formatter writes it: run `fmt --dotless --write`");
        }
    }
}

#[test]
fn the_native_rotozoomer_works_its_sine_table_out_with_sin() {
    // The ca65 version lists the same 256 values, and asar's rounds its own sin(): the bytes of
    // the three programs are compared by the tests above.
    let source = read("rotozoom", "rotozoom-as65c816.s");
    assert!(
        source.contains("round(sin("),
        "the table is no longer worked out by sin()"
    );
}

// ---- the rainbow ------------------------------------------------------------------------------

/// What the rainbow has set up as each blank begins: the 200 scanline control bytes, the 16
/// palettes of 16 colours, and the pixels of the screen.
fn rainbow_frames(program: &[u8], frames: u32) -> Vec<(Vec<u8>, Vec<u16>, Vec<u8>)> {
    let mut bus = Iigs {
        ram: RamBus::new(),
        vbl_reads: 0,
        frames: 0,
    };
    fill_with_junk(&mut bus.ram.memory[..0x1_0000]);
    fill_with_junk(&mut bus.ram.memory[0xE1_0000..0xE2_0000]);
    bus.ram.memory[0x2000..0x2000 + program.len()].copy_from_slice(program);
    bus.ram.memory[0xFFFC] = 0x00;
    bus.ram.memory[0xFFFD] = 0x20;
    let mut cpu = Cpu::new();
    cpu.reset(&mut bus);
    let mut seen = Vec::new();
    let mut done = 0;
    for _ in 0..50_000_000u64 {
        cpu.step(&mut bus);
        if bus.frames > done {
            done = bus.frames;
            let m = &bus.ram.memory;
            let colours = (0..256)
                .map(|n| {
                    let at = 0xE1_9E00 + n * 2;
                    u16::from(m[at]) | (u16::from(m[at + 1]) << 8)
                })
                .collect();
            seen.push((
                m[0xE1_9D00..0xE1_9D00 + 200].to_vec(),
                colours,
                m[0xE1_2000..0xE1_2000 + 32_000].to_vec(),
            ));
            if done == frames {
                break;
            }
        }
    }
    assert_eq!(seen.len() as u32, frames, "the rainbow stopped drawing");
    seen
}

#[test]
fn the_rainbow_shows_all_256_colours_and_slides() {
    let (program, warnings) = build(
        "rainbow-as65c816.s",
        &read("rainbow", "rainbow-as65c816.s"),
        &ca65_options(),
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    let frames = rainbow_frames(&program, 8);
    let (scb, colours, pixels) = &frames[7];
    // Every scanline is drawn with the palette of its band of 13 lines.
    for (line, palette) in scb.iter().enumerate() {
        assert_eq!(usize::from(*palette), line / 13, "line {line}");
    }
    // Every line has the same 16 columns of 20 pixels, in colours 0 to 15.
    for (n, byte) in pixels.iter().enumerate() {
        let column = (n % 160) / 10;
        assert_eq!(usize::from(*byte), column * 17, "byte {n}");
    }
    // Each palette is one brightness, with the hue going round the wheel across its colours, and
    // the brightness falls from one palette to the next.
    let mut distinct = colours.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert!(distinct.len() >= 150, "only {} colours", distinct.len());
    let brightness = |p: usize| -> u32 {
        colours[p * 16..p * 16 + 16]
            .iter()
            .map(|c| u32::from(c & 0xF) + u32::from((c >> 4) & 0xF) + u32::from((c >> 8) & 0xF))
            .sum()
    };
    for p in 0..15 {
        assert!(brightness(p) > brightness(p + 1), "palette {p}");
    }
    // The hues slide: four frames on, each colour has what the next one had.
    let earlier = &frames[3].1;
    for p in 0..16 {
        for c in 0..15 {
            assert_eq!(colours[p * 16 + c], earlier[p * 16 + c + 1], "{p}/{c}");
        }
    }
}
