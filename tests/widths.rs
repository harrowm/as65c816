//! The register widths (M and X) at each instruction, worked out over the whole program: where
//! the paths into a label agree they are known, and where they do not, or cannot be known, an
//! instruction whose size depends on them is an error.

use as65c816::diag::{Diagnostics, Severity};
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};

/// The bytes, and the errors (code and message).
fn run(source: &str) -> (Vec<u8>, Vec<(&'static str, String)>) {
    let mut loader = MemoryLoader::new();
    loader.insert("main.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let assembly = assemble("main.s", &loader, &mut sink, &Options::default());
    let mut out = Vec::new();
    if assembly.succeeded() {
        RawBinary { fill: 0 }
            .write(&assembly.image, &mut out)
            .unwrap();
    }
    let errors = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| (d.code, d.message.clone()))
        .collect();
    (out, errors)
}

/// The one warning of a program that assembles.
fn warning(source: &str) -> String {
    let mut loader = MemoryLoader::new();
    loader.insert("main.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let assembly = assemble("main.s", &loader, &mut sink, &Options::default());
    assert!(assembly.succeeded(), "should assemble");
    let found: Vec<_> = sink
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .collect();
    assert_eq!(found.len(), 1, "expected one warning");
    assert_eq!(found[0].code, "W0040");
    found[0].message.clone()
}

fn bytes(source: &str) -> Vec<u8> {
    let (out, errors) = run(source);
    assert!(errors.is_empty(), "{errors:?}");
    out
}

fn error(source: &str) -> String {
    let (_, errors) = run(source);
    assert!(!errors.is_empty(), "expected an error");
    assert!(errors.iter().all(|(c, _)| *c == "E0040"), "{errors:?}");
    errors[0].1.clone()
}

#[test]
fn a_program_starts_with_8_bit_registers_and_rep_sep_and_directives_change_them() {
    assert_eq!(bytes(" lda #1\n ldx #2"), [0xA9, 1, 0xA2, 2]);
    assert_eq!(
        bytes(" rep #$30\n lda #1\n ldx #2")[2..],
        [0xA9, 1, 0, 0xA2, 2, 0]
    );
    assert_eq!(bytes(" rep #$20\n sep #$20\n lda #1")[4..], [0xA9, 1]);
    assert_eq!(
        bytes(".a16\n.i16\n lda #1\n ldy #2"),
        [0xA9, 1, 0, 0xA0, 2, 0]
    );
}

#[test]
fn a_label_reached_only_by_a_branch_takes_the_width_the_branch_had() {
    // After `rts` nothing falls into `odd`; the `bcs` arrives with the accumulator at 8 bits.
    let out = bytes(" rep #$20\n sep #$20\n bcs odd\n rep #$20\n rts\nodd: and #$F0\n rts\n");
    assert_eq!(out[out.len() - 3..], [0x29, 0xF0, 0x60]);
}

#[test]
fn a_backward_branch_counts_too() {
    // `top` is entered only by the `bne` below it, which leaves with the accumulator at 8 bits.
    let out = bytes(" sep #$20\n bra skip\ntop: and #$F0\n rts\nskip: bne top\n rts\n");
    assert_eq!(out[2 + 2..2 + 2 + 2], [0x29, 0xF0]);
}

#[test]
fn paths_that_disagree_are_an_error_where_the_width_matters() {
    // Falling in at 16 bits and branching in at 8.
    let message = error(" rep #$20\nl: lda #1\n sep #$20\n bra l\n");
    assert!(message.contains("not the same on every path"), "{message}");
    assert!(
        message.contains("16 bits") && message.contains("8 bits"),
        "{message}"
    );
    assert!(message.contains("`bra l`"), "{message}");
    assert!(error(" rep #$10\nl: ldx #1\n sep #$10\n jmp l\n").contains("index registers"));
    // Where nothing depends on it, it does not matter.
    assert_eq!(
        bytes(" rep #$20\nl: nop\n sep #$20\n bra l\n").len(),
        2 + 1 + 2 + 2
    );
    // ... and a reset before any use settles it.
    bytes(" rep #$20\nl: sep #$20\n lda #1\n bra l\n");
}

#[test]
fn a_declaration_settles_a_label_and_every_way_in_must_match() {
    bytes(" sep #$20\n bra l\n rts\nl:\n.a8\n lda #1\n");
    // A way in that disagrees with the declaration is a warning, not an error: the programmer's
    // declaration is taken (as ca65 takes it), and the bytes are those of the declared width.
    let message = warning(" rep #$20\n bra l\nl:\n.a8\n lda #1\n");
    assert!(
        message.contains("`bra l` arrives at `l`") && message.contains("`.a8`"),
        "{message}"
    );
    // A declaration also settles a routine that nothing calls.
    bytes(" rts\nentry:\n.a16\n lda #$1234\n");
}

#[test]
fn a_label_nothing_goes_to_has_unknown_widths() {
    let message = error(" rts\nentry: lda #1\n");
    assert!(message.contains("not known here"), "{message}");
    assert!(
        message.contains("nothing in this program branches or calls here"),
        "{message}"
    );
    bytes(" rts\nentry: sep #$20\n lda #1\n");
}

#[test]
fn a_routine_gets_its_widths_from_its_callers() {
    let out = bytes(" rep #$30\n jsr r\n rts\nr: lda #1\n rts\n");
    assert_eq!(out[out.len() - 4..], [0xA9, 1, 0, 0x60]);
    // Called both ways: it depends on the caller, so it is an error where it matters.
    let message = error(" rep #$20\n jsr r\n sep #$20\n jsr r\n rts\nr: lda #1\n rts\n");
    assert!(message.contains("not the same on every path"), "{message}");
    assert!(message.contains("`jsr r`"), "{message}");
}

#[test]
fn what_a_routine_leaves_is_what_its_caller_has_afterwards() {
    // `r` ends with the accumulator at 16 bits, whatever it was.
    let out = bytes(" sep #$20\n jsr r\n lda #$1234\n rts\nr: rep #$20\n rts\n");
    assert_eq!(out[5..8], [0xA9, 0x34, 0x12]);
    // A routine that is not in the program is assumed to leave the widths alone.
    assert_eq!(bytes(" sep #$20\n jsr $8000\n lda #1\n")[5..], [0xA9, 1]);
    // `jmp` to another routine ends where that one ends.
    let out = bytes(" sep #$20\n jsr r\n lda #$1234\n rts\nr: jmp s\ns: rep #$20\n rts\n");
    assert_eq!(out[5..8], [0xA9, 0x34, 0x12]);
    // A routine that can return both ways cannot be relied on.
    let message = error(" jsr r\n lda #1\n rts\nr: bcs k\n rep #$20\n rts\nk: sep #$20\n rts\n");
    assert!(message.contains("not the same on every path"), "{message}");
}

#[test]
fn php_and_plp_save_and_restore_the_widths() {
    let out = bytes(" sep #$20\n php\n rep #$20\n plp\n lda #1\n");
    assert_eq!(out[out.len() - 2..], [0xA9, 1]);
    let out = bytes(" rep #$20\n php\n sep #$20\n plp\n lda #1\n");
    assert_eq!(out[out.len() - 3..], [0xA9, 1, 0]);
    // The saved widths survive a branch.
    bytes(" sep #$20\n php\n bcc l\n nop\nl: rep #$20\n plp\n lda #1\n");
    let message = error(" clc\n xce\n rep #$30\n plp\n lda #1\n");
    assert!(message.contains("no `php`"), "{message}");
}

#[test]
fn xce_makes_the_widths_unknown_until_rep_or_sep() {
    assert!(error(" rts\nentry: .a8\n nop\n xce\n lda #1\n").contains("`xce`"));
    // Going native keeps what is known: 8 bits if it was emulation, whatever it was if not.
    bytes(" rts\nentry: .a8\n clc\n xce\n lda #1\n");
    // From the start of the program (emulation mode), or with `sec`, both are 8 bits.
    assert_eq!(bytes(" clc\n xce\n lda #1\n")[2..], [0xA9, 1]);
    assert_eq!(bytes(" rep #$30\n sec\n xce\n lda #1\n")[4..], [0xA9, 1]);
    assert_eq!(
        bytes(" lda #1\n clc\n xce\n rep #$30\n lda #1\n")[6..],
        [0xA9, 1, 0]
    );
    bytes(" clc\n xce\n.a8\n lda #1\n");
}

#[test]
fn a_size_written_on_the_instruction_needs_no_width() {
    bytes(" rts\nentry: lda.w #1\n");
}

#[test]
fn a_loop_keeps_its_width() {
    let out = bytes(" rep #$30\n ldx #3\nl: dex\n bne l\n lda #1\n");
    assert_eq!(out[out.len() - 3..], [0xA9, 1, 0]);
}

#[test]
fn plp_in_emulation_mode_keeps_the_registers_at_8_bits() {
    // A program that never leaves emulation mode (the start of every program).
    assert_eq!(bytes(" lda #1\n plp\n lda #2\n")[3..], [0xA9, 2]);
    // Native mode: `plp` can set them to anything.
    assert!(error(" clc\n xce\n rep #$30\n plp\n lda #1\n").contains("`plp`"));
}

#[test]
fn an_equate_after_a_return_does_not_make_the_next_label_a_continuation() {
    // `bar` is still entered from outside, so what it assumes must be said.
    let message = error(" rts\nK = 1\nbar: lda #$12\n rts\n");
    assert!(message.contains("not known"), "{message}");
    assert_eq!(
        bytes(" rts\nK = 1\nbar: .a8\n lda #$12\n rts\n"),
        [0x60, 0xA9, 0x12, 0x60]
    );
}

#[test]
fn a_declared_width_that_differs_from_the_one_arriving_is_a_warning() {
    // `.a8` after the accumulator was made 16 bits: the declaration wins, with a warning.
    let (out, errors) = run(" rep #$20\nl:\n.a8\n lda #1\n");
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(out, [0xC2, 0x20, 0xA9, 1]);
}

/// Every warning of a program that assembles: its code and message.
fn warnings(source: &str) -> Vec<(&'static str, String)> {
    let mut loader = MemoryLoader::new();
    loader.insert("main.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let assembly = assemble("main.s", &loader, &mut sink, &Options::default());
    assert!(assembly.succeeded(), "should assemble");
    sink.iter()
        .filter(|d| d.severity == Severity::Warning)
        .map(|d| (d.code, d.message.clone()))
        .collect()
}

#[test]
fn a_jsr_to_a_routine_that_returns_with_rtl_is_a_warning() {
    let found = warnings(" jsr far\n rts\nfar: nop\n rtl\n");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "W0041");
    assert!(found[0].1.contains("`jsr` calls `far`") && found[0].1.contains("use `jsl`"));
    let found = warnings(" jsl near\n rts\nnear: nop\n rts\n");
    assert!(found[0].1.contains("`jsl` calls `near`") && found[0].1.contains("use `jsr`"));
}

#[test]
fn matching_and_mixed_returns_are_not_warned_about() {
    assert!(warnings(" jsr near\n jsl far\n rts\nnear: rts\nfar: rtl\n").is_empty());
    // A routine that can return either way (a branch to each) says nothing.
    assert!(warnings(" jsr both\n rts\nboth: beq other\n rts\nother: rtl\n").is_empty());
    // A call whose target is not in the program, or a routine that never returns.
    assert!(warnings(" jsr elsewhere\nelsewhere = $9000\n").is_empty());
    assert!(warnings(" jsr forever\n rts\nforever: bra forever\n").is_empty());
}

#[test]
fn a_return_with_something_still_pushed_is_a_warning() {
    let found = warnings(" jsr f\n rts\nf: pha\n phx\n rts\n");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "W0042");
    assert!(found[0].1.contains("leaves 2 on the stack") && found[0].1.contains("`pha`, `phx`"));
    // A pull that makes up for it on one path but not the other.
    let found = warnings(" jsr f\n rts\nf: pha\n beq out\n pla\nout: rts\n");
    assert!(!found.is_empty(), "{found:?}");
}

#[test]
fn balanced_pushes_and_the_rts_trick_are_not_warned_about() {
    assert!(warnings(" jsr f\n rts\nf: php\n pha\n phx\n plx\n pla\n plp\n rts\n").is_empty());
    // Pushing an address to "return" into: constants loaded, pushed, and `rts`.
    assert!(warnings(" lda #>dest-1\n pha\n lda #<dest-1\n pha\n rts\ndest: nop\n").is_empty());
    // `pea` addresses, and a routine that sets the stack pointer itself.
    assert!(warnings(" pea dest-1\n rts\ndest: nop\n").is_empty());
    assert!(warnings(" jsr f\n rts\nf: pha\n tcs\n rts\n").is_empty());
    // A loop that pushes and pulls the same on every pass.
    assert!(warnings("f: ldx #3\nl: phx\n plx\n dex\n bne l\n rts\n").is_empty());
}

#[test]
fn an_rti_with_nothing_left_pushed_is_not_warned_about() {
    assert!(warnings(" jsr f\n rts\nf: pha\n pla\n rti\n").is_empty());
    assert!(warnings("f: rti\n").is_empty());
}

#[test]
fn paths_with_different_numbers_of_pushes_are_a_warning() {
    let found = warnings("f: lda #1\n beq skip\n pha\nskip: nop\n pla\n rts\n");
    assert!(
        found
            .iter()
            .any(|(c, m)| *c == "W0042" && m.contains("different numbers of pushes")),
        "{found:?}"
    );
}

#[test]
fn a_label_that_only_marks_the_end_of_a_routine_does_not_unsettle_the_next_one() {
    // `done` is only named in a `cycles()` call: nothing branches to it, and it is no way in.
    let source = " rep #$30\n jsr first\n jsr second\n rts\nfirst: lda #1\n rts\ndone:\nsecond: lda #2\n rts\n";
    assert!(warnings(source).is_empty(), "{:?}", warnings(source));
}

#[test]
fn pulls_below_the_start_of_a_routine_are_not_pushes_left_behind() {
    // A routine that takes its caller's data off the stack and puts a return address back, as a
    // toolbox stand-in does: net bytes are what count, and a pull of the caller's bytes is fine.
    let source = " jsl f\n rts\nf: rep #$30\n ply\n sep #$20\n pla\n rep #$20\n pla\n sep #$20\n pha\n rep #$20\n phy\n rtl\n";
    assert!(warnings(source).is_empty(), "{:?}", warnings(source));
    // Byte counts matter: a 16-bit push pulled by an 8-bit pull leaves a byte.
    let found = warnings(" jsl f\n rts\nf: rep #$30\n pha\n sep #$20\n pla\n rtl\n");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].1.contains("leaves 1 on the stack"), "{found:?}");
}

#[test]
fn a_routine_that_takes_its_argument_off_the_stack_balances_its_caller() {
    // The caller pushes, the routine pulls: neither is warned about.
    assert!(warnings(" rep #$30\n pha\n jsr f\n rts\nf: pla\n rts\n").is_empty());
    // A routine that pushes and returns is still the one at fault, and only once.
    let found = warnings(" rep #$30\n jsr f\n rts\nf: pha\n rts\n");
    assert_eq!(found.len(), 1, "{found:?}");
    // Routines that call routines: the effect is carried up.
    assert!(warnings(" rep #$30\n pha\n jsr g\n rts\ng: jsr f\n rts\nf: pla\n rts\n").is_empty());
    // A routine whose returns disagree cannot be followed: its callers are not guessed at.
    assert!(
        warnings(" rep #$30\n pha\n jsr f\n rts\nf: beq e\n pla\ne: rts\n")
            .iter()
            .all(|(_, m)| !m.contains("leaves"))
    );
}

#[test]
fn every_width_declaration_at_a_label_wins_over_the_way_in_with_a_warning() {
    // A path arrives with one width and the label says another: the declaration is used (and the
    // size of the instruction after it follows it), with a warning that names the declaration.
    for (way_in, declared, instruction, expected) in [
        ("sep #$20", ".a16", "lda #$1234", vec![0xA9, 0x34, 0x12]),
        ("rep #$20", ".a8", "lda #$12", vec![0xA9, 0x12]),
        ("rep #$10", ".i8", "ldx #$12", vec![0xA2, 0x12]),
        ("sep #$10", ".i16", "ldx #$1234", vec![0xA2, 0x34, 0x12]),
    ] {
        let source = format!(" {way_in}\n bra l\n rts\nl:\n{declared}\n {instruction}\n");
        let message = warning(&source);
        assert!(
            message.contains(&format!("`{declared}`")),
            "{declared}: {message}"
        );
        let (out, errors) = run(&source);
        assert!(errors.is_empty(), "{declared}: {errors:?}");
        assert!(out.ends_with(&expected), "{declared}: {out:02X?}");
    }
}

#[test]
fn an_instruction_that_only_names_a_label_is_not_a_way_into_it() {
    // `lda data` reads `data`: it does not jump there, so the 16-bit accumulator at that point
    // says nothing about the width `data` is reached with (8 bits, by the `bra`).
    let source = " sep #$20\n bra data\n rep #$20\n lda data\nnext: rts\ndata: lda #1\n";
    let (out, errors) = run(source);
    assert!(errors.is_empty(), "{errors:?}");
    assert!(out.ends_with(&[0x60, 0xA9, 0x01]), "{out:02X?}");
}

#[test]
fn an_unconditional_branch_inside_a_proc_does_not_hide_the_width_after_the_call() {
    // A name inside a `proc` is looked up under the proc's name first; the width analysis used to
    // look only for the name as written, lost the jump's target and gave the caller 8 bits.
    for body in [
        " bra @x\n@x:\n rts",
        " jmp @x\n@x:\n rts",
        "@loop: bcs @done\n bra @loop\n@done: rts",
    ] {
        let source = format!(
            ".setcpu \"65816\"\nStart:\n rep #$30\n jsr Draw\n lda #$1234\n rts\nproc Draw\n{body}\nendproc\n"
        );
        let (bytes, errors) = run(&source);
        assert!(errors.is_empty(), "{body}: {errors:?}");
        assert!(bytes.windows(3).any(|w| w == [0xA9, 0x34, 0x12]), "{body}");
    }
}

fn warnings_of(source: &str) -> Vec<String> {
    let mut loader = MemoryLoader::new();
    loader.insert("main.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let assembly = assemble("main.s", &loader, &mut sink, &Options::default());
    assert!(
        assembly.succeeded(),
        "{:?}",
        sink.iter().map(|d| d.message.clone()).collect::<Vec<_>>()
    );
    sink.iter()
        .filter(|d| d.severity == Severity::Warning)
        .map(|d| format!("{} {}", d.code, d.message))
        .collect()
}

#[test]
fn a_pea_that_a_pull_undoes_is_balanced_in_a_routine_called_from_a_loop() {
    // 0.9.1 counted the pull and not the `pea`, so the caller's stack differed on the second visit.
    let source = ".setcpu \"65816\"\nStart:\n rep #$30\n lda #3\n@f:\n jsr Step\n dec\n bpl @f\n rts\n\
                  Step:\n pea $0200\n pld\n rts\n";
    assert_eq!(warnings_of(source), Vec::<String>::new());
}

#[test]
fn the_pea_rts_jump_is_not_a_push_left_on_the_stack() {
    let trick = ".setcpu \"65816\"\nStart:\n rep #$30\n pea Target-1\n rts\nTarget:\n rts\n";
    assert_eq!(warnings_of(trick), Vec::<String>::new());
}

#[test]
fn a_return_address_pushed_by_hand_returns_to_the_label() {
    // `pea @back-1` then `jmp (Vec)`: the routine ends in `rts`, which comes back to `@back`.
    let source = ".setcpu \"65816\"\nStart:\n rep #$30\n pea @back-1\n jmp (Vec)\n@back:\n lda #$1234\n rts\n\
                  Vec: .word Target\nTarget:\n rts\n";
    let (bytes, errors) = run(source);
    assert!(errors.is_empty(), "{errors:?}");
    assert!(bytes.windows(3).any(|w| w == [0xA9, 0x34, 0x12]));
}

#[test]
fn a_routine_nothing_calls_is_named_when_it_makes_a_width_unknown() {
    let (_, errors) = run(
        "    org $8000\nStart:\n    rep #$30\n    jsr Shared\n    rts\nOrphan:\n    jsr Shared\n    rts\nShared:\n    lda #$1234\n    rts\n",
    );
    let e = errors.iter().find(|(c, _)| *c == "E0040").expect("E0040");
    assert!(
        e.1.contains("`jsr Shared`, in `Orphan`, which nothing"),
        "{}",
        e.1
    );
}

const DISPATCH: &str = "    org $2000\nStart:\n    clc\n    xce\n    rep #$30\n    jsr Dispatch\n    jsr After\n    stp\nDispatch:\n    jmp (Table,x)\nTable:\n    word Handler\nHandler:\n    rts\nAfter:\n";

#[test]
fn a_call_of_a_routine_that_ends_in_an_indirect_jump_leaves_the_width_unknown() {
    // Nothing the analysis can see returns from `Dispatch`, so what it leaves is not known: say
    // so, rather than size `ldx #0` as 8 bits (issue #40).
    let (_, errors) = run(&format!("{DISPATCH}    ldx #0\n    rts\n"));
    let e = errors.iter().find(|(c, _)| *c == "E0040").expect("E0040");
    assert!(e.1.contains("`Dispatch` ends in a jump"), "{}", e.1);
}

#[test]
fn a_declared_width_wins_after_a_call_that_cannot_be_followed() {
    let (bytes, errors) = run(&format!(
        "{DISPATCH}    a16\n    i16\n    ldx #0\n    rts\n"
    ));
    assert!(errors.is_empty(), "{errors:?}");
    assert!(bytes.ends_with(&[0xA2, 0x00, 0x00, 0x60]), "{bytes:02X?}");
}

#[test]
fn a_routine_that_never_returns_is_still_silent() {
    let (_, errors) = run(
        "    org $8000\nStart:\n    rep #$30\n    jsr Halt\n    lda #1\n    rts\nHalt:\n    bra Halt\n",
    );
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn widths_written_just_before_a_label_apply_at_it() {
    // An interrupt handler nothing calls: the directives above its label say what it starts with
    // (issue #43).
    let source = "    .org $8000\n    clc\n    xce\n    .a8\n    .i8\n    lda #$00\nl:  bra l\n\n    .org $8100\n    .a8\n    .i8\nirq: lda #$40\n    rti\n";
    let (_, errors) = run(source);
    assert!(errors.is_empty(), "{errors:?}");
    let wide = source.replace(".a8\n    .i8\nirq", ".a16\n    .i16\nirq");
    let (bytes, errors) = run(&wide);
    assert!(errors.is_empty(), "{errors:?}");
    assert!(bytes.windows(3).any(|w| w == [0xA9, 0x40, 0x00]));
}

/// Like `run`, with the whole program 16-bit only (`--wide`, `width = 16`).
fn run_wide(source: &str) -> (Vec<u8>, Vec<(&'static str, String)>) {
    let mut loader = MemoryLoader::new();
    loader.insert("main.s", source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.checks.wide = true;
    let assembly = assemble("main.s", &loader, &mut sink, &options);
    let mut out = Vec::new();
    if assembly.succeeded() {
        RawBinary { fill: 0 }
            .write(&assembly.image, &mut out)
            .unwrap();
    }
    let errors = sink
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| (d.code, d.message.clone()))
        .collect();
    (out, errors)
}

#[test]
fn a_wide_program_starts_every_routine_at_16_bits() {
    // Issue #41: no `a16`/`i16` at the entry of a routine nothing calls (an interrupt handler).
    let source = "    org $8000\nStart:\n    clc\n    xce\n    rep #$30\n    rts\nIrq:\n    lda #$1234\n    ldx #1\n    rti\n";
    let (_, errors) = run(source);
    assert!(errors.iter().any(|(c, _)| *c == "E0040"), "{errors:?}");
    let (bytes, errors) = run_wide(source);
    assert!(errors.is_empty(), "{errors:?}");
    assert!(
        bytes.ends_with(&[0xA9, 0x34, 0x12, 0xA2, 0x01, 0x00, 0x40]),
        "{bytes:02X?}"
    );
}

#[test]
fn a_wide_program_refuses_8_bit_registers() {
    // Issue #37: `sep`, `.a8` and `.i8` are errors (E0041); `rep` and a `sep` of other flags are not.
    let source = "    org $8000\n    clc\n    xce\n    rep #$30\n    sep #$20\n    .i8\n    sep #$01\n    rts\n";
    let (_, errors) = run_wide(source);
    let found: Vec<_> = errors.iter().filter(|(c, _)| *c == "E0041").collect();
    assert_eq!(found.len(), 2, "{errors:?}");
    assert!(found[0].1.contains("`sep` of M or X"), "{}", found[0].1);
    assert!(found[1].1.contains("`.i8`"), "{}", found[1].1);
    assert!(run(source).1.iter().all(|(c, _)| *c != "E0041"));
}

#[test]
fn require_wide_starts_at_the_directive_and_any_opens_an_exception() {
    let source = "    org $8000\n    clc\n    xce\n    sep #$30\n    lda #1\n    .require wide\n    rep #$30\n    lda #$1234\n    .require any\n    sep #$20\n    lda #5\n    rep #$20\n    .require wide\n    sep #$10\n    rts\n";
    let (_, errors) = run(source);
    let found: Vec<_> = errors.iter().filter(|(c, _)| *c == "E0041").collect();
    assert_eq!(found.len(), 1, "{errors:?}");
    let (_, errors) = run(&source.replace(".require wide\n    sep", ".require any\n    sep"));
    assert!(errors.is_empty(), "{errors:?}");
    let (_, errors) = run("    .require tall\n");
    assert!(
        errors
            .iter()
            .any(|(c, m)| *c == "E0003" && m.contains("`.require`")),
        "{errors:?}"
    );
}
