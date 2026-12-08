; ============================================================================
; Apple IIgs 3D Solid Cube Demo (ca65 / 65c816)
; ============================================================================
; A rotating cube with six differently coloured solid faces. Faces that point
; away from the viewer are not drawn (back-face culling: the sign of the 2D
; cross product of two edges of the projected face tells which way it faces).
; Each visible face is filled with horizontal runs of pixels, one per scanline.
;
; Assemble & Link (a ProDOS BIN file: load address $2000, direct page at $00):
;   ca65 --cpu 65816 3dsolid-ca65.s -o solid.o
;   ld65 -C 3dsolid.cfg solid.o -o SOLID#062000
; ============================================================================

        .setcpu "65816"
        .smart  on
        .a8
        .i8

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
; Program Code (Loaded at $002000)
; ----------------------------------------------------------------------------
        .code

Start:
        clc
        xce                 ; Switch from 6502 emulation to native 65c816 mode
        rep #$30            ; 16-bit A, X, Y
        .a16
        .i16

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
        .a8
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
        .a8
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
        .a8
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
        .a8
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
        .a16
        .i16
        ldx #$0000
        lda #$0000
@ClearSCB:
        sta SHR_SCB,x
        inx
        inx
        cpx #200
        bcc @ClearSCB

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
        .a16
        .i16
        ldx #$0000
        lda #$0000
@ClearVRAM:
        sta SHR_BASE,x
        inx
        inx
        cpx #32000
        bcc @ClearVRAM
        rts

; ============================================================================
; CleanupSHR: Turn off SHR and return to Text Mode
; ============================================================================
CleanupSHR:
        sep #$20
        .a8
        lda #$01            ; Standard Apple II video mode
        sta NEWVIDEO
        rts

; ============================================================================
; InitSpans: Every scanline starts empty: left end beyond the right edge of
; the screen, right end at 0 (SpanL > SpanR means "nothing here")
; ============================================================================
InitSpans:
        rep #$30
        .a16
        .i16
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
        .a8
        lda ang_x
        clc
        adc vel_x
        sta ang_x

        lda ang_y
        clc
        adc vel_y
        sta ang_y

        lda ang_z
        clc
        adc vel_z
        sta ang_z

        rep #$20
        .a16
        inc frame_cnt
        lda frame_cnt
        and #$007F          ; Every 128 frames (~2.1 seconds)
        bne @Done

        ; Pick new random angular velocities between -4 and +3
        jsr NextRand
        sep #$20
        .a8
        and #$07
        sec
        sbc #$04
        sta vel_x

        jsr NextRand
        sep #$20
        .a8
        and #$07
        sec
        sbc #$04
        sta vel_y

        jsr NextRand
        sep #$20
        .a8
        and #$07
        sec
        sbc #$04
        sta vel_z
        rep #$20            ; 16-bit A on this path too, as on the branch to @Done
        .a16

@Done:
        rts

; 16-bit Galois LFSR Pseudo-Random Number Generator
NextRand:
        rep #$20
        .a16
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
        .a16
        .i16
        ldy #$0000          ; Vertex index * 2 (0, 2, 4 ... 14)

@VertexLoop:
        ; Load initial vertex (X, Y, Z)
        lda CubeX,y
        sta cur_x
        lda CubeY,y
        sta cur_y
        lda CubeZ,y
        sta cur_z

        ; --- Rotate around X-axis ---
        ; y' = y*cos(ax) - z*sin(ax)
        ; z' = y*sin(ax) + z*cos(ax)
        lda ang_x
        and #$00FF
        jsr GetSinCos       ; Sets sin_val and cos_val (8.8 fixed point)

        lda cur_y
        ldx cos_val
        jsr Mul16           ; A = y * cos(ax)
        sta tmp_a
        lda cur_z
        ldx sin_val
        jsr Mul16           ; A = z * sin(ax)
        sta tmp_b
        lda tmp_a
        sec
        sbc tmp_b
        sta tmp_a           ; tmp_a = new Y

        lda cur_y
        ldx sin_val
        jsr Mul16
        sta tmp_b
        lda cur_z
        ldx cos_val
        jsr Mul16
        clc
        adc tmp_b
        sta cur_z           ; cur_z = new Z
        lda tmp_a
        sta cur_y           ; cur_y = new Y

        ; --- Rotate around Y-axis (rotates Z and X) ---
        ; z' = z*cos(ay) - x*sin(ay)
        ; x' = z*sin(ay) + x*cos(ay)
        lda ang_y
        and #$00FF
        jsr GetSinCos

        lda cur_z
        ldx cos_val
        jsr Mul16
        sta tmp_a
        lda cur_x
        ldx sin_val
        jsr Mul16
        sta tmp_b
        lda tmp_a
        sec
        sbc tmp_b
        sta tmp_a           ; tmp_a = new Z

        lda cur_z
        ldx sin_val
        jsr Mul16
        sta tmp_b
        lda cur_x
        ldx cos_val
        jsr Mul16
        clc
        adc tmp_b
        sta cur_x           ; cur_x = new X
        lda tmp_a
        sta cur_z           ; cur_z = new Z

        ; --- Rotate around Z-axis ---
        ; x' = x*cos(az) - y*sin(az)
        ; y' = x*sin(az) + y*cos(az)
        lda ang_z
        and #$00FF
        jsr GetSinCos

        lda cur_x
        ldx cos_val
        jsr Mul16
        sta tmp_a
        lda cur_y
        ldx sin_val
        jsr Mul16
        sta tmp_b
        lda tmp_a
        sec
        sbc tmp_b
        sta tmp_a           ; tmp_a = new X

        lda cur_x
        ldx sin_val
        jsr Mul16
        sta tmp_b
        lda cur_y
        ldx cos_val
        jsr Mul16
        clc
        adc tmp_b
        sta cur_y           ; cur_y = new Y
        lda tmp_a
        sta cur_x           ; cur_x = new X

        ; --- Weak Perspective Projection ---
        ; ScreenX = 160 + cur_x + (cur_x * cur_z) / 512
        ; ScreenY = 100 + cur_y + (cur_y * cur_z) / 512
        lda cur_z
        asl a               ; Scale Z to 8.8 fraction for perspective factor
        tax
        lda cur_x
        jsr Mul16           ; A = (cur_x * cur_z * 2) >> 8 = (cur_x * cur_z) / 128
        ; Divide by 4 (arithmetic shift right) for subtle depth foreshortening
        cmp #$8000
        ror a
        cmp #$8000
        ror a
        clc
        adc cur_x
        clc
        adc #160            ; Center X on 320-wide screen
        sta ProjX,y
        lda cur_z
        asl a
        tax
        lda cur_y
        jsr Mul16
        cmp #$8000
        ror a
        cmp #$8000
        ror a
        clc
        adc cur_y
        clc
        adc #100            ; Center Y on 200-high screen
        sta ProjY,y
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
        ; Abs(A)
        lda mul_a
        bpl @PosA
        eor #$FFFF
        inc a
        sta mul_a
@PosA:
        ; Abs(X)
        lda mul_b
        bpl @PosX
        eor #$FFFF
        inc a
        sta mul_b
@PosX:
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
        eor #$FFFF
        inc a
@DoneMul:
        ply
        rts


; ============================================================================
; DrawFaces: Paint every face that points towards the viewer
; ============================================================================
DrawFaces:
        rep #$30
        .a16
        .i16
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

        lda vb_x
        sec
        sbc va_x
        sta e1x
        lda vb_y
        sec
        sbc va_y
        sta e1y
        lda vc_x
        sec
        sbc vb_x
        sta e2x
        lda vc_y
        sec
        sbc vb_y
        sta e2y

        lda e1x
        ldx e2y
        jsr MulS
        sta prod_a
        lda e1y
        ldx e2x
        jsr MulS
        sta tmp_a
        lda prod_a
        sec
        sbc tmp_a           ; A = cross product (small enough not to overflow)
        beq @Hidden
        bmi @Hidden

        ; Face number + 1 is its colour (1-6); col_byte holds it in both nibbles
        lda face_i
        lsr a
        lsr a
        inc a
        sta draw_col
        asl a
        asl a
        asl a
        asl a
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
        ldx line_x0         ; Swap the ends so that the edge runs downwards
        lda line_x1
        sta line_x0
        stx line_x1
        ldx line_y0
        lda line_y1
        sta line_y0
        stx line_y1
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
        asl a
        asl a
        asl a
        asl a
        asl a
        sta tmp_a
        asl a
        asl a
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
        .a8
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
        sta f:SHR_BASE,x    ; Long addressing into Bank $E1
        inx
        bra @Middle
@LastByte:
        lda mask_r
        sta pmask
        jsr PaintByte
@Done:
        rep #$20
        .a16
        rts

; PaintByte: In the byte at SHR_BASE + X, the nibbles selected by pmask become col_byte's
PaintByte:
        .a8
        lda f:SHR_BASE,x
        sta old
        eor col_byte
        and pmask
        eor old
        sta f:SHR_BASE,x
        rts

; ============================================================================
; Data Tables (Cube Geometry, Faces, Palette, 256-entry Sine Table)
; ============================================================================
.rodata
; 8 Vertices of a cube centered at (0,0,0) with half-width = 45
CubeX:  .word $FFD3,  45,  45, $FFD3, $FFD3,  45,  45, $FFD3
CubeY:  .word $FFD3, $FFD3,  45,  45, $FFD3, $FFD3,  45,  45
CubeZ:  .word $FFD3, $FFD3, $FFD3, $FFD3,  45,  45,  45,  45
; 6 Faces: four vertex indices each, counter-clockwise seen from outside the cube
FaceVerts:
        .byte 4, 5, 6, 7    ; front  (+Z)  red
        .byte 0, 3, 2, 1    ; back   (-Z)  green
        .byte 0, 4, 7, 3    ; left   (-X)  blue
        .byte 1, 2, 6, 5    ; right  (+X)  yellow
        .byte 0, 1, 5, 4    ; top    (-Y)  magenta
        .byte 3, 7, 6, 2    ; bottom (+Y)  cyan
; Palette 0, colours 0-6 ($0RGB): black, red, green, blue, yellow, magenta, cyan
PaletteData:
        .word $0000, $0F00, $00F0, $000F, $0FF0, $0F0F, $00FF
; 256-entry Signed 8.8 Fixed-Point Sine Table (sin(i * 2*pi / 256) * 256)
SinTable:
.word    0,    6,   13,   19,   25,   31,   38,   44
.word   50,   56,   62,   68,   74,   80,   86,   92
.word   98,  104,  109,  115,  121,  126,  132,  137
.word  142,  147,  152,  157,  162,  167,  172,  177
.word  181,  185,  190,  194,  198,  202,  206,  209
.word  213,  216,  220,  223,  226,  229,  231,  234
.word  237,  239,  241,  243,  245,  247,  248,  250
.word  251,  252,  253,  254,  255,  255,  256,  256
.word  256,  256,  256,  255,  255,  254,  253,  252
.word  251,  250,  248,  247,  245,  243,  241,  239
.word  237,  234,  231,  229,  226,  223,  220,  216
.word  213,  209,  206,  202,  198,  194,  190,  185
.word  181,  177,  172,  167,  162,  157,  152,  147
.word  142,  137,  132,  126,  121,  115,  109,  104
.word   98,   92,   86,   80,   74,   68,   62,   56
.word   50,   44,   38,   31,   25,   19,   13,    6
.word    0,   $FFFA,  $FFF3,  $FFED,  $FFE7,  $FFE1,  $FFDA,  $FFD4
.word  $FFCE,  $FFC8,  $FFC2,  $FFBC,  $FFB6,  $FFB0,  $FFAA,  $FFA4
.word  $FF9E, $FF98, $FF93, $FF8D, $FF87, $FF82, $FF7C, $FF77
.word $FF72, $FF6D, $FF68, $FF63, $FF5E, $FF59, $FF54, $FF4F
.word $FF4B, $FF47, $FF42, $FF3E, $FF3A, $FF36, $FF32, $FF2F
.word $FF2B, $FF28, $FF24, $FF21, $FF1E, $FF1B, $FF19, $FF16
.word $FF13, $FF11, $FF0F, $FF0D, $FF0B, $FF09, $FF08, $FF06
.word $FF05, $FF04, $FF03, $FF02, $FF01, $FF01, $FF00, $FF00
.word $FF00, $FF00, $FF00, $FF01, $FF01, $FF02, $FF03, $FF04
.word $FF05, $FF06, $FF08, $FF09, $FF0B, $FF0D, $FF0F, $FF11
.word $FF13, $FF16, $FF19, $FF1B, $FF1E, $FF21, $FF24, $FF28
.word $FF2B, $FF2F, $FF32, $FF36, $FF3A, $FF3E, $FF42, $FF47
.word $FF4B, $FF4F, $FF54, $FF59, $FF5E, $FF63, $FF68, $FF6D
.word $FF72, $FF77, $FF7C, $FF82, $FF87, $FF8D, $FF93, $FF98
.word  $FF9E,  $FFA4,  $FFAA,  $FFB0,  $FFB6,  $FFBC,  $FFC2,  $FFC8
.word  $FFCE,  $FFD4,  $FFDA,  $FFE1,  $FFE7,  $FFED,  $FFF3,   $FFFA
.bss
ProjX:  .res 16             ; Projected 2D X coordinates for 8 vertices
ProjY:  .res 16             ; Projected 2D Y coordinates for 8 vertices
SpanL:  .res 400            ; Leftmost x painted on each of the 200 scanlines
SpanR:  .res 400            ; Rightmost x painted on each scanline
