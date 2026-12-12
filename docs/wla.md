# WLA-DX (`--dialect wla`)

The 65816 language of WLA-DX, built to the same ROM as `wla-65816` and `wlalink`. The WLA front end
(`src/lower/wla*.rs`) only turns text into native text and `Item`s; everything that depends on the
state of a pass (register widths, addresses, alignment) is an `Item` or a host function.

## Supported
* Memory: `.MEMORYMAP`, `.ROMBANKMAP`, `.BANK/.SLOT/.ORG/.ORGA/.BASE`, `.LOROM/.HIROM`, `.SNESHEADER`
  (checksum, vectors).
* Sections: all kinds, `AFTER`, `APPENDTO`, `PRIORITY`, `RETURNORG`, `.RAMSECTION`; code outside a
  section is a running counter, as in the real tool.
* Data: `.DB/.DW/.DL/.DD`, `.DSB/.DSW/.DSL/.DSD`, `.ASCIITABLE/.ASC`, `.INCBIN`, `.STRUCT/.ENUM/.DSTRUCT`,
  `.DEFINE/.REDEFINE/.UNDEFINE`, `.FUNCTION`, `.MACRO` (isolated or not), `.REPEAT/.REPT`.
* Conditionals, including `.IF` on the state functions, which is decided late.
* State functions: `slot() base() org() orga() accu() index() align() section.alignment`, `bank()`.
* Several objects in one build (exports, link-time `-D` definitions).

## Link files
`build --dialect wla --linkfile FILE [--discard-unused]` reads a `wlalink` link file. Each `x.o` or
`x.lib` in it stands for the source `x.s` (or `.asm`) beside it; the sources are built together in
the file's order. Checked byte for byte against the real `wla-65816` and `wlalink`:

* `[objects]`, and `[libraries]` with `bank B slot S [base N] file.lib` (the library's sections go in
  that bank and slot; sections are placed largest first as `wlalink` does).
* `[definitions]` (as `-D`), `[header]` and `[footer]` (files put before and after the ROM).
* `[sections]` and `[ramsections]` rules: `bank`, `slot`, `org`, `orga`, `force`/`free`/... types,
  `priority`, `align`, `offset`, `after`, `appendto`. An `org` fixes the section there.
* `--discard-unused` is `wlalink -d`: FREE, SEMI* and RAM sections nothing refers to are left out.

`[sectionwriteorder]` and `[ramsectionwriteorder]` are refused with a message.

## Not supported
* WLA's binary `.o` and `.lib` files are not read or written: the sources are built in one go.
  `.LIBRARY` is not a directive of WLA-DX 10.8, so there is nothing to support.
* The `window`, `bitwindow`, `keep` and `span` rules of `[sections]`; other CPUs.
* Floating point is worked out at assembly time, with fractions cut toward zero as the real tools do.

Five showcase programs are in `examples/*/*-wla.s` (see the README).
