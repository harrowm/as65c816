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

## Not supported
* Object/library files (`.o`, `.lib`) written to disk, `.LIBRARY`, linker scripts other than what the
  corpus uses, other CPUs.
* Floating point that the linker works out from object files is evaluated at compile time; a few
  rounding cases differ from the real tools (`function_test` in the corpus, in about 25 bytes).
