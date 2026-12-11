; ============================================================================
; Banner: a text-mode ProDOS 8 system program (WLA-DX syntax)
; ============================================================================
; Prints three messages through the monitor's COUT routine, waits for a key, then quits to ProDOS.
;   as65c816 build banner-wla.s --no-project --dialect wla -o banner.bin
; (The same file builds with the real `wla-65816` and `wlalink`; the program is the first bytes of
; the file, which load at $2000.)
;
; What the language does here: .MEMORYMAP puts the program at $2000; .SECTION with APPENDTO lines
; the pieces up one after the other; .ENUM numbers the messages; .ASCIITABLE gives every letter the
; high bit the Apple II wants, so .ASC writes text as the screen takes it; a .MACRO writes a message
; and its zero; `_labels` belong to their section. The native, asar, ca65 and Merlin versions
; assemble to the same bytes.
; ============================================================================

.MEMORYMAP
    SLOTSIZE $400
    DEFAULTSLOT 0
    SLOT 0 $2000
.ENDME
.ROMBANKSIZE $400
.ROMBANKS 1

.DEFINE COUT  $FDED             ; monitor: print the character in A (high bit set)
.DEFINE RDKEY $FD0C             ; monitor: wait for a key, and return it in A
.DEFINE MLI   $BF00             ; ProDOS 8 machine language interface
.DEFINE PTR   $06               ; zero page: where the message being printed is

.DEFINE MAJOR 0
.DEFINE MINOR 3

; The messages, in the order they are shown.
.ENUM 0
    msg_greeting db
    msg_version  db
    msg_goodbye  db
.ENDE

; Every printable character is written with its high bit set.
.ASCIITABLE
    MAP " " TO "~" = $A0
.ENDA

; A message: a label, the text, and a zero on the end.
.MACRO Message
\1:
    .ASC \2
    .DB 0
.ENDM

; ---- the program ---------------------------------------------------------------
.BANK 0 SLOT 0
.ORG 0
.SECTION "Main" FORCE
Main:
    ldx #0
_each:
    txa
    pha                         ; Show uses X
    jsr Show
    pla
    tax
    inx
    cpx #msg_goodbye + 1        ; how many messages there are
    bcc _each
    jsr RDKEY                   ; wait for a key, so the messages can be read
    jsr MLI                     ; ProDOS 8: QUIT, back to the program that started this one
    .DB $65
    .DW QuitParms
QuitParms:
    .DB 4, 0, 0, 0, 0, 0, 0
.ENDS

; ---- the printing routine ----------------------------------------------------
; Show message number A, then a carriage return.
.SECTION "Text" APPENDTO "Main"
Show:
    tax
    lda.w MsgLo,x
    sta PTR
    lda.w MsgHi,x
    sta PTR+1
    ldy #0
_next:
    lda (PTR),y
    beq _done
    jsr COUT
    iny
    bne _next
_done:
    lda #$8D                    ; carriage return, high bit set
    jmp COUT

; Where each message is, by number (the order of the enum).
MsgLo: .DB <Greeting, <Version, <Goodbye
MsgHi: .DB >Greeting, >Version, >Goodbye
.ENDS

; ---- the messages -----------------------------------------------------------------
.SECTION "Messages" APPENDTO "Text"
    Message Greeting, "HELLO FROM AS65C816"
Version:
    .ASC "VERSION "
    .DB ASC('0') + MAJOR, ASC('.'), ASC('0') + MINOR, 0
    Message Goodbye, "GOODBYE"
.ENDS
