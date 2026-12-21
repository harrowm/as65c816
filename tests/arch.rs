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
    if options.language.dialect == as65c816::Dialect::Asar {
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
    options.language.dialect = as65c816::Dialect::Asar;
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
        options.linking.object = true;
        let assembly = assemble(name, &loader, &mut sink, &options);
        let messages: Vec<_> = sink.iter().map(|d| d.message.clone()).collect();
        assert!(assembly.succeeded(), "{name}: {messages:?}");
        assembly.object.expect("an object")
    };
    let linked = link(&[object("a.s", main), object("b.s", lib)], &layout()).unwrap();
    let mut options = Options::default();
    options.linking.layout = Some(layout());
    let together = build(&[("w.s", whole)], &options).unwrap();
    assert_eq!(flat(&linked.image), together);
}

fn asar(text: &str) -> Result<Vec<u8>, Vec<String>> {
    let mut options = Options::default();
    options.language.dialect = as65c816::Dialect::Asar;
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
    assert!(error("norom\nspcblock\nendspcblock\n").contains("too few"));
    assert!(error("norom\nspcblock $5000 nspc x y\nendspcblock\n").contains("too many"));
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
    options.language.arch = as65c816::arch::Arch::Spc700;
    let bytes = build(&[("m.s", " mov a,x\n.arch 65816\n nop\n")], &options).unwrap();
    assert_eq!(bytes, [0x7D, 0xEA]);
}

fn gsu(source: &str) -> Vec<u8> {
    build(
        &[("m.s", &format!(".arch superfx\n{source}"))],
        &Options::default(),
    )
    .unwrap_or_else(|e| panic!("{e:?}"))
}

fn gsu_error(source: &str) -> String {
    build(
        &[("m.s", &format!(".arch superfx\n{source}"))],
        &Options::default(),
    )
    .expect_err("should not assemble")
    .remove(0)
}

#[test]
fn a_program_for_the_super_fx() {
    let bytes = gsu("\
top: ibt r1,#$12
 iwt r2,#$1234
 move r3,r1
 add r3
 add #2
 adc r4
 lm r5,($1234)
 sm ($1236),r5
 moveb r6,(r7)
 bne top
 stop
");
    assert_eq!(
        bytes,
        [
            0xA1, 0x12, 0xF2, 0x34, 0x12, 0x21, 0x13, 0x53, 0x3E, 0x52, 0x3D, 0x54, 0x3D, 0xF5,
            0x34, 0x12, 0x3E, 0xF5, 0x36, 0x12, 0x16, 0x3D, 0x47, 0x08, 0xE7, 0x00
        ]
    );
}

#[test]
fn move_picks_the_short_or_the_long_form_from_the_value() {
    assert_eq!(gsu(" move r1,#5\n"), [0xA1, 0x05]);
    assert_eq!(gsu(" move r1,#$7F\n"), [0xA1, 0x7F]);
    assert_eq!(gsu(" move r1,#$80\n"), [0xF1, 0x80, 0x00]);
    assert_eq!(gsu(" move r1,#-1\n"), [0xA1, 0xFF]);
    assert_eq!(gsu(" move r1,#$FF80\n"), [0xA1, 0x80]);
    assert_eq!(gsu(" move r1,#$1234\n"), [0xF1, 0x34, 0x12]);
    // A value that is not known until later is found in a later round.
    assert_eq!(gsu(" move r1,#v\nv = 3\n"), [0xA1, 0x03]);
}

#[test]
fn lms_and_sms_hold_half_the_address() {
    assert_eq!(gsu(" lms r1,($10)\n"), [0x3D, 0xA1, 0x08]);
    assert_eq!(gsu(" sms ($1FE),r2\n"), [0x3E, 0xA2, 0xFF]);
    assert_eq!(gsu(" move r1,($10)\n"), [0x3D, 0xA1, 0x08]);
    assert_eq!(gsu(" move ($10),r1\n"), [0x3E, 0xA1, 0x08]);
    // An odd address, or one over $1FE, only has the long form.
    assert_eq!(gsu(" move r1,($11)\n"), [0x3D, 0xF1, 0x11, 0x00]);
    assert_eq!(gsu(" move r1,($200)\n"), [0x3D, 0xF1, 0x00, 0x02]);
    assert!(gsu_error(" lms r1,($11)\n").contains("even"));
    assert!(gsu_error(" sms ($200),r1\n").contains("even"));
}

#[test]
fn super_fx_mistakes() {
    assert!(gsu_error(" and r0\n").contains("1 to 15"));
    assert!(gsu_error(" frob\n").contains("not an instruction of the Super FX"));
    assert!(gsu_error(" ibt r1,#$1234\n").contains("does not fit"));
    assert!(gsu_error(" bra far\n .res 200\nfar:\n").contains("reaches only"));
    assert!(gsu_error(" iwt r1,#nowhere\n").contains("nowhere"));
}

#[test]
fn super_fx_in_asar_and_in_objects() {
    let mut options = Options::default();
    options.language.dialect = as65c816::Dialect::Asar;
    let rom = build(
        &[(
            "m.asm",
            "norom\norg 0\narch superfx\nibt r1,#$12\nbra $02\nnop\narch 65816\nnop\n",
        )],
        &options,
    )
    .unwrap();
    assert_eq!(rom, [0xA1, 0x12, 0x05, 0x02, 0x01, 0xEA]);
    // An object: an imported address in an immediate is the linker's to fill in.
    let mut object_options = Options::default();
    object_options.linking.object = true;
    let mut loader = MemoryLoader::new();
    loader.insert(
        "a.s",
        ".arch superfx\n.import where\n iwt r1,#where\n lea r2,where+2\n".as_bytes(),
    );
    let mut sink = Diagnostics::new();
    let assembly = assemble("a.s", &loader, &mut sink, &object_options);
    assert!(assembly.succeeded());
    let relocations = &assembly.object.unwrap().sections[0].relocs;
    assert_eq!(relocations.len(), 2);
    assert_eq!(relocations[0].offset, 1);
    assert_eq!(relocations[1].offset, 4);
}

#[test]
fn custom_spcblocks_are_checked_as_asar_checks_them_and_then_refused() {
    let error = |text: &str| asar(text).unwrap_err().remove(0);
    let has = |text: &str, part: &str| {
        let e = error(text);
        assert!(e.contains(part), "{text:?}: {e}");
    };
    // The block type.
    has(
        "norom\nspcblock $5000 custom\nendspcblock\n",
        "must name a macro",
    );
    has(
        "norom\nspcblock $5000 weird\nendspcblock\n",
        "unknown `spcblock` type",
    );
    has(
        "norom\nspcblock $5000 nspc thing\nendspcblock\n",
        "fourth argument",
    );
    // The macro.
    has(
        "norom\nspcblock $5000 custom nothere\nendspcblock\n",
        "does not exist",
    );
    let with = |header: &str| {
        format!("norom\nmacro {header}\n nop\nendmacro\nspcblock $5000 custom m\nendspcblock\n")
    };
    has(&with("m(a, b, c)"), "must be variadic");
    has(&with("m(a, b, ...)"), "three fixed arguments");
    // A macro that would do: still refused, as asar has not built this yet.
    has(&with("m(a, b, c, ...)"), "not supported");
    // `nspc` can be named.
    assert!(asar("norom\nspcblock $5000 nspc\nnop\nendspcblock\n").is_ok());
}

#[test]
fn labels_in_an_spcblock_are_in_a_namespace_of_their_own() {
    let ok = |text: &str| asar(text).unwrap_or_else(|e| panic!("{text}: {e:?}"));
    // The same name in the block and outside does not clash.
    ok("norom\nlab: nop\nspcblock $5000\nlab: nop\nendspcblock\n");
    // The block sees the program's labels, before and after it.
    let bytes = ok(
        "norom\norg 0\nbefore: nop\nspcblock $5000\n call before\n call after\nendspcblock\nafter: nop\n",
    );
    // nop, the block's length and address, then `call before` and `call after`.
    assert_eq!(
        bytes[..11],
        [
            0xEA, 0x06, 0x00, 0x00, 0x50, 0x3F, 0x00, 0x00, 0x3F, 0x0B, 0x00
        ]
    );
    // `execute` names a label in the block.
    ok("norom\nspcblock $5000\nstart: nop\nendspcblock execute start\n");
    // The program does not see the block's labels.
    let error = asar("norom\nspcblock $5000\ninner: nop\nendspcblock\n dw inner\n").unwrap_err();
    assert!(error.iter().any(|e| e.contains("inner")), "{error:?}");
    // Two blocks share one namespace, as in asar, so a label cannot be defined in both.
    let error =
        asar("norom\nspcblock $5000\nx: nop\nendspcblock\nspcblock $6000\nx: nop\nendspcblock\n")
            .unwrap_err();
    assert!(error.iter().any(|e| e.contains("x")), "{error:?}");
    // Inside a `namespace` the block's labels are in that one, then in the block's.
    ok("norom\nnamespace n\nspcblock $5000\nin: nop\nendspcblock execute in\nnamespace off\n");
}

#[test]
fn some_directives_cannot_be_used_inside_an_spcblock() {
    for line in [
        "org $8000",
        "freecode",
        "namespace x",
        "pushns",
        "lorom",
        "norom",
    ] {
        let error = asar(&format!("norom\nspcblock $5000\n{line}\nendspcblock\n")).unwrap_err();
        assert!(
            error
                .iter()
                .any(|e| e.contains("while an spcblock is open")),
            "{line}: {error:?}"
        );
    }
}

#[test]
fn byte_operands_of_the_super_fx_are_signed_bytes_and_halves_are_even() {
    assert_eq!(gsu(" ibt r1,#127"), [0xA1, 0x7F]);
    assert_eq!(gsu(" ibt r1,#128"), [0xA1, 0x80]);
    assert_eq!(gsu(" ibt r1,#-128"), [0xA1, 0x80]);
    assert!(gsu_error(" ibt r1,#-129").contains("does not fit"));
    assert!(gsu_error(" ibt r1,#$FF80").contains("does not fit"));
    assert_eq!(gsu(" lms r1,($1FE)"), [0x3D, 0xA1, 0xFF]);
    assert_eq!(gsu(" lms r1,($0)"), [0x3D, 0xA1, 0x00]);
    assert_eq!(gsu(" sms ($1FE),r1"), [0x3E, 0xA1, 0xFF]);
    assert!(gsu_error(" lms r1,($1FF)").contains("even and under $200"));
    assert!(gsu_error(" lms r1,($200)").contains("even and under $200"));
    assert!(gsu_error(" sms ($1FF),r1").contains("even and under $200"));
}

#[test]
fn spc700_direct_page_absolute_and_bit_addresses() {
    assert_eq!(spc(" mov a,$FF"), [0xE4, 0xFF]);
    assert_eq!(spc(" mov a,$100"), [0xE5, 0x00, 0x01]);
    assert!(spc_error(" mov a,#$100").contains("does not fit"));
    // A bit address is 13 bits of address and 3 of bit number.
    assert_eq!(spc(" mov1 c,$1FFF.7"), [0xAA, 0xFF, 0xFF]);
    assert_eq!(spc(" mov1 c,$0.7"), [0xAA, 0x00, 0xE0]);
    assert_eq!(spc(" mov1 c,$123.1"), [0xAA, 0x23, 0x21]);
    assert!(spc_error(" mov1 c,$2000.0").contains("13 bits"));
}

#[test]
fn spc700_branches_reach_127_forward_and_128_back() {
    let at = |text: &str| spc(&format!(".org $1000\n{text}\n"));
    assert_eq!(at(" bne $1081"), [0xD0, 0x7F]);
    assert_eq!(at(" bne $0F82"), [0xD0, 0x80]);
    assert_eq!(at(" bbs $12.3,$1082"), [0x63, 0x12, 0x7F]);
    assert_eq!(at(" bbs $12.3,$0F83"), [0x63, 0x12, 0x80]);
    let far = |text: &str| spc_error(&format!(".org $1000\n{text}\n"));
    assert!(far(" bne $1082").contains("bytes away"));
    assert!(far(" bne $0F81").contains("bytes away"));
    assert!(far(" bbs $12.3,$1083").contains("bytes away"));
}

#[test]
fn spc700_bang_forces_the_long_form_for_labels() {
    // `!label` is an absolute address like `!$1234`, forward or back (issue #46).
    let bytes = spc(
        ".org $0200\n call !Fwd\n jmp !Fwd\n mov a,!Tab+x\n call !Back\nBack:\n ret\nFwd:\n ret\nTab:\n byte 1,2\n",
    );
    assert_eq!(
        bytes,
        [
            0x3F, 0x0D, 0x02, 0x5F, 0x0D, 0x02, 0xF5, 0x0E, 0x02, 0x3F, 0x0C, 0x02, 0x6F, 0x6F, 1,
            2
        ]
    );
    assert_eq!(spc(".org $0200\n mov a,!$12\n"), [0xE5, 0x12, 0x00]);
}
