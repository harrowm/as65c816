; ============================================================================
; Apple IIgs rainbow: the palette changes down the screen (as65c816 native syntax)
; ============================================================================
;   as65c816 build rainbow-as65c816.s --config rainbow.toml -o rainbow.bin
; A ProDOS BIN image: load address $2000. Super Hi-Res has 16 palettes, and a control byte for
; each of the 200 scanlines says which palette that line is drawn with. So the screen is all
; colour 0, and every band of 13 lines uses a palette whose colour 0 is a different hue: the
; palette changes in the middle of the screen, and the bands make a rainbow. Each frame the hues
; move one step along, so the rainbow slides. Press a key to quit.
; ============================================================================

macpack iigs                    ; names for the hardware (NEWVIDEO, SHADOW, SHR_SCB, ...)

BAND = 13                       ; scanlines to a palette: 200 / 13 = 15.4, so 16 palettes

struct DP
    frame: word                 ; counts the frames; the colours move every second one
endstruct

macro mode16
    rep #$30
endmacro

macro mode8
    sep #$20
endmacro

code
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
    stz DP::frame
    jsr InitSHR

MainLoop:
    mode8
@low: lda RDVBLBAR              ; wait for the start of the blank
    bmi @low
@high: lda RDVBLBAR
    bpl @high
    jsr SetColours
    mode16
    inc DP::frame
    mode8
    lda KBD
    bpl MainLoop
    sta KBDSTRB
    lda #$01                    ; back to text
    sta NEWVIDEO
    sec
    xce
    jsr $BF00                   ; ProDOS 8: QUIT, back to the program that started this one
    byte $65
    word QuitParms
QuitParms:
    byte 4, 0, 0, 0, 0, 0, 0

; ---- Super Hi-Res on, the screen cleared to colour 0, a palette for each band --
InitSHR:
    mode8
    lda #$C0
    sta NEWVIDEO
    lda SHADOW
    and #$F7
    sta SHADOW
    mode16
    ldx #$7CFE                  ; the 32,000 bytes of pixels (160 per line): all colour 0
    lda #0
@clear: sta.l SHR_OFFSET,x
    dex
    dex
    bpl @clear
    mode8
    ldx #0
@scb: lda ScbTable,x            ; the palette (0..15) that scanline x is drawn with
    sta.l SHR_SCB,x
    inx
    cpx #200
    bcc @scb
    rts

; ---- colour 0 of every palette: a hue, a step along from the one before ------
SetColours:
    mode16
    lda DP::frame
    and #$003E                  ; the hue to start from, two bytes to a step, every second frame
    tay
    ldx #0                      ; palette 0, then 1 ... (32 bytes to a palette)
@palette: lda RainbowLUT,y
    sta.l SHR_PAL,x
    iny                         ; two steps (4 bytes) along the colour wheel for each palette
    iny
    iny
    iny
    tya
    and #$003F
    tay
    txa
    clc
    adc #32
    tax
    cpx #16 * 32
    bcc @palette
    rts

; ---- tables, made while assembling ---------------------------------------------------
SHR_OFFSET = $E12000            ; the pixels of the screen, in bank $E1

rodata

; The palette of each scanline: 13 lines of palette 0, 13 of palette 1 ...
ScbTable:
    repeat 200, line
        byte line / BAND
    endrepeat

; A colour wheel of 32 steps ($0RGB): each channel is a ramp up, a plateau and a ramp down.
macro channel out, phase        ; out = 0..15
    out .set (((phase) mod 192) - 96)
    if out < 0
        out .set -out
    endif
    out .set ((out - 32) * 15 / 32)
    if out < 0
        out .set 0
    endif
    if out > 15
        out .set 15
    endif
endmacro

RainbowLUT:
    repeat 32, h
        channel red,h * 6
        channel green,h * 6 + 128
        channel blue,h * 6 + 64
        word (red << 8) | (green << 4) | blue
    endrepeat
