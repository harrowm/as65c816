; ============================================================================
; Apple IIgs: 256 colours at once, a spectrum that changes palette down the screen
; ============================================================================
;   as65c816 build rainbow-as65c816.s --config rainbow.toml -o rainbow.bin
; A ProDOS BIN image: load address $2000. Super Hi-Res has 16 palettes of 16 colours, and a control
; byte for each of the 200 scanlines says which palette that line is drawn with. Here the screen is
; 16 columns of colour 0 to 15, and each band of 13 lines uses a different palette: colour c of
; palette p is hue c at brightness p. So the screen is a grid of all 16 x 16 = 256 colours, the most
; the hardware can show without timing tricks. Every second frame the hues move one step along, so
; the spectrum slides sideways. Press a key to quit.
; ============================================================================

macpack iigs                    ; names for the hardware (NEWVIDEO, SHADOW, SHR_SCB, ...)

BAND = 13                       ; scanlines to a palette: 200 / 13 = 15.4, so 16 palettes

struct DP
    frame: word                 ; counts the frames; the hues move every second one
    hue:   word                 ; where on the colour wheel to start: 2 bytes a step
    row:   word                 ; the brightness: which row of ColourTable (64 bytes a row)
    step:  word                 ; the hue of the colour being set: 4 bytes a colour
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

; ---- Super Hi-Res on, 16 columns of pixels, the palette of each band -----------
InitSHR:
    mode8
    lda #$C0
    sta NEWVIDEO
    lda SHADOW
    and #$F7
    sta SHADOW
    mode16
    ldx #0                      ; where in the screen (bank $E1) the next word goes
@line: ldy #0                   ; the same 160 bytes on every line: column 0 to 15, 20 pixels each
@pixels: lda ColumnLine,y
    sta.l SHR_OFFSET,x
    inx
    inx
    iny
    iny
    cpy #160
    bcc @pixels
    cpx #32000
    bcc @line
    mode8
    ldx #0
@scb: lda ScbTable,x            ; the palette (0..15) that scanline x is drawn with
    sta.l SHR_SCB,x
    inx
    cpx #200
    bcc @scb
    rts

; ---- every colour of every palette: hue c, brightness p ---------------------
SetColours:
    mode16
    lda DP::frame
    and #$003E                  ; the hue to start from, two bytes to a step, every second frame
    sta DP::hue
    ldx #0                      ; where palette p, colour c is: p * 32 + c * 2
    stz DP::row
@palette: stz DP::step
@colour: lda DP::step
    clc
    adc DP::hue
    and #$003F                  ; round the 32 hues of the wheel
    clc
    adc DP::row
    tay
    lda ColourTable,y
    sta.l SHR_PAL,x
    inx
    inx
    lda DP::step
    clc
    adc #4                      ; two hues on for each colour: 16 colours go round the wheel
    sta DP::step
    cmp #64
    bcc @colour
    lda DP::row
    clc
    adc #64
    sta DP::row
    cpx #16 * 32
    bcc @palette
    rts

; ---- tables, made while assembling ---------------------------------------------------
SHR_OFFSET = $E12000            ; the pixels of the screen, in bank $E1

rodata

; One line of pixels: 16 columns of 20 pixels (10 bytes) in colours 0 to 15.
ColumnLine:
    repeat 16, c
        repeat 10, k
            byte (c << 4) | c
        endrepeat
    endrepeat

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

; 16 rows (brightness, from full at the top to one sixteenth) of the 32 hues of the wheel.
ColourTable:
    repeat 16, level
        repeat 32, h
            channel red,h * 6
            channel green,h * 6 + 128
            channel blue,h * 6 + 64
            word ((red * (16 - level) / 16) << 8) | ((green * (16 - level) / 16) << 4) | (blue * (16 - level) / 16)
        endrepeat
    endrepeat
