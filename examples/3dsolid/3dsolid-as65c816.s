; ============================================================================
; Apple IIgs 3D Solid Cube Demo (as65c816 native syntax)
; ============================================================================
; A rotating cube with six differently coloured solid faces. Faces that point
; away from the viewer are not drawn (back-face culling: the sign of the 2D
; cross product of two edges of the projected face tells which way it faces).
; Each visible face is filled with horizontal runs of pixels, one per scanline.
;
; Assemble (a ProDOS BIN image: load address $2000, direct page at $00):
;   as65c816 build 3dsolid-as65c816.s --config 3dsolid.toml -o 3dsolid.bin
; The layout in 3dsolid.toml is the same one the ca65 version links with. rep/sep set
; the register widths, and a label reached by a branch takes the width the branch had.
; ============================================================================

; ----------------------------------------------------------------------------
; Hardware Registers & Memory Map
; ----------------------------------------------------------------------------
NEWVIDEO    = $E0C029       ; SHR Video Control Register
SHADOW      = $E0C035       ; Memory Shadowing Control
RDVBLBAR    = $E0C019       ; Vertical Blank Status (Bit 7: 1 = VBL)
KBD         = $E0C000       ; Keyboard Data
KBDSTRB     = $E0C010       ; Keyboard Strobe

SHR_BASE    = $E12000       ; Bank $E1 Super Hi-Res Pixel Buffer (32,000 bytes)
SHR_SCB     = $E19D00       ; Scanline Control Bytes (200 bytes)
SHR_PAL     = $E19E00       ; Color Palettes (16 palettes * 32 bytes)

CENTRE_X    = 160           ; The middle of the 320 x 200 screen
CENTRE_Y    = 100
HALF_SIZE   = 45            ; Half the width of the cube

; ----------------------------------------------------------------------------
; Zero Page / Direct Page Variables ($00 - $59)
; ----------------------------------------------------------------------------
        .zeropage

; 3D Rotation Angles (0-255 represents 0-360 degrees)
ang_x:      .res 1
ang_y:      .res 1
ang_z:      .res 1

; Angular Velocities (signed 8-bit)
vel_x:      .res 1
vel_y:      .res 1
vel_z:      .res 1

; Frame counter & PRNG state
frame_cnt:  .res 2
rng_seed:   .res 2

; 3D Math Working Registers (16-bit)
cur_x:      .res 2
cur_y:      .res 2
cur_z:      .res 2
tmp_a:      .res 2
tmp_b:      .res 2
sin_val:    .res 2
cos_val:    .res 2

; Edge walker: one projected edge, and how far along it we are
line_x0:    .res 2
line_y0:    .res 2
line_x1:    .res 2
line_y1:    .res 2
dx:         .res 2
dy:         .res 2
sx:         .res 2
err:        .res 2
last_row:   .res 2

; Face drawing
draw_col:   .res 2          ; Colour index of the face (1-6)
col_byte:   .res 2          ; The colour in both nibbles of a byte (two pixels)
face_i:     .res 2          ; Offset of the current face in FaceVerts (4 per face)
edge_n:     .res 2          ; Which of the face's four edges
ymin:       .res 2          ; Topmost and bottommost scanlines of the face
ymax:       .res 2
row:        .res 2          ; Scanline being filled
va_x:       .res 2          ; First three projected corners of the face...
va_y:       .res 2
vb_x:       .res 2
vb_y:       .res 2
vc_x:       .res 2
vc_y:       .res 2
e1x:        .res 2          ; ...and the two edges between them
e1y:        .res 2
e2x:        .res 2
e2y:        .res 2
mul_a:      .res 2          ; MulS working registers
mul_b:      .res 2
prod_a:     .res 2
mask_l:     .res 2          ; Which nibbles of the first and last byte of a run are painted
mask_r:     .res 2
pmask:      .res 2
old:        .res 2

; ----------------------------------------------------------------------------
; Macro: FetchPoint
; Y = offset into FaceVerts of a corner; fetch its projected position.
; ----------------------------------------------------------------------------
.macro FetchPoint px, py
        lda FaceVerts,y
        and #$00FF
        asl a
        tax
        lda ProjX,x
        sta px
        lda ProjY,x
        sta py
.endmacro

; ----------------------------------------------------------------------------
; Macros (all 16-bit unless it says otherwise)
; ----------------------------------------------------------------------------
.macro neg                          ; A = -A
        eor #$FFFF
        inc a
.endmacro

.macro asl_n count                  ; shift A left `count` times
        .repeat count
        asl a
        .endrepeat
.endmacro

.macro asr                          ; shift A right, keeping the sign
        cmp #$8000
        ror a
.endmacro

.macro abs16 var                    ; var = |var|
        lda var
        bpl @positive
        neg
        sta var
@positive:
.endmacro

.macro mul16 value, trig            ; A = value * trig / 256 (trig is 8.8 fixed point)
        lda value
        ldx trig
        jsr Mul16
.endmacro

.macro product lhs, rhs             ; A = lhs * rhs (low 16 bits)
        lda lhs
        ldx rhs
        jsr MulS
.endmacro

.macro minus lhs, rhs               ; A = lhs - rhs
        lda lhs
        sec
        sbc rhs
.endmacro

.macro diff dest, lhs, rhs          ; dest = lhs - rhs
        minus lhs, rhs
        sta dest
.endmacro

.macro swap_words first, second     ; exchange two words of memory
        ldx first
        lda second
        sta first
        stx second
.endmacro

.macro clear_words dest, bytes      ; fill `bytes` bytes at dest (in bank $E1) with 0
        ldx #$0000
        lda #$0000
@loop:  sta dest,x
        inx
        inx
        cpx #bytes
        bcc @loop
.endmacro

; Turn (u, v) by `angle`:  u' = u cos - v sin,  v' = u sin + v cos
.macro rotate angle, u, v
        lda angle
        and #$00FF
        jsr GetSinCos       ; sin_val and cos_val (8.8 fixed point)
        mul16 u, cos_val
        sta tmp_a
        mul16 v, sin_val
        sta tmp_b
        diff tmp_a, tmp_a, tmp_b    ; tmp_a = the new u
        mul16 u, sin_val
        sta tmp_b
        mul16 v, cos_val
        clc
        adc tmp_b
        sta v               ; v = the new v
        lda tmp_a
        sta u
.endmacro

; Weak perspective: dest[Y] = centre + coord + (coord * cur_z) / 512
.macro project coord, centre, dest
        lda cur_z
        asl a               ; Scale Z to 8.8 fraction for perspective factor
        tax
        lda coord
        jsr Mul16           ; A = (coord * cur_z * 2) >> 8 = (coord * cur_z) / 128
        asr                 ; Divide by 4 for subtle depth foreshortening
        asr
        clc
        adc coord
        clc
        adc #centre
        sta dest,y
.endmacro

; Add an angular velocity to an angle (8-bit)
.macro advance angle, vel
        lda angle
        clc
        adc vel
        sta angle
.endmacro

; A new random angular velocity between -4 and +3 (8-bit)
.macro new_velocity vel
        jsr NextRand
        sep #$20
        and #$07
        sec
        sbc #$04
        sta vel
.endmacro

; ----------------------------------------------------------------------------
; Program Code (Loaded at $002000)
; ----------------------------------------------------------------------------
        .code

Start:
        clc
        xce                 ; Switch from 6502 emulation to native 65c816 mode
        rep #$30            ; 16-bit A, X, Y

        ; Set up clean stack and Direct Page
        lda #$01FF
        tcs
        lda #$0000
        tcd

        ; Initialize variables
        stz ang_x
        stz ang_y
        stz frame_cnt
        lda #$ACE1          ; Non-zero seed for LFSR PRNG
        sta rng_seed

        sep #$20            ; 8-bit A
        lda #2
        sta vel_x
        lda #3
        sta vel_y
        lda #1
        sta vel_z

        ; Enable Super Hi-Res Mode, then empty the span tables
        jsr InitSHR
        jsr InitSpans

; ----------------------------------------------------------------------------
; Main Animation Loop
; ----------------------------------------------------------------------------
MainLoop:
        ; 1. Rotate and project the eight corners while the screen is still showing
        ;    the previous frame
        jsr ProjectVertices

        ; 2. Wait for Vertical Blank (prevents flicker & caps at 60 FPS)
        sep #$20
@WaitVBL1:
        lda RDVBLBAR
        bmi @WaitVBL1       ; Wait until VBL ends if currently in VBL
@WaitVBL2:
        lda RDVBLBAR
        bpl @WaitVBL2       ; Wait until next VBL starts

        ; 3. Wipe the screen and paint the visible faces
        jsr ClearScreen
        jsr DrawFaces

        ; 4. Check for keypress to exit cleanly back to ProDOS
        sep #$20
        lda KBD
        bmi @Exit

        ; 5. Update angles & occasionally randomize rotation speeds
        jsr UpdateRotation
        bra MainLoop

@Exit:
        sta KBDSTRB
        jsr CleanupSHR      ; Restore classic text mode & exit
        sec
        xce                 ; Back to 6502 emulation mode
        jsr $BF00             ; ProDOS 8: QUIT, back to the program that started this one
        .byte $65
        .word QuitParms
QuitParms:
        .byte 4, 0, 0, 0, 0, 0, 0

; ============================================================================
; InitSHR: Enable 320x200 Super Hi-Res Graphics & Set Palette
; ============================================================================
InitSHR:
        sep #$20
        ; Enable SHR display ($80) and Linearize SHR memory ($40) -> $C0
        lda #$C0
        sta NEWVIDEO

        ; Ensure Bank $E1 shadowing is enabled (clear bit 3 of SHADOW)
        lda SHADOW
        and #$F7
        sta SHADOW

        ; Set all 200 Scanline Control Bytes (SCB) to $00
        ; ($00 = 320 mode, 16 colors, palette 0, no fill, no interrupt)
        rep #$30
        clear_words SHR_SCB, 200

        ; Set Palette 0 colors 0-6 (Format: $0RGB, 4 bits per channel)
        ldx #$0000
@Palette:
        lda PaletteData,x
        sta SHR_PAL,x
        inx
        inx
        cpx #14
        bcc @Palette
        jmp ClearScreen

; ============================================================================
; ClearScreen: Fill the 32,000-byte pixel buffer ($E12000 - $E19CFF) with colour 0
; ============================================================================
ClearScreen:
        rep #$30
        clear_words SHR_BASE, 32000
        rts

; ============================================================================
; CleanupSHR: Turn off SHR and return to Text Mode
; ============================================================================
CleanupSHR:
        sep #$20
        lda #$01            ; Standard Apple II video mode
        sta NEWVIDEO
        rts

; ============================================================================
; InitSpans: Every scanline starts empty: left end beyond the right edge of
; the screen, right end at 0 (SpanL > SpanR means "nothing here")
; ============================================================================
InitSpans:
        rep #$30
        ldx #398            ; Last of 200 words
        lda #$FFFF
@Empty:
        sta SpanL,x
        stz SpanR,x
        dex
        dex
        bpl @Empty
        rts

; ============================================================================
; UpdateRotation: Advance angles and randomize velocities every 128 frames
; ============================================================================
UpdateRotation:
        sep #$20
        advance ang_x, vel_x
        advance ang_y, vel_y
        advance ang_z, vel_z

        rep #$20
        inc frame_cnt
        lda frame_cnt
        and #$007F          ; Every 128 frames (~2.1 seconds)
        bne @Done

        ; Pick new random angular velocities between -4 and +3
        new_velocity vel_x
        new_velocity vel_y
        new_velocity vel_z
        rep #$20            ; 16-bit A on this path too, as on the branch to @Done

@Done:
        rts

; 16-bit Galois LFSR Pseudo-Random Number Generator
NextRand:
        rep #$20
        lda rng_seed
        lsr a
        bcc @NoXor
        eor #$B400
@NoXor:
        sta rng_seed
        rts

; ============================================================================
; ProjectVertices: Rotate all 8 cube vertices around X, Y, Z and project to 2D
; ============================================================================
ProjectVertices:
        rep #$30
        ldy #$0000          ; Vertex index * 2 (0, 2, 4 ... 14)

@VertexLoop:
        ; Load initial vertex (X, Y, Z)
        lda CubeX,y
        sta cur_x
        lda CubeY,y
        sta cur_y
        lda CubeZ,y
        sta cur_z

        ; --- Rotate around X-axis (y and z) ---
        rotate ang_x, cur_y, cur_z

        ; --- Rotate around Y-axis (z and x) ---
        rotate ang_y, cur_z, cur_x

        ; --- Rotate around Z-axis (x and y) ---
        rotate ang_z, cur_x, cur_y

        ; --- Weak Perspective Projection ---
        ; ScreenX = 160 + cur_x + (cur_x * cur_z) / 512
        ; ScreenY = 100 + cur_y + (cur_y * cur_z) / 512
        project cur_x, CENTRE_X, ProjX
        project cur_y, CENTRE_Y, ProjY
        iny
        iny
        cpy #16
        bcs @DoneProj
        jmp @VertexLoop
@DoneProj:
        rts

; GetSinCos: Input A = angle (0..255), Output sin_val & cos_val (signed 16-bit)
GetSinCos:
        phy
        asl a               ; Word index
        tax
        lda SinTable,x
        sta sin_val
        txa
        clc
        adc #128            ; +64 entries (90 degrees) for cosine
        and #$01FE
        tax
        lda SinTable,x
        sta cos_val
        ply
        rts

; Mul16: Signed 16-bit * 8.8 Fixed-Point Multiply -> (A * X) >> 8
; Preserves Y and every variable but mul_a / mul_b. Input: A = coord, X = trig (8.8
; fixed, |X| <= 256). Output: A = result
Mul16:
        phy
        sta mul_a           ; Save multiplicand
        stx mul_b           ; Save multiplier
        ; Determine sign of result
        eor mul_b
        php                 ; Save N flag (sign of product)
        abs16 mul_a
        abs16 mul_b
        lda #$0000          ; Accumulator
        ldy #9              ; The multiplier has at most 9 bits (|X| <= 256)
@MulLoop:
        lsr mul_b           ; Next multiplier bit into Carry
        bcc @NoAdd
        clc
        adc mul_a
@NoAdd:
        asl mul_a
        dey
        bne @MulLoop
        xba                 ; The product is below 65536: divide it by 256 by
        and #$00FF          ; keeping only its high byte
        ; Restore sign
        plp
        bpl @DoneMul
        neg
@DoneMul:
        ply
        rts


; ============================================================================
; DrawFaces: Paint every face that points towards the viewer
; ============================================================================
DrawFaces:
        rep #$30
        ldy #$0000          ; Offset of the face in FaceVerts (0, 4, 8 ... 20)
@Face:
        sty face_i

        ; Back-face culling. Take the first three corners A, B, C of the face
        ; (listed counter-clockwise as seen from outside the cube), and the
        ; edges e1 = B - A and e2 = C - B. Seen from the front the turn from
        ; e1 to e2 is clockwise on the screen (the Y axis points down), so
        ; the cross product e1.x*e2.y - e1.y*e2.x is positive. A face turned
        ; away has a negative one, and a face seen edge-on has zero.
        FetchPoint va_x, va_y
        iny
        FetchPoint vb_x, vb_y
        iny
        FetchPoint vc_x, vc_y

        diff e1x, vb_x, va_x
        diff e1y, vb_y, va_y
        diff e2x, vc_x, vb_x
        diff e2y, vc_y, vb_y

        product e1x, e2y
        sta prod_a
        product e1y, e2x
        sta tmp_a
        minus prod_a, tmp_a ; A = cross product (small enough not to overflow)
        beq @Hidden
        bmi @Hidden

        ; Face number + 1 is its colour (1-6); col_byte holds it in both nibbles
        lda face_i
        lsr a
        lsr a
        inc a
        sta draw_col
        asl_n 4
        ora draw_col
        sta col_byte

        ; Walk the four edges, noting for each scanline how far left and right
        ; the face reaches
        lda #$7FFF
        sta ymin
        stz ymax
        stz edge_n
@Edge:
        lda face_i
        clc
        adc edge_n
        tay
        FetchPoint line_x0, line_y0     ; Start of the edge
        lda edge_n
        inc a
        and #$0003          ; The edge from the fourth corner goes back to the first
        clc
        adc face_i
        tay
        FetchPoint line_x1, line_y1     ; End of the edge
        jsr AddEdge
        inc edge_n
        lda edge_n
        cmp #4
        bcc @Edge

        jsr FillSpans
@Hidden:
        lda face_i
        clc
        adc #4
        tay
        cpy #24
        bcs @AllDone
        jmp @Face           ; (too far for a branch)
@AllDone:
        rts

; ============================================================================
; MulS: A = A * X (signed 16-bit; the low 16 bits of a product are the same
; whether the operands are signed or not). Preserves Y.
; ============================================================================
MulS:
        sta mul_a
        stx mul_b
        lda #$0000
        ldx #16
@Bit:
        lsr mul_b           ; Next bit of the multiplier into Carry
        bcc @NoAdd
        clc
        adc mul_a
@NoAdd:
        asl mul_a
        dex
        bne @Bit
        rts

; ============================================================================
; AddEdge: Walk the edge (line_x0, line_y0) - (line_x1, line_y1) one scanline at
; a time (Bresenham), widening SpanL / SpanR of each scanline it crosses.
; Also widens ymin / ymax.
; ============================================================================
AddEdge:
        lda line_y1
        cmp line_y0
        bcs @Ordered
        swap_words line_x0, line_x1     ; Swap the ends so that the edge runs downwards
        swap_words line_y0, line_y1
@Ordered:
        lda line_y0
        cmp ymin
        bcs @TopKnown
        sta ymin
@TopKnown:
        lda line_y1
        cmp ymax
        bcc @BottomKnown
        sta ymax
@BottomKnown:
        sec
        sbc line_y0
        sta dy              ; Scanlines to cross
        lda line_y1
        asl a
        sta last_row        ; Word offset of the last scanline

        ; dx = abs(x1 - x0), sx = direction in which x moves
        lda line_x1
        sec
        sbc line_x0
        bpl @Rightwards
        eor #$FFFF
        inc a
        sta dx
        lda #$FFFF
        bra @StoreSx
@Rightwards:
        sta dx
        lda #$0001
@StoreSx:
        sta sx
        stz err
        lda line_y0
        asl a
        tay                 ; Y = word offset of the current scanline
@Scanline:
        jsr RecordX
        cpy last_row
        beq @LastRow
        lda err
        clc
        adc dx
@Shift:
        cmp dy              ; Moved across a whole pixel of x yet?
        bcc @Shifted
        sbc dy
        sta err
        lda line_x0
        clc
        adc sx
        sta line_x0
        jsr RecordX         ; A run of pixels on one scanline all count
        lda err
        bra @Shift
@Shifted:
        sta err
        iny
        iny
        bra @Scanline
@LastRow:
        lda line_x1         ; Always finish exactly on the end point
        sta line_x0
        ; (falls into RecordX)

; RecordX: Widen the span of the scanline at word offset Y to include line_x0
RecordX:
        lda line_x0
        cmp SpanL,y
        bcs @LeftKnown
        sta SpanL,y
@LeftKnown:
        cmp SpanR,y
        bcc @RightKnown
        sta SpanR,y
@RightKnown:
        rts

; ============================================================================
; FillSpans: Paint scanlines ymin..ymax from the span tables, emptying the
; tables again as it goes
; ============================================================================
FillSpans:
        lda ymin
        sta row
@Row:
        asl a
        tay
        lda SpanL,y
        sta line_x0
        lda SpanR,y
        sta line_x1
        lda #$FFFF
        sta SpanL,y
        lda #$0000
        sta SpanR,y
        lda line_x1
        cmp line_x0
        bcc @NextRow        ; Nothing on this scanline
        jsr PaintSpan
@NextRow:
        inc row
        lda row
        cmp ymax
        bcc @Row
        beq @Row
        rts

; ============================================================================
; PaintSpan: Paint pixels line_x0 .. line_x1 (inclusive) of scanline `row` with
; col_byte. SHR 320-mode layout: 160 bytes per scanline, 2 pixels per byte
; (left pixel in the high nibble). The first and last byte of the run may be
; half painted; the bytes between are stored whole.
; ============================================================================
PaintSpan:
        ; tmp_a = row * 160 = (row * 128) + (row * 32)
        lda row
        asl_n 5
        sta tmp_a
        asl_n 2
        clc
        adc tmp_a
        sta tmp_a

        ; tmp_b = offset of the first byte; mask_l = which of its nibbles to paint
        lda line_x0
        lsr a               ; Carry = 1 if the run starts on a right-hand pixel
        php
        clc
        adc tmp_a
        sta tmp_b
        plp
        lda #$00FF
        bcc @LeftMask
        lda #$000F
@LeftMask:
        sta mask_l

        ; tmp_a = offset of the last byte; mask_r = which of its nibbles to paint
        lda line_x1
        lsr a               ; Carry = 1 if the run ends on a right-hand pixel
        php
        clc
        adc tmp_a
        sta tmp_a
        plp
        lda #$00FF
        bcs @RightMask
        lda #$00F0
@RightMask:
        sta mask_r

        ldx tmp_b
        sep #$20
        cpx tmp_a
        bne @Several
        lda mask_l          ; The whole run is inside one byte
        and mask_r
        sta pmask
        jsr PaintByte
        bra @Done
@Several:
        lda mask_l
        sta pmask
        jsr PaintByte       ; First byte
        inx
        lda col_byte
@Middle:
        cpx tmp_a
        beq @LastByte
        sta >SHR_BASE,x    ; Long addressing into Bank $E1
        inx
        bra @Middle
@LastByte:
        lda mask_r
        sta pmask
        jsr PaintByte
@Done:
        rep #$20
        rts

; PaintByte: In the byte at SHR_BASE + X, the nibbles selected by pmask become col_byte's
PaintByte:
        lda >SHR_BASE,x
        sta old
        eor col_byte
        and pmask
        eor old
        sta >SHR_BASE,x
        rts

; ============================================================================
; Data Tables (Cube Geometry, Faces, Palette, 256-entry Sine Table)
; ============================================================================
.rodata
; The 8 corners of a cube centred on (0,0,0), numbered by their bits: bit 0 (shifted by one: corners
; 1, 2, 5, 6 are right) is x, bit 1 is y, bit 2 is z. `-HALF_SIZE` for 0, `+HALF_SIZE` for 1.
.define SIDE(n) (HALF_SIZE * (2 * ((n) .bitand 1) - 1))

CubeX:  .repeat 8, i
        .word SIDE((i + 1) .shr 1)
        .endrepeat
CubeY:  .repeat 8, i
        .word SIDE(i .shr 1)
        .endrepeat
CubeZ:  .repeat 8, i
        .word SIDE(i .shr 2)
        .endrepeat

; 6 Faces: four vertex indices each, counter-clockwise seen from outside the cube
FaceVerts:
        .byte 4, 5, 6, 7    ; front  (+Z)  red
        .byte 0, 3, 2, 1    ; back   (-Z)  green
        .byte 0, 4, 7, 3    ; left   (-X)  blue
        .byte 1, 2, 6, 5    ; right  (+X)  yellow
        .byte 0, 1, 5, 4    ; top    (-Y)  magenta
        .byte 3, 7, 6, 2    ; bottom (+Y)  cyan

; Palette 0, colours 0-6 ($0RGB): black, red, green, blue, yellow, magenta, cyan
.define RGB(r, g, b) (((r) .shl 8) .bitor ((g) .shl 4) .bitor (b))
PaletteData:
        .word RGB(0, 0, 0), RGB(15, 0, 0), RGB(0, 15, 0), RGB(0, 0, 15)
        .word RGB(15, 15, 0), RGB(15, 0, 15), RGB(0, 15, 15)

; 256-entry Signed 8.8 Fixed-Point Sine Table (sin(i * 2*pi / 256) * 256): one quarter turn is
; listed, and the rest of the turn is that quarter run backwards, then the same again negated.
.define QUARTER 0, 6, 13, 19, 25, 31, 38, 44, 50, 56, 62, 68, 74, 80, 86, 92, 98, 104, 109, 115, 121, 126, 132, 137, 142, 147, 152, 157, 162, 167, 172, 177, 181, 185, 190, 194, 198, 202, 206, 209, 213, 216, 220, 223, 226, 229, 231, 234, 237, 239, 241, 243, 245, 247, 248, 250, 251, 252, 253, 254, 255, 255, 256, 256, 256
.define ENTRY(k) .mid(2 * (k), 1, {QUARTER})   ; the k-th of those (the commas count as tokens)

SinTable:
        .repeat 256, i
        .if i <= 64
        .word ENTRY(i)
        .elseif i <= 128
        .word ENTRY(128 - i)
        .elseif i <= 192
        .word -ENTRY(i - 128)
        .else
        .word -ENTRY(256 - i)
        .endif
        .endrepeat
.bss
ProjX:  .res 16             ; Projected 2D X coordinates for 8 vertices
ProjY:  .res 16             ; Projected 2D Y coordinates for 8 vertices
SpanL:  .res 400            ; Leftmost x painted on each of the 200 scanlines
SpanR:  .res 400            ; Rightmost x painted on each scanline
