; ============================================================================
; Apple IIgs: 256 colours at once, a spectrum that changes palette down the screen (WLA-DX syntax)
; ============================================================================
;   as65c816 build rainbow-wla.s --no-project --dialect wla -o rainbow.bin
; (The same file builds with the real `wla-65816` and `wlalink`.) The program is the start of the
; file, which loads at $2000 as a ProDOS BIN. Super Hi-Res has 16 palettes of 16 colours, and a
; control byte for each of the 200 scanlines says which palette that line is drawn with. Here the
; screen is 16 columns of colour 0 to 15, and each band of 13 lines uses a different palette: colour
; c of palette p is hue c at brightness p. So the screen is a grid of all 16 x 16 = 256 colours.
; Every second frame the hues move one step along, so the spectrum slides sideways. Press a key to
; quit.
;
; What the language does here: .FUNCTION works the colour wheel out from min(), max() and abs(),
; .REPEAT ... INDEX makes the tables, .ENUM names the direct page, and .ACCU and .INDEX tell the
; assembler what the register widths are after a REP or SEP (WLA does not follow them by itself).
; The native, asar, ca65 and Merlin versions assemble to the same bytes.
; ============================================================================

.MEMORYMAP
    SLOTSIZE $800
    DEFAULTSLOT 0
    SLOT 0 $2000
.ENDME
.ROMBANKSIZE $800
.ROMBANKS 1

.DEFINE KBD        $E0C000      ; keyboard data (bit 7: a key is waiting)
.DEFINE KBDSTRB    $E0C010      ; keyboard strobe: any access clears the key
.DEFINE RDVBLBAR   $E0C019      ; bit 7 is 0 during the vertical blank
.DEFINE NEWVIDEO   $E0C029      ; video mode: bit 7 super hi-res on, bit 6 linearise
.DEFINE SHADOW     $E0C035      ; which memory is shadowed into the screen
.DEFINE SHR_OFFSET $E12000      ; the pixels of the screen, in bank $E1
.DEFINE SHR_SCB    $E19D00      ; one scan-line control byte per line (200)
.DEFINE SHR_PAL    $E19E00

.DEFINE BAND 13                 ; scanlines to a palette: 200 / 13 = 15.4, so 16 palettes

.ENUM $00                       ; the direct page
    frame dw                    ; counts the frames; the hues move every second one
    hue   dw                    ; where on the colour wheel to start: 2 bytes a step
    row   dw                    ; the brightness: which row of ColourTable (64 bytes a row)
    step  dw                    ; the hue of the colour being set: 4 bytes a colour
.ENDE

.MACRO mode16
    rep #$30
    .ACCU 16
    .INDEX 16
.ENDM

.MACRO mode8
    sep #$20
    .ACCU 8
.ENDM

.BANK 0 SLOT 0
.ORG 0
.SECTION "Code" FORCE
Start:
    clc
    xce                         ; native mode
    mode16
    lda #$01FF
    tcs
    lda #0
    tcd
    phk
    plb                         ; data bank 0
    stz frame
    jsr InitSHR

MainLoop:
    mode8
_low:
    lda.l RDVBLBAR              ; wait for the start of the blank
    bmi _low
_high:
    lda.l RDVBLBAR
    bpl _high
    jsr SetColours
    mode16
    inc frame
    mode8
    lda.l KBD
    bpl MainLoop
    sta.l KBDSTRB
    lda #$01                    ; back to text
    sta.l NEWVIDEO
    sec
    xce
    jsr $BF00                   ; ProDOS 8: QUIT, back to the program that started this one
    .DB $65
    .DW QuitParms
QuitParms:
    .DB 4, 0, 0, 0, 0, 0, 0

; ---- Super Hi-Res on, 16 columns of pixels, the palette of each band -----------
InitSHR:
    mode8
    lda #$C0
    sta.l NEWVIDEO
    lda.l SHADOW
    and #$F7
    sta.l SHADOW
    mode16
    ldx #0                      ; where in the screen (bank $E1) the next word goes
_line:
    ldy #0                      ; the same 160 bytes on every line: column 0 to 15, 20 pixels each
_pixels:
    lda.w ColumnLine,y
    sta.l SHR_OFFSET,x
    inx
    inx
    iny
    iny
    cpy #160
    bcc _pixels
    cpx #32000
    bcc _line
    mode8
    ldx #0
_scb:
    lda.w ScbTable,x            ; the palette (0..15) that scanline x is drawn with
    sta.l SHR_SCB,x
    inx
    cpx #200
    bcc _scb
    rts

; ---- every colour of every palette: hue c, brightness p ---------------------
SetColours:
    mode16
    lda frame
    and #$003E                  ; the hue to start from, two bytes to a step, every second frame
    sta hue
    ldx #0                      ; where palette p, colour c is: p * 32 + c * 2
    stz row
_palette:
    stz step
_colour:
    lda step
    clc
    adc hue
    and #$003F                  ; round the 32 hues of the wheel
    clc
    adc row
    tay
    lda.w ColourTable,y
    sta.l SHR_PAL,x
    inx
    inx
    lda step
    clc
    adc #4                      ; two hues on for each colour: 16 colours go round the wheel
    sta step
    cmp #64
    bcc _colour
    lda row
    clc
    adc #64
    sta row
    cpx #16 * 32
    bcc _palette
    rts
.ENDS

; ---- tables, made while assembling ---------------------------------------------------
; A colour wheel of 32 steps ($0RGB): each channel is a ramp up, a plateau and a ramp down,
; 0..15; and a channel at a brightness level (0 is full, 15 is one sixteenth). WLA keeps the
; fractions of a division until something needs a whole number, so floor() cuts them where the
; other versions of this program do.
.FUNCTION channel(phase) floor(min(15, max(0, (abs(((phase) # 192) - 96) - 32) * 15 / 32)))
.FUNCTION shade(c, level) floor((c) * (16 - (level)) / 16)

.SECTION "Tables" APPENDTO "Code"
; One line of pixels: 16 columns of 20 pixels (10 bytes) in colours 0 to 15.
ColumnLine:
    .REPEAT 16 INDEX c
        .REPEAT 10
            .DB (c << 4) | c
        .ENDR
    .ENDR

; The palette of each scanline: 13 lines of palette 0, 13 of palette 1 ...
ScbTable:
    .REPEAT 200 INDEX line
        .DB line / BAND
    .ENDR

; 16 rows (brightness, from full at the top to one sixteenth) of the 32 hues of the wheel.
ColourTable:
    .REPEAT 16 INDEX level
        .REPEAT 32 INDEX h
            .DW (shade(channel(h * 6), level) << 8) | (shade(channel(h * 6 + 128), level) << 4) | shade(channel(h * 6 + 64), level)
        .ENDR
    .ENDR
.ENDS
