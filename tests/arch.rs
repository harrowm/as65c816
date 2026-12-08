//! The SPC700 (and, later, the Super FX) through the whole assembler: `.arch` in the native
//! dialect, `arch` in asar's, sizes, errors, macros, and objects.

use as65c816::diag::{Diagnostics, Severity};
use as65c816::layout::{Area, Layout};
use as65c816::link::link;
use as65c816::output::{Image, OutputFormat, RawBinary};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};

fn flat(image: &Image) -> Vec<u8> {
    let mut out = Vec::new();
    RawBinary { fill: 0 }.write(image, &mut out).unwrap();
    out
}

/// Assemble `files[0]`; the bytes, or the first error's message.
fn build(files: &[(&str, &str)], options: &Options) -> Result<Vec<u8>, Vec<String>> {
    let mut loader = MemoryLoader::new();
    for (name, text) in files {
        loader.insert(*name, text.as_bytes());
    }
    let mut sink = Diagnostics::new();
    let assembly = assemble(files[0].0, &loader, &mut sink, options);
    if options.asar {
        return match assembly.rom {
            Some(rom) if assembly.succeeded() => Ok(rom),
            _ => Err(sink
                .iter()
                .filter(|d| d.severity == Severity::Error)
                .map(|d| d.message.clone())
                .collect()),
        };
    }
    let errors: Vec<String> = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect();
    if errors.is_empty() {
        Ok(flat(&assembly.image))
    } else {
        Err(errors)
    }
}

fn spc(source: &str) -> Vec<u8> {
    build(
        &[("m.s", &format!(".arch spc700\n{source}"))],
        &Options::default(),
    )
    .unwrap_or_else(|e| panic!("{e:?}"))
}

fn spc_error(source: &str) -> String {
    build(
        &[("m.s", &format!(".arch spc700\n{source}"))],
        &Options::default(),
    )
    .expect_err("should not assemble")
    .remove(0)
}

#[test]
fn a_program_for_the_spc700() {
    let bytes = spc("\
start: mov a,#$12
 mov $33,#$44
 mov a,$1234
 mov a,$12+x
 bne start
 set1 $12.3
 bbs $12.3,start
 or1 c,$12.3
 jmp start
");
    assert_eq!(
        bytes,
        [
            0xE8, 0x12, 0x8F, 0x44, 0x33, 0xE5, 0x34, 0x12, 0xF4, 0x12, 0xD0, 0xF4, 0x62, 0x12,
            0x63, 0x12, 0xEF, 0x0A, 0x12, 0x60, 0x5F, 0x00, 0x00
        ]
    );
}

#[test]
fn short_or_long_follows_the_value_and_can_be_forced() {
    // A constant that fits a byte is a direct page address.
    assert_eq!(spc("zp = $20\n mov a,zp\n"), [0xE4, 0x20]);
    // One defined after the use is found to be small in a later round, and stays correct.
    assert_eq!(spc(" mov a,zp\nzp = $20\n"), [0xE4, 0x20]);
    assert_eq!(spc(" mov a,$1234\n"), [0xE5, 0x34, 0x12]);
    // A suffix forces the form.
    assert_eq!(spc(" mov.w a,$12\n"), [0xE5, 0x12, 0x00]);
    assert_eq!(spc(" mov.b a,$12\n"), [0xE4, 0x12]);
    // A label up in the page is a long form.
    assert_eq!(
        spc(".org $200\nhere: mov a,here\n")[..3],
        [0xE5, 0x00, 0x02]
    );
}

#[test]
fn a_cpu_switch_in_the_middle_of_a_file() {
    let bytes = build(
        &[(
            "m.s",
            ".p816\n nop\n.arch spc700\n nop\n mov a,x\n.arch 65816\n lda #1\n",
        )],
        &Options::default(),
    )
    .unwrap();
    assert_eq!(bytes, [0xEA, 0x00, 0x7D, 0xA9, 0x01]);
}

#[test]
fn macros_are_read_as_the_cpu_that_runs_them() {
    let bytes = spc("\
.macro clear addr
 mov a,#0
 mov addr,a
.endmacro
 clear $40
 clear $4141
");
    assert_eq!(
        bytes,
        [0xE8, 0x00, 0xC4, 0x40, 0xE8, 0x00, 0xC5, 0x41, 0x41]
    );
}

#[test]
fn the_mistakes() {
    assert!(spc_error(" frob a\n").contains("not an instruction of the SPC700"));
    assert!(spc_error(" mov a,(x)+\n").contains("(x+)"));
    assert!(spc_error(" set1 $12.9\n").contains("not an instruction"));
    assert!(spc_error(" tcall 16\n").contains("0 to 15"));
    assert!(spc_error(" mov a,#$1234\n").contains("does not fit"));
    assert!(spc_error(" or1 c,$2000.1\n").contains("13 bits"));
    assert!(spc_error(" mov a,nowhere\n").contains("nowhere"));
    assert!(spc_error(" mov.l a,$12\n").contains("size suffix"));
    // A branch too far: 200 bytes of nops, then a branch back to the start.
    let far = "top:\n .res 200\n bne top\n";
    assert!(spc_error(far).contains("reaches only"));
    let bad = build(&[("m.s", ".arch z80\n")], &Options::default()).unwrap_err();
    assert!(bad[0].contains("spc700"));
}

#[test]
fn asar_reads_arch_and_its_own_rules_for_size() {
    let mut options = Options::default();
    options.asar = true;
    let asm = |text: &str| build(&[("m.asm", text)], &options);
    // `$12` is one byte, `$0012` two, a label two whatever its value.
    assert_eq!(
        asm("norom\narch spc700\norg 0\nmov a,$12\nmov a,$0012\nz = $12\nmov a,z\n").unwrap(),
        [0xE4, 0x12, 0xE5, 0x12, 0x00, 0xE5, 0x12, 0x00]
    );
    // Back to the 65816.
    assert_eq!(
        asm("norom\norg 0\narch spc700\nnop\narch 65816\nnop\n").unwrap(),
        [0x00, 0xEA]
    );
    // A byte that is too big is cut, as asar does (with a warning of its own).
    assert_eq!(
        asm("norom\norg 0\narch spc700\nmov a,#$1234\n").unwrap(),
        [0xE8, 0x34]
    );
    // A short number as a branch target is the distance itself.
    assert_eq!(
        asm("norom\norg 0\narch spc700\nbne $05\n").unwrap(),
        [0xD0, 0x05]
    );
    assert!(asm("arch z80\n").is_err());
}

#[test]
fn objects_linked_give_the_bytes_of_the_whole() {
    let layout = || Layout {
        areas: vec![Area {
            name: "ROM".into(),
            start: 0x200,
            size: 0x400,
            ..Default::default()
        }],
        segments: vec![("CODE".into(), "ROM".into()), ("DATA".into(), "ROM".into())],
        ..Default::default()
    };
    let main = "\
.arch spc700
.segment \"CODE\"
.export start
.import table, util
start: call util
 mov a,table
 mov x,#<table
 mov y,#>table
 bne start
 mov table+1,a
";
    let lib = "\
.arch spc700
.export util, table
.segment \"CODE\"
util: ret
.segment \"DATA\"
table: .db 1, 2
";
    let whole = "\
.arch spc700
.segment \"CODE\"
start: call util
 mov a,table
 mov x,#<table
 mov y,#>table
 bne start
 mov table+1,a
util: ret
.segment \"DATA\"
table: .db 1, 2
";
    let object = |name: &str, text: &str| {
        let mut loader = MemoryLoader::new();
        loader.insert(name, text.as_bytes());
        let mut sink = Diagnostics::new();
        let mut options = Options::default();
        options.object = true;
        let assembly = assemble(name, &loader, &mut sink, &options);
        let messages: Vec<_> = sink.iter().map(|d| d.message.clone()).collect();
        assert!(assembly.succeeded(), "{name}: {messages:?}");
        assembly.object.expect("an object")
    };
    let linked = link(&[object("a.s", main), object("b.s", lib)], &layout()).unwrap();
    let mut options = Options::default();
    options.layout = Some(layout());
    let together = build(&[("w.s", whole)], &options).unwrap();
    assert_eq!(flat(&linked.image), together);
}

fn asar(text: &str) -> Result<Vec<u8>, Vec<String>> {
    let mut options = Options::default();
    options.asar = true;
    build(&[("m.asm", text)], &options)
}

#[test]
fn spcblock_writes_a_length_an_address_and_code_that_runs_there() {
    let bytes = asar(
        "norom\norg 0\nlda #$AA\nspcblock $6000\n mov $33,#$44\nendspcblock\n\
         spcblock $5000 nspc\nstart:\n jmp lab\nlab:\n mov $11,#$22\nendspcblock execute start\n\
         lda #$BB\n",
    )
    .unwrap();
    assert_eq!(
        bytes,
        [
            0xA9, 0xAA, 0x03, 0x00, 0x00, 0x60, 0x8F, 0x44, 0x33, 0x06, 0x00, 0x00, 0x50, 0x5F,
            0x03, 0x50, 0x8F, 0x22, 0x11, 0x00, 0x00, 0x00, 0x50, 0xA9, 0xBB
        ]
    );
}

#[test]
fn spcblock_mistakes() {
    let error = |text: &str| asar(text).unwrap_err().remove(0);
    assert!(error("norom\nspcblock $5000\nnop\n").contains("without an `endspcblock`"));
    assert!(error("norom\nendspcblock\n").contains("without an `spcblock`"));
    assert!(error("norom\nspcblock $5000 custom\nendspcblock\n").contains("nspc"));
    assert!(error("norom\nspcblock\nendspcblock\n").contains("spcblock address"));
    assert!(
        error("norom\nspcblock $5000\narch 65816\nendspcblock\n").contains("inside an spcblock")
    );
    assert!(error("norom\nspcblock $5000\nendspcblock oops\n").contains("endspcblock"));
}

#[test]
fn the_cpu_comes_back_after_a_block() {
    // Inside the block instructions are the SPC700's; after it, the 65816's again.
    let bytes = asar("norom\norg 0\nspcblock $5000\n nop\nendspcblock\n nop\n").unwrap();
    assert_eq!(bytes, [0x01, 0x00, 0x00, 0x50, 0x00, 0xEA]);
}

#[test]
fn inline_spc_code_in_blocks() {
    let bytes = asar(
        "norom\norg 0\narch spc700-inline\norg $5000\nnop\norg $6000\nstartpos $5000\nnop\nnop\narch 65816\nnop\n",
    )
    .unwrap();
    assert_eq!(
        bytes,
        [
            0x01, 0x00, 0x00, 0x50, 0x00, 0x02, 0x00, 0x00, 0x60, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x50, 0xEA
        ]
    );
    // Without a `startpos` the end says zero; the program may simply end in inline mode.
    assert_eq!(
        asar("norom\norg 0\narch spc700-inline\norg $5000\nnop\n").unwrap(),
        [0x01, 0x00, 0x00, 0x50, 0x00, 0x00, 0x00, 0x00, 0x00]
    );
    let error = asar("norom\narch spc700-inline\nbase $10\n")
        .unwrap_err()
        .remove(0);
    assert!(error.contains("spc700-inline"));
}

#[test]
fn the_initial_cpu_is_an_option() {
    let mut options = Options::default();
    options.arch = as65c816::arch::Arch::Spc700;
    let bytes = build(&[("m.s", " mov a,x\n.arch 65816\n nop\n")], &options).unwrap();
    assert_eq!(bytes, [0x7D, 0xEA]);
}
