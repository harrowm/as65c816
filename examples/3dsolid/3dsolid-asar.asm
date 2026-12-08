; ============================================================================
; Apple IIgs 3D Solid Cube Demo (Asar / 65c816 with Macros)
; ============================================================================
; A rotating cube with six differently coloured solid faces. Faces that point
; away from the viewer are not drawn (back-face culling: the sign of the 2D
; cross product of two edges of the projected face tells which way it faces).
; Each visible face is filled with horizontal runs of pixels, one per scanline.
;
; Assembles to a ROM image whose file offsets are the addresses: the program
; is the bytes from $2000 (load address of a ProDOS BIN file):
;   asar 3dsolid-asar.asm solid.bin
; ============================================================================

norom
org $002000
optimize dp always
optimize address mirrors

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
; 3D Rotation Angles (0-255 represents 0-360 degrees)
ang_x       = $00   ; 1 byte
ang_y       = $01   ; 1 byte
ang_z       = $02   ; 1 byte

; Angular Velocities (signed 8-bit)
vel_x       = $03   ; 1 byte
vel_y       = $04   ; 1 byte
vel_z       = $05   ; 1 byte

; Frame counter & PRNG state
frame_cnt   = $06   ; 2 bytes
rng_seed    = $08   ; 2 bytes

; 3D Math Working Registers (16-bit)
cur_x       = $0A   ; 2 bytes
cur_y       = $0C   ; 2 bytes
cur_z       = $0E   ; 2 bytes
tmp_a       = $10   ; 2 bytes
tmp_b       = $12   ; 2 bytes
sin_val     = $14   ; 2 bytes
cos_val     = $16   ; 2 bytes

; Edge walker: one projected edge, and how far along it we are
line_x0     = $18   ; 2 bytes
line_y0     = $1A   ; 2 bytes
line_x1     = $1C   ; 2 bytes
line_y1     = $1E   ; 2 bytes
dx          = $20   ; 2 bytes
dy          = $22   ; 2 bytes
sx          = $24   ; 2 bytes
err         = $26   ; 2 bytes
last_row    = $28   ; 2 bytes

; Face drawing
draw_col    = $2A  ; Colour index of the face (1-6)
col_byte    = $2C  ; The colour in both nibbles of a byte (two pixels)
face_i      = $2E  ; Offset of the current face in FaceVerts (4 per face)
edge_n      = $30  ; Which of the face's four edges
ymin        = $32  ; Topmost and bottommost scanlines of the face
ymax        = $34   ; 2 bytes
row         = $36  ; Scanline being filled
va_x        = $38  ; First three projected corners of the face...
va_y        = $3A   ; 2 bytes
vb_x        = $3C   ; 2 bytes
vb_y        = $3E   ; 2 bytes
vc_x        = $40   ; 2 bytes
vc_y        = $42   ; 2 bytes
e1x         = $44  ; ...and the two edges between them
e1y         = $46   ; 2 bytes
e2x         = $48   ; 2 bytes
e2y         = $4A   ; 2 bytes
mul_a       = $4C  ; MulS working registers
mul_b       = $4E   ; 2 bytes
prod_a      = $50   ; 2 bytes
mask_l      = $52  ; Which nibbles of the first and last byte of a run are painted
mask_r      = $54   ; 2 bytes
pmask       = $56   ; 2 bytes
old         = $58   ; 2 bytes

; ----------------------------------------------------------------------------
; Macro: FetchPoint
; Y = offset into FaceVerts of a corner; fetch its projected position.
; ----------------------------------------------------------------------------


; ============================================================================
; Asar Macros for 65c816 3D Math & Screen Coordinates
; ============================================================================

; Rotate2D: Performs a 2D rotation step on two axes (u, v) using sin/cos
;   u' = u*cos - v*sin
;   v' = u*sin + v*cos
macro Rotate2D(u, v)
        lda <u>
        ldx cos_val
        jsr Mul16
        sta tmp_a
        lda <v>
        ldx sin_val
        jsr Mul16
        sta tmp_b
        lda tmp_a
        sec
        sbc tmp_b
        sta tmp_a           ; tmp_a = u'

        lda <u>
        ldx sin_val
        jsr Mul16
        sta tmp_b
        lda <v>
        ldx cos_val
        jsr Mul16
        clc
        adc tmp_b
        sta <v>              ; v' = u*sin + v*cos
        lda tmp_a
        sta <u>              ; u' = u*cos - v*sin
endmacro

; ProjectAxis: Weak perspective projection for a single screen axis
;   screen_out = center + coord + (coord * cur_z) / 512
macro ProjectAxis(coord, center, dest)
        lda cur_z
        asl a
        tax
        lda <coord>
        jsr Mul16
        cmp #$8000
        ror a
        cmp #$8000
        ror a
        clc
        adc <coord>
        clc
        adc.w #<center>
        sta <dest>,y
endmacro

; Abs16: Replaces a signed 16-bit value in RAM with its absolute value
macro Abs16(addr)
        lda <addr>
        bpl ?skip
        eor #$FFFF
        inc a
        sta <addr>
?skip:
endmacro

; Neg16: Two's complement negation of a 16-bit value in Accumulator
macro Neg16()
        eor #$FFFF
        inc a
endmacro

; FetchPoint: Y = offset into FaceVerts of a corner; fetch its projected position
macro FetchPoint(px, py)
        lda FaceVerts,y
        and #$00FF
        asl a
        tax
        lda ProjX,x
        sta <px>
        lda ProjY,x
        sta <py>
endmacro

; ----------------------------------------------------------------------------
; Program Code (Loaded at $002000)
; ----------------------------------------------------------------------------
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
.WaitVBL1:
        lda RDVBLBAR
        bmi .WaitVBL1       ; Wait until VBL ends if currently in VBL
.WaitVBL2:
        lda RDVBLBAR
        bpl .WaitVBL2       ; Wait until next VBL starts

        ; 3. Wipe the screen and paint the visible faces
        jsr ClearScreen
        jsr DrawFaces

        ; 4. Check for keypress to exit cleanly back to ProDOS
        sep #$20
        lda KBD
        bmi .Exit

        ; 5. Update angles & occasionally randomize rotation speeds
        jsr UpdateRotation
        bra MainLoop

.Exit:
        sta KBDSTRB
        jsr CleanupSHR      ; Restore classic text mode & exit
        sec
        xce                 ; Back to 6502 emulation mode
        jsr $BF00             ; ProDOS 8: QUIT, back to the program that started this one
        db $65
        dw QuitParms
QuitParms:
        db 4, 0, 0, 0, 0, 0, 0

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
        ldx #$0000
        lda #$0000
.ClearSCB:
        sta SHR_SCB,x
        inx
        inx
        cpx.w #200
        bcc .ClearSCB

        ; Set Palette 0 colors 0-6 (Format: $0RGB, 4 bits per channel)
        ldx #$0000
.Palette:
        lda PaletteData,x
        sta SHR_PAL,x
        inx
        inx
        cpx.w #14
        bcc .Palette
        jmp ClearScreen

; ============================================================================
; ClearScreen: Fill the 32,000-byte pixel buffer ($E12000 - $E19CFF) with colour 0
; ============================================================================
ClearScreen:
        rep #$30
        ldx #$0000
        lda #$0000
.ClearVRAM:
        sta SHR_BASE,x
        inx
        inx
        cpx.w #32000
        bcc .ClearVRAM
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
        ldx.w #398            ; Last of 200 words
        lda #$FFFF
.Empty:
        sta SpanL,x
        stz SpanR,x
        dex
        dex
        bpl .Empty
        rts

; ============================================================================
; UpdateRotation: Advance angles and randomize velocities every 128 frames
; ============================================================================
UpdateRotation:
        sep #$20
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
        inc frame_cnt
        lda frame_cnt
        and #$007F          ; Every 128 frames (~2.1 seconds)
        bne .Done

        ; Pick new random angular velocities between -4 and +3
        jsr NextRand
        sep #$20
        and #$07
        sec
        sbc #$04
        sta vel_x

        jsr NextRand
        sep #$20
        and #$07
        sec
        sbc #$04
        sta vel_y

        jsr NextRand
        sep #$20
        and #$07
        sec
        sbc #$04
        sta vel_z
        rep #$20            ; 16-bit A on this path too, as on the branch to .Done

.Done:
        rts

; 16-bit Galois LFSR Pseudo-Random Number Generator
NextRand:
        rep #$20
        lda rng_seed
        lsr a
        bcc .NoXor
        eor #$B400
.NoXor:
        sta rng_seed
        rts

; ============================================================================
; ProjectVertices: Rotate all 8 cube vertices around X, Y, Z and project to 2D
; ============================================================================
ProjectVertices:
        rep #$30
        ldy #$0000          ; Vertex index * 2 (0, 2, 4 ... 14)

.VertexLoop:
        ; Load initial vertex (X, Y, Z)
        lda CubeX,y
        sta cur_x
        lda CubeY,y
        sta cur_y
        lda CubeZ,y
        sta cur_z

        ; Rotate around X (rotates Y and Z)
        lda ang_x
        and #$00FF
        jsr GetSinCos
        %Rotate2D(cur_y, cur_z)

        ; Rotate around Y (rotates Z and X)
        lda ang_y
        and #$00FF
        jsr GetSinCos
        %Rotate2D(cur_z, cur_x)

        ; Rotate around Z (rotates X and Y)
        lda ang_z
        and #$00FF
        jsr GetSinCos
        %Rotate2D(cur_x, cur_y)

        ; Project to 320x200 screen center (160, 100)
        %ProjectAxis(cur_x, 160, ProjX)
        %ProjectAxis(cur_y, 100, ProjY)

        iny
        iny
        cpy.w #16
        bcs .DoneProj
        jmp .VertexLoop
.DoneProj:
        rts

; GetSinCos: Input A = angle (0..255), Output sin_val & cos_val (signed 16-bit)
GetSinCos:
        phy
        asl a
        tax
        lda SinTable,x
        sta sin_val

        txa
        clc
        adc.w #128            ; +64 entries (90 degrees) for cosine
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
        sta mul_a
        stx mul_b

        eor mul_b
        php                 ; Save N flag (sign of product)

        %Abs16(mul_a)
        %Abs16(mul_b)

        lda #$0000
        ldy.w #9            ; The multiplier has at most 9 bits (|X| <= 256)
.MulLoop:
        lsr mul_b           ; Next multiplier bit into Carry
        bcc .NoAdd
        clc
        adc mul_a
.NoAdd:
        asl mul_a
        dey
        bne .MulLoop

        xba                 ; The product is below 65536: divide it by 256 by
        and #$00FF          ; keeping only its high byte

        plp
        bpl .DoneMul
        %Neg16()
.DoneMul:
        ply
        rts

; ============================================================================
; DrawFaces: Paint every face that points towards the viewer
; ============================================================================
DrawFaces:
        rep #$30
        ldy #$0000          ; Offset of the face in FaceVerts (0, 4, 8 ... 20)
.Face:
        sty face_i

        ; Back-face culling. Take the first three corners A, B, C of the face
        ; (listed counter-clockwise as seen from outside the cube), and the
        ; edges e1 = B - A and e2 = C - B. Seen from the front the turn from
        ; e1 to e2 is clockwise on the screen (the Y axis points down), so
        ; the cross product e1.x*e2.y - e1.y*e2.x is positive. A face turned
        ; away has a negative one, and a face seen edge-on has zero.
        %FetchPoint(va_x, va_y)
        iny
        %FetchPoint(vb_x, vb_y)
        iny
        %FetchPoint(vc_x, vc_y)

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
        beq .Hidden
        bmi .Hidden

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
.Edge:
        lda face_i
        clc
        adc edge_n
        tay
        %FetchPoint(line_x0, line_y0)     ; Start of the edge
        lda edge_n
        inc a
        and #$0003          ; The edge from the fourth corner goes back to the first
        clc
        adc face_i
        tay
        %FetchPoint(line_x1, line_y1)     ; End of the edge
        jsr AddEdge
        inc edge_n
        lda edge_n
        cmp.w #4
        bcc .Edge

        jsr FillSpans
.Hidden:
        lda face_i
        clc
        adc.w #4
        tay
        cpy.w #24
        bcs .AllDone
        jmp .Face           ; (too far for a branch)
.AllDone:
        rts

; ============================================================================
; MulS: A = A * X (signed 16-bit; the low 16 bits of a product are the same
; whether the operands are signed or not). Preserves Y.
; ============================================================================
MulS:
        sta mul_a
        stx mul_b
        lda #$0000
        ldx.w #16
.Bit:
        lsr mul_b           ; Next bit of the multiplier into Carry
        bcc .NoAdd
        clc
        adc mul_a
.NoAdd:
        asl mul_a
        dex
        bne .Bit
        rts

; ============================================================================
; AddEdge: Walk the edge (line_x0, line_y0) - (line_x1, line_y1) one scanline at
; a time (Bresenham), widening SpanL / SpanR of each scanline it crosses.
; Also widens ymin / ymax.
; ============================================================================
AddEdge:
        lda line_y1
        cmp line_y0
        bcs .Ordered
        ldx line_x0         ; Swap the ends so that the edge runs downwards
        lda line_x1
        sta line_x0
        stx line_x1
        ldx line_y0
        lda line_y1
        sta line_y0
        stx line_y1
.Ordered:
        lda line_y0
        cmp ymin
        bcs .TopKnown
        sta ymin
.TopKnown:
        lda line_y1
        cmp ymax
        bcc .BottomKnown
        sta ymax
.BottomKnown:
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
        bpl .Rightwards
        eor #$FFFF
        inc a
        sta dx
        lda #$FFFF
        bra .StoreSx
.Rightwards:
        sta dx
        lda #$0001
.StoreSx:
        sta sx
        stz err
        lda line_y0
        asl a
        tay                 ; Y = word offset of the current scanline
.Scanline:
        jsr RecordX
        cpy last_row
        beq .LastRow
        lda err
        clc
        adc dx
.Shift:
        cmp dy              ; Moved across a whole pixel of x yet?
        bcc .Shifted
        sbc dy
        sta err
        lda line_x0
        clc
        adc sx
        sta line_x0
        jsr RecordX         ; A run of pixels on one scanline all count
        lda err
        bra .Shift
.Shifted:
        sta err
        iny
        iny
        bra .Scanline
.LastRow:
        lda line_x1         ; Always finish exactly on the end point
        sta line_x0
        ; (falls into RecordX)

; RecordX: Widen the span of the scanline at word offset Y to include line_x0
RecordX:
        lda line_x0
        cmp SpanL,y
        bcs .LeftKnown
        sta SpanL,y
.LeftKnown:
        cmp SpanR,y
        bcc .RightKnown
        sta SpanR,y
.RightKnown:
        rts

; ============================================================================
; FillSpans: Paint scanlines ymin..ymax from the span tables, emptying the
; tables again as it goes
; ============================================================================
FillSpans:
        lda ymin
        sta row
.Row:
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
        bcc .NextRow        ; Nothing on this scanline
        jsr PaintSpan
.NextRow:
        inc row
        lda row
        cmp ymax
        bcc .Row
        beq .Row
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
        bcc .LeftMask
        lda #$000F
.LeftMask:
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
        bcs .RightMask
        lda #$00F0
.RightMask:
        sta mask_r

        ldx tmp_b
        sep #$20
        cpx tmp_a
        bne .Several
        lda mask_l          ; The whole run is inside one byte
        and mask_r
        sta pmask
        jsr PaintByte
        bra .Done
.Several:
        lda mask_l
        sta pmask
        jsr PaintByte       ; First byte
        inx
        lda col_byte
.Middle:
        cpx tmp_a
        beq .LastByte
        sta.l SHR_BASE,x    ; Long addressing into Bank $E1
        inx
        bra .Middle
.LastByte:
        lda mask_r
        sta pmask
        jsr PaintByte
.Done:
        rep #$20
        rts

; PaintByte: In the byte at SHR_BASE + X, the nibbles selected by pmask become col_byte's
PaintByte:
        lda.l SHR_BASE,x
        sta old
        eor col_byte
        and pmask
        eor old
        sta.l SHR_BASE,x
        rts

; ============================================================================
; Data Tables (Cube Geometry, Faces, Palette, 256-entry Sine Table)
; ============================================================================
; 8 Vertices of a cube centered at (0,0,0) with half-width = 45
CubeX:  dw -45,  45,  45, -45, -45,  45,  45, -45
CubeY:  dw -45, -45,  45,  45, -45, -45,  45,  45
CubeZ:  dw -45, -45, -45, -45,  45,  45,  45,  45

; 6 Faces: four vertex indices each, counter-clockwise seen from outside the cube
FaceVerts:
        db 4, 5, 6, 7       ; front  (+Z)  red
        db 0, 3, 2, 1       ; back   (-Z)  green
        db 0, 4, 7, 3       ; left   (-X)  blue
        db 1, 2, 6, 5       ; right  (+X)  yellow
        db 0, 1, 5, 4       ; top    (-Y)  magenta
        db 3, 7, 6, 2       ; bottom (+Y)  cyan

; Palette 0, colours 0-6 ($0RGB): black, red, green, blue, yellow, magenta, cyan
PaletteData:
        dw $0000, $0F00, $00F0, $000F, $0FF0, $0F0F, $00FF

; 256-entry Signed 8.8 Fixed-Point Sine Table (sin(i * 2*pi / 256) * 256)
SinTable:
        dw    0,    6,   13,   19,   25,   31,   38,   44
        dw   50,   56,   62,   68,   74,   80,   86,   92
        dw   98,  104,  109,  115,  121,  126,  132,  137
        dw  142,  147,  152,  157,  162,  167,  172,  177
        dw  181,  185,  190,  194,  198,  202,  206,  209
        dw  213,  216,  220,  223,  226,  229,  231,  234
        dw  237,  239,  241,  243,  245,  247,  248,  250
        dw  251,  252,  253,  254,  255,  255,  256,  256
        dw  256,  256,  256,  255,  255,  254,  253,  252
        dw  251,  250,  248,  247,  245,  243,  241,  239
        dw  237,  234,  231,  229,  226,  223,  220,  216
        dw  213,  209,  206,  202,  198,  194,  190,  185
        dw  181,  177,  172,  167,  162,  157,  152,  147
        dw  142,  137,  132,  126,  121,  115,  109,  104
        dw   98,   92,   86,   80,   74,   68,   62,   56
        dw   50,   44,   38,   31,   25,   19,   13,    6
        dw    0,   -6,  -13,  -19,  -25,  -31,  -38,  -44
        dw  -50,  -56,  -62,  -68,  -74,  -80,  -86,  -92
        dw  -98, -104, -109, -115, -121, -126, -132, -137
        dw -142, -147, -152, -157, -162, -167, -172, -177
        dw -181, -185, -190, -194, -198, -202, -206, -209
        dw -213, -216, -220, -223, -226, -229, -231, -234
        dw -237, -239, -241, -243, -245, -247, -248, -250
        dw -251, -252, -253, -254, -255, -255, -256, -256
        dw -256, -256, -256, -255, -255, -254, -253, -252
        dw -251, -250, -248, -247, -245, -243, -241, -239
        dw -237, -234, -231, -229, -226, -223, -220, -216
        dw -213, -209, -206, -202, -198, -194, -190, -185
        dw -181, -177, -172, -167, -162, -157, -152, -147
        dw -142, -137, -132, -126, -121, -115, -109, -104
        dw  -98,  -92,  -86,  -80,  -74,  -68,  -62,  -56
        dw  -50,  -44,  -38,  -31,  -25,  -19,  -13,   -6

; Uninitialized BSS buffers placed right after the binary in RAM
ProjX:  skip 16             ; Projected 2D X coordinates for 8 vertices
ProjY:  skip 16             ; Projected 2D Y coordinates for 8 vertices
SpanL:  skip 400            ; Leftmost x painted on each of the 200 scanlines
SpanR:  skip 400            ; Rightmost x painted on each scanline
