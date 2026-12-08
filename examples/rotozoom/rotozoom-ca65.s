; ============================================================================
; Apple IIgs 320x200 rotozoomer with colour cycling (ca65 / 65c816)
; ============================================================================
; Assemble & link (a ProDOS 8 system file: load address $2000, direct page at $00):
;   ca65 --cpu 65816 rotozoom-ca65.s -o rotozoom.o
;   ld65 -C rotozoom.cfg rotozoom.o -o ROTOZO.C.SYSTEM
; The 64x64 texture is not stored: the program draws it into RAM at start-up, from a grid of rainbow
; cells and an 8x8 font. Everything that can be worked out while assembling is: the sine table, the
; rainbow, the font's byte order. The same program, byte for byte, as the asar and native versions.
; ============================================================================

        .setcpu "65816"
        .smart  on
        .a8
        .i8

TEXTURE     = $4000                 ; 64x64 bytes, one palette index (0..15) each
SHR_PIXELS  = $2000                 ; offset in bank $E1
NEWVIDEO    = $E0C029
SHADOW      = $E0C035
RDVBLBAR    = $E0C019
KBD         = $E0C000
KBDSTRB     = $E0C010
SHR_SCB     = $E19D00
SHR_PAL     = $E19E00

; ---- direct page: a struct whose offsets are the addresses -----------------
.struct DP
angle       .byte                   ; rotation, 0..255 = a full turn
zoom_idx    .byte                   ; position on the zoom sine
pal_offset  .word                   ; colour cycling, 0..31
du_x        .word                   ; the step for one pixel right (8.8 fixed point)
dv_x        .word
du_y        .word                   ; ... and for one scanline down
dv_y        .word
row_u       .word                   ; texture position at the start of the scanline
row_v       .word
cur_u       .word
cur_v       .word
zoom        .word
sin_val     .word
cos_val     .word
tmp         .word                   ; scratch for macros and Mul16
keep        .word                   ; CalcVectors' own
mag         .word                   ; Mul16's |a|, its product and the sign
lo          .word
hi          .word
sign        .word
acc         .word                   ; a screen word, built from four pixels
acc2        .word
vram        .word
vram_end    .word
lines       .word
tp          .word                   ; DrawText: text pointer, destination, the font row
dst         .word
bits        .word
rows        .word
cidx        .word
.endstruct

; ---- macros ---------------------------------------------------------------
.macro mode16
        rep #$30
.endmacro

.macro mode8
        sep #$20
.endmacro

.macro neg                          ; A = -A
        eor #$FFFF
        inc a
.endmacro

.macro repeat_asl count             ; count shifts left
        .repeat count
        asl a
        .endrepeat
.endmacro

.macro mul16 value, scale           ; A = (value * scale) / 256, signed
        lda value
        ldx scale
        jsr Mul16
.endmacro

.macro mullow value, scale          ; A = value * scale, the low 16 bits
        lda value
        ldx scale
        jsr MulLow
.endmacro

; The texture index of the position (cur_u, cur_v): A = (v & 63) * 64 + (u & 63), then the colour.
.macro texel
        lda DP::cur_v
        and #$3F00
        lsr a
        lsr a
        sta DP::tmp
        lda DP::cur_u
        xba
        and #$003F
        ora DP::tmp
        tax
        lda f:TEXTURE,x             ; (long: the data bank is the screen's while drawing)
        and #$000F
.endmacro

.macro step                         ; one pixel to the right
        clc
        lda DP::cur_u
        adc DP::du_x
        sta DP::cur_u
        clc
        lda DP::cur_v
        adc DP::dv_x
        sta DP::cur_v
.endmacro

; Pixel n of four (they make two bytes, written as one word): the first is the high nibble.
.macro pixel n
        texel
        .if n = 0
        repeat_asl 4
        sta DP::acc
        .elseif n = 1
        ora DP::acc
        sta DP::acc
        .elseif n = 2
        xba
        repeat_asl 4
        sta DP::acc2
        .else
        xba
        ora DP::acc2
        ora DP::acc
        sta SHR_PIXELS,y
        .endif
        step
.endmacro

; ---- the program ------------------------------------------------------------
        .segment "CODE"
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
        stz DP::angle               ; angle and zoom_idx
        stz DP::pal_offset
        jsr InitSHR
        jsr BuildTexture

MainLoop:
        mode8
@low:   lda RDVBLBAR                ; wait for the start of the blank
        bmi @low
@high:  lda RDVBLBAR
        bpl @high
        jsr CyclePalette
        jsr CalcVectors
        jsr RenderFrame
        mode8
        inc DP::angle
        lda DP::zoom_idx
        clc
        adc #2
        sta DP::zoom_idx
        lda DP::pal_offset
        inc a
        and #$1F
        sta DP::pal_offset
        lda KBD
        bpl MainLoop
        sta KBDSTRB
        lda #$01                    ; back to text
        sta NEWVIDEO
        sec
        xce
        jsr $BF00             ; ProDOS 8: QUIT, back to the program that started this one
        .byte $65
        .word QuitParms
QuitParms:
        .byte 4, 0, 0, 0, 0, 0, 0

; ---- Super Hi-Res on, palettes and screen cleared ---------------------------
InitSHR:
        mode8
        lda #$C0
        sta NEWVIDEO
        lda SHADOW
        and #$F7
        sta SHADOW
        mode16
        ldx #0
        lda #0
@scb:   sta f:SHR_SCB,x             ; 320 mode, palette 0
        inx
        inx
        cpx #200
        bcc @scb
        sta f:SHR_PAL               ; colour 0 black, colour 15 white
        lda #$0FFF
        sta f:SHR_PAL+30
        rts

; ---- rainbow, rotating through colours 1..14 ---------------------------------
CyclePalette:
        mode16
        ldx #0
@loop:  txa
        and #$FFFE
        clc
        adc DP::pal_offset
        and #$001F
        asl a
        tay
        lda RainbowLUT,y
        sta f:SHR_PAL+2,x
        inx
        inx
        cpx #28
        bcc @loop
        rts

; ---- the texture: grid cells, then text -------------------------------------
BuildTexture:
        mode16
        ldx #0
@clear: stz TEXTURE,x
        inx
        inx
        cpx #4096
        bne @clear
        stz DP::dst                 ; the index of the cell's first pixel
        stz DP::cidx                ; the cell's colour: its row + its column
@cell:  ldx DP::cidx
        ldy DP::dst
        mode8
        lda GridColour,x
        .repeat 8, k                ; the cell's top row and left column
        sta TEXTURE+k,y
        .endrepeat
        .repeat 7, k
        sta TEXTURE+64*(k+1),y
        .endrepeat
        mode16
        inc DP::cidx
        lda DP::dst
        clc
        adc #8
        sta DP::dst
        and #$3F
        bne @more
        lda DP::dst                 ; a row of cells done: 7 more pixel rows down, and the colour
        clc                         ; starts one higher
        adc #7*64
        sta DP::dst
        lda DP::cidx
        sec
        sbc #7
        sta DP::cidx
@more:  lda DP::dst
        cmp #4096
        bcc @cell
        ldx #TextA
        ldy #TEXTURE+8*64
        jsr DrawText
        ldx #TextB
        ldy #TEXTURE+32*64
        ; falls into DrawText

; Draw eight 8x8 glyphs, listed by number at X, in colour 15 at index Y of the memory.
DrawText:
        mode16
        stx DP::tp
        sty DP::dst
        lda #8
        sta DP::lines
@glyph: lda (DP::tp)
        and #$00FF
        repeat_asl 3
        tax
        inc DP::tp
        ldy DP::dst
        lda #8
        sta DP::rows
@row:   mode8
        lda Font,x
        sta DP::bits
        .repeat 8, k                ; one font row: a pixel for each set bit, left to right
        asl DP::bits
        bcc :+
        lda #15
        sta k,y
        :
        .endrepeat
        mode16
        inx
        tya
        clc
        adc #64
        tay
        dec DP::rows
        bne @row
        lda DP::dst
        clc
        adc #8
        sta DP::dst
        dec DP::lines
        bne @glyph
        rts

; ---- the zoom and the step vectors --------------------------------------------
CalcVectors:
        mode16
        lda DP::zoom_idx            ; zoom = 256 + sin/2: 0.5x to 1.5x
        and #$00FF
        asl a
        tax
        lda SinTable,x
        cmp #$8000
        ror a
        clc
        adc #256
        sta DP::zoom
        lda DP::angle
        and #$00FF
        asl a
        tax
        lda SinTable,x
        sta DP::sin_val
        txa                         ; cos is sin a quarter turn on
        clc
        adc #128
        and #$01FE
        tax
        lda SinTable,x
        sta DP::cos_val
        mul16 DP::cos_val, DP::zoom
        sta DP::du_x
        mul16 DP::sin_val, DP::zoom
        sta DP::dv_x
        neg                         ; down is a quarter turn from right
        sta DP::du_y
        lda DP::du_x
        sta DP::dv_y
        ; Centre the texture on the middle of the screen: row = 32.0 - 160 * x_step - 100 * y_step (8.8: no shift)
        mullow DP::du_x, #160
        sta DP::keep
        mullow DP::du_y, #100
        clc
        adc DP::keep
        neg
        clc
        adc #$2000
        sta DP::row_u
        mullow DP::dv_x, #160
        sta DP::keep
        mullow DP::dv_y, #100
        clc
        adc DP::keep
        neg
        clc
        adc #$2000
        sta DP::row_v
        rts

; ---- A * X for A signed and X from 0 to 1023: MulCore leaves |A| * X in hi:lo and the sign ----
.macro with_sign                    ; negate A if the product was negative
        ldx DP::sign
        beq @positive
        neg
@positive:
.endmacro

Mul16:                              ; A = (A * X) / 256: bits 8..23 of the product
        jsr MulCore
        lda DP::lo
        xba
        and #$00FF
        sta DP::tmp
        lda DP::hi
        xba
        and #$FF00
        ora DP::tmp
        with_sign
        rts

MulLow:                             ; A = A * X, the low 16 bits (what 8.8 positions need)
        jsr MulCore
        lda DP::lo
        with_sign
        rts

MulCore:
        mode16
        stz DP::sign
        cmp #$8000
        bcc @positive
        neg
        inc DP::sign
@positive:
        sta DP::mag
        txa
        repeat_asl 6                ; the multiplier's top bit at bit 15
        sta DP::tmp
        stz DP::lo
        stz DP::hi
        ldy #10
@bit:   asl DP::lo                  ; the product is 32 bits, hi:lo
        rol DP::hi
        asl DP::tmp
        bcc @zero
        lda DP::lo
        clc
        adc DP::mag
        sta DP::lo
        bcc @zero
        inc DP::hi
@zero:  dey
        bne @bit
        rts

; ---- the frame: 200 lines of 80 words, written straight into bank $E1 ---------------
RenderFrame:
        mode16
        phb
        mode8
        lda #$E1
        pha
        plb
        mode16
        stz DP::vram
        lda #200
        sta DP::lines
@line:  lda DP::row_u
        sta DP::cur_u
        lda DP::row_v
        sta DP::cur_v
        ldy DP::vram
        tya
        clc
        adc #160
        sta DP::vram_end
@quad:  pixel 0                     ; four pixels, two bytes of screen
        pixel 1
        pixel 2
        pixel 3
        iny
        iny
        cpy DP::vram_end
        beq @end
        brl @quad
@end:   sty DP::vram
        clc
        lda DP::row_u
        adc DP::du_y
        sta DP::row_u
        clc
        lda DP::row_v
        adc DP::dv_y
        sta DP::row_v
        dec DP::lines
        beq @frame
        brl @line
@frame: plb
        rts

; ---- tables, made while assembling ---------------------------------------------------
        .segment "RODATA"

; sin(i * 2pi/256) * 256, as Bhaskara's integer approximation (within one step): the half turn
; is 4096 p / (81920 - 4 p), where p = i (128 - i).
.macro bhaskara k                   ; sinv = sin(k * 2pi/256) * 256 for k from 0 to 128
        p .set (k) * (128 - (k))
        sinv .set 4096 * p / (81920 - 4 * p)
.endmacro

SinTable:
        .repeat 256, i
        .if i < 128
        bhaskara i
        .word sinv
        .else
        bhaskara i - 128
        .word .loword(-sinv)        ; (ca65 will not take a negative .word)
        .endif
        .endrepeat

; A colour wheel of 32 steps ($0RGB): each channel is a ramp up, a plateau and a ramp down.
.macro channel out, phase           ; out = 0..15
        out .set (((phase) .mod 192) - 96)
        .if out < 0
        out .set -out
        .endif
        out .set ((out - 32) * 15 / 32)
        .if out < 0
        out .set 0
        .endif
        .if out > 15
        out .set 15
        .endif
.endmacro

RainbowLUT:
        .repeat 32, h
        channel red, h * 6
        channel green, h * 6 + 128
        channel blue, h * 6 + 64
        .word (red << 8) | (green << 4) | blue
        .endrepeat

; The colour of a grid cell by (column + row), then the 8x8 font and the two lines of text.
GridColour:
        .repeat 15, i
        .byte 1 + (i .mod 14)
        .endrepeat

Font:   .byte %00000000, %00000000, %00000000, %00000000, %00000000, %00000000, %00000000, %00000000 ; (blank)
        .byte %00000000, %00000000, %00111100, %00000110, %00111110, %01100110, %00111110, %00000000 ; a
        .byte %00000000, %00000000, %00111110, %01100000, %00111100, %00000110, %01111100, %00000000 ; s
        .byte %00111100, %01100000, %01111100, %01100110, %01100110, %01100110, %00111100, %00000000 ; 6
        .byte %01111110, %01100000, %01111100, %00000110, %00000110, %01100110, %00111100, %00000000 ; 5
        .byte %00000000, %00000000, %00111100, %01100110, %01100000, %01100110, %00111100, %00000000 ; c
        .byte %00111100, %01100110, %01100110, %00111100, %01100110, %01100110, %00111100, %00000000 ; 8
        .byte %00011000, %00111000, %00011000, %00011000, %00011000, %00011000, %01111110, %00000000 ; 1
        .byte %00000000, %00000000, %00000000, %01111110, %00000000, %00000000, %00000000, %00000000 ; -
        .byte %00000000, %00000000, %01101100, %01110110, %01100000, %01100000, %01100000, %00000000 ; r

TextA:  .byte 1, 2, 3, 4, 5, 6, 7, 3        ; a s 6 5 c 8 1 6
TextB:  .byte 0, 0, 8, 9, 2, 0, 0, 0        ;     - r s

        .assert * <= TEXTURE, error, "the program has grown into the texture"
