//! Differential testing against ca65 (from cc65): the same instructions, written for each
//! assembler, must give the same bytes.
//!
//! The two have different dialects, which the generator papers over:
//! * ca65 picks direct page or absolute by the *value*; this assembler by the *digits written*
//!   (`$12` is direct page, `$0012` absolute). The generator writes every operand in the form
//!   both agree on: below `$100` two digits, then four, then six.
//! * ca65 spells a block move `mvn #$01,#$02`, and gives `cop`/`wdm`/`brk` their signature byte
//!   without a `#`. Both spellings are accepted here too (see tests/compat.rs), but the generator
//!   writes the plain forms. (A bare `brk` is one byte on the 6502 and 65C02 here as in ca65, but
//!   two on the 65816, where the CPU reads a signature byte; the generator does not use it.)
//! * Sizing by value alone is `Options::width_hints = false`; tests/snes_corpus.rs uses it.
//!
//! Skipped (with a message) when `ca65`/`ld65` are not installed, unless `REQUIRE_CA65=1`.

use std::path::Path;
use std::process::Command;

use as65c816::diag::Diagnostics;
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};
use m65c816_isa::opcodes::{Mnemonic, Mode, OPCODES};

fn have_ca65() -> bool {
    let ok = |tool: &str| Command::new(tool).arg("--version").output().is_ok();
    let have = ok("ca65") && ok("ld65");
    assert!(
        have || std::env::var_os("REQUIRE_CA65").is_none_or(|v| v.is_empty()),
        "REQUIRE_CA65 is set but ca65/ld65 are not installed"
    );
    if !have {
        eprintln!("skipping: ca65/ld65 not installed");
    }
    have
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 24
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// One instruction, in each dialect.
struct Line {
    ours: String,
    ca65: String,
}

/// The widths the program has set, so immediates fit.
#[derive(Clone, Copy)]
struct State {
    m8: bool,
    x8: bool,
}

fn line(opcode: u8, state: State, rng: &mut Rng) -> Line {
    let (mnemonic, mode) = OPCODES[usize::from(opcode)];
    let name = format!("{mnemonic:?}").to_ascii_lowercase();
    let byte = |r: &mut Rng| format!("${:02X}", r.below(0x100));
    let word = |r: &mut Rng| format!("${:04X}", 0x100 + r.below(0xFF00));
    let long = |r: &mut Rng| format!("${:06X}", 0x1_0000 + r.below(0xFF_0000));
    let same = |text: String| Line {
        ours: format!(" {name} {text}"),
        ca65: format!(" {name} {text}"),
    };
    match mode {
        Mode::Implied => same(String::new()),
        Mode::Accumulator => same("a".into()),
        Mode::ImmediateM | Mode::ImmediateX => {
            let eight = if mode == Mode::ImmediateM {
                state.m8
            } else {
                state.x8
            };
            let value = if eight { byte(rng) } else { word(rng) };
            same(format!("#{value}"))
        }
        Mode::Immediate8 => {
            let value = byte(rng);
            if matches!(mnemonic, Mnemonic::REP | Mnemonic::SEP) {
                same(format!("#{value}"))
            } else {
                // brk / cop / wdm
                Line {
                    ours: format!(" {name} #{value}"),
                    ca65: format!(" {name} {value}"),
                }
            }
        }
        Mode::Immediate16 => same(word(rng)),
        Mode::Direct => same(byte(rng)),
        Mode::DirectX => same(format!("{},x", byte(rng))),
        Mode::DirectY => same(format!("{},y", byte(rng))),
        Mode::DirectIndirect => same(format!("({})", byte(rng))),
        Mode::DirectXIndirect => same(format!("({},x)", byte(rng))),
        Mode::DirectIndirectY => same(format!("({}),y", byte(rng))),
        Mode::DirectIndirectLong => same(format!("[{}]", byte(rng))),
        Mode::DirectIndirectLongY => same(format!("[{}],y", byte(rng))),
        Mode::Absolute => same(word(rng)),
        Mode::AbsoluteX => same(format!("{},x", word(rng))),
        Mode::AbsoluteY => same(format!("{},y", word(rng))),
        Mode::Long => same(long(rng)),
        Mode::LongX => same(format!("{},x", long(rng))),
        Mode::StackRelative => same(format!("{},s", byte(rng))),
        Mode::StackRelativeIndirectY => same(format!("({},s),y", byte(rng))),
        Mode::Relative => {
            // The displacement from the next instruction is -128..127: the target is -126..129 away.
            let offset = rng.below(256) as i64 - 126;
            same(format!("*{offset:+}"))
        }
        Mode::RelativeLong => {
            let offset = rng.below(60000) as i64 - 30000;
            same(format!("*{offset:+}"))
        }
        Mode::AbsoluteIndirect => same(format!("({})", word(rng))),
        Mode::AbsoluteXIndirect => same(format!("({},x)", word(rng))),
        Mode::AbsoluteIndirectLong => same(format!("[{}]", word(rng))),
        Mode::BlockMove => {
            let (a, b) = (byte(rng), byte(rng));
            Line {
                ours: format!(" {name} {a},{b}"),
                ca65: format!(" {name} #{a},#{b}"),
            }
        }
    }
}

/// `rep`/`sep` change the widths; the generator follows, as both assemblers do.
fn track(opcode: u8, text: &str, state: &mut State) {
    let (mnemonic, _) = OPCODES[usize::from(opcode)];
    if matches!(mnemonic, Mnemonic::REP | Mnemonic::SEP) {
        let mask = u8::from_str_radix(text.rsplit('$').next().unwrap(), 16).unwrap();
        let set = mnemonic == Mnemonic::SEP;
        if mask & 0x20 != 0 {
            state.m8 = set;
        }
        if mask & 0x10 != 0 {
            state.x8 = set;
        }
    }
}

fn ours(lines: &[String]) -> Vec<u8> {
    ours_with_listing(lines).0
}

/// The bytes, and the listing (to find the source line of a byte).
fn ours_with_listing(lines: &[String]) -> (Vec<u8>, String) {
    let source = format!(".org $8000\n{}\n", lines.join("\n"));
    let mut loader = MemoryLoader::new();
    loader.insert("p.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let assembly = assemble("p.s", &loader, &mut sink, &linear());
    let errors: Vec<_> = sink.iter().map(|d| d.message.clone()).collect();
    assert!(assembly.succeeded(), "ours: {errors:?}\n{source}");
    let mut out = Vec::new();
    RawBinary { fill: 0 }
        .write(&assembly.image, &mut out)
        .unwrap();
    (out, as65c816::listing::listing(&assembly))
}

fn ca65(dir: &Path, lines: &[String]) -> Vec<u8> {
    let source = format!(
        ".p816\n.smart on\n.segment \"CODE\"\n{}\n",
        lines.join("\n")
    );
    std::fs::write(dir.join("p.s"), &source).unwrap();
    std::fs::write(
        dir.join("cfg"),
        "MEMORY { ROM: start=$8000, size=$20000, file=%O, fill=no; }\nSEGMENTS { CODE: load=ROM, type=ro; }\n",
    )
    .unwrap();
    let run = |tool: &str, args: &[&str]| {
        let out = Command::new(tool)
            .args(args)
            .current_dir(dir)
            .output()
            .expect("run tool");
        assert!(
            out.status.success(),
            "{tool}: {}\n{source}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run("ca65", &["p.s", "-o", "p.o"]);
    run("ld65", &["-C", "cfg", "p.o", "-o", "p.bin"]);
    std::fs::read(dir.join("p.bin")).unwrap()
}

struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("as65c816-diff-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Compare; on a difference say which instruction it is.
fn compare(dir: &Path, lines: &[Line], state_note: &str) {
    let ours_lines: Vec<String> = lines.iter().map(|l| l.ours.clone()).collect();
    let ca65_lines: Vec<String> = lines.iter().map(|l| l.ca65.clone()).collect();
    let ((a, listing), b) = (ours_with_listing(&ours_lines), ca65(dir, &ca65_lines));
    if a != b {
        let at = a
            .iter()
            .zip(&b)
            .position(|(x, y)| x != y)
            .unwrap_or(a.len().min(b.len()));
        // The listing row of the instruction that holds byte `at`.
        let address = 0x8000 + at;
        let culprit = listing
            .lines()
            .filter_map(|row| Some((usize::from_str_radix(row.get(..6)?, 16).ok()?, row)))
            .take_while(|(a, _)| *a <= address)
            .last()
            .map_or("?".to_string(), |(_, row)| row.to_string());
        let (ours_bytes, ca65_bytes) = (
            &a[at.saturating_sub(4)..(at + 6).min(a.len())],
            &b[at.saturating_sub(4)..(at + 6).min(b.len())],
        );
        panic!(
            "{state_note}: outputs differ at byte {at} (lengths {} and {})\n  listing: {culprit}\n  ours:  {ours_bytes:02X?}\n  ca65:  {ca65_bytes:02X?}",
            a.len(),
            b.len()
        );
    }
}

#[test]
fn every_opcode_in_every_width_matches_ca65() {
    if !have_ca65() {
        return;
    }
    let dir = Scratch::new("opcodes");
    let mut rng = Rng(0x0123_4567_89AB_CDEF);
    for (m8, x8) in [(true, true), (true, false), (false, true), (false, false)] {
        for round in 0..3 {
            // Each program fixes the widths with directives and avoids rep/sep, so that
            // every opcode is tried in exactly that width.
            let state = State { m8, x8 };
            let mut lines = vec![Line {
                ours: format!(
                    " .{}\n .{}",
                    if m8 { "a8" } else { "a16" },
                    if x8 { "i8" } else { "i16" }
                ),
                ca65: format!(
                    " .{}\n .{}",
                    if m8 { "a8" } else { "a16" },
                    if x8 { "i8" } else { "i16" }
                ),
            }];
            for opcode in 0..=255u8 {
                let (mnemonic, _) = OPCODES[usize::from(opcode)];
                if matches!(mnemonic, Mnemonic::REP | Mnemonic::SEP) {
                    continue;
                }
                lines.push(line(opcode, state, &mut rng));
            }
            compare(&dir.0, &lines, &format!("m8={m8} x8={x8} round {round}"));
        }
    }
}

#[test]
fn random_programs_with_rep_and_sep_match_ca65() {
    if !have_ca65() {
        return;
    }
    let dir = Scratch::new("random");
    let mut rng = Rng(0xFEED_FACE_CAFE_BEEF);
    for program in 0..30 {
        let mut state = State { m8: true, x8: true };
        let mut lines = Vec::new();
        for _ in 0..400 {
            let opcode = rng.below(256) as u8;
            let l = line(opcode, state, &mut rng);
            track(opcode, &l.ours, &mut state);
            lines.push(l);
        }
        compare(&dir.0, &lines, &format!("program {program}"));
    }
}

#[test]
fn the_known_dialect_differences() {
    if !have_ca65() {
        return;
    }
    let dir = Scratch::new("dialect");
    // ca65 reads `$0012` as a value and picks direct page; here four digits mean absolute.
    assert_eq!(ca65(&dir.0, &[" lda $0012".into()]), [0xA5, 0x12]);
    assert_eq!(ours(&[" lda $0012".into()]), [0xAD, 0x12, 0x00]);
    // ca65's bare `brk` is one byte; here, on the 65816 (the default), it carries its signature
    // byte. (On the 6502 and 65C02 it is one byte, as in ca65: tests/compat.rs.)
    assert_eq!(ca65(&dir.0, &[" brk".into()]), [0x00]);
    assert_eq!(ours(&[" brk".into()]), [0x00, 0x00]);
    // A block move names banks: ca65 needs `#` for that, and takes the bank of a plain address.
    assert_eq!(ca65(&dir.0, &[" mvn #$01,#$02".into()]), [0x54, 0x02, 0x01]);
    assert_eq!(ours(&[" mvn $01,$02".into()]), [0x54, 0x02, 0x01]);
}

#[test]
#[should_panic(expected = "outputs differ at byte 0")]
fn the_comparison_notices_a_difference() {
    if !have_ca65() {
        // Without ca65 there is nothing to compare; satisfy `should_panic` honestly.
        panic!("outputs differ at byte 0 (skipped)");
    }
    let dir = Scratch::new("selfcheck");
    // `$0012` really does assemble differently, so this must be reported.
    compare(
        &dir.0,
        &[Line {
            ours: " lda $0012".into(),
            ca65: " lda $0012".into(),
        }],
        "self-check",
    );
}

#[test]
fn programs_with_labels_and_references_match_ca65() {
    if !have_ca65() {
        return;
    }
    let dir = Scratch::new("labels");
    let mut rng = Rng(0x0BAD_C0DE_1234_5678);
    for program in 0..25 {
        let blocks = 40u64;
        let mut lines: Vec<Line> = Vec::new();
        let both = |text: String| Line {
            ours: text.clone(),
            ca65: text,
        };
        for i in 0..blocks {
            lines.push(both(format!("L{i}:")));
            for _ in 0..1 + rng.below(4) {
                lines.push(both(match rng.below(3) {
                    0 => " nop".to_string(),
                    1 => " lda #$12".to_string(),
                    _ => " inx".to_string(),
                }));
            }
            // A reference: branches only to near labels (they must be in range), the rest anywhere.
            let near = |rng: &mut Rng| {
                let lo = i.saturating_sub(3);
                let hi = (i + 3).min(blocks - 1);
                lo + rng.below(hi - lo + 1)
            };
            let any = rng.below(blocks);
            let text = match rng.below(14) {
                0 => format!(" bra L{}", near(&mut rng)),
                1 => format!(" bne L{}", near(&mut rng)),
                2 => format!(" bcs L{}", near(&mut rng)),
                3 => format!(" brl L{any}"),
                4 => format!(" jmp L{any}"),
                5 => format!(" jsr L{any}"),
                6 => format!(" jml L{any}"),
                7 => format!(" jsl L{any}"),
                8 => format!(" lda L{any}"),
                9 => format!(" lda L{any},x"),
                10 => format!(" lda #<L{any}"),
                11 => format!(" lda #>L{any}+1"),
                12 => format!(" .word L{any}, L{any}+2\n .byte ^L{any}, <(L{any}-1)"),
                _ => format!(" pea L{any}\n per L{}", near(&mut rng)),
            };
            lines.push(both(text));
        }
        compare(&dir.0, &lines, &format!("labels program {program}"));
    }
}

/// ca65 follows `rep` and `sep` in the order they are written, and these programs rely on it.
fn linear() -> Options {
    let mut options = Options::default();
    options.checks.linear_widths = true;
    options
}
