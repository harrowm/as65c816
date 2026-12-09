; ============================================================================
; Banner: a text-mode ProDOS 8 system program (ca65 syntax)
; ============================================================================
; Prints three messages through the monitor's COUT routine, waits for a key, then quits to ProDOS.
;   ca65 banner-ca65.s -o banner.o
;   ld65 -C banner.cfg banner.o -o BANNER.C.SYSTEM
;
; What the language does here: .scope and .proc keep the names of the printing routine to
; themselves (Text::Show from outside, `Show` from inside); .enum numbers the messages; the text is
; built while assembling with .concat and .sprintf, and each letter gets the high bit the Apple II
; wants with .strat in a .repeat loop. The native and asar versions assemble to the same bytes.
; ============================================================================

        .setcpu "6502"          ; ProDOS 8 runs in 8-bit emulation mode: no widths to track

COUT        = $FDED         ; monitor: print the character in A (high bit set)
RDKEY       = $FD0C         ; monitor: wait for a key, and return it in A
MLI         = $BF00         ; ProDOS 8 machine language interface

.define PROGRAM "AS65C816"
MAJOR       = 0
MINOR       = 3

; The messages, in the order they are shown.
.enum Msg
        greeting
        version
        goodbye
.endenum

; ---- the printing routine ----------------------------------------------------
; It is written first, so that Main can name Text::Show, but it is placed after Main in the
; file: segment TEXT comes after CODE in the layout, and the program starts at the first byte.
        .segment "TEXT"
.scope Text
PTR         = $06           ; zero page: where the message being printed is

; Show message number A, then a carriage return.
.proc Show
        tax
        lda MsgLo,x
        sta PTR
        lda MsgHi,x
        sta PTR+1
        ldy #0
@next:  lda (PTR),y
        beq @done
        jsr COUT
        iny
        bne @next
@done:  lda #$8D            ; carriage return, high bit set
        jmp COUT
.endproc

; Where each message is, by number (the order of Msg).
MsgLo:  .byte <Greeting, <Version, <Goodbye
MsgHi:  .byte >Greeting, >Version, >Goodbye
.endscope

; ---- the program ---------------------------------------------------------------
        .segment "CODE"
.proc Main
        ldx #0
@each:  txa
        pha                 ; Show uses X
        jsr Text::Show
        pla
        tax
        inx
        cpx #Msg::goodbye + 1       ; how many messages there are
        bcc @each
        jsr RDKEY            ; wait for a key, so the messages can be read
        jsr MLI             ; ProDOS 8: QUIT, back to the program that started this one
        .byte $65
        .word QuitParms
.endproc
QuitParms:
        .byte 4, 0, 0, 0, 0, 0, 0

; ---- the messages -----------------------------------------------------------------
        .segment "RODATA"

; The characters of a string, each with its high bit set.
.macro highstr s
        .repeat .strlen(s), i
        .byte .strat(s, i) | $80
        .endrepeat
.endmacro

; A message: a label, and the text with a zero on the end.
.macro message name, text
name:   highstr text
        .byte 0
.endmacro

        message Greeting, .concat("HELLO FROM ", PROGRAM)
        message Version, .sprintf("VERSION %d.%d", MAJOR, MINOR)
        message Goodbye, "GOODBYE"
