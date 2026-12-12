; ============================================================================
; Apple IIgs 3D Solid Cube Demo (asar)
; ============================================================================

; Conventional operator priority, as asar 1.90 has it.
asar 1.90
; A rotating cube with six differently coloured solid faces. Faces that point
; away from the viewer are not drawn (back-face culling: the sign of the 2D
; cross product of two edges of the projected face tells which way it faces).
; Each visible face is filled with horizontal runs of pixels, one per scanline.
;
; Assembles to a ROM image whose file offsets are the addresses: the program
; is the bytes from $2000 (load address of a ProDOS BIN file):
;   asar 3dsolid-asar.asm solid.bin
;
; What asar does here: a struct lays out the direct page; macros with <arguments>, ?labels
; and nested calls write the repeated work; functions and for loops build the cube, the
; palette and the whole sine table (from sin() itself) while assembling; a namespace keeps
; the maths routines together; assert and print check and report the result. The bytes are
; the same as the ca65 version's, which spells all of that out by hand.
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

CENTRE_X    = 160           ; The middle of the 320 x 200 screen
CENTRE_Y    = 100
HALF_SIZE   = 45            ; Half the width of the cube

; ----------------------------------------------------------------------------
; Zero Page / Direct Page Variables ($00 - $59): a struct, so DP.name is the address
; ----------------------------------------------------------------------------
struct DP $00

; 3D Rotation Angles (0-255 represents 0-360 degrees)
.ang_x:      skip 1
.ang_y:      skip 1
.ang_z:      skip 1

; Angular Velocities (signed 8-bit)
.vel_x:      skip 1
.vel_y:      skip 1
.vel_z:      skip 1

; Frame counter & PRNG state
.frame_cnt:  skip 2
.rng_seed:   skip 2

; 3D Math Working Registers (16-bit)
.cur_x:      skip 2
.cur_y:      skip 2
.cur_z:      skip 2
.tmp_a:      skip 2
.tmp_b:      skip 2
.sin_val:    skip 2
.cos_val:    skip 2

; Edge walker: one projected edge, and how far along it we are
.line_x0:    skip 2
.line_y0:    skip 2
.line_x1:    skip 2
.line_y1:    skip 2
.dx:         skip 2
.dy:         skip 2
.sx:         skip 2
.err:        skip 2
.last_row:   skip 2

; Face drawing
.draw_col:   skip 2 ; Colour index of the face (1-6)
.col_byte:   skip 2 ; The colour in both nibbles of a byte (two pixels)
.face_i:     skip 2 ; Offset of the current face in FaceVerts (4 per face)
.edge_n:     skip 2 ; Which of the face's four edges
.ymin:       skip 2 ; Topmost and bottommost scanlines of the face
.ymax:       skip 2
.row:        skip 2 ; Scanline being filled
.va_x:       skip 2 ; First three projected corners of the face...
.va_y:       skip 2
.vb_x:       skip 2
.vb_y:       skip 2
.vc_x:       skip 2
.vc_y:       skip 2
.e1x:        skip 2 ; ...and the two edges between them
.e1y:        skip 2
.e2x:        skip 2
.e2y:        skip 2
.mul_a:      skip 2 ; MulS working registers
.mul_b:      skip 2
.prod_a:     skip 2
.mask_l:     skip 2 ; Which nibbles of the first and last byte of a run are painted
.mask_r:     skip 2
.pmask:      skip 2
.old:        skip 2

; ----------------------------------------------------------------------------
; Macro: FetchPoint
; Y = offset into FaceVerts of a corner; fetch its projected position.
; ----------------------------------------------------------------------------
endstruct

; Macro: FetchPoint
; Y = offset into FaceVerts of a corner; fetch its projected position.
; ----------------------------------------------------------------------------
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
; Macros (all 16-bit unless it says otherwise)
; ----------------------------------------------------------------------------
macro neg() ; A = -A
        eor #$FFFF
        inc a
endmacro

macro asl_n(count) ; shift A left `count` times
        rep <count> : asl a
endmacro

macro asr() ; shift A right, keeping the sign
        cmp #$8000
        ror a
endmacro

macro abs16(var) ; var = |var|
        lda <var>
        bpl ?positive
        %neg()
        sta <var>
?positive:
endmacro

macro mul16(value, trig) ; A = value * trig / 256 (trig is 8.8 fixed point)
        lda <value>
        ldx <trig>
        jsr Math_Mul16
endmacro

macro product(lhs, rhs) ; A = lhs * rhs (low 16 bits)
        lda <lhs>
        ldx <rhs>
        jsr Math_MulS
endmacro

macro minus(lhs, rhs) ; A = lhs - rhs
        lda <lhs>
        sec
        sbc <rhs>
endmacro

macro diff(dest, lhs, rhs) ; dest = lhs - rhs
        %minus(<lhs>, <rhs>)
        sta <dest>
endmacro

macro swap_words(first, second) ; exchange two words of memory
        ldx <first>
        lda <second>
        sta <first>
        stx <second>
endmacro

macro clear_words(dest, bytes) ; fill `bytes` bytes at dest (in bank $E1) with 0
        ldx #$0000
        lda #$0000
?loop:  sta <dest>,x
        inx
        inx
        cpx.w #<bytes>
        bcc ?loop
endmacro

; Turn (u, v) by `angle`:  u' = u cos - v sin,  v' = u sin + v cos
macro rotate(angle, u, v)
        lda <angle>
        and #$00FF
        jsr Math_GetSinCos ; sin_val and cos_val (8.8 fixed point)
        %mul16(<u>, DP.cos_val)
        sta DP.tmp_a
        %mul16(<v>, DP.sin_val)
        sta DP.tmp_b
        %diff(DP.tmp_a, DP.tmp_a, DP.tmp_b) ; tmp_a = the new u
        %mul16(<u>, DP.sin_val)
        sta DP.tmp_b
        %mul16(<v>, DP.cos_val)
        clc
        adc DP.tmp_b
        sta <v> ; v = the new v
        lda DP.tmp_a
        sta <u>
endmacro

; Weak perspective: dest[Y] = centre + coord + (coord * cur_z) / 512
macro project(coord, centre, dest)
        lda DP.cur_z
        asl a ; Scale Z to 8.8 fraction for perspective factor
        tax
        lda <coord>
        jsr Math_Mul16 ; A = (coord * cur_z * 2) >> 8 = (coord * cur_z) / 128
        %asr() ; Divide by 4 for subtle depth foreshortening
        %asr()
        clc
        adc <coord>
        clc
        adc.w #<centre>
        sta <dest>,y
endmacro

; Add an angular velocity to an angle (8-bit)
macro advance(angle, vel)
        lda <angle>
        clc
        adc <vel>
        sta <angle>
endmacro

; A new random angular velocity between -4 and +3 (8-bit)
macro new_velocity(vel)
        jsr NextRand
        sep #$20
        and #$07
        sec
        sbc #$04
        sta <vel>
endmacro

; ----------------------------------------------------------------------------
; Program Code (Loaded at $002000)
; ----------------------------------------------------------------------------

; ----------------------------------------------------------------------------
; Program Code (Loaded at $002000)
; ----------------------------------------------------------------------------

Start:
        clc
        xce ; Switch from 6502 emulation to native 65c816 mode
        rep #$30 ; 16-bit A, X, Y

; Set up clean stack and Direct Page
        lda #$01FF
        tcs
        lda #$0000
        tcd

; Initialize variables
        stz DP.ang_x
        stz DP.ang_y
        stz DP.frame_cnt
        lda #$ACE1 ; Non-zero seed for LFSR PRNG
        sta DP.rng_seed

        sep #$20 ; 8-bit A
        lda #2
        sta DP.vel_x
        lda #3
        sta DP.vel_y
        lda #1
        sta DP.vel_z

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
        bmi .WaitVBL1 ; Wait until VBL ends if currently in VBL
.WaitVBL2:
        lda RDVBLBAR
        bpl .WaitVBL2 ; Wait until next VBL starts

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
        jsr CleanupSHR ; Restore classic text mode & exit
        sec
        xce ; Back to 6502 emulation mode
        jsr $BF00 ; ProDOS 8: QUIT, back to the program that started this one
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
        %clear_words(SHR_SCB, 200)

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
        %clear_words(SHR_BASE, 32000)
        rts

; ============================================================================
; CleanupSHR: Turn off SHR and return to Text Mode
; ============================================================================
CleanupSHR:
        sep #$20
        lda #$01 ; Standard Apple II video mode
        sta NEWVIDEO
        rts

; ============================================================================
; InitSpans: Every scanline starts empty: left end beyond the right edge of
; the screen, right end at 0 (SpanL > SpanR means "nothing here")
; ============================================================================
InitSpans:
        rep #$30
        ldx #398 ; Last of 200 words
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
        %advance(DP.ang_x, DP.vel_x)
        %advance(DP.ang_y, DP.vel_y)
        %advance(DP.ang_z, DP.vel_z)

        rep #$20
        inc DP.frame_cnt
        lda DP.frame_cnt
        and #$007F ; Every 128 frames (~2.1 seconds)
        bne .Done

; Pick new random angular velocities between -4 and +3
        %new_velocity(DP.vel_x)
        %new_velocity(DP.vel_y)
        %new_velocity(DP.vel_z)
        rep #$20 ; 16-bit A on this path too, as on the branch to @Done

.Done:
        rts

; 16-bit Galois LFSR Pseudo-Random Number Generator
NextRand:
        rep #$20
        lda DP.rng_seed
        lsr a
        bcc .NoXor
        eor #$B400
.NoXor:
        sta DP.rng_seed
        rts

; ============================================================================
; ProjectVertices: Rotate all 8 cube vertices around X, Y, Z and project to 2D
; ============================================================================
ProjectVertices:
        rep #$30
        ldy #$0000 ; Vertex index * 2 (0, 2, 4 ... 14)

.VertexLoop:
; Load initial vertex (X, Y, Z)
        lda CubeX,y
        sta DP.cur_x
        lda CubeY,y
        sta DP.cur_y
        lda CubeZ,y
        sta DP.cur_z

; --- Rotate around X-axis (y and z) ---
        %rotate(DP.ang_x, DP.cur_y, DP.cur_z)

; --- Rotate around Y-axis (z and x) ---
        %rotate(DP.ang_y, DP.cur_z, DP.cur_x)

; --- Rotate around Z-axis (x and y) ---
        %rotate(DP.ang_z, DP.cur_x, DP.cur_y)

; --- Weak Perspective Projection ---
; ScreenX = 160 + cur_x + (cur_x * cur_z) / 512
; ScreenY = 100 + cur_y + (cur_y * cur_z) / 512
        %project(DP.cur_x, CENTRE_X, ProjX)
        %project(DP.cur_y, CENTRE_Y, ProjY)
        iny
        iny
        cpy.w #16
        bcs .DoneProj
        jmp .VertexLoop
.DoneProj:
        rts
namespace Math

; GetSinCos: Input A = angle (0..255), Output sin_val & cos_val (signed 16-bit)
GetSinCos:
        phy
        asl a ; Word index
        tax
        lda SinTable,x
        sta DP.sin_val
        txa
        clc
        adc.w #128 ; +64 entries (90 degrees) for cosine
        and #$01FE
        tax
        lda SinTable,x
        sta DP.cos_val
        ply
        rts
namespace off
namespace Math

; Mul16: Signed 16-bit * 8.8 Fixed-Point Multiply -> (A * X) >> 8
; Preserves Y and every variable but mul_a / mul_b. Input: A = coord, X = trig (8.8
; fixed, |X| <= 256). Output: A = result
Mul16:
        phy
        sta DP.mul_a ; Save multiplicand
        stx DP.mul_b ; Save multiplier
; Determine sign of result
        eor DP.mul_b
        php ; Save N flag (sign of product)
        %abs16(DP.mul_a)
        %abs16(DP.mul_b)
        lda #$0000 ; Accumulator
        ldy.w #9 ; The multiplier has at most 9 bits (|X| <= 256)
.MulLoop:
        lsr DP.mul_b ; Next multiplier bit into Carry
        bcc .NoAdd
        clc
        adc DP.mul_a
.NoAdd:
        asl DP.mul_a
        dey
        bne .MulLoop
        xba ; The product is below 65536: divide it by 256 by
        and #$00FF ; keeping only its high byte
; Restore sign
        plp
        bpl .DoneMul
        %neg()
.DoneMul:
        ply
        rts
namespace off


; ============================================================================
; DrawFaces: Paint every face that points towards the viewer
; ============================================================================
DrawFaces:
        rep #$30
        ldy #$0000 ; Offset of the face in FaceVerts (0, 4, 8 ... 20)
.Face:
        sty DP.face_i

; Back-face culling. Take the first three corners A, B, C of the face
; (listed counter-clockwise as seen from outside the cube), and the
; edges e1 = B - A and e2 = C - B. Seen from the front the turn from
; e1 to e2 is clockwise on the screen (the Y axis points down), so
; the cross product e1.x*e2.y - e1.y*e2.x is positive. A face turned
; away has a negative one, and a face seen edge-on has zero.
        %FetchPoint(DP.va_x, DP.va_y)
        iny
        %FetchPoint(DP.vb_x, DP.vb_y)
        iny
        %FetchPoint(DP.vc_x, DP.vc_y)

        %diff(DP.e1x, DP.vb_x, DP.va_x)
        %diff(DP.e1y, DP.vb_y, DP.va_y)
        %diff(DP.e2x, DP.vc_x, DP.vb_x)
        %diff(DP.e2y, DP.vc_y, DP.vb_y)

        %product(DP.e1x, DP.e2y)
        sta DP.prod_a
        %product(DP.e1y, DP.e2x)
        sta DP.tmp_a
        %minus(DP.prod_a, DP.tmp_a) ; A = cross product (small enough not to overflow)
        beq .Hidden
        bmi .Hidden

; Face number + 1 is its colour (1-6); col_byte holds it in both nibbles
        lda DP.face_i
        lsr a
        lsr a
        inc a
        sta DP.draw_col
        %asl_n(4)
        ora DP.draw_col
        sta DP.col_byte

; Walk the four edges, noting for each scanline how far left and right
; the face reaches
        lda #$7FFF
        sta DP.ymin
        stz DP.ymax
        stz DP.edge_n
.Edge:
        lda DP.face_i
        clc
        adc DP.edge_n
        tay
        %FetchPoint(DP.line_x0, DP.line_y0) ; Start of the edge
        lda DP.edge_n
        inc a
        and #$0003 ; The edge from the fourth corner goes back to the first
        clc
        adc DP.face_i
        tay
        %FetchPoint(DP.line_x1, DP.line_y1) ; End of the edge
        jsr AddEdge
        inc DP.edge_n
        lda DP.edge_n
        cmp.w #4
        bcc .Edge

        jsr FillSpans
.Hidden:
        lda DP.face_i
        clc
        adc.w #4
        tay
        cpy.w #24
        bcs .AllDone
        jmp .Face ; (too far for a branch)
.AllDone:
        rts
namespace Math

; ============================================================================
; MulS: A = A * X (signed 16-bit; the low 16 bits of a product are the same
; whether the operands are signed or not). Preserves Y.
; ============================================================================
MulS:
        sta DP.mul_a
        stx DP.mul_b
        lda #$0000
        ldx.w #16
.Bit:
        lsr DP.mul_b ; Next bit of the multiplier into Carry
        bcc .NoAdd
        clc
        adc DP.mul_a
.NoAdd:
        asl DP.mul_a
        dex
        bne .Bit
        rts
namespace off

; ============================================================================
; AddEdge: Walk the edge (line_x0, line_y0) - (line_x1, line_y1) one scanline at
; a time (Bresenham), widening SpanL / SpanR of each scanline it crosses.
; Also widens ymin / ymax.
; ============================================================================
AddEdge:
        lda DP.line_y1
        cmp DP.line_y0
        bcs .Ordered
        %swap_words(DP.line_x0, DP.line_x1) ; Swap the ends so that the edge runs downwards
        %swap_words(DP.line_y0, DP.line_y1)
.Ordered:
        lda DP.line_y0
        cmp DP.ymin
        bcs .TopKnown
        sta DP.ymin
.TopKnown:
        lda DP.line_y1
        cmp DP.ymax
        bcc .BottomKnown
        sta DP.ymax
.BottomKnown:
        sec
        sbc DP.line_y0
        sta DP.dy ; Scanlines to cross
        lda DP.line_y1
        asl a
        sta DP.last_row ; Word offset of the last scanline

; dx = abs(x1 - x0), sx = direction in which x moves
        lda DP.line_x1
        sec
        sbc DP.line_x0
        bpl .Rightwards
        eor #$FFFF
        inc a
        sta DP.dx
        lda #$FFFF
        bra .StoreSx
.Rightwards:
        sta DP.dx
        lda #$0001
.StoreSx:
        sta DP.sx
        stz DP.err
        lda DP.line_y0
        asl a
        tay ; Y = word offset of the current scanline
.Scanline:
        jsr RecordX
        cpy DP.last_row
        beq .LastRow
        lda DP.err
        clc
        adc DP.dx
.Shift:
        cmp DP.dy ; Moved across a whole pixel of x yet?
        bcc .Shifted
        sbc DP.dy
        sta DP.err
        lda DP.line_x0
        clc
        adc DP.sx
        sta DP.line_x0
        jsr RecordX ; A run of pixels on one scanline all count
        lda DP.err
        bra .Shift
.Shifted:
        sta DP.err
        iny
        iny
        bra .Scanline
.LastRow:
        lda DP.line_x1 ; Always finish exactly on the end point
        sta DP.line_x0
; (falls into RecordX)

; RecordX: Widen the span of the scanline at word offset Y to include line_x0
RecordX:
        lda DP.line_x0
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
        lda DP.ymin
        sta DP.row
.Row:
        asl a
        tay
        lda SpanL,y
        sta DP.line_x0
        lda SpanR,y
        sta DP.line_x1
        lda #$FFFF
        sta SpanL,y
        lda #$0000
        sta SpanR,y
        lda DP.line_x1
        cmp DP.line_x0
        bcc .NextRow ; Nothing on this scanline
        jsr PaintSpan
.NextRow:
        inc DP.row
        lda DP.row
        cmp DP.ymax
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
        lda DP.row
        %asl_n(5)
        sta DP.tmp_a
        %asl_n(2)
        clc
        adc DP.tmp_a
        sta DP.tmp_a

; tmp_b = offset of the first byte; mask_l = which of its nibbles to paint
        lda DP.line_x0
        lsr a ; Carry = 1 if the run starts on a right-hand pixel
        php
        clc
        adc DP.tmp_a
        sta DP.tmp_b
        plp
        lda #$00FF
        bcc .LeftMask
        lda #$000F
.LeftMask:
        sta DP.mask_l

; tmp_a = offset of the last byte; mask_r = which of its nibbles to paint
        lda DP.line_x1
        lsr a ; Carry = 1 if the run ends on a right-hand pixel
        php
        clc
        adc DP.tmp_a
        sta DP.tmp_a
        plp
        lda #$00FF
        bcs .RightMask
        lda #$00F0
.RightMask:
        sta DP.mask_r

        ldx DP.tmp_b
        sep #$20
        cpx DP.tmp_a
        bne .Several
        lda DP.mask_l ; The whole run is inside one byte
        and DP.mask_r
        sta DP.pmask
        jsr PaintByte
        bra .Done
.Several:
        lda DP.mask_l
        sta DP.pmask
        jsr PaintByte ; First byte
        inx
        lda DP.col_byte
.Middle:
        cpx DP.tmp_a
        beq .LastByte
        sta.l SHR_BASE,x ; Long addressing into Bank $E1
        inx
        bra .Middle
.LastByte:
        lda DP.mask_r
        sta DP.pmask
        jsr PaintByte
.Done:
        rep #$20
        rts

; PaintByte: In the byte at SHR_BASE + X, the nibbles selected by pmask become col_byte's
PaintByte:
        lda.l SHR_BASE,x
        sta DP.old
        eor DP.col_byte
        and DP.pmask
        eor DP.old
        sta.l SHR_BASE,x
        rts

; ============================================================================
; Data Tables (Cube Geometry, Faces, Palette, 256-entry Sine Table)
; ============================================================================




; ============================================================================
; Data Tables (Cube Geometry, Faces, Palette, 256-entry Sine Table)
; ============================================================================
; The 8 corners of a cube centred on (0,0,0), numbered by their bits: x is bit 0 (shifted by
; one: corners 1, 2, 5, 6 are right), y is bit 1 and z is bit 2. A function turns a bit into
; -HALF_SIZE or +HALF_SIZE.
function side(n) = HALF_SIZE*(2*((n)&1)-1)

CubeX:
for i = 0..8
        dw side((!i+1)>>1)
endfor
CubeY:
for i = 0..8
        dw side(!i>>1)
endfor
CubeZ:
for i = 0..8
        dw side(!i>>2)
endfor

; 6 Faces: four vertex indices each, counter-clockwise seen from outside the cube
FaceVerts:
        db 4, 5, 6, 7       ; front  (+Z)  red
        db 0, 3, 2, 1       ; back   (-Z)  green
        db 0, 4, 7, 3       ; left   (-X)  blue
        db 1, 2, 6, 5       ; right  (+X)  yellow
        db 0, 1, 5, 4       ; top    (-Y)  magenta
        db 3, 7, 6, 2       ; bottom (+Y)  cyan

; Palette 0, colours 0-6 ($0RGB): black, red, green, blue, yellow, magenta, cyan
function rgb(r, g, b) = ((r)<<8)|((g)<<4)|(b)
PaletteData:
        dw rgb(0, 0, 0), rgb(15, 0, 0), rgb(0, 15, 0), rgb(0, 0, 15)
        dw rgb(15, 15, 0), rgb(15, 0, 15), rgb(0, 15, 15)

; 256-entry Signed 8.8 Fixed-Point Sine Table: sin(i * 2*pi / 256) * 256, rounded. asar works
; this out itself, in floating point, so there is no table to type or to get wrong.
!pi = 3.14159265358979
SinTable:
for i = 0..256
        dw round(sin(!i*2*!pi/256)*256, 0)
endfor

; The program and its tables must stay clear of the buffers that follow.
assert pc() < $2800, "the program has grown into the buffers"
print "3dsolid: program and tables end at $", hex(pc()), ", ", dec(pc()-$2000), " bytes"

; Uninitialised buffers (not part of the file: it ends before them)
ProjX:  skip 16             ; Projected 2D X coordinates for 8 vertices
ProjY:  skip 16             ; Projected 2D Y coordinates for 8 vertices
SpanL:  skip 400            ; Leftmost x painted on each of the 200 scanlines
SpanR:  skip 400            ; Rightmost x painted on each scanline
