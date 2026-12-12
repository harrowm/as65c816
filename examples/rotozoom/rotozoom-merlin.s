* ============================================================================
* Apple IIgs 320x200 rotozoomer with colour cycling (Merlin 32)
* ============================================================================
*   as65c816 build rotozoom-merlin.s --no-project --dialect merlin -o rotozoom.bin
* (The same file builds with the real merlin32.) A ProDOS BIN image: load address $2000, direct
* page at $00. The 64x64 texture is not stored: the program draws it into RAM at start-up, from a
* grid of rainbow cells and an 8x8 font.
*
* What the language does here: DUM names the direct page; MAC macros with ]1..]2 arguments, nested,
* with DO/ELSE/FIN choosing what each of four pixels does and :labels private to each call; LUP
* with a ]variable repeats code; REP and SEP set the register widths as Merlin reads them; and
* `>` or the L opcodes take long addresses. Merlin has no precedence and no functions, so the sine
* table and the rainbow (formulas below) were worked out beforehand and written as data. The
* native, asar, ca65 and WLA-DX versions assemble to the same bytes.
* ============================================================================

         ORG   $2000

KBD      EQU   $E0C000                  ; keyboard data (bit 7: a key is waiting)
KBDSTRB  EQU   $E0C010                  ; keyboard strobe: any access clears the key
RDVBLBAR EQU   $E0C019                  ; bit 7 is 0 during the vertical blank
NEWVIDEO EQU   $E0C029                  ; video mode: bit 7 super hi-res on, bit 6 linearise
SHADOW   EQU   $E0C035                  ; which memory is shadowed into the screen
SHRSCB   EQU   $E19D00                  ; one scan-line control byte per line (200)
SHRPAL   EQU   $E19E00
TEXTURE  EQU   $4000                    ; 64x64 bytes, one palette index (0..15) each
SHROFFS  EQU   $2000                    ; offset in bank $E1

* ---- direct page --------------------------------------------------------------
         DUM   $00
ANGLE    DS    1                        ; rotation, 0..255 = a full turn
ZOOMIDX  DS    1                        ; position on the zoom sine
PALOFFS  DS    2                        ; colour cycling, 0..31
DUX      DS    2                        ; the step for one pixel right (8.8 fixed point)
DVX      DS    2
DUY      DS    2                        ; ... and for one scanline down
DVY      DS    2
ROWU     DS    2                        ; texture position at the start of the scanline
ROWV     DS    2
CURU     DS    2
CURV     DS    2
ZOOM     DS    2
SINVAL   DS    2
COSVAL   DS    2
TMP      DS    2                        ; scratch for macros and MUL16
KEEP     DS    2                        ; CALCVECTORS' own
MAG      DS    2                        ; MUL16's |a|, its product and the sign
LO       DS    2
HI       DS    2
NEGATIVE DS    2
ACC      DS    2                        ; a screen word, built from four pixels
ACC2     DS    2
VRAM     DS    2
VRAMEND  DS    2
LINES    DS    2
TP       DS    2                        ; DRAWTEXT: text pointer, destination, the font row
DST      DS    2
BITS     DS    2
ROWS     DS    2
CIDX     DS    2
         DEND

* ---- macros ---------------------------------------------------------------
MODE16   MAC
         REP   #$30
         <<<

MODE8    MAC
         SEP   #$20
         <<<

NEG      MAC                            ; A = -A
         EOR   #$FFFF
         INC
         <<<

SHIFTS   MAC                            ; ]1 shifts left
         LUP   ]1
         ASL
         --^
         <<<

MUL16    MAC                            ; A = (]1 * ]2) / 256, signed
         LDA   ]1
         LDX   ]2
         JSR   MUL16SUB
         <<<

MULLOW   MAC                            ; A = ]1 * ]2, the low 16 bits
         LDA   ]1
         LDX   ]2
         JSR   MULLOWSUB
         <<<

* The texture index of the position (CURU, CURV): A = (v & 63) * 64 + (u & 63), then the colour.
TEXEL    MAC
         LDA   CURV
         AND   #$3F00
         LSR
         LSR
         STA   TMP
         LDA   CURU
         XBA
         AND   #$003F
         ORA   TMP
         TAX
         LDAL  TEXTURE,X                ; (long: the data bank is the screen's while drawing)
         AND   #$000F
         <<<

NEXTPIX  MAC                            ; one pixel to the right
         CLC
         LDA   CURU
         ADC   DUX
         STA   CURU
         CLC
         LDA   CURV
         ADC   DVX
         STA   CURV
         <<<

* Pixel ]1 of four (they make two bytes, written as one word): the first is the high nibble.
PIXEL    MAC
         TEXEL
         DO    ]1=0
         SHIFTS 4
         STA   ACC
         ELSE
         DO    ]1=1
         ORA   ACC
         STA   ACC
         ELSE
         DO    ]1=2
         XBA
         SHIFTS 4
         STA   ACC2
         ELSE
         XBA
         ORA   ACC2
         ORA   ACC
         STA   |SHROFFS,Y
         FIN
         FIN
         FIN
         NEXTPIX
         <<<

WITHSIGN MAC                            ; negate A if the product was negative
         LDX   NEGATIVE
         BEQ   *+6                      ; over the NEG (4 bytes)
         NEG
         <<<

* ---- the program ------------------------------------------------------------
START    CLC
         XCE                            ; native mode
         MODE16
         LDA   #$01FF
         TCS
         LDA   #0
         TCD
         PHK
         PLB                            ; data bank 0
         STZ   ANGLE                    ; angle and zoom_idx
         STZ   PALOFFS
         JSR   INITSHR
         JSR   BUILDTEXTURE

MAINLOOP MODE8
:LOW     LDAL  RDVBLBAR                 ; wait for the start of the blank
         BMI   :LOW
:HIGH    LDAL  RDVBLBAR
         BPL   :HIGH
         JSR   CYCLEPALETTE
         JSR   CALCVECTORS
         JSR   RENDERFRAME
         MODE8
         INC   ANGLE
         LDA   ZOOMIDX
         CLC
         ADC   #2
         STA   ZOOMIDX
         LDA   PALOFFS
         INC
         AND   #$1F
         STA   PALOFFS
         LDAL  KBD
         BPL   MAINLOOP
         STAL  KBDSTRB
         LDA   #$01                     ; back to text
         STAL  NEWVIDEO
         SEC
         XCE
         JSR   $BF00                    ; ProDOS 8: QUIT, back to the program that started this one
         DFB   $65
         DA    QUITPARMS
QUITPARMS DFB  4,0,0,0,0,0,0

* ---- Super Hi-Res on, palettes and screen cleared ---------------------------
INITSHR  MODE8
         LDA   #$C0
         STAL  NEWVIDEO
         LDAL  SHADOW
         AND   #$F7
         STAL  SHADOW
         MODE16
         LDX   #0
         LDA   #0
:SCB     STAL  SHRSCB,X                 ; 320 mode, palette 0
         INX
         INX
         CPX   #200
         BCC   :SCB
         STAL  SHRPAL                   ; colour 0 black, colour 15 white
         LDA   #$0FFF
         STAL  SHRPAL+30
         RTS

* ---- rainbow, rotating through colours 1..14 ---------------------------------
CYCLEPALETTE MODE16
         LDX   #0
:LOOP    TXA
         AND   #$FFFE
         CLC
         ADC   PALOFFS
         AND   #$001F
         ASL
         TAY
         LDA   |RAINBOWLUT,Y
         STAL  SHRPAL+2,X
         INX
         INX
         CPX   #28
         BCC   :LOOP
         RTS

* ---- the texture: grid cells, then text -------------------------------------
BUILDTEXTURE MODE16
         LDX   #0
:CLEAR   STZ   |TEXTURE,X
         INX
         INX
         CPX   #4096
         BNE   :CLEAR
         STZ   DST                      ; the index of the cell's first pixel
         STZ   CIDX                     ; the cell's colour: its row + its column
:CELL    LDX   CIDX
         LDY   DST
         MODE8
         LDA   |GRIDCOLOUR,X
]K       =     0
         LUP   8                        ; the cell's top row and left column
         STA   |TEXTURE+]K,Y
]K       =     ]K+1
         --^
]K       =     64
         LUP   7
         STA   |TEXTURE+]K,Y
]K       =     ]K+64
         --^
         MODE16
         INC   CIDX
         LDA   DST
         CLC
         ADC   #8
         STA   DST
         AND   #$3F
         BNE   :MORE
         LDA   DST                      ; a row of cells done: 7 more pixel rows down, and the colour
         CLC                            ; starts one higher
         ADC   #7*64
         STA   DST
         LDA   CIDX
         SEC
         SBC   #7
         STA   CIDX
:MORE    LDA   DST
         CMP   #4096
         BCC   :CELL
         LDX   #TEXTA
         LDY   #TEXTURE+512
         JSR   DRAWTEXT
         LDX   #TEXTB
         LDY   #TEXTURE+2048
* falls into DRAWTEXT

* Draw eight 8x8 glyphs, listed by number at X, in colour 15 at index Y of the memory.
DRAWTEXT MODE16
         STX   TP
         STY   DST
         LDA   #8
         STA   LINES
:GLYPH   LDA   (TP)
         AND   #$00FF
         SHIFTS 3
         TAX
         INC   TP
         LDY   DST
         LDA   #8
         STA   ROWS
:ROW     MODE8
         LDA   |FONT,X
         STA   BITS
]K       =     0
         LUP   8                        ; one font row: a pixel for each set bit, left to right
         ASL   BITS
         BCC   *+7
         LDA   #15
         STA   |]K,Y
]K       =     ]K+1
         --^
         MODE16
         INX
         TYA
         CLC
         ADC   #64
         TAY
         DEC   ROWS
         BNE   :ROW
         LDA   DST
         CLC
         ADC   #8
         STA   DST
         DEC   LINES
         BNE   :GLYPH
         RTS

* ---- the zoom and the step vectors --------------------------------------------
CALCVECTORS MODE16
         LDA   ZOOMIDX                  ; zoom = 256 + sin/2: 0.5x to 1.5x
         AND   #$00FF
         ASL
         TAX
         LDA   |SINTABLE,X
         CMP   #$8000
         ROR
         CLC
         ADC   #256
         STA   ZOOM
         LDA   ANGLE
         AND   #$00FF
         ASL
         TAX
         LDA   |SINTABLE,X
         STA   SINVAL
         TXA                            ; cos is sin a quarter turn on
         CLC
         ADC   #128
         AND   #$01FE
         TAX
         LDA   |SINTABLE,X
         STA   COSVAL
         MUL16 COSVAL;ZOOM
         STA   DUX
         MUL16 SINVAL;ZOOM
         STA   DVX
         NEG                            ; down is a quarter turn from right
         STA   DUY
         LDA   DUX
         STA   DVY
* Centre the texture on the middle of the screen: row = 32.0 - 160 * x_step - 100 * y_step (8.8: no shift)
         MULLOW DUX;#160
         STA   KEEP
         MULLOW DUY;#100
         CLC
         ADC   KEEP
         NEG
         CLC
         ADC   #$2000
         STA   ROWU
         MULLOW DVX;#160
         STA   KEEP
         MULLOW DVY;#100
         CLC
         ADC   KEEP
         NEG
         CLC
         ADC   #$2000
         STA   ROWV
         RTS

* ---- A * X for A signed and X from 0 to 1023: MULCORE leaves |A| * X in hi:lo and the sign ----
MUL16SUB JSR   MULCORE                  ; A = (A * X) / 256: bits 8..23 of the product
         LDA   LO
         XBA
         AND   #$00FF
         STA   TMP
         LDA   HI
         XBA
         AND   #$FF00
         ORA   TMP
         WITHSIGN
         RTS

MULLOWSUB JSR  MULCORE                  ; A = A * X, the low 16 bits (what 8.8 positions need)
         LDA   LO
         WITHSIGN
         RTS

MULCORE  MODE16
         STZ   NEGATIVE
         CMP   #$8000
         BCC   :POSITIVE
         NEG
         INC   NEGATIVE
:POSITIVE STA  MAG
         TXA
         SHIFTS 6                       ; the multiplier's top bit at bit 15
         STA   TMP
         STZ   LO
         STZ   HI
         LDY   #10
:BIT     ASL   LO                       ; the product is 32 bits, hi:lo
         ROL   HI
         ASL   TMP
         BCC   :ZERO
         LDA   LO
         CLC
         ADC   MAG
         STA   LO
         BCC   :ZERO
         INC   HI
:ZERO    DEY
         BNE   :BIT
         RTS

* ---- the frame: 200 lines of 80 words, written straight into bank $E1 ---------------
RENDERFRAME MODE16
         PHB
         MODE8
         LDA   #$E1
         PHA
         PLB
         MODE16
         STZ   VRAM
         LDA   #200
         STA   LINES
:LINE    LDA   ROWU
         STA   CURU
         LDA   ROWV
         STA   CURV
         LDY   VRAM
         TYA
         CLC
         ADC   #160
         STA   VRAMEND
:QUAD    PIXEL 0                        ; four pixels, two bytes of screen
         PIXEL 1
         PIXEL 2
         PIXEL 3
         INY
         INY
         CPY   VRAMEND
         BEQ   :END
         BRL   :QUAD
:END     STY   VRAM
         CLC
         LDA   ROWU
         ADC   DUY
         STA   ROWU
         CLC
         LDA   ROWV
         ADC   DVY
         STA   ROWV
         DEC   LINES
         BEQ   :FRAME
         BRL   :LINE
:FRAME   PLB
         RTS

* ---- tables ---------------------------------------------------------------------------------
* sin(i * 2pi/256) * 256 for i = 0..255, each to the nearest whole number.
SINTABLE
         DA    $0000,$0006,$000D,$0013,$0019,$001F,$0026,$002C
         DA    $0032,$0038,$003E,$0044,$004A,$0050,$0056,$005C
         DA    $0062,$0068,$006D,$0073,$0079,$007E,$0084,$0089
         DA    $008E,$0093,$0098,$009D,$00A2,$00A7,$00AC,$00B1
         DA    $00B5,$00B9,$00BE,$00C2,$00C6,$00CA,$00CE,$00D1
         DA    $00D5,$00D8,$00DC,$00DF,$00E2,$00E5,$00E7,$00EA
         DA    $00ED,$00EF,$00F1,$00F3,$00F5,$00F7,$00F8,$00FA
         DA    $00FB,$00FC,$00FD,$00FE,$00FF,$00FF,$0100,$0100
         DA    $0100,$0100,$0100,$00FF,$00FF,$00FE,$00FD,$00FC
         DA    $00FB,$00FA,$00F8,$00F7,$00F5,$00F3,$00F1,$00EF
         DA    $00ED,$00EA,$00E7,$00E5,$00E2,$00DF,$00DC,$00D8
         DA    $00D5,$00D1,$00CE,$00CA,$00C6,$00C2,$00BE,$00B9
         DA    $00B5,$00B1,$00AC,$00A7,$00A2,$009D,$0098,$0093
         DA    $008E,$0089,$0084,$007E,$0079,$0073,$006D,$0068
         DA    $0062,$005C,$0056,$0050,$004A,$0044,$003E,$0038
         DA    $0032,$002C,$0026,$001F,$0019,$0013,$000D,$0006
         DA    $0000,$FFFA,$FFF3,$FFED,$FFE7,$FFE1,$FFDA,$FFD4
         DA    $FFCE,$FFC8,$FFC2,$FFBC,$FFB6,$FFB0,$FFAA,$FFA4
         DA    $FF9E,$FF98,$FF93,$FF8D,$FF87,$FF82,$FF7C,$FF77
         DA    $FF72,$FF6D,$FF68,$FF63,$FF5E,$FF59,$FF54,$FF4F
         DA    $FF4B,$FF47,$FF42,$FF3E,$FF3A,$FF36,$FF32,$FF2F
         DA    $FF2B,$FF28,$FF24,$FF21,$FF1E,$FF1B,$FF19,$FF16
         DA    $FF13,$FF11,$FF0F,$FF0D,$FF0B,$FF09,$FF08,$FF06
         DA    $FF05,$FF04,$FF03,$FF02,$FF01,$FF01,$FF00,$FF00
         DA    $FF00,$FF00,$FF00,$FF01,$FF01,$FF02,$FF03,$FF04
         DA    $FF05,$FF06,$FF08,$FF09,$FF0B,$FF0D,$FF0F,$FF11
         DA    $FF13,$FF16,$FF19,$FF1B,$FF1E,$FF21,$FF24,$FF28
         DA    $FF2B,$FF2F,$FF32,$FF36,$FF3A,$FF3E,$FF42,$FF47
         DA    $FF4B,$FF4F,$FF54,$FF59,$FF5E,$FF63,$FF68,$FF6D
         DA    $FF72,$FF77,$FF7C,$FF82,$FF87,$FF8D,$FF93,$FF98
         DA    $FF9E,$FFA4,$FFAA,$FFB0,$FFB6,$FFBC,$FFC2,$FFC8
         DA    $FFCE,$FFD4,$FFDA,$FFE1,$FFE7,$FFED,$FFF3,$FFFA

* A colour wheel of 32 steps ($0RGB): for hue h each channel is a ramp up, a plateau and a ramp
* down: with p = h*6 (red), h*6+128 (green) or h*6+64 (blue), v = abs(p mod 192 - 96), the channel
* is (v-32)*15/32 cut to 0..15.
RAINBOWLUT
         DA    $0F00,$0F20,$0F50,$0F80,$0FB0,$0FE0,$0DF0,$0AF0
         DA    $07F0,$04F0,$01F0,$00F0,$00F3,$00F6,$00F9,$00FC
         DA    $00FF,$00CF,$009F,$006F,$003F,$000F,$010F,$040F
         DA    $070F,$0A0F,$0D0F,$0F0E,$0F0B,$0F08,$0F05,$0F02

* The colour of a grid cell by (column + row), then the 8x8 font and the two lines of text.
GRIDCOLOUR
         HEX   0102030405060708090A0B0C0D0E01

FONT     DFB   %00000000,%00000000,%00000000,%00000000,%00000000,%00000000,%00000000,%00000000   ; (blank)
         DFB   %00000000,%00000000,%00111100,%00000110,%00111110,%01100110,%00111110,%00000000   ; a
         DFB   %00000000,%00000000,%00111110,%01100000,%00111100,%00000110,%01111100,%00000000   ; s
         DFB   %00111100,%01100000,%01111100,%01100110,%01100110,%01100110,%00111100,%00000000   ; 6
         DFB   %01111110,%01100000,%01111100,%00000110,%00000110,%01100110,%00111100,%00000000   ; 5
         DFB   %00000000,%00000000,%00111100,%01100110,%01100000,%01100110,%00111100,%00000000   ; c
         DFB   %00111100,%01100110,%01100110,%00111100,%01100110,%01100110,%00111100,%00000000   ; 8
         DFB   %00011000,%00111000,%00011000,%00011000,%00011000,%00011000,%01111110,%00000000   ; 1
         DFB   %00000000,%00000000,%00000000,%01111110,%00000000,%00000000,%00000000,%00000000   ; -
         DFB   %00000000,%00000000,%01101100,%01110110,%01100000,%01100000,%01100000,%00000000   ; r

TEXTA    DFB   1,2,3,4,5,6,7,3          ; a s 6 5 c 8 1 6
TEXTB    DFB   0,0,8,9,2,0,0,0          ;     - r s
