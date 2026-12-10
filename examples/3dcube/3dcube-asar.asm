; ============================================================================
; Apple IIgs 3D Wireframe Cube Demo (asar)
; ============================================================================

; Conventional operator priority, as asar 1.90 has it.
asar 1.90
; Assembles to a ROM image whose file offsets are the addresses: the program
; is the bytes from $2000 (load address of a ProDOS BIN file):
;   asar 3dcube-asar.asm cube.bin
;
; What asar does here: a struct lays out the direct page (DP.name is the address); macros
; with <arguments> and ?labels write the work that repeats (a rotation about an axis is one
; line, and so is the perspective, the wait for the screen and the change of a speed); functions and
; for loops build the cube's corners, its edges and the whole sine table (from sin()
; itself) while assembling; the maths live in a namespace; assert and print check and report.
; The bytes are the same as the ca65 version's, which spells all of that out by hand.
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
; Direct Page Variables: a struct, so DP.name is the address ($00 - $7F)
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

; Bresenham Line Drawing Variables
.line_x0:    skip 2
.line_y0:    skip 2
.line_x1:    skip 2
.line_y1:    skip 2
.dx:         skip 2
.dy:         skip 2
.sx:         skip 2
.sy:         skip 2
.err:        skip 2
.e2:         skip 2
.draw_col:   skip 1 ; Color index (0-15)
endstruct

; ----------------------------------------------------------------------------
; Macros (all 16-bit unless it says otherwise)
; ----------------------------------------------------------------------------
macro asl_n(count) ; shift A left `count` times
        rep <count> : asl a
endmacro

macro asr() ; shift A right, keeping the sign
        cmp #$8000
        ror a
endmacro

macro mul16(value, trig) ; A = value * trig / 256 (trig is 8.8 fixed point)
        lda <value>
        ldx <trig>
        jsr Math_Mul16
endmacro

macro minus(lhs, rhs) ; A = lhs - rhs
        lda <lhs>
        sec
        sbc <rhs>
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
        %minus(DP.tmp_a, DP.tmp_b)
        sta DP.tmp_a ; tmp_a = the new u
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

; Wait for Vertical Blank (prevents flicker & caps at 60 FPS)
macro wait_for_vbl()
        sep #$20
?in_vbl:
        lda RDVBLBAR
        bmi ?in_vbl ; Wait until VBL ends if currently in VBL
?wait:
        lda RDVBLBAR
        bpl ?wait ; Wait until next VBL starts
endmacro

macro draw_in(colour) ; draw the cube in this colour (0 erases it); 8-bit A
        lda #<colour>
        sta DP.draw_col
        jsr DrawCube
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

; The projected position of a corner of an edge: edge table[Y] -> (x, y)
macro fetch_end(table, px, py)
        lda <table>,y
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

; Enable Super Hi-Res Mode
        jsr InitSHR

; The first pass round the loop erases the previous cube: give it one to erase (ProjX and
; ProjY are not in the file, so they hold whatever the machine had there)
        jsr ProjectVertices

; ----------------------------------------------------------------------------
; Main Animation Loop
; ----------------------------------------------------------------------------
MainLoop:
        %wait_for_vbl() ; 1. wait for the screen
        %draw_in(0) ; 2. erase the previous cube (colour 0 is black)
        jsr UpdateRotation ; 3. update angles & occasionally randomize speeds
        jsr ProjectVertices ; 4. project the 8 vertices to 2D screen coordinates
        sep #$20
        %draw_in(1) ; 5. draw the new cube (colour 1 is bright cyan)

; 6. Check for keypress to exit cleanly back to ProDOS
        sep #$20
        lda KBD
        bpl MainLoop
        sta KBDSTRB

; Restore classic text mode & exit
        jsr CleanupSHR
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
function rgb(r, g, b) = ((r)<<8)|((g)<<4)|(b)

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

; Set Palette 0 Colors (Format: $0RGB, 4 bits per channel)
        lda.w #rgb(0, 0, 0) ; Color 0: Black (Background)
        sta SHR_PAL
        lda.w #rgb(3, 14, 15) ; Color 1: Bright Cyan (Cube Wireframe)
        sta SHR_PAL+2

; Clear the 32,000-byte pixel buffer ($E12000 - $E19CFF)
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

        %rotate(DP.ang_x, DP.cur_y, DP.cur_z) ; around the X axis (Y and Z turn)
        %rotate(DP.ang_y, DP.cur_z, DP.cur_x) ; around the Y axis (Z and X turn)
        %rotate(DP.ang_z, DP.cur_x, DP.cur_y) ; around the Z axis (X and Y turn)

; Weak Perspective Projection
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
; Preserves Y and every variable but dx / dy (the line drawing variables, idle
; while projecting). Input: A = coord, X = trig (8.8 fixed, |X| <= 256).
; Output: A = result
Mul16:
        phy
        sta DP.dx ; Save multiplicand
        stx DP.dy ; Save multiplier
; Determine sign of result
        eor DP.dy
        php ; Save N flag (sign of product)
; Abs(A)
        lda DP.dx
        bpl .PosA
        eor #$FFFF
        inc a
        sta DP.dx
.PosA:
; Abs(X)
        lda DP.dy
        bpl .PosX
        eor #$FFFF
        inc a
        sta DP.dy
.PosX:
        lda #$0000 ; Accumulator
        ldy.w #9 ; The multiplier has at most 9 bits (|X| <= 256)
.MulLoop:
        lsr DP.dy ; Next multiplier bit into Carry
        bcc .NoAdd
        clc
        adc DP.dx
.NoAdd:
        asl DP.dx
        dey
        bne .MulLoop
        xba ; The product is below 65536: divide it by 256 by
        and #$00FF ; keeping only its high byte
; Restore sign
        plp
        bpl .DoneMul
        eor #$FFFF
        inc a
.DoneMul:
        ply
        rts
namespace off


; ============================================================================
; DrawCube: Iterate through all 12 edges and draw lines
; ============================================================================
DrawCube:
        rep #$30
        ldy #$0000 ; Edge index (0..11)
.EdgeLoop:
        %fetch_end(EdgeStart, DP.line_x0, DP.line_y0) ; Get Start Vertex
        %fetch_end(EdgeEnd, DP.line_x1, DP.line_y1) ; Get End Vertex
        phy
        jsr DrawLine
        ply
        iny
        cpy.w #12
        bcc .EdgeLoop
        rts


; ============================================================================
; DrawLine: 16-bit Bresenham Line Algorithm for 320x200 (4bpp) SHR Buffer
; ============================================================================
DrawLine:
        rep #$30
; dx = abs(x1 - x0), sx = (x0 < x1) ? 1 : -1
        lda DP.line_x1
        sec
        sbc DP.line_x0
        bpl .DxPos
        eor #$FFFF
        inc a
        sta DP.dx
        lda #$FFFF ; sx = -1
        sta DP.sx
        bra .CalcDy
.DxPos:
        sta DP.dx
        lda #$0001 ; sx = 1
        sta DP.sx
.CalcDy:
; dy = -abs(y1 - y0), sy = (y0 < y1) ? 1 : -1
        lda DP.line_y1
        sec
        sbc DP.line_y0
        bpl .DyPos
        sta DP.dy ; Already negative!
        lda #$FFFF ; sy = -1
        sta DP.sy
        bra .InitErr
.DyPos:
        eor #$FFFF
        inc a
        sta DP.dy ; Make negative
        lda #$0001 ; sy = 1
        sta DP.sy
.InitErr:
        lda DP.dx
        clc
        adc DP.dy
        sta DP.err
.PixelLoop:
        jsr PlotPixel
; Check if x0 == x1 && y0 == y1
        lda DP.line_x0
        cmp DP.line_x1
        bne .Step
        lda DP.line_y0
        cmp DP.line_y1
        beq .LineDone
.Step:
        lda DP.err
        asl a
        sta DP.e2 ; e2 = 2 * err
; if (e2 >= dy) { err += dy; x0 += sx; }
; Signed comparison: e2 - dy >= 0
        sec
        sbc DP.dy
        bmi .CheckY
        lda DP.err
        clc
        adc DP.dy
        sta DP.err
        lda DP.line_x0
        clc
        adc DP.sx
        sta DP.line_x0
.CheckY:
; if (e2 <= dx) { err += dx; y0 += sy; }
; Signed comparison: dx - e2 >= 0
        lda DP.dx
        sec
        sbc DP.e2
        bmi .PixelLoop
        lda DP.err
        clc
        adc DP.dx
        sta DP.err
        lda DP.line_y0
        clc
        adc DP.sy
        sta DP.line_y0
        bra .PixelLoop
.LineDone:
        rts


; ============================================================================
; PlotPixel: Plot pixel at (line_x0, line_y0) with color draw_col
; SHR 320-mode layout: 160 bytes per scanline, 2 pixels per byte (high/low nibble)
; ============================================================================
PlotPixel:
; Bounds check (0 <= x < 320, 0 <= y < 200)
        lda DP.line_x0
        cmp #320
        bcs .SkipPixel
        lda DP.line_y0
        cmp.w #200
        bcs .SkipPixel
; Calculate Y offset = line_y0 * 160 = (y * 128) + (y * 32)
        lda DP.line_y0
        %asl_n(5) ; A = y * 32
        sta DP.tmp_a
        %asl_n(2) ; A = y * 128
        clc
        adc DP.tmp_a ; A = y * 160
        sta DP.tmp_a
; Add X / 2
        lda DP.line_x0
        lsr a ; Carry = X & 1 (0 = even/left pixel, 1 = odd/right pixel)
        php ; Save Carry
        clc
        adc DP.tmp_a
        tax ; X = byte offset in Bank $E1 ($2000 + offset)
        plp ; Restore Carry (odd/even pixel)
        sep #$20
        bcs .OddPixel
; Even pixel (carry clear): the left pixel, the high nibble ($F0)
        lda DP.draw_col
        %asl_n(4)
        sta DP.tmp_b
        lda.l SHR_BASE,x ; Long addressing into Bank $E1
        and #$0F
        ora DP.tmp_b
        sta.l SHR_BASE,x
        rep #$20
        rts
.OddPixel:
; Right pixel is low nibble ($0F)
        lda.l SHR_BASE,x
        and #$F0
        ora DP.draw_col
        sta.l SHR_BASE,x
        rep #$20
.SkipPixel:
        rts


; ============================================================================
; Data Tables (Cube Geometry, Projected Buffer, 256-entry Sine Table)
; ============================================================================

; ============================================================================
; Data Tables (Cube Geometry, Projected Buffer, 256-entry Sine Table)
; ============================================================================
; The 8 corners of a cube centred on (0,0,0), numbered by their bits: x is bit 0 (shifted by one:
; corners 1, 2, 5, 6 are right), y is bit 1, z is bit 2. -HALF_SIZE for a 0 bit, +HALF_SIZE for a 1.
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

; The 12 edges, as pairs of corners (0..7): the bottom square (0-3), the top square (4-7) and the
; four pillars between them. Corner i + 1 follows corner i round a square.
EdgeStart:
for i = 0..12
        db select(less(!i, 8), !i, !i-8)
endfor
EdgeEnd:
for i = 0..12
        db select(less(!i, 8), (!i&4)+((!i+1)&3), !i-4)
endfor

; 256-entry Signed 8.8 Fixed-Point Sine Table: sin(i * 2*pi / 256) * 256, rounded. asar works
; this out itself, in floating point, so there is no table to type or to get wrong.
!pi = 3.14159265358979
SinTable:
for i = 0..256
        dw round(sin(!i*2*!pi/256)*256, 0)
endfor

; The program and its tables must stay clear of the buffers that follow.
assert pc() <= $2800, "the program has grown into the buffers"
print "3dcube: program and tables end at $", hex(pc()), ", ", dec(pc()-$2000), " bytes"

; Uninitialised buffers (not part of the file: it ends before them)
ProjX:  skip 16             ; Projected 2D X coordinates for 8 vertices
ProjY:  skip 16             ; Projected 2D Y coordinates for 8 vertices
