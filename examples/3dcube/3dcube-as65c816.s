; ============================================================================
; Apple IIgs 3D Wireframe Cube Demo (as65c816 native syntax)
; ============================================================================
; Assemble (a ProDOS BIN image: load address $2000, direct page at $00):
;   as65c816 build 3dcube-as65c816.s --config 3dcube.toml -o 3dcube.bin
; The layout in 3dcube.toml is the same one the ca65 version links with. rep/sep set
; the register widths, and a label reached by a branch takes the width the branch had.
;
; What the language does here: a .struct lays out the direct page (DP::name is the address);
; macros write the work that repeats (a rotation about an axis is one line, and so is the
; perspective, the wait for the screen and the change of a speed); .repeat and .define build the
; cube's corners, its edges and the whole sine table while assembling; .assert checks the size.
; The bytes are the same as the ca65 version's, which spells all of that out by hand.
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
; Direct Page Variables: a struct whose offsets are the addresses ($00 - $7F)
; ----------------------------------------------------------------------------
struct DP
; 3D Rotation Angles (0-255 represents 0-360 degrees)
ang_x:      byte
ang_y:      byte
ang_z:      byte

; Angular Velocities (signed 8-bit)
vel_x:      byte
vel_y:      byte
vel_z:      byte

; Frame counter & PRNG state
frame_cnt:  word
rng_seed:   word

; 3D Math Working Registers (16-bit)
cur_x:      word
cur_y:      word
cur_z:      word
tmp_a:      word
tmp_b:      word
sin_val:    word
cos_val:    word

; Bresenham Line Drawing Variables
line_x0:    word
line_y0:    word
line_x1:    word
line_y1:    word
dx:         word
dy:         word
sx:         word
sy:         word
err:        word
e2:         word
draw_col:   byte           ; Color index (0-15)
endstruct

; ----------------------------------------------------------------------------
; Macros (all 16-bit unless it says otherwise)
; ----------------------------------------------------------------------------
macro asl_n count                  ; shift A left `count` times
        repeat count
        asl a
        endrepeat
endmacro

macro asr                          ; shift A right, keeping the sign
        cmp #$8000
        ror a
endmacro

macro mul16 value, trig            ; A = value * trig / 256 (trig is 8.8 fixed point)
        lda value
        ldx trig
        jsr Mul16
endmacro

macro minus lhs, rhs               ; A = lhs - rhs
        lda lhs
        sec
        sbc rhs
endmacro

macro clear_words dest, bytes      ; fill `bytes` bytes at dest (in bank $E1) with 0
        ldx #$0000
        lda #$0000
@loop:  sta dest,x
        inx
        inx
        cpx #bytes
        bcc @loop
endmacro

; Turn (u, v) by `angle`:  u' = u cos - v sin,  v' = u sin + v cos
macro rotate angle, u, v
        lda angle
        and #$00FF
        jsr GetSinCos       ; sin_val and cos_val (8.8 fixed point)
        mul16 u, DP::cos_val
        sta DP::tmp_a
        mul16 v, DP::sin_val
        sta DP::tmp_b
        minus DP::tmp_a, DP::tmp_b
        sta DP::tmp_a       ; tmp_a = the new u
        mul16 u, DP::sin_val
        sta DP::tmp_b
        mul16 v, DP::cos_val
        clc
        adc DP::tmp_b
        sta v               ; v = the new v
        lda DP::tmp_a
        sta u
endmacro

; Weak perspective: dest[Y] = centre + coord + (coord * cur_z) / 512
macro project coord, centre, dest
        lda DP::cur_z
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
endmacro

; Wait for Vertical Blank (prevents flicker & caps at 60 FPS)
macro wait_for_vbl
        sep #$20
@in_vbl:
        lda RDVBLBAR
        bmi @in_vbl         ; Wait until VBL ends if currently in VBL
@wait:
        lda RDVBLBAR
        bpl @wait           ; Wait until next VBL starts
endmacro

macro draw_in colour               ; draw the cube in this colour (0 erases it); 8-bit A
        lda #colour
        sta DP::draw_col
        jsr DrawCube
endmacro

; Add an angular velocity to an angle (8-bit)
macro advance angle, vel
        lda angle
        clc
        adc vel
        sta angle
endmacro

; A new random angular velocity between -4 and +3 (8-bit)
macro new_velocity vel
        jsr NextRand
        sep #$20
        and #$07
        sec
        sbc #$04
        sta vel
endmacro

; The projected position of a corner of an edge: edge table[Y] -> (x, y)
macro fetch_end table, px, py
        lda table,y
        and #$00FF
        asl a
        tax
        lda ProjX,x
        sta px
        lda ProjY,x
        sta py
endmacro

; ----------------------------------------------------------------------------
; Program Code (Loaded at $002000)
; ----------------------------------------------------------------------------
        code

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
        stz DP::ang_x
        stz DP::ang_y
        stz DP::frame_cnt
        lda #$ACE1          ; Non-zero seed for LFSR PRNG
        sta DP::rng_seed

        sep #$20            ; 8-bit A
        lda #2
        sta DP::vel_x
        lda #3
        sta DP::vel_y
        lda #1
        sta DP::vel_z

        ; Enable Super Hi-Res Mode
        jsr InitSHR

        ; The first pass round the loop erases the previous cube: give it one to erase (ProjX and
        ; ProjY are not in the file, so they hold whatever the machine had there)
        jsr ProjectVertices

; ----------------------------------------------------------------------------
; Main Animation Loop
; ----------------------------------------------------------------------------
MainLoop:
        wait_for_vbl                ; 1. wait for the screen
        draw_in 0                   ; 2. erase the previous cube (colour 0 is black)
        jsr UpdateRotation          ; 3. update angles & occasionally randomize speeds
        jsr ProjectVertices         ; 4. project the 8 vertices to 2D screen coordinates
        sep #$20
        draw_in 1                   ; 5. draw the new cube (colour 1 is bright cyan)

        ; 6. Check for keypress to exit cleanly back to ProDOS
        sep #$20
        lda KBD
        bpl MainLoop
        sta KBDSTRB

        ; Restore classic text mode & exit
        jsr CleanupSHR
        sec
        xce                 ; Back to 6502 emulation mode
        jsr $BF00             ; ProDOS 8: QUIT, back to the program that started this one
        byte $65
        word QuitParms
QuitParms:
        byte 4, 0, 0, 0, 0, 0, 0

; ============================================================================
; InitSHR: Enable 320x200 Super Hi-Res Graphics & Set Palette
; ============================================================================
.define RGB(r, g, b) (((r) .shl 8) .bitor ((g) .shl 4) .bitor (b))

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

        ; Set Palette 0 Colors (Format: $0RGB, 4 bits per channel)
        lda #RGB(0, 0, 0)   ; Color 0: Black (Background)
        sta SHR_PAL
        lda #RGB(3, 14, 15) ; Color 1: Bright Cyan (Cube Wireframe)
        sta SHR_PAL+2

        ; Clear the 32,000-byte pixel buffer ($E12000 - $E19CFF)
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
; UpdateRotation: Advance angles and randomize velocities every 128 frames
; ============================================================================
UpdateRotation:
        sep #$20
        advance DP::ang_x, DP::vel_x
        advance DP::ang_y, DP::vel_y
        advance DP::ang_z, DP::vel_z

        rep #$20
        inc DP::frame_cnt
        lda DP::frame_cnt
        and #$007F          ; Every 128 frames (~2.1 seconds)
        bne @Done

        ; Pick new random angular velocities between -4 and +3
        new_velocity DP::vel_x
        new_velocity DP::vel_y
        new_velocity DP::vel_z
        rep #$20            ; 16-bit A on this path too, as on the branch to @Done

@Done:
        rts

; 16-bit Galois LFSR Pseudo-Random Number Generator
NextRand:
        rep #$20
        lda DP::rng_seed
        lsr a
        bcc @NoXor
        eor #$B400
@NoXor:
        sta DP::rng_seed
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
        sta DP::cur_x
        lda CubeY,y
        sta DP::cur_y
        lda CubeZ,y
        sta DP::cur_z

        rotate DP::ang_x, DP::cur_y, DP::cur_z      ; around the X axis (Y and Z turn)
        rotate DP::ang_y, DP::cur_z, DP::cur_x      ; around the Y axis (Z and X turn)
        rotate DP::ang_z, DP::cur_x, DP::cur_y      ; around the Z axis (X and Y turn)

        ; Weak Perspective Projection
        ; ScreenX = 160 + cur_x + (cur_x * cur_z) / 512
        ; ScreenY = 100 + cur_y + (cur_y * cur_z) / 512
        project DP::cur_x, CENTRE_X, ProjX
        project DP::cur_y, CENTRE_Y, ProjY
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
        sta DP::sin_val
        txa
        clc
        adc #128            ; +64 entries (90 degrees) for cosine
        and #$01FE
        tax
        lda SinTable,x
        sta DP::cos_val
        ply
        rts
GetSinCosEnd:
; The turn is done for every corner of every frame, so it has a budget: `cycles_max` is the most the
; code between two labels can take (the fewest is `cycles`). Over it, the build stops.
        assert cycles_max(GetSinCos, GetSinCosEnd) <= 55, error, "GetSinCos has got slower"

; Mul16: Signed 16-bit * 8.8 Fixed-Point Multiply -> (A * X) >> 8
; Preserves Y and every variable but dx / dy (the line drawing variables, idle
; while projecting). Input: A = coord, X = trig (8.8 fixed, |X| <= 256).
; Output: A = result
Mul16:
        phy
        sta DP::dx          ; Save multiplicand
        stx DP::dy          ; Save multiplier
        ; Determine sign of result
        eor DP::dy
        php                 ; Save N flag (sign of product)
        ; Abs(A)
        lda DP::dx
        bpl @PosA
        eor #$FFFF
        inc a
        sta DP::dx
@PosA:
        ; Abs(X)
        lda DP::dy
        bpl @PosX
        eor #$FFFF
        inc a
        sta DP::dy
@PosX:
        lda #$0000          ; Accumulator
        ldy #9              ; The multiplier has at most 9 bits (|X| <= 256)
@MulLoop:
        lsr DP::dy          ; Next multiplier bit into Carry
        bcc @NoAdd
        clc
        adc DP::dx
@NoAdd:
        asl DP::dx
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
; DrawCube: Iterate through all 12 edges and draw lines
; ============================================================================
DrawCube:
        rep #$30
        ldy #$0000          ; Edge index (0..11)
@EdgeLoop:
        fetch_end EdgeStart, DP::line_x0, DP::line_y0   ; Get Start Vertex
        fetch_end EdgeEnd, DP::line_x1, DP::line_y1     ; Get End Vertex
        phy
        jsr DrawLine
        ply
        iny
        cpy #12
        bcc @EdgeLoop
        rts


; ============================================================================
; DrawLine: 16-bit Bresenham Line Algorithm for 320x200 (4bpp) SHR Buffer
; ============================================================================
DrawLine:
        rep #$30
        ; dx = abs(x1 - x0), sx = (x0 < x1) ? 1 : -1
        lda DP::line_x1
        sec
        sbc DP::line_x0
        bpl @DxPos
        eor #$FFFF
        inc a
        sta DP::dx
        lda #$FFFF          ; sx = -1
        sta DP::sx
        bra @CalcDy
@DxPos:
        sta DP::dx
        lda #$0001          ; sx = 1
        sta DP::sx
@CalcDy:
        ; dy = -abs(y1 - y0), sy = (y0 < y1) ? 1 : -1
        lda DP::line_y1
        sec
        sbc DP::line_y0
        bpl @DyPos
        sta DP::dy          ; Already negative!
        lda #$FFFF          ; sy = -1
        sta DP::sy
        bra @InitErr
@DyPos:
        eor #$FFFF
        inc a
        sta DP::dy          ; Make negative
        lda #$0001          ; sy = 1
        sta DP::sy
@InitErr:
        lda DP::dx
        clc
        adc DP::dy
        sta DP::err
@PixelLoop:
        jsr PlotPixel
        ; Check if x0 == x1 && y0 == y1
        lda DP::line_x0
        cmp DP::line_x1
        bne @Step
        lda DP::line_y0
        cmp DP::line_y1
        beq @LineDone
@Step:
        lda DP::err
        asl a
        sta DP::e2          ; e2 = 2 * err
        ; if (e2 >= dy) { err += dy; x0 += sx; }
        ; Signed comparison: e2 - dy >= 0
        sec
        sbc DP::dy
        bmi @CheckY
        lda DP::err
        clc
        adc DP::dy
        sta DP::err
        lda DP::line_x0
        clc
        adc DP::sx
        sta DP::line_x0
@CheckY:
        ; if (e2 <= dx) { err += dx; y0 += sy; }
        ; Signed comparison: dx - e2 >= 0
        lda DP::dx
        sec
        sbc DP::e2
        bmi @PixelLoop
        lda DP::err
        clc
        adc DP::dx
        sta DP::err
        lda DP::line_y0
        clc
        adc DP::sy
        sta DP::line_y0
        bra @PixelLoop
@LineDone:
        rts


; ============================================================================
; PlotPixel: Plot pixel at (line_x0, line_y0) with color draw_col
; SHR 320-mode layout: 160 bytes per scanline, 2 pixels per byte (high/low nibble)
; ============================================================================
PlotPixel:
        ; Bounds check (0 <= x < 320, 0 <= y < 200)
        lda DP::line_x0
        cmp #320
        bcs @SkipPixel
        lda DP::line_y0
        cmp #200
        bcs @SkipPixel
        ; Calculate Y offset = line_y0 * 160 = (y * 128) + (y * 32)
        lda DP::line_y0
        asl_n 5             ; A = y * 32
        sta DP::tmp_a
        asl_n 2             ; A = y * 128
        clc
        adc DP::tmp_a       ; A = y * 160
        sta DP::tmp_a
        ; Add X / 2
        lda DP::line_x0
        lsr a               ; Carry = X & 1 (0 = even/left pixel, 1 = odd/right pixel)
        php                 ; Save Carry
        clc
        adc DP::tmp_a
        tax                 ; X = byte offset in Bank $E1 ($2000 + offset)
        plp                 ; Restore Carry (odd/even pixel)
        sep #$20
        bcs @OddPixel
@EvenPixel:
        ; Left pixel is high nibble ($F0)
        lda DP::draw_col
        asl_n 4
        sta DP::tmp_b
        lda >SHR_BASE,x    ; Long addressing into Bank $E1
        and #$0F
        ora DP::tmp_b
        sta >SHR_BASE,x
        rep #$20
        rts
@OddPixel:
        ; Right pixel is low nibble ($0F)
        lda >SHR_BASE,x
        and #$F0
        ora DP::draw_col
        sta >SHR_BASE,x
        rep #$20
@SkipPixel:
        rts


; ============================================================================
; Data Tables (Cube Geometry, Projected Buffer, 256-entry Sine Table)
; ============================================================================
rodata
; The 8 corners of a cube centred on (0,0,0), numbered by their bits: x is bit 0 (shifted by one:
; corners 1, 2, 5, 6 are right), y is bit 1, z is bit 2. -HALF_SIZE for a 0 bit, +HALF_SIZE for a 1.
define SIDE(n) (HALF_SIZE * (2 * ((n) bitand 1) - 1))

CubeX:  repeat 8, i
        word SIDE((i + 1) shr 1)
        endrepeat
CubeY:  repeat 8, i
        word SIDE(i shr 1)
        endrepeat
CubeZ:  repeat 8, i
        word SIDE(i shr 2)
        endrepeat

; The 12 edges, as pairs of corners (0..7): the bottom square (0-3), the top square (4-7) and the
; four pillars between them. Corner i + 1 follows corner i round a square.
EdgeStart:
        repeat 12, i
        if i < 8
        byte i
        else
        byte i - 8
        endif
        endrepeat
EdgeEnd:
        repeat 12, i
        if i < 8
        byte (i bitand 4) + ((i + 1) bitand 3)
        else
        byte i - 4
        endif
        endrepeat

; 256-entry Signed 8.8 Fixed-Point Sine Table (sin(i * 2*pi / 256) * 256): one quarter turn is
; listed, and the rest of the turn is that quarter run backwards, then the same again negated.
define QUARTER 0, 6, 13, 19, 25, 31, 38, 44, 50, 56, 62, 68, 74, 80, 86, 92, 98, 104, 109, 115, 121, 126, 132, 137, 142, 147, 152, 157, 162, 167, 172, 177, 181, 185, 190, 194, 198, 202, 206, 209, 213, 216, 220, 223, 226, 229, 231, 234, 237, 239, 241, 243, 245, 247, 248, 250, 251, 252, 253, 254, 255, 255, 256, 256, 256
define ENTRY(k) mid(2 * (k), 1, {QUARTER})   ; the k-th of those (the commas count as tokens)

SinTable:
        repeat 256, i
        if i <= 64
        word ENTRY(i)
        elseif i <= 128
        word ENTRY(128 - i)
        elseif i <= 192
        word -ENTRY(i - 128)
        else
        word -ENTRY(256 - i)
        endif
        endrepeat

        assert * <= $2800, error, "the program has grown into the buffers"
bss
ProjX:  res 16             ; Projected 2D X coordinates for 8 vertices
ProjY:  res 16             ; Projected 2D Y coordinates for 8 vertices
