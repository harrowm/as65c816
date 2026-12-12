; ============================================================================
; Apple IIgs 320x200 rotozoomer with colour cycling (WLA-DX syntax)
; ============================================================================
;   as65c816 build rotozoom-wla.s --no-project --dialect wla -o rotozoom.bin
; (The same file builds with the real `wla-65816` and `wlalink`.) A ProDOS BIN image: the program is
; the start of the file, which loads at $2000, with the direct page at $00. The 64x64 texture is not
; stored: the program draws it into RAM at start-up, from a grid of rainbow cells and an 8x8 font.
; Everything that can be worked out while assembling is: the sine table, the rainbow.
;
; What the language does here: .ENUM names the direct page; .MACRO with \1, \2 and .IF/.ELIF picks
; what each of four pixels does; .ACCU and .INDEX follow the REP and SEP that WLA does not follow by
; itself; .REPEAT ... INDEX and sin() and round() make the tables; anonymous `+` labels keep a macro
; used twice from clashing with itself. (WLA drops a `#` on a macro's argument, so `mullow` puts
; the `#` in the macro.) The native, asar, ca65 and Merlin versions assemble to the
; same bytes.
; ============================================================================

.MEMORYMAP
    SLOTSIZE $2000
    DEFAULTSLOT 0
    SLOT 0 $2000
.ENDME
.ROMBANKSIZE $2000
.ROMBANKS 1

.DEFINE KBD        $E0C000      ; keyboard data (bit 7: a key is waiting)
.DEFINE KBDSTRB    $E0C010      ; keyboard strobe: any access clears the key
.DEFINE RDVBLBAR   $E0C019      ; bit 7 is 0 during the vertical blank
.DEFINE NEWVIDEO   $E0C029      ; video mode: bit 7 super hi-res on, bit 6 linearise
.DEFINE SHADOW     $E0C035      ; which memory is shadowed into the screen
.DEFINE SHR_SCB    $E19D00      ; one scan-line control byte per line (200)
.DEFINE SHR_PAL    $E19E00

.DEFINE TEXTURE    $4000        ; 64x64 bytes, one palette index (0..15) each
.DEFINE SHR_OFFSET $2000        ; offset in bank $E1

; ---- direct page ------------------------------------------------------------
.ENUM $00
    angle      db               ; rotation, 0..255 = a full turn
    zoom_idx   db               ; position on the zoom sine
    pal_offset dw               ; colour cycling, 0..31
    du_x       dw               ; the step for one pixel right (8.8 fixed point)
    dv_x       dw
    du_y       dw               ; ... and for one scanline down
    dv_y       dw
    row_u      dw               ; texture position at the start of the scanline
    row_v      dw
    cur_u      dw
    cur_v      dw
    zoom       dw
    sin_val    dw
    cos_val    dw
    tmp        dw               ; scratch for macros and Mul16
    keep       dw               ; CalcVectors' own
    mag        dw               ; Mul16's |a|, its product and the sign
    lo         dw
    hi         dw
    negative   dw
    acc        dw               ; a screen word, built from four pixels
    acc2       dw
    vram       dw
    vram_end   dw
    lines      dw
    tp         dw               ; DrawText: text pointer, destination, the font row
    dst        dw
    bits       dw
    rows       dw
    cidx       dw
.ENDE

; ---- macros ---------------------------------------------------------------
.MACRO mode16
    rep #$30
    .ACCU 16
    .INDEX 16
.ENDM

.MACRO mode8
    sep #$20
    .ACCU 8
.ENDM

.MACRO neg                      ; A = -A
    eor #$FFFF
    inc a
.ENDM

.MACRO repeat_asl               ; \1 shifts left
    .REPEAT \1
        asl a
    .ENDR
.ENDM

.MACRO mul16                    ; A = (\1 * \2) / 256, signed
    lda \1
    ldx \2
    jsr Mul16
.ENDM

.MACRO mullow                   ; A = \1 * the number \2, the low 16 bits
    lda \1
    ldx #\2
    jsr MulLow
.ENDM

; The texture index of the position (cur_u, cur_v): A = (v & 63) * 64 + (u & 63), then the colour.
.MACRO texel
    lda cur_v
    and #$3F00
    lsr a
    lsr a
    sta tmp
    lda cur_u
    xba
    and #$003F
    ora tmp
    tax
    lda.l TEXTURE,x             ; (long: the data bank is the screen's while drawing)
    and #$000F
.ENDM

.MACRO nextpixel                ; one pixel to the right
    clc
    lda cur_u
    adc du_x
    sta cur_u
    clc
    lda cur_v
    adc dv_x
    sta cur_v
.ENDM

; Pixel \1 of four (they make two bytes, written as one word): the first is the high nibble.
.MACRO pixel
    texel
    .IF \1 == 0
        repeat_asl 4
        sta acc
    .ELIF \1 == 1
        ora acc
        sta acc
    .ELIF \1 == 2
        xba
        repeat_asl 4
        sta acc2
    .ELSE
        xba
        ora acc2
        ora acc
        sta.w SHR_OFFSET,y
    .ENDIF
    nextpixel
.ENDM

.MACRO with_sign                ; negate A if the product was negative
    ldx negative
    beq +
    neg
+
.ENDM

; ---- the program ------------------------------------------------------------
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
    stz angle                   ; angle and zoom_idx
    stz pal_offset
    jsr InitSHR
    jsr BuildTexture

MainLoop:
    mode8
_low:
    lda.l RDVBLBAR              ; wait for the start of the blank
    bmi _low
_high:
    lda.l RDVBLBAR
    bpl _high
    jsr CyclePalette
    jsr CalcVectors
    jsr RenderFrame
    mode8
    inc angle
    lda zoom_idx
    clc
    adc #2
    sta zoom_idx
    lda pal_offset
    inc a
    and #$1F
    sta pal_offset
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

; ---- Super Hi-Res on, palettes and screen cleared ---------------------------
InitSHR:
    mode8
    lda #$C0
    sta.l NEWVIDEO
    lda.l SHADOW
    and #$F7
    sta.l SHADOW
    mode16
    ldx #0
    lda #0
_scb:
    sta.l SHR_SCB,x             ; 320 mode, palette 0
    inx
    inx
    cpx #200
    bcc _scb
    sta.l SHR_PAL               ; colour 0 black, colour 15 white
    lda #$0FFF
    sta.l SHR_PAL+30
    rts

; ---- rainbow, rotating through colours 1..14 ---------------------------------
CyclePalette:
    mode16
    ldx #0
_loop:
    txa
    and #$FFFE
    clc
    adc pal_offset
    and #$001F
    asl a
    tay
    lda.w RainbowLUT,y
    sta.l SHR_PAL+2,x
    inx
    inx
    cpx #28
    bcc _loop
    rts

; ---- the texture: grid cells, then text -------------------------------------
BuildTexture:
    mode16
    ldx #0
_clear:
    stz.w TEXTURE,x
    inx
    inx
    cpx #4096
    bne _clear
    stz dst                     ; the index of the cell's first pixel
    stz cidx                    ; the cell's colour: its row + its column
_cell:
    ldx cidx
    ldy dst
    mode8
    lda.w GridColour,x
    .REPEAT 8 INDEX k           ; the cell's top row and left column
        sta.w TEXTURE+k,y
    .ENDR
    .REPEAT 7 INDEX k
        sta.w TEXTURE+64*(k+1),y
    .ENDR
    mode16
    inc cidx
    lda dst
    clc
    adc #8
    sta dst
    and #$3F
    bne _more
    lda dst                     ; a row of cells done: 7 more pixel rows down, and the colour
    clc                         ; starts one higher
    adc #7*64
    sta dst
    lda cidx
    sec
    sbc #7
    sta cidx
_more:
    lda dst
    cmp #4096
    bcc _cell
    ldx #TextA
    ldy #TEXTURE+8*64
    jsr DrawText
    ldx #TextB
    ldy #TEXTURE+32*64
    ; falls into DrawText

; Draw eight 8x8 glyphs, listed by number at X, in colour 15 at index Y of the memory.
DrawText:
    mode16
    stx tp
    sty dst
    lda #8
    sta lines
_glyph:
    lda (tp)
    and #$00FF
    repeat_asl 3
    tax
    inc tp
    ldy dst
    lda #8
    sta rows
_row:
    mode8
    lda.w Font,x
    sta bits
    .REPEAT 8 INDEX k           ; one font row: a pixel for each set bit, left to right
        asl bits
        bcc +
        lda #15
        sta.w k,y
+
    .ENDR
    mode16
    inx
    tya
    clc
    adc #64
    tay
    dec rows
    bne _row
    lda dst
    clc
    adc #8
    sta dst
    dec lines
    bne _glyph
    rts

; ---- the zoom and the step vectors --------------------------------------------
CalcVectors:
    mode16
    lda zoom_idx                ; zoom = 256 + sin/2: 0.5x to 1.5x
    and #$00FF
    asl a
    tax
    lda.w SinTable,x
    cmp #$8000
    ror a
    clc
    adc #256
    sta zoom
    lda angle
    and #$00FF
    asl a
    tax
    lda.w SinTable,x
    sta sin_val
    txa                         ; cos is sin a quarter turn on
    clc
    adc #128
    and #$01FE
    tax
    lda.w SinTable,x
    sta cos_val
    mul16 cos_val,zoom
    sta du_x
    mul16 sin_val,zoom
    sta dv_x
    neg                         ; down is a quarter turn from right
    sta du_y
    lda du_x
    sta dv_y
    ; Centre the texture on the middle of the screen: row = 32.0 - 160 * x_step - 100 * y_step (8.8: no shift)
    mullow du_x,160
    sta keep
    mullow du_y,100
    clc
    adc keep
    neg
    clc
    adc #$2000
    sta row_u
    mullow dv_x,160
    sta keep
    mullow dv_y,100
    clc
    adc keep
    neg
    clc
    adc #$2000
    sta row_v
    rts

; ---- A * X for A signed and X from 0 to 1023: MulCore leaves |A| * X in hi:lo and the sign ----
Mul16:                          ; A = (A * X) / 256: bits 8..23 of the product
    jsr MulCore
    lda lo
    xba
    and #$00FF
    sta tmp
    lda hi
    xba
    and #$FF00
    ora tmp
    with_sign
    rts

MulLow:                         ; A = A * X, the low 16 bits (what 8.8 positions need)
    jsr MulCore
    lda lo
    with_sign
    rts

MulCore:
    mode16
    stz negative
    cmp #$8000
    bcc _positive
    neg
    inc negative
_positive:
    sta mag
    txa
    repeat_asl 6                ; the multiplier's top bit at bit 15
    sta tmp
    stz lo
    stz hi
    ldy #10
_bit:
    asl lo                      ; the product is 32 bits, hi:lo
    rol hi
    asl tmp
    bcc _zero
    lda lo
    clc
    adc mag
    sta lo
    bcc _zero
    inc hi
_zero:
    dey
    bne _bit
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
    stz vram
    lda #200
    sta lines
_line:
    lda row_u
    sta cur_u
    lda row_v
    sta cur_v
    ldy vram
    tya
    clc
    adc #160
    sta vram_end
_quad:
    pixel 0                     ; four pixels, two bytes of screen
    pixel 1
    pixel 2
    pixel 3
    iny
    iny
    cpy vram_end
    beq _end
    brl _quad
_end:
    sty vram
    clc
    lda row_u
    adc du_y
    sta row_u
    clc
    lda row_v
    adc dv_y
    sta row_v
    dec lines
    beq _frame
    brl _line
_frame:
    plb
    rts

; ---- tables, made while assembling ---------------------------------------------------
; A colour wheel of 32 steps ($0RGB): each channel is a ramp up, a plateau and a ramp down. (WLA
; keeps the fractions of a division, so floor() cuts them where the other versions do.)
.FUNCTION channel(phase) floor(min(15, max(0, (abs(((phase) # 192) - 96) - 32) * 15 / 32)))

; sin(i * 2pi/256) * 256, worked out by the assembler's own sin(). `round` goes to the nearest whole
; number (the other versions of this program hold the same values).
SinTable:
    .REPEAT 256 INDEX i
        .DW round(sin(i * 2 * 3.14159265358979 / 256) * 256)
    .ENDR

RainbowLUT:
    .REPEAT 32 INDEX h
        .DW (channel(h * 6) << 8) | (channel(h * 6 + 128) << 4) | channel(h * 6 + 64)
    .ENDR

; The colour of a grid cell by (column + row), then the 8x8 font and the two lines of text.
GridColour:
    .REPEAT 15 INDEX i
        .DB 1 + (i # 14)
    .ENDR

Font:
    .DB %00000000, %00000000, %00000000, %00000000, %00000000, %00000000, %00000000, %00000000  ; (blank)
    .DB %00000000, %00000000, %00111100, %00000110, %00111110, %01100110, %00111110, %00000000  ; a
    .DB %00000000, %00000000, %00111110, %01100000, %00111100, %00000110, %01111100, %00000000  ; s
    .DB %00111100, %01100000, %01111100, %01100110, %01100110, %01100110, %00111100, %00000000  ; 6
    .DB %01111110, %01100000, %01111100, %00000110, %00000110, %01100110, %00111100, %00000000  ; 5
    .DB %00000000, %00000000, %00111100, %01100110, %01100000, %01100110, %00111100, %00000000  ; c
    .DB %00111100, %01100110, %01100110, %00111100, %01100110, %01100110, %00111100, %00000000  ; 8
    .DB %00011000, %00111000, %00011000, %00011000, %00011000, %00011000, %01111110, %00000000  ; 1
    .DB %00000000, %00000000, %00000000, %01111110, %00000000, %00000000, %00000000, %00000000  ; -
    .DB %00000000, %00000000, %01101100, %01110110, %01100000, %01100000, %01100000, %00000000  ; r

TextA: .DB 1, 2, 3, 4, 5, 6, 7, 3  ; a s 6 5 c 8 1 6
TextB: .DB 0, 0, 8, 9, 2, 0, 0, 0  ;     - r s
ProgramEnd:
.ENDS

.ASSERT ProgramEnd <= TEXTURE
