* ============================================================================
* Banner: a text-mode ProDOS 8 system program (Merlin 32 syntax)
* ============================================================================
* Prints three messages through the monitor's COUT routine, waits for a key, then quits to
* ProDOS.
*   as65c816 build banner-merlin.s --no-project --dialect merlin -o banner.bin
* (The same file builds with the real merlin32.)
*
* What the language does here: columns say what is a label, an opcode and an operand; ASC "..."
* writes text with the high bit set, as the Apple II screen wants; DUM numbers the messages; a MAC
* writes a message and its zero; :labels belong to the label above them; and expressions run left
* to right, with no precedence. The native, asar, ca65 and WLA-DX versions assemble to the same
* bytes.
* ============================================================================

         ORG   $2000
         MX    %11                      ; ProDOS 8 runs in 8-bit mode

COUT     EQU   $FDED                    ; monitor: print the character in A (high bit set)
RDKEY    EQU   $FD0C                    ; monitor: wait for a key, and return it in A
MLI      EQU   $BF00                    ; ProDOS 8 machine language interface
PTR      EQU   $06                      ; zero page: where the message being printed is
MAJOR    EQU   0
MINOR    EQU   3

* The messages, in the order they are shown.
         DUM   0
MSGGREET DS    1
MSGVERS  DS    1
MSGBYE   DS    1
         DEND

* A message: the text, and a zero on the end (the label goes on the line that calls it).
MESSAGE  MAC
         ASC   ]1
         DFB   0
         <<<

* ---- the program ---------------------------------------------------------------
MAIN     LDX   #0
:EACH    TXA
         PHA                            ; SHOW uses X
         JSR   SHOW
         PLA
         TAX
         INX
         CPX   #MSGBYE+1                ; how many messages there are
         BCC   :EACH
         JSR   RDKEY                    ; wait for a key, so the messages can be read
         JSR   MLI                      ; ProDOS 8: QUIT, back to the program that started this one
         DFB   $65
         DA    QUITPARMS
QUITPARMS DFB  4,0,0,0,0,0,0

* ---- the printing routine ----------------------------------------------------
* Show message number A, then a carriage return.
SHOW     TAX
         LDA   MSGLO,X
         STA   PTR
         LDA   MSGHI,X
         STA   PTR+1
         LDY   #0
:NEXT    LDA   (PTR),Y
         BEQ   :DONE
         JSR   COUT
         INY
         BNE   :NEXT
:DONE    LDA   #$8D                     ; carriage return, high bit set
         JMP   COUT

* Where each message is, by number.
MSGLO    DFB   <GREETING,<VERSION,<GOODBYE
MSGHI    DFB   >GREETING,>VERSION,>GOODBYE

* ---- the messages -----------------------------------------------------------------
GREETING MESSAGE "HELLO FROM AS65C816"
VERSION  ASC   "VERSION "
         DFB   "0"+MAJOR,".","0"+MINOR,0
GOODBYE  MESSAGE "GOODBYE"
