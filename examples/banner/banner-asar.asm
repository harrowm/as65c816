; ============================================================================
; Banner: a text-mode ProDOS 8 system program (asar)
; ============================================================================

; Conventional operator priority, as asar 1.90 has it.
asar 1.90
; Prints three messages through the monitor's COUT routine, waits for a key, then quits to ProDOS.
; Assembles to a ROM image whose file offsets are the addresses: the program is the bytes
; from $2000 (load address of a ProDOS system file):
;   asar banner-asar.asm BANNER.A.SYSTEM
;
; What asar does here: a table file (apple2.tbl) says what each character is on an Apple II (the
; letter with its high bit set), so a string is written as plain text; defines work inside strings;
; a struct numbers the messages; a namespace keeps the printing routine's names to itself; print
; reports the size. The native and ca65 versions assemble to the same bytes.
; ============================================================================

norom
org $002000
optimize dp always

COUT        = $FDED         ; monitor: print the character in A (high bit set)
RDKEY       = $FD0C         ; monitor: wait for a key, and return it in A
MLI         = $BF00         ; ProDOS 8 machine language interface

!program    = "AS65C816"
!major      = 0
!minor      = 3

; The messages, in the order they are shown: Msg.greeting is 0, and sizeof(Msg) is how many.
struct Msg $00
.greeting:  skip 1
.version:   skip 1
.goodbye:   skip 1
endstruct

; ---- the program ---------------------------------------------------------------
Main:
        ldx #0
.each:  txa
        pha                 ; Show uses X
        jsr Text_Show
        pla
        tax
        inx
        cpx.b #sizeof(Msg)  ; how many messages there are
        bcc .each
        jsr RDKEY            ; wait for a key, so the messages can be read
        jsr MLI             ; ProDOS 8: QUIT, back to the program that started this one
        db $65
        dw QuitParms
QuitParms:
        db 4, 0, 0, 0, 0, 0, 0

; ---- the printing routine ----------------------------------------------------
namespace Text
PTR         = $06           ; zero page: where the message being printed is

; Show message number A, then a carriage return.
Show:
        tax
        lda MsgLo,x
        sta PTR
        lda MsgHi,x
        sta PTR+1
        ldy #0
.next:  lda (PTR),y
        beq .done
        jsr COUT
        iny
        bne .next
.done:  lda #$8D            ; carriage return, high bit set
        jmp COUT

; Where each message is, by number (the order of Msg).
MsgLo:  db Greeting&$FF, Version&$FF, Goodbye&$FF
MsgHi:  db Greeting>>8, Version>>8, Goodbye>>8
namespace off

; ---- the messages -----------------------------------------------------------------
; The table makes each letter the Apple II's own (high bit set); a zero ends the text.
table "apple2.tbl"

Greeting:   db "HELLO FROM !program", 0
Version:    db "VERSION !major.!minor", 0
Goodbye:    db "GOODBYE", 0
cleartable

assert pc() < $2800, "the program has grown into the buffers"
print "banner: ", dec(pc()-$2000), " bytes"
