//! The disassembler for the SPC700 and the Super FX: the text of every opcode assembles back to the
//! bytes it was read from.

use as65c816::arch::Arch;
use as65c816::diag::{Diagnostics, Severity};
use as65c816::disasm::{DisasmOptions, disassemble_bytes};
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};

fn reassemble(text: &str) -> Vec<u8> {
    let mut loader = MemoryLoader::new();
    loader.insert("d.s", text.as_bytes());
    let mut sink = Diagnostics::new();
    let assembly = assemble("d.s", &loader, &mut sink, &Options::default());
    let errors: Vec<_> = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect();
    assert!(errors.is_empty(), "{text}\n{errors:?}");
    let mut out = Vec::new();
    RawBinary { fill: 0 }
        .write(&assembly.image, &mut out)
        .unwrap();
    out
}

fn options(arch: Arch, origin: u32) -> DisasmOptions {
    DisasmOptions {
        arch,
        origin,
        ..Default::default()
    }
}

/// Every opcode, with a few operand byte pairs, disassembled alone and put back together.
fn every_opcode(arch: Arch, origin: u32) {
    for operands in [
        [0x12, 0x34],
        [0xF0, 0x80],
        [0x7F, 0x01],
        [0x00, 0x00],
        [0xFF, 0xFF],
    ] {
        for op in 0..=255u8 {
            let bytes = [op, operands[0], operands[1], 0xEA, 0xEA, 0xEA];
            let text = disassemble_bytes(&bytes, &options(arch, origin));
            // The first instruction's length is as many bytes as it comes back to (the rest are
            // the padding, which also disassembles).
            let back = reassemble(&text);
            assert_eq!(
                back, bytes,
                "{arch:?} opcode {op:02X} {operands:02X?}:\n{text}"
            );
        }
    }
}

#[test]
fn every_spc700_opcode_round_trips() {
    every_opcode(Arch::Spc700, 0x0200);
}

#[test]
fn every_super_fx_opcode_round_trips() {
    every_opcode(Arch::SuperFx, 0x008000);
    // After an ALT prefix too.
    for prefix in [0x3D, 0x3E, 0x3F] {
        for op in 0..=255u8 {
            let bytes = [prefix, op, 0x12, 0x34, 0xEA];
            let text = disassemble_bytes(&bytes, &options(Arch::SuperFx, 0x008000));
            assert_eq!(reassemble(&text), bytes, "{prefix:02X} {op:02X}:\n{text}");
        }
    }
}

#[test]
fn the_text_reads_as_the_instructions_were_written() {
    let text = disassemble_bytes(
        &[0xE8, 0x12, 0xC4, 0x20, 0x2F, 0xFC, 0x01, 0x3F, 0x34, 0x12],
        &options(Arch::Spc700, 0x0400),
    );
    assert_eq!(
        text,
        ".arch spc700\n.org $0400\n    mov a,#$12\n    mov $20,a\n    bra $0402\n    tcall 0\n    call $1234\n"
    );
    let text = disassemble_bytes(
        &[0xB1, 0x3D, 0x51, 0xA2, 0x7F],
        &options(Arch::SuperFx, 0x8000),
    );
    assert_eq!(
        text,
        ".arch superfx\n.org $008000\n    from r1\n    adc r1\n    ibt r2,#$7F\n"
    );
}

#[test]
fn bytes_that_end_inside_an_instruction_become_data() {
    let text = disassemble_bytes(&[0x00, 0x3F, 0x12], &options(Arch::Spc700, 0));
    assert!(text.ends_with("    nop\n    .db $3F, $12\n"), "{text}");
    let text = disassemble_bytes(&[0x01, 0xF1, 0x12], &options(Arch::SuperFx, 0));
    assert!(text.ends_with("    nop\n    .db $F1, $12\n"), "{text}");
}

#[test]
fn annotations_show_the_address_and_bytes() {
    let text = disassemble_bytes(
        &[0xE8, 0x12],
        &DisasmOptions {
            annotate: true,
            ..options(Arch::Spc700, 0x0400)
        },
    );
    assert!(
        text.contains("mov a,#$12") && text.contains("; 0400: E8 12"),
        "{text}"
    );
}

#[cfg(feature = "lsp")]
#[test]
fn the_language_server_knows_these_cpus() {
    use lsp_types::{HoverContents, Position};
    let text = ".arch spc700\n mov a,#$12\n.arch 65816\n lda #$12\n";
    let value = |position| match as65c816::lsp::hover(text, position)
        .expect("hover")
        .contents
    {
        HoverContents::Markup(m) => m.value,
        other => panic!("{other:?}"),
    };
    let spc = value(Position::new(1, 2));
    assert!(
        spc.contains("SPC700") && spc.contains("`mov a,#dp`") && spc.contains("E8"),
        "{spc}"
    );
    assert!(value(Position::new(3, 2)).contains("LDA"));
    let names = |t: &str| -> Vec<String> {
        as65c816::lsp::completions(t)
            .into_iter()
            .map(|i| i.label)
            .collect()
    };
    let spc = names(".arch spc700\n");
    assert!(spc.contains(&"tcall".to_string()) && spc.contains(&"mov".to_string()));
    assert!(!spc.contains(&"lda".to_string()));
    let gsu = names("arch superfx\n");
    assert!(gsu.contains(&"ibt".to_string()) && !gsu.contains(&"lda".to_string()));
    assert!(names("").contains(&"lda".to_string()));
}

#[cfg(feature = "cli")]
#[test]
fn the_command_line_disassembles_for_another_cpu() {
    let dir = std::env::temp_dir().join(format!("as65c816-dis-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.bin");
    std::fs::write(&file, [0xE8, 0x12, 0x6F]).unwrap();
    let out = assert_cmd::Command::cargo_bin("as65c816")
        .unwrap()
        .args(["disasm", "--arch", "spc700", "--origin", "0x400"])
        .arg(&file)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        ".arch spc700\n.org $0400\n    mov a,#$12\n    ret\n"
    );
}

/// Bytes that end inside an instruction come back as nothing (the caller turns them into data),
/// whichever byte is missing.
#[test]
fn every_prefix_of_every_instruction_is_cut_or_whole() {
    use as65c816::arch::{spc700, superfx};
    for op in 0..=255u8 {
        for second in [0x00u8, 0x12, 0xA5, 0xF0] {
            let bytes = [op, second, 0x34, 0x56];
            for len in 0..=bytes.len() {
                for (name, f) in [
                    (
                        "spc700",
                        spc700::disassemble as fn(&[u8], u32) -> Option<(String, usize)>,
                    ),
                    ("superfx", superfx::disassemble),
                ] {
                    if let Some((text, taken)) = f(&bytes[..len], 0x8000) {
                        assert!(taken >= 1 && taken <= len, "{name} {op:02X} {len}: {text}");
                    } else {
                        assert!(len < 4 || len == 0, "{name} {op:02X} {len}");
                    }
                }
            }
        }
    }
}

/// Every instruction of the two CPUs has documented forms, and each says its syntax and length.
#[test]
fn every_instruction_lists_its_forms() {
    for arch in [Arch::Spc700, Arch::SuperFx] {
        let names = arch.mnemonics();
        assert!(names.len() > 40, "{arch:?}");
        for name in names {
            let forms = arch.forms(&name);
            assert!(!forms.is_empty(), "{arch:?} {name}");
            for form in forms {
                assert!(form.syntax.starts_with(&name), "{}", form.syntax);
                assert!(!form.opcode.is_empty() && form.bytes >= 1);
            }
        }
        assert!(arch.forms("nothing-like-this").is_empty());
    }
}
