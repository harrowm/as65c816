; ============================================================================
; Apple IIgs 320x200 rotozoomer with colour cycling (asar)
; ============================================================================

; Conventional operator priority, as asar 1.90 has it.
asar 1.90
; Assemble directly into a ProDOS BIN file ($06, load address $2000):
;   asar rotozoom-asar.asm ROTOZOOM#062000
; The 64x64 texture is not stored: the program draws it into RAM at start-up, from a grid of rainbow
; cells and an 8x8 font. Everything that can be worked out while assembling is: the sine table, the
; rainbow, the font's byte order. The same program, byte for byte, as rotozoom-as65c816.s.
; ============================================================================

norom
org $002000
optimize dp always
optimize address mirrors

!TEXTURE    = $4000                 ; 64x64 bytes, one palette index (0..15) each
!SHR_PIXELS = $2000                 ; offset in bank $E1
!NEWVIDEO   = $E0C029
!SHADOW     = $E0C035
!RDVBLBAR   = $E0C019
!KBD        = $E0C000
!KBDSTRB    = $E0C010
!SHR_SCB    = $E19D00
!SHR_PAL    = $E19E00

; ---- direct page: a struct, fields are addresses from $00 ---------------------
struct DP $00
.angle:      skip 1                 ; rotation, 0..255 = a full turn
.zoom_idx:   skip 1                 ; position on the zoom sine
.pal_offset: skip 2                 ; colour cycling, 0..31
.du_x:       skip 2                 ; the step for one pixel right (8.8 fixed point)
.dv_x:       skip 2
.du_y:       skip 2                 ; ... and for one scanline down
.dv_y:       skip 2
.row_u:      skip 2                 ; texture position at the start of the scanline
.row_v:      skip 2
.cur_u:      skip 2
.cur_v:      skip 2
.zoom:       skip 2
.sin_val:    skip 2
.cos_val:    skip 2
.tmp:        skip 2                 ; scratch for macros and Mul16
.keep:       skip 2                 ; CalcVectors' own
.mag:        skip 2                 ; Mul16's |a|, its product and the sign
.lo:         skip 2
.hi:         skip 2
.sign:       skip 2
.acc:        skip 2                 ; a screen word, built from four pixels
.acc2:       skip 2
.vram:       skip 2
.vram_end:   skip 2
.lines:      skip 2
.tp:         skip 2                 ; DrawText: text pointer, destination, the font row
.dst:        skip 2
.bits:       skip 2
.rows:       skip 2
.cidx:       skip 2
endstruct

; ---- macros ---------------------------------------------------------------
macro mode16()
        rep #$30
endmacro

macro mode8()
        sep #$20
endmacro

macro neg()                         ; A = -A
        eor #$FFFF
        inc a
endmacro

macro shifts(count)                 ; count shifts left
        for i = 0..<count>
                asl a
        endfor
endmacro

macro mul16(value, scale)           ; A = (value * scale) / 256, signed
        lda <value>
        ldx <scale>
        jsr Mul16
endmacro

macro mullow(value, scale)          ; A = value * scale, the low 16 bits
        lda <value>
        ldx.w #<scale>
        jsr MulLow
endmacro

; The texture index of the position (cur_u, cur_v): (v & 63) * 64 + (u & 63), then the colour.
macro texel()
        lda DP.cur_v
        and #$3F00
        lsr a
        lsr a
        sta DP.tmp
        lda DP.cur_u
        xba
        and #$003F
        ora DP.tmp
        tax
        lda.l !TEXTURE,x            ; (long: the data bank is the screen's while drawing)
        and #$000F
endmacro

macro step()                        ; one pixel to the right
        clc
        lda DP.cur_u
        adc DP.du_x
        sta DP.cur_u
        clc
        lda DP.cur_v
        adc DP.dv_x
        sta DP.cur_v
endmacro

; Pixel n of four (they make two bytes, written as one word): the first is the high nibble.
macro pixel(n)
        %texel()
        if <n> == 0
                %shifts(4)
                sta DP.acc
        elseif <n> == 1
                ora DP.acc
                sta DP.acc
        elseif <n> == 2
                xba
                %shifts(4)
                sta DP.acc2
        else
                xba
                ora DP.acc2
                ora DP.acc
                sta !SHR_PIXELS,y
        endif
        %step()
endmacro

macro with_sign()                   ; negate A if the product was negative
        ldx DP.sign
        beq ?positive
        %neg()
?positive:
endmacro

; ---- the program ------------------------------------------------------------
Start:
        clc
        xce                         ; native mode
        %mode16()
        lda.w #$01FF
        tcs
        lda.w #0
        tcd
        phk
        plb                         ; data bank 0
        stz DP.angle                ; angle and zoom_idx
        stz DP.pal_offset
        jsr InitSHR
        jsr BuildTexture

MainLoop:
        %mode8()
.low:   lda !RDVBLBAR               ; wait for the start of the blank
        bmi .low
.high:  lda !RDVBLBAR
        bpl .high
        jsr CyclePalette
        jsr CalcVectors
        jsr RenderFrame
        %mode8()
        inc DP.angle
        lda DP.zoom_idx
        clc
        adc #2
        sta DP.zoom_idx
        lda DP.pal_offset
        inc a
        and #$1F
        sta DP.pal_offset
        lda !KBD
        bpl MainLoop
        sta !KBDSTRB
        lda #$01                    ; back to text
        sta !NEWVIDEO
        sec
        xce
        jsr $BF00             ; ProDOS 8: QUIT, back to the program that started this one
        db $65
        dw QuitParms
QuitParms:
        db 4, 0, 0, 0, 0, 0, 0

; ---- Super Hi-Res on, palettes and screen cleared ---------------------------
InitSHR:
        %mode8()
        lda #$C0
        sta !NEWVIDEO
        lda !SHADOW
        and #$F7
        sta !SHADOW
        %mode16()
        ldx.w #0
        lda.w #0
.scb:   sta.l !SHR_SCB,x            ; 320 mode, palette 0
        inx
        inx
        cpx.w #200
        bcc .scb
        sta.l !SHR_PAL              ; colour 0 black, colour 15 white
        lda #$0FFF
        sta.l !SHR_PAL+30
        rts

; ---- rainbow, rotating through colours 1..14 ---------------------------------
CyclePalette:
        %mode16()
        ldx.w #0
.loop:  txa
        and #$FFFE
        clc
        adc DP.pal_offset
        and #$001F
        asl a
        tay
        lda RainbowLUT,y
        sta.l !SHR_PAL+2,x
        inx
        inx
        cpx.w #28
        bcc .loop
        rts

; ---- the texture: grid cells, then text -------------------------------------
BuildTexture:
        %mode16()
        ldx.w #0
.clear: stz !TEXTURE,x
        inx
        inx
        cpx.w #4096
        bne .clear
        stz DP.dst                  ; the index of the cell's first pixel
        stz DP.cidx                 ; the cell's colour: its row + its column
.cell:  ldx DP.cidx
        ldy DP.dst
        %mode8()
        lda GridColour,x
        for k = 0..8                ; the cell's top row and left column
                sta !TEXTURE+!k,y
        endfor
        for k = 0..7
                sta !TEXTURE+64*(!k+1),y
        endfor
        %mode16()
        inc DP.cidx
        lda DP.dst
        clc
        adc.w #8
        sta DP.dst
        and.w #$3F
        bne .more
        lda DP.dst                  ; a row of cells done: 7 more pixel rows down, and the colour
        clc                         ; starts one higher
        adc.w #7*64
        sta DP.dst
        lda DP.cidx
        sec
        sbc.w #7
        sta DP.cidx
.more:  lda DP.dst
        cmp.w #4096
        bcc .cell
        ldx.w #TextA
        ldy.w #!TEXTURE+8*64
        jsr DrawText
        ldx.w #TextB
        ldy.w #!TEXTURE+32*64
        ; falls into DrawText

; Draw eight 8x8 glyphs, listed by number at X, in colour 15 at index Y of the memory.
DrawText:
        %mode16()
        stx DP.tp
        sty DP.dst
        lda.w #8
        sta DP.lines
.glyph: lda (DP.tp)
        and #$00FF
        %shifts(3)
        tax
        inc DP.tp
        ldy DP.dst
        lda.w #8
        sta DP.rows
.row:
        %mode8()
        lda Font,x
        sta DP.bits
        for k = 0..8                ; one font row: a pixel for each set bit, left to right
                asl DP.bits
                bcc +
                lda #15
                sta !k,y
        +
        endfor
        %mode16()
        inx
        tya
        clc
        adc.w #64
        tay
        dec DP.rows
        bne .row
        lda DP.dst
        clc
        adc.w #8
        sta DP.dst
        dec DP.lines
        bne .glyph
        rts

; ---- the zoom and the step vectors --------------------------------------------
CalcVectors:
        %mode16()
        lda DP.zoom_idx             ; zoom = 256 + sin/2: 0.5x to 1.5x
        and #$00FF
        asl a
        tax
        lda SinTable,x
        cmp #$8000
        ror a
        clc
        adc.w #256
        sta DP.zoom
        lda DP.angle
        and #$00FF
        asl a
        tax
        lda SinTable,x
        sta DP.sin_val
        txa                         ; cos is sin a quarter turn on
        clc
        adc.w #128
        and #$01FE
        tax
        lda SinTable,x
        sta DP.cos_val
        %mul16(DP.cos_val, DP.zoom)
        sta DP.du_x
        %mul16(DP.sin_val, DP.zoom)
        sta DP.dv_x
        %neg()                      ; down is a quarter turn from right
        sta DP.du_y
        lda DP.du_x
        sta DP.dv_y
        ; Centre the texture on the middle of the screen: row = 32.0 - 160 * x_step - 100 * y_step (8.8: no shift)
        %mullow(DP.du_x, 160)
        sta DP.keep
        %mullow(DP.du_y, 100)
        clc
        adc DP.keep
        %neg()
        clc
        adc #$2000
        sta DP.row_u
        %mullow(DP.dv_x, 160)
        sta DP.keep
        %mullow(DP.dv_y, 100)
        clc
        adc DP.keep
        %neg()
        clc
        adc #$2000
        sta DP.row_v
        rts

; ---- A * X for A signed and X from 0 to 1023: MulCore leaves |A| * X in hi:lo and the sign ----
Mul16:                              ; A = (A * X) / 256: bits 8..23 of the product
        jsr MulCore
        lda DP.lo
        xba
        and #$00FF
        sta DP.tmp
        lda DP.hi
        xba
        and #$FF00
        ora DP.tmp
        %with_sign()
        rts

MulLow:                             ; A = A * X, the low 16 bits (what 8.8 positions need)
        jsr MulCore
        lda DP.lo
        %with_sign()
        rts

MulCore:
        %mode16()
        stz DP.sign
        cmp #$8000
        bcc .positive
        %neg()
        inc DP.sign
.positive:
        sta DP.mag
        txa
        %shifts(6)                  ; the multiplier's top bit at bit 15
        sta DP.tmp
        stz DP.lo
        stz DP.hi
        ldy.w #10
.bit:   asl DP.lo                   ; the product is 32 bits, hi:lo
        rol DP.hi
        asl DP.tmp
        bcc .zero
        lda DP.lo
        clc
        adc DP.mag
        sta DP.lo
        bcc .zero
        inc DP.hi
.zero:  dey
        bne .bit
        rts

; ---- the frame: 200 lines of 80 words, written straight into bank $E1 ---------------
RenderFrame:
        %mode16()
        phb
        %mode8()
        lda #$E1
        pha
        plb
        %mode16()
        stz DP.vram
        lda.w #200
        sta DP.lines
.line:  lda DP.row_u
        sta DP.cur_u
        lda DP.row_v
        sta DP.cur_v
        ldy DP.vram
        tya
        clc
        adc.w #160
        sta DP.vram_end
.quad:
        %pixel(0)                   ; four pixels, two bytes of screen
        %pixel(1)
        %pixel(2)
        %pixel(3)
        iny
        iny
        cpy DP.vram_end
        beq .end
        brl .quad
.end:   sty DP.vram
        clc
        lda DP.row_u
        adc DP.du_y
        sta DP.row_u
        clc
        lda DP.row_v
        adc DP.dv_y
        sta DP.row_v
        dec DP.lines
        beq .frame
        brl .line
.frame: plb
        rts

; ---- tables, made while assembling ---------------------------------------------------

; sin(i * 2pi/256) * 256, as Bhaskara's integer approximation (within one step): the half turn
; is 4096 p / (81920 - 4 p), where p = i (128 - i).
function bhaskara(i) = 4096*(i*(128-i))/(81920-4*(i*(128-i)))

SinTable:
        for i = 0..256
                if !i < 128
                        dw bhaskara(!i)
                else
                        dw -bhaskara(!i-128)
                endif
        endfor

; A colour wheel of 32 steps ($0RGB): each channel is a ramp up, a plateau and a ramp down.
function channel(phase) = clamp((abs(phase % 192 - 96)-32)*15/32, 0, 15)

RainbowLUT:
        for h = 0..32
                dw (channel(!h*6)<<8)|(channel(!h*6+128)<<4)|channel(!h*6+64)
        endfor

; The colour of a grid cell by (column + row), then the 8x8 font and the two lines of text.
GridColour:
        for i = 0..15
                db 1+(!i % 14)
        endfor

Font:   db %00000000,%00000000,%00000000,%00000000,%00000000,%00000000,%00000000,%00000000 ; (blank)
        db %00000000,%00000000,%00111100,%00000110,%00111110,%01100110,%00111110,%00000000 ; a
        db %00000000,%00000000,%00111110,%01100000,%00111100,%00000110,%01111100,%00000000 ; s
        db %00111100,%01100000,%01111100,%01100110,%01100110,%01100110,%00111100,%00000000 ; 6
        db %01111110,%01100000,%01111100,%00000110,%00000110,%01100110,%00111100,%00000000 ; 5
        db %00000000,%00000000,%00111100,%01100110,%01100000,%01100110,%00111100,%00000000 ; c
        db %00111100,%01100110,%01100110,%00111100,%01100110,%01100110,%00111100,%00000000 ; 8
        db %00011000,%00111000,%00011000,%00011000,%00011000,%00011000,%01111110,%00000000 ; 1
        db %00000000,%00000000,%00000000,%01111110,%00000000,%00000000,%00000000,%00000000 ; -
        db %00000000,%00000000,%01101100,%01110110,%01100000,%01100000,%01100000,%00000000 ; r

TextA:  db 1,2,3,4,5,6,7,3          ; a s 6 5 c 8 1 6
TextB:  db 0,0,8,9,2,0,0,0          ;     - r s

assert pc() <= !TEXTURE, "the program has grown into the texture"
print "program and tables end at $", hex(pc()), ", ", dec(!TEXTURE-pc()), " bytes below the texture"
