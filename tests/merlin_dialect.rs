//! Merlin 32 programs and the bytes the real `merlin32` 1.1.10 made from them.
use as65c816::output::OutputFormat;
use as65c816::source::MemoryLoader;
use as65c816::{Dialect, Options, assemble};

fn bytes(source: &str) -> Vec<u8> {
    let mut loader = MemoryLoader::new();
    loader.insert("t.s", source.as_bytes());
    let mut sink = as65c816::diag::Diagnostics::new();
    let mut options = Options::default();
    options.language.dialect = Dialect::Merlin;
    let out = assemble("t.s", &loader, &mut sink, &options);
    assert_eq!(
        out.errors,
        0,
        "{source}: {:?}",
        sink.iter().map(|d| d.message.clone()).collect::<Vec<_>>()
    );
    let mut bytes = Vec::new();
    as65c816::output::RawBinary { fill: 0 }
        .write(&out.image, &mut bytes)
        .unwrap();
    bytes
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn operators_run_left_to_right() {
    let source =
        " ORG $8000\n DB 2+3*4\n DB 10-2-3\n DB $10.$01\n DB 7/2\n DB 5.2\n DB 2!1\n DB 6&3\n";
    assert_eq!(hex(&bytes(source)), "14051103070302");
}

#[test]
fn addressing_modes() {
    let source = " ORG $8000\nBACK NOP\n LDA ($12),Y\n LDA [$12]\n LDA [$12],Y\n LDA ($12,X)\n LDA $12,S\n LDA ($12,S),Y\n LDA $1234,X\n JMP ($1234)\n JMP [$1234]\n JMP ($1234,X)\n MVN $01,$02\n PEI ($12)\n BRA FWD\n BRL FWD\n JSL FWD\nFWD NOP\n";
    assert_eq!(
        hex(&bytes(source)),
        "eab112a712b712a112a312b312bd34126c3412dc34127c3412540201d412800782040022278000ea"
    );
}

#[test]
fn size_prefixes() {
    let source = " ORG $8000\nL EQU $1234\n LDA $12\n LDA $0012\n LDA <$1234\n LDA >$12\n LDA ^$123456\n LDA |$12\n LDA $123456\n LDA $fff0+24\n LDA L\n LDA <L\n LDA >L\n LDA ^L\n LDA |L\n";
    assert_eq!(
        hex(&bytes(source)),
        "a512a512a534af120000a512ad1200ad5634ad0800ad3412a534af341200a500ad3412"
    );
}

#[test]
fn indexing_without_a_direct_page_form() {
    let source = " ORG $8000\nZ EQU $C0\n LDA Z,Y\n LDA Z,X\n LDX Z,Y\n STX Z,Y\n";
    assert_eq!(hex(&bytes(source)), "b9c000b5c0b6c096c0");
}

#[test]
fn immediates_follow_the_register_widths() {
    let source = " ORG $8000\n LDA #$12\n REP #$20\n LDA #$1234\n SEP #$20\n LDA #$12\n";
    assert_eq!(hex(&bytes(source)), "a912c220a93412e220a912");
}

#[test]
fn mx_sets_the_widths() {
    let source = " ORG $8000\n MX %00\n LDA #$1234\n MX %01\n LDA #$1234\n LDX #$12\n";
    assert_eq!(hex(&bytes(source)), "a93412a93412a212");
}

#[test]
fn immediate_prefixes_take_the_whole_expression() {
    let source = " ORG $8000\n LDA #<$fff0+24\n LDA #>$fff0+24\n LDA #^$fff0+24\n LDA #$1FF\n";
    assert_eq!(hex(&bytes(source)), "a908a900a901a9ff");
}

#[test]
fn immediate_prefixes_in_sixteen_bits() {
    let source = " ORG $8000\n MX %00\n LDA #<$1234\n LDA #>$1234\n LDA #^$123456\n";
    assert_eq!(hex(&bytes(source)), "a93412a91200a91200");
}

#[test]
fn data_directives() {
    let source = " ORG $8000\n DB 1,2\n DW 1+1*3\n DB \"A\"\n DB >$1234\n DB <$1234\n DB ^$123456\n DB *\n DW *\n DW *+2\n HEX 01,02\n HEX 0102AB\n DDB $1234\n ADR $123456\n ADRL $12345678\n";
    assert_eq!(
        hex(&bytes(source)),
        "01020600c11234120809800d8001020102ab123456341278563412"
    );
}

#[test]
fn strings() {
    let source = " ORG $8000\n ASC \"ab\"\n ASC 'ab'\n DCI \"abc\"\n REV \"abc\"\n STR \"ab\"\n STRL \"ab\"\n ASC \"aB\"8D\n";
    assert_eq!(
        hex(&bytes(source)),
        "e1e26162e1e263e3e2e102e1e20200e1e2e1c28d"
    );
}

#[test]
fn equates_and_storage() {
    let source = " ORG $8000\nX EQU $1234\nY = X+1\n DW X,Y\n DS 2\n DS 2,$AA\n DS \\\n DB 1\n";
    assert_eq!(
        hex(&bytes(source)),
        "341235120000aaaa000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000001"
    );
}

#[test]
fn local_labels_belong_to_the_last_label() {
    let source = " ORG $8000\nA1 NOP\n LDA :L\n:L NOP\nB1 NOP\n LDA :L\n:L NOP\n";
    assert_eq!(hex(&bytes(source)), "eaad0480eaeaad0980ea");
}

#[test]
fn variables_can_be_set_again() {
    let source = " ORG $8000\n]V = 5\n DB ]V\n]V = 6\n DB ]V\n";
    assert_eq!(hex(&bytes(source)), "0506");
}

#[test]
fn variable_labels_are_addresses() {
    let source = " ORG $8000\n]LOOP\n DEX\n BNE ]LOOP\n";
    assert_eq!(hex(&bytes(source)), "cad0fd");
}

#[test]
fn conditionals() {
    let source = " ORG $8000\n DO 1\n DB 1\n ELSE\n DB 2\n FIN\n DO 0\n DB 3\n ELSE\n DB 4\n FIN\n";
    assert_eq!(hex(&bytes(source)), "0104");
}

#[test]
fn lup_repeats_its_body() {
    let source = " ORG $8000\n LUP 3\n DB 7\n --^\n";
    assert_eq!(hex(&bytes(source)), "070707");
}

#[test]
fn dummy_sections_make_labels() {
    let source = " ORG $8000\n DUM $100\nA DS 2\nB DS 1\nSIZE = *\n DEND\n DW A,B,SIZE\n";
    assert_eq!(hex(&bytes(source)), "000102010301");
}

#[test]
fn macros_with_arguments() {
    let source = " ORG $8000\nM MAC\n DB ]1,]2\n <<<\n M 1;2\n M 3;4\n";
    assert_eq!(hex(&bytes(source)), "01020304");
}

#[test]
fn macro_calls_by_pmc_and_arrows() {
    let source = " ORG $8000\nM MAC\n DB ]1+1,]0\n <<<\n >>> M.3;4\n PMC M,5;6\n";
    assert_eq!(hex(&bytes(source)), "04020602");
}

#[test]
fn inverse_and_flashing_text() {
    let source = " ORG $8000\n INV \"AB\"\n FLS \"AB\"\n";
    assert_eq!(hex(&bytes(source)), "01024142");
}

#[test]
fn dummy_sections_count_data_and_orgs() {
    let source = " ORG $8000\n DUM $10\nA DB 1,2\nB DW 1\nC DDB 1\nD ADR 1\nE ADRL 1\n ORG $40\nF DS 3*2-1\nG DS $10&$FC.1!1\nH DS 1\n DEND\n DW A,B,C,D,E,F,G,H\n";
    assert_eq!(hex(&bytes(source)), "10001200140016001900400045005500");
}

#[test]
fn dummy_sizes_use_every_operator() {
    let source = " ORG $8000\nN EQU 6\n DUM 0\nA DS N-2*3+10/5\nB DS >$0300\nC DS ^$20000+1\nD DS <$1201&$FF.2!3\n DEND\n DW A,B,C,D\n";
    assert_eq!(hex(&bytes(source)), "0000040007000900");
}

#[test]
fn block_moves_with_forward_banks() {
    let source = " ORG $8000\n MVN FWD,FWD\nFWD NOP\n";
    assert_eq!(hex(&bytes(source)), "540000ea");
}

#[test]
fn prefixes_apply_to_the_whole_expression() {
    let source = " ORG $8000\n DB >$12ff+$0100\n DB ^$20000+$10000\n DB <$1234+$1\n DB -1+3\n";
    assert_eq!(hex(&bytes(source)), "13033502");
}

#[test]
fn macros_run_on_into_the_next() {
    let source = " ORG $8000\nA MAC\n DB 1\nB MAC\n DB 2\n <<<\n A\n B\n";
    assert_eq!(hex(&bytes(source)), "010202");
}

#[test]
fn macro_arguments_are_text() {
    let source = " ORG $8000\nLD MAC\n LDA ]1\n <<<\n LD #5\n LD $12,X\n LD ($12),Y\n LD [$12]\n";
    assert_eq!(hex(&bytes(source)), "a905b512b112a712");
}

#[test]
fn macros_call_macros() {
    let source = " ORG $8000\nIN MAC\n DB ]1\n <<<\nOUT MAC\n IN ]1\n IN ]2\n <<<\n OUT 3;4\n";
    assert_eq!(hex(&bytes(source)), "0304");
}

#[test]
fn missing_arguments_are_empty() {
    let source = " ORG $8000\nM MAC\n DB ]0,]1,]2,]3\n <<<\n M\n M 1\n M 1;2;3\n";
    assert_eq!(hex(&bytes(source)), "00010103010203");
}

#[test]
fn a_macros_labels_are_its_own() {
    let source = " ORG $8000\nM MAC\nL1 NOP\n BRA L1\n BRA :X\n:X NOP\n <<<\n M\nZ NOP\n M\n";
    assert_eq!(hex(&bytes(source)), "ea80fd8000eaeaea80fd8000ea");
}

#[test]
fn a_label_on_a_macro_call() {
    let source = " ORG $8000\nM MAC\n NOP\n <<<\nHERE M\n DW HERE\n";
    assert_eq!(hex(&bytes(source)), "ea0080");
}

#[test]
fn loop_count_from_an_equate() {
    let source = " ORG $8000\nN EQU 2\n LUP N+1\n NOP\n --^\n";
    assert_eq!(hex(&bytes(source)), "eaeaea");
}

#[test]
fn conditions_inside_macros() {
    let source = " ORG $8000\nM MAC\n DO ]1\n DB 1\n ELSE\n DB 2\n FIN\n <<<\n M 1\n M 0\n";
    assert_eq!(hex(&bytes(source)), "0102");
}

#[test]
fn loops_with_letters_in_labels() {
    let source = " ORG $8000\n LUP 3\nL@ NOP\n --^\n";
    assert_eq!(hex(&bytes(source)), "eaeaea");
}

#[test]
fn a_loop_in_a_macro() {
    let source = " ORG $8000\nM MAC\n LUP ]1\n DB ]1\n --^\n <<<\n M 2\n";
    assert_eq!(hex(&bytes(source)), "0202");
}

#[test]
fn several_orgs_pack_the_bytes() {
    let source = " ORG $8000\nA DB 1\n ORG $9000\nB DB 2\n ORG $8100\nC DB 3\n DW A,B,C\n";
    assert_eq!(hex(&bytes(source)), "010203008000900081");
}

#[test]
fn an_org_with_no_operand_is_nothing() {
    let source = " ORG $8000\n DB 1\n ORG\n DB 2\n";
    assert_eq!(hex(&bytes(source)), "0102");
}

#[test]
fn strings_of_quotes_and_hex() {
    let source = " ORG $8000\n STR $10\n STR $1020\n ASC $10\n ASC 8D\"a\"8D\n ASC \"a\"8D'b'\n";
    assert_eq!(hex(&bytes(source)), "0110021020108de18de18d62");
}

#[test]
fn empty_operands() {
    let source = " ORG $8000\n STR\n STRL\n ASC\n DCI\n HEX\n DB\n DDB\n INV\n DB 1\n";
    assert_eq!(hex(&bytes(source)), "00000001");
}

#[test]
fn rep_and_sep_without_a_hash() {
    let source = " ORG $8000\n REP %00100000\n LDA #$1234\n SEP $20\n LDA #$12\n";
    assert_eq!(hex(&bytes(source)), "c220a93412e220a912");
}

#[test]
fn a_hash_in_a_condition_or_count() {
    let source = " ORG $8000\nM MAC\n DO ]1\n DB 1\n FIN\n LUP ]1\n NOP\n --^\n <<<\n M #2\n";
    assert_eq!(hex(&bytes(source)), "01eaea");
}

#[test]
fn long_aliases() {
    let source = " ORG $8000\n LDAL $12\n LDAL $123456,X\n STAL $12\n ADCL $12\n JMPL $1234\n ANDL $12\n CMPL $12\n EORL $12\n ORAL $12\n SBCL $12\n JMP >$1234\n";
    assert_eq!(
        hex(&bytes(source)),
        "af120000bf5634128f1200006f1200005c3412002f120000cf1200004f1200000f120000ef1200005c341200"
    );
}

#[test]
fn conditions_on_the_register_widths() {
    let source = " ORG $8000\n DO MX&2\n DB 1\n FIN\n MX %00\n IF MX=0\n DB 2\n FIN\n";
    assert_eq!(hex(&bytes(source)), "0102");
}

#[test]
fn character_tests_in_conditions() {
    let source = " ORG $8000\nM MAC\n IF #=]1\n DB 1\n ELSE\n DB 2\n FIN\n <<<\n M #5\n M $5\n";
    assert_eq!(hex(&bytes(source)), "0102");
}

#[test]
fn expression_operators() {
    let source =
        " ORG $8000\n DB 6*7,100/7,$F0&$3C,$F0.$0F,$FF!$0F,-1,2-3,<-1\n DW 5=5,5=4,3<4,3>4,2+3*4\n";
    assert_eq!(hex(&bytes(source)), "2a0e30fff0ffffff01000000010000001400");
}

#[test]
fn macro_text_with_quotes_comments_and_own_labels() {
    let source = " ORG $8000\nM MAC\nLOOP ASC \"a;b\" ; keep ; this\n BRA LOOP\n ASC 'x;y' ; note\n <<<\n M\n M\n";
    assert_eq!(hex(&bytes(source)), "e1bbe280fb783b79e1bbe280fb783b79");
}

#[test]
fn immediate_prefix_forms() {
    let source = " ORG $8000\n LDA #<$1234\n LDA #>$1234\n LDA #^$123456\n LDA #$12+1\n LDA #-1\n";
    assert_eq!(hex(&bytes(source)), "a934a912a912a913a9ff");
}

#[test]
fn pea_and_block_moves() {
    let source = " ORG $8000\nB2 EQU $020000\nB3 EQU $030000\nS NOP\n MVN B2,B3\n MVP B3,B2\n MVN $010000,$02\n PEA ^S\n PEA S\n PEA #$12345\n PEA <$12345\n PEA >$12345\n PEA #<$12345\n PEA #^$123456\n";
    assert_eq!(
        hex(&bytes(source)),
        "ea540302440203540201f40000f40080f44523f44500f42301f44523f41200"
    );
}
