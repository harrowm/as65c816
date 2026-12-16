//! asar's warnings and messages: `warn`, `print`, `warnings push/pull/disable/enable`, and the
//! warning for a value that does not fit in a field.

use as65c816::diag::{Diagnostics, Severity};
use as65c816::source::MemoryLoader;
use as65c816::{Options, assemble};

/// `(severity, message)` of everything reported, for asar's dialect.
fn reports(source: &str) -> Vec<(Severity, String)> {
    let mut loader = MemoryLoader::new();
    loader.insert("t.asm", source.as_bytes());
    let mut sink = Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = as65c816::Dialect::Asar;
    options.inputs.rom = Some(vec![0; 0x8000]);
    let _ = assemble("t.asm", &loader, &mut sink, &options);
    sink.iter()
        .map(|d| (d.severity, d.message.clone()))
        .collect()
}

fn messages(source: &str, severity: Severity) -> Vec<String> {
    reports(&format!("lorom\norg $008000\n{source}\n"))
        .into_iter()
        .filter(|(s, _)| *s == severity)
        .map(|(_, m)| m)
        .collect()
}

#[test]
fn warn_reports_its_text_as_a_warning() {
    assert_eq!(messages("warn \"careful\"", Severity::Warning), ["careful"]);
    assert!(messages("warn \"careful\"", Severity::Error).is_empty());
}

#[test]
fn print_reports_a_note_with_numbers_in_the_radix_asked_for() {
    let notes = messages(
        "x = 255\nprint \"x is \", dec(x), \" or $\", hex(x), \" or \", hex(x, 4), \" or %\", bin(5), \" \", x+1",
        Severity::Note,
    );
    assert_eq!(notes, ["x is 255 or $FF or 00FF or %101 256"]);
}

#[test]
fn a_label_can_be_printed_once_it_is_known() {
    let notes = messages("start: nop\nprint hex(start)", Severity::Note);
    assert_eq!(notes, ["8000"]);
    // A label defined later too.
    let notes = messages("print hex(later)\n nop\nlater: nop", Severity::Note);
    assert_eq!(notes, ["8001"]);
}

#[test]
fn a_message_is_given_once_however_many_passes_it_took() {
    let source = "print \"once\"\n lda later\nlater: nop";
    assert_eq!(messages(source, Severity::Note), ["once"]);
}

#[test]
fn warnings_can_be_turned_off_and_on_by_name() {
    let off = "warnings disable Wwarn_command\nwarn \"quiet\"\nwarnings enable Wwarn_command\nwarn \"loud\"";
    assert_eq!(messages(off, Severity::Warning), ["loud"]);
    // `push` and `pull` bring back what was there.
    let pushed = "warnings push\nwarnings disable Wwarn_command\nwarn \"quiet\"\nwarnings pull\nwarn \"loud\"";
    assert_eq!(messages(pushed, Severity::Warning), ["loud"]);
    // The code works as a name too.
    assert!(messages("warnings disable W0100\nwarn \"quiet\"", Severity::Warning).is_empty());
}

#[test]
fn a_value_that_does_not_fit_is_cut_with_a_warning() {
    let source = "arch spc700\n mov a,#$123\n";
    let warnings = messages(source, Severity::Warning);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("$123") && warnings[0].contains("1 byte"),
        "{warnings:?}"
    );
    assert!(messages(source, Severity::Error).is_empty());
    // Not when it fits, and not when the warning is off.
    assert!(messages("arch spc700\n mov a,#$FF\n mov a,#-1\n", Severity::Warning).is_empty());
    assert!(
        messages(
            "arch spc700\nwarnings disable Wvalue_cut\n mov a,#$123\n",
            Severity::Warning
        )
        .is_empty()
    );
}

#[test]
fn print_can_show_a_decimal_fraction() {
    let notes = messages(
        "print double(1.5), \" \", double(10.340173, 2), \" \", double(3, 1)",
        Severity::Note,
    );
    assert_eq!(notes, ["1.50000 10.34 3.0"]);
}

#[test]
fn a_function_asar_does_not_have_is_an_error_in_print_too() {
    // Real asar: `error: (Eunknown_variable): Unknown variable.` And a function of another
    // assembler's (`abs`, `pow`, `sign`) is no better.
    for name in ["nosuchfunction", "abs", "pow", "sinh"] {
        let source = format!("print \"v=\", {name}(1)");
        assert!(
            !messages(&source, Severity::Error).is_empty(),
            "{name} should be an error"
        );
    }
}

#[test]
fn print_can_show_how_many_bytes_have_been_written_and_reset_it() {
    assert_eq!(
        messages("db 1,2,3\nprint \"n=\", bytes", Severity::Note),
        ["n=3"]
    );
    assert_eq!(
        messages(
            "db 1,2,3\nreset bytes\ndw 9\nprint \"n=\", bytes",
            Severity::Note
        ),
        ["n=2"]
    );
    assert_eq!(
        messages("db 1\nprint bytes\ndb 2\nprint bytes", Severity::Note),
        ["1", "2"]
    );
}

#[test]
fn print_pc_gives_the_address_as_six_hex_digits() {
    // From the real asar: after two bytes at $008000, `pc` is 008002.
    assert_eq!(messages("db 1,2\nprint pc", Severity::Note), ["008002"]);
    assert_eq!(
        messages("db 1,2\nprint \"[\", pc, \"]\"", Severity::Note),
        ["[008002]"]
    );
    // It is the address as asar shows it, not an offset into the ROM.
    assert_eq!(
        messages("org $018000\nprint pc", Severity::Note),
        ["018000"]
    );
}
