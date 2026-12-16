.MEMORYMAP
    SLOTSIZE $2000
    DEFAULTSLOT 0
    SLOT 0 $2000
.ENDME
.ROMBANKSIZE $2000
.ROMBANKS 1

; ============================================================================
; Apple IIgs 3D Wireframe Cube Demo (WLA-DX syntax)
; ============================================================================
; Assemble (a ProDOS BIN image: the program is the start of the file, which loads at $2000, with
; the direct page at $00):
;   as65c816 build 3dcube-wla.s --no-project --dialect wla -o 3dcube.bin
; (The same file builds with the real `wla-65816` and `wlalink`.)
;
; What the language does here: .MEMORYMAP puts the program at $2000; .ENUM lays out the direct
; page; .MACRO with \1, \2 writes the work that repeats (a rotation about an axis is one line, and
; so is the perspective, the wait for the screen and the change of a speed); .FUNCTION, .REPEAT ...
; INDEX and .IF build the cube's corners, its edges and the whole sine table while assembling;
; .ASSERT checks the size; and .ACCU and .INDEX tell the assembler the register widths after each
; REP and SEP, which WLA does not follow by itself (so a label reached by a branch needs its width
; written where the branch had a different one: see _OddPixel). The native, asar and ca65
; versions assemble to the same bytes.
; ============================================================================

; ----------------------------------------------------------------------------
; Hardware Registers & Memory Map
; ----------------------------------------------------------------------------
.DEFINE KBD        $E0C000
.DEFINE KBDSTRB    $E0C010
.DEFINE RDVBLBAR   $E0C019
.DEFINE NEWVIDEO   $E0C029
.DEFINE SHADOW     $E0C035
.DEFINE SHR_BASE   $E12000
.DEFINE SHR_SCB    $E19D00
.DEFINE SHR_PAL    $E19E00

.DEFINE CENTRE_X 160 ; The middle of the 320 x 200 screen
.DEFINE CENTRE_Y 100
.DEFINE HALF_SIZE 45 ; Half the width of the cube

; ----------------------------------------------------------------------------
; Direct Page Variables: a struct whose offsets are the addresses ($00 - $7F)
; ----------------------------------------------------------------------------
.ENUM $00                       ; the direct page
; 3D Rotation Angles (0-255 represents 0-360 degrees)
    ang_x      db
    ang_y      db
    ang_z      db

; Angular Velocities (signed 8-bit)
    vel_x      db
    vel_y      db
    vel_z      db

; Frame counter & PRNG state
    frame_cnt  dw
    rng_seed   dw

; 3D Math Working Registers (16-bit)
    cur_x      dw
    cur_y      dw
    cur_z      dw
    tmp_a      dw
    tmp_b      dw
    sin_val    dw
    cos_val    dw

; Bresenham Line Drawing Variables
    line_x0    dw
    line_y0    dw
    line_x1    dw
    line_y1    dw
    dx         dw
    dy         dw
    sx         dw
    sy         dw
    err        dw
    e2         dw
    draw_col   db        ; Color index (0-15)
.ENDE

; ----------------------------------------------------------------------------
; Macros (all 16-bit unless it says otherwise)
; ----------------------------------------------------------------------------
.MACRO asl_n            ; shift A left `count` times
    .REPEAT \1
        asl a
    .ENDR
.ENDM

.MACRO asr              ; shift A right, keeping the sign
    cmp #$8000
    ror a
.ENDM

.MACRO mul16            ; A = value * trig / 256 (trig is 8.8 fixed point)
    lda \1
    ldx \2
    jsr Mul16
.ENDM

.MACRO minus            ; A = lhs - rhs
    lda \1
    sec
    sbc \2
.ENDM

.MACRO clear_words      ; fill `bytes` bytes at dest (in bank $E1) with 0
    ldx #$0000
    lda #$0000
- sta \1,x
    inx
    inx
    cpx #\2
    bcc -
.ENDM

; Turn (u, v) by `angle`:  u' = u cos - v sin,  v' = u sin + v cos
.MACRO rotate
    lda \1
    and #$00FF
    jsr GetSinCos                ; sin_val and cos_val (8.8 fixed point)
    mul16 \2,cos_val
    sta tmp_a
    mul16 \3,sin_val
    sta tmp_b
    minus tmp_a,tmp_b
    sta tmp_a                ; tmp_a = the new u
    mul16 \2,sin_val
    sta tmp_b
    mul16 \3,cos_val
    clc
    adc tmp_b
    sta \3                        ; v = the new v
    lda tmp_a
    sta \2
.ENDM

; Weak perspective: dest[Y] = centre + coord + (coord * cur_z) / 512
.MACRO project
    lda cur_z
    asl a                        ; Scale Z to 8.8 fraction for perspective factor
    tax
    lda \1
    jsr Mul16                    ; A = (coord * cur_z * 2) >> 8 = (coord * cur_z) / 128
    asr                          ; Divide by 4 for subtle depth foreshortening
    asr
    clc
    adc \1
    clc
    adc #\2
    sta.w \3,y
.ENDM

; Wait for Vertical Blank (prevents flicker & caps at 60 FPS)
.MACRO wait_for_vbl
    sep #$20
    .ACCU 8
-
    lda.l RDVBLBAR
    bmi -                  ; Wait until VBL ends if currently in VBL
-
    lda.l RDVBLBAR
    bpl -                    ; Wait until next VBL starts
.ENDM

.MACRO draw_in          ; draw the cube in this colour (0 erases it); 8-bit A
    lda #\1
    sta draw_col
    jsr DrawCube
.ENDM

; Add an angular velocity to an angle (8-bit)
.MACRO advance
    lda \1
    clc
    adc \2
    sta \1
.ENDM

; A new random angular velocity between -4 and +3 (8-bit)
.MACRO new_velocity
    jsr NextRand
    sep #$20
    .ACCU 8
    and #$07
    sec
    sbc #$04
    sta \1
.ENDM

; The projected position of a corner of an edge: edge table[Y] -> (x, y)
.MACRO fetch_end
    lda.w \1,y
    and #$00FF
    asl a
    tax
    lda.w ProjX,x
    sta \2
    lda.w ProjY,x
    sta \3
.ENDM

; ----------------------------------------------------------------------------
; Program Code (Loaded at $002000)
; ----------------------------------------------------------------------------
.BANK 0 SLOT 0
.ORG 0
.SECTION "Code" FORCE

Start:
    clc
    xce                          ; Switch from 6502 emulation to native 65c816 mode
    rep #$30                     ; 16-bit A, X, Y
    .ACCU 16
    .INDEX 16

    ; Set up clean stack and Direct Page
    lda #$01FF
    tcs
    lda #$0000
    tcd

    ; Initialize variables
    stz ang_x
    stz ang_y
    stz frame_cnt
    lda #$ACE1                   ; Non-zero seed for LFSR PRNG
    sta rng_seed

    sep #$20                     ; 8-bit A
    .ACCU 8
    lda #2
    sta vel_x
    lda #3
    sta vel_y
    lda #1
    sta vel_z

    ; Enable Super Hi-Res Mode
    jsr InitSHR

    ; The first pass round the loop erases the previous cube: give it one to erase (ProjX and
    ; ProjY are not in the file, so they hold whatever the machine had there)
    jsr ProjectVertices

; ----------------------------------------------------------------------------
; Main Animation Loop
; ----------------------------------------------------------------------------
MainLoop:
    wait_for_vbl                 ; 1. wait for the screen
    draw_in 0                    ; 2. erase the previous cube (colour 0 is black)
    jsr UpdateRotation           ; 3. update angles & occasionally randomize speeds
    jsr ProjectVertices          ; 4. project the 8 vertices to 2D screen coordinates
    sep #$20
    .ACCU 8
    draw_in 1                    ; 5. draw the new cube (colour 1 is bright cyan)

    ; 6. Check for keypress to exit cleanly back to ProDOS
    sep #$20
    .ACCU 8
    lda.l KBD
    bpl MainLoop
    sta.l KBDSTRB

    ; Restore classic text mode & exit
    jsr CleanupSHR
    sec
    xce                          ; Back to 6502 emulation mode
    jsr $BF00                    ; ProDOS 8: QUIT, back to the program that started this one
    .DB $65
    .DW QuitParms
QuitParms:
    .DB 4, 0, 0, 0, 0, 0, 0

; ============================================================================
; InitSHR: Enable 320x200 Super Hi-Res Graphics & Set Palette
; ============================================================================
.FUNCTION RGB(r, g, b) (((r) << 8) | ((g) << 4) | (b))

InitSHR:
    sep #$20
    .ACCU 8
    ; Enable SHR display ($80) and Linearize SHR memory ($40) -> $C0
    lda #$C0
    sta.l NEWVIDEO

    ; Ensure Bank $E1 shadowing is enabled (clear bit 3 of SHADOW)
    lda.l SHADOW
    and #$F7
    sta.l SHADOW

    ; Set all 200 Scanline Control Bytes (SCB) to $00
    ; ($00 = 320 mode, 16 colors, palette 0, no fill, no interrupt)
    rep #$30
    .ACCU 16
    .INDEX 16
    clear_words SHR_SCB,200

    ; Set Palette 0 Colors (Format: $0RGB, 4 bits per channel)
    lda #RGB(0, 0, 0)    ; Color 0: Black (Background)
    sta.l SHR_PAL
    lda #RGB(3, 14, 15)  ; Color 1: Bright Cyan (Cube Wireframe)
    sta.l SHR_PAL+2

    ; Clear the 32,000-byte pixel buffer ($E12000 - $E19CFF)
    clear_words SHR_BASE,32000
    rts

; ============================================================================
; CleanupSHR: Turn off SHR and return to Text Mode
; ============================================================================
CleanupSHR:
    sep #$20
    .ACCU 8
    lda #$01                     ; Standard Apple II video mode
    sta.l NEWVIDEO
    rts

; ============================================================================
; UpdateRotation: Advance angles and randomize velocities every 128 frames
; ============================================================================
UpdateRotation:
    sep #$20
    .ACCU 8
    advance ang_x,vel_x
    advance ang_y,vel_y
    advance ang_z,vel_z

    rep #$20
    .ACCU 16
    inc frame_cnt
    lda frame_cnt
    and #$007F                   ; Every 128 frames (~2.1 seconds)
    bne _Done

    ; Pick new random angular velocities between -4 and +3
    new_velocity vel_x
    new_velocity vel_y
    new_velocity vel_z
    rep #$20                     ; 16-bit A on this path too, as on the branch to @Done
    .ACCU 16

_Done:
    rts

; 16-bit Galois LFSR Pseudo-Random Number Generator
NextRand:
    rep #$20
    .ACCU 16
    lda rng_seed
    lsr a
    bcc _NoXor
    eor #$B400
_NoXor:
    sta rng_seed
    rts

; ============================================================================
; ProjectVertices: Rotate all 8 cube vertices around X, Y, Z and project to 2D
; ============================================================================
ProjectVertices:
    rep #$30
    .ACCU 16
    .INDEX 16
    ldy #$0000                   ; Vertex index * 2 (0, 2, 4 ... 14)

_VertexLoop:
    ; Load initial vertex (X, Y, Z)
    lda.w CubeX,y
    sta cur_x
    lda.w CubeY,y
    sta cur_y
    lda.w CubeZ,y
    sta cur_z

    rotate ang_x,cur_y,cur_z   ; around the X axis (Y and Z turn)
    rotate ang_y,cur_z,cur_x   ; around the Y axis (Z and X turn)
    rotate ang_z,cur_x,cur_y   ; around the Z axis (X and Y turn)

    ; Weak Perspective Projection
    ; ScreenX = 160 + cur_x + (cur_x * cur_z) / 512
    ; ScreenY = 100 + cur_y + (cur_y * cur_z) / 512
    project cur_x,CENTRE_X,ProjX
    project cur_y,CENTRE_Y,ProjY
    iny
    iny
    cpy #16
    bcs _DoneProj
    jmp _VertexLoop
_DoneProj:
    rts

; GetSinCos: Input A = angle (0..255), Output sin_val & cos_val (signed 16-bit)
GetSinCos:
    phy
    asl a                        ; Word index
    tax
    lda.w SinTable,x
    sta sin_val
    txa
    clc
    adc #128                     ; +64 entries (90 degrees) for cosine
    and #$01FE
    tax
    lda.w SinTable,x
    sta cos_val
    ply
    rts
; The turn is done for every corner of every frame, so it has a budget: `cycles_max` is the most the
; code from a label to its `rts` can take (the fewest is `cycles`). Over it, the build stops.
; (the native version also asserts a cycle budget for GetSinCos here: WLA has no cycles())

; Mul16: Signed 16-bit * 8.8 Fixed-Point Multiply -> (A * X) >> 8
; Preserves Y and every variable but dx / dy (the line drawing variables, idle
; while projecting). Input: A = coord, X = trig (8.8 fixed, |X| <= 256).
; Output: A = result
Mul16:
    phy
    sta dx                   ; Save multiplicand
    stx dy                   ; Save multiplier
    ; Determine sign of result
    eor dy
    php                          ; Save N flag (sign of product)
    ; Abs(A)
    lda dx
    bpl _PosA
    eor #$FFFF
    inc a
    sta dx
_PosA:
    ; Abs(X)
    lda dy
    bpl _PosX
    eor #$FFFF
    inc a
    sta dy
_PosX:
    lda #$0000                   ; Accumulator
    ldy #9                       ; The multiplier has at most 9 bits (|X| <= 256)
_MulLoop:
    lsr dy                   ; Next multiplier bit into Carry
    bcc _NoAdd
    clc
    adc dx
_NoAdd:
    asl dx
    dey
    bne _MulLoop
    xba                          ; The product is below 65536: divide it by 256 by
    and #$00FF                   ; keeping only its high byte
    ; Restore sign
    plp
    bpl _DoneMul
    eor #$FFFF
    inc a
_DoneMul:
    ply
    rts

; ============================================================================
; DrawCube: Iterate through all 12 edges and draw lines
; ============================================================================
DrawCube:
    rep #$30
    .ACCU 16
    .INDEX 16
    ldy #$0000                   ; Edge index (0..11)
_EdgeLoop:
    fetch_end EdgeStart,line_x0,line_y0   ; Get Start Vertex
    fetch_end EdgeEnd,line_x1,line_y1   ; Get End Vertex
    phy
    jsr DrawLine
    ply
    iny
    cpy #12
    bcc _EdgeLoop
    rts

; ============================================================================
; DrawLine: 16-bit Bresenham Line Algorithm for 320x200 (4bpp) SHR Buffer
; ============================================================================
DrawLine:
    rep #$30
    .ACCU 16
    .INDEX 16
    ; dx = abs(x1 - x0), sx = (x0 < x1) ? 1 : -1
    lda line_x1
    sec
    sbc line_x0
    bpl _DxPos
    eor #$FFFF
    inc a
    sta dx
    lda #$FFFF                   ; sx = -1
    sta sx
    bra _CalcDy
_DxPos:
    sta dx
    lda #$0001                   ; sx = 1
    sta sx
_CalcDy:
    ; dy = -abs(y1 - y0), sy = (y0 < y1) ? 1 : -1
    lda line_y1
    sec
    sbc line_y0
    bpl _DyPos
    sta dy                   ; Already negative!
    lda #$FFFF                   ; sy = -1
    sta sy
    bra _InitErr
_DyPos:
    eor #$FFFF
    inc a
    sta dy                   ; Make negative
    lda #$0001                   ; sy = 1
    sta sy
_InitErr:
    lda dx
    clc
    adc dy
    sta err
_PixelLoop:
    jsr PlotPixel
    ; Check if x0 == x1 && y0 == y1
    lda line_x0
    cmp line_x1
    bne _Step
    lda line_y0
    cmp line_y1
    beq _LineDone
_Step:
    lda err
    asl a
    sta e2                   ; e2 = 2 * err
    ; if (e2 >= dy) { err += dy; x0 += sx; }
    ; Signed comparison: e2 - dy >= 0
    sec
    sbc dy
    bmi _CheckY
    lda err
    clc
    adc dy
    sta err
    lda line_x0
    clc
    adc sx
    sta line_x0
_CheckY:
    ; if (e2 <= dx) { err += dx; y0 += sy; }
    ; Signed comparison: dx - e2 >= 0
    lda dx
    sec
    sbc e2
    bmi _PixelLoop
    lda err
    clc
    adc dx
    sta err
    lda line_y0
    clc
    adc sy
    sta line_y0
    bra _PixelLoop
_LineDone:
    rts

; ============================================================================
; PlotPixel: Plot pixel at (line_x0, line_y0) with color draw_col
; SHR 320-mode layout: 160 bytes per scanline, 2 pixels per byte (high/low nibble)
; ============================================================================
PlotPixel:
    ; Bounds check (0 <= x < 320, 0 <= y < 200)
    lda line_x0
    cmp #320
    bcs _SkipPixel
    lda line_y0
    cmp #200
    bcs _SkipPixel
    ; Calculate Y offset = line_y0 * 160 = (y * 128) + (y * 32)
    lda line_y0
    asl_n 5                      ; A = y * 32
    sta tmp_a
    asl_n 2                      ; A = y * 128
    clc
    adc tmp_a                ; A = y * 160
    sta tmp_a
    ; Add X / 2
    lda line_x0
    lsr a                        ; Carry = X & 1 (0 = even/left pixel, 1 = odd/right pixel)
    php                          ; Save Carry
    clc
    adc tmp_a
    tax                          ; X = byte offset in Bank $E1 ($2000 + offset)
    plp                          ; Restore Carry (odd/even pixel)
    sep #$20
    .ACCU 8
    bcs _OddPixel
    ; Left pixel is high nibble ($F0)
    lda draw_col
    asl_n 4
    sta tmp_b
    lda.l SHR_BASE,x ; Long addressing into Bank $E1
    and #$0F
    ora tmp_b
    sta.l SHR_BASE,x
    rep #$20
    .ACCU 16
    rts
_OddPixel:
    .ACCU 8
    ; Right pixel is low nibble ($0F)
    lda.l SHR_BASE,x
    and #$F0
    ora draw_col
    sta.l SHR_BASE,x
    rep #$20
    .ACCU 16
_SkipPixel:
    rts

; ============================================================================
; Data Tables (Cube Geometry, Projected Buffer, 256-entry Sine Table)
; ============================================================================
; ---- data ----
; The 8 corners of a cube centred on (0,0,0), numbered by their bits: x is bit 0 (shifted by one:
; corners 1, 2, 5, 6 are right), y is bit 1, z is bit 2. -HALF_SIZE for a 0 bit, +HALF_SIZE for a 1.
.FUNCTION SIDE(n) (HALF_SIZE * (2 * ((n) & 1) - 1))

CubeX:
    .REPEAT 8 INDEX i
        .DW SIDE((i + 1) >> 1)
    .ENDR
CubeY:
    .REPEAT 8 INDEX i
        .DW SIDE(i >> 1)
    .ENDR
CubeZ:
    .REPEAT 8 INDEX i
        .DW SIDE(i >> 2)
    .ENDR

; The 12 edges, as pairs of corners (0..7): the bottom square (0-3), the top square (4-7) and the
; four pillars between them. Corner i + 1 follows corner i round a square.
EdgeStart:
    .REPEAT 12 INDEX i
        .IF i < 8
            .DB i
        .ELSE
            .DB i - 8
        .ENDIF
    .ENDR
EdgeEnd:
    .REPEAT 12 INDEX i
        .IF i < 8
            .DB (i & 4) + ((i + 1) & 3)
        .ELSE
            .DB i - 4
        .ENDIF
    .ENDR

; 256-entry Signed 8.8 Fixed-Point Sine Table: sin(i * 2*pi / 256) * 256, worked out by the
; assembler's own sin(). `round` goes to the nearest whole number, which is what the hand-made
; tables of the ca65 and asar versions hold (ca65 has no sin, and asar's cuts the fraction off).
SinTable:
    .REPEAT 256 INDEX i
        .DW round(sin(i * 2 * 3.14159265358979 / 256) * 256)
    .ENDR

ProgramEnd:
.ASSERT ProgramEnd <= $2800
.ENDS
.DEFINE ProjX $25B3   ; 16 bytes, not in the file (the native version's .bss)
.DEFINE ProjY $25C3   ; 16 bytes, not in the file (the native version's .bss)
.ASSERT ProgramEnd == $25B3
