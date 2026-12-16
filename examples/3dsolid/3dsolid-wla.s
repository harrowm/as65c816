.MEMORYMAP
    SLOTSIZE $4000
    DEFAULTSLOT 0
    SLOT 0 $2000
.ENDME
.ROMBANKSIZE $4000
.ROMBANKS 1

; ============================================================================
; Apple IIgs 3D Solid Cube Demo (WLA-DX syntax)
; ============================================================================
; A rotating cube with six differently coloured solid faces. Faces that point
; away from the viewer are not drawn (back-face culling: the sign of the 2D
; cross product of two edges of the projected face tells which way it faces).
; Each visible face is filled with horizontal runs of pixels, one per scanline.
;
; Assemble (a ProDOS BIN image: the program is the start of the file, which loads at $2000, with
; the direct page at $00):
;   as65c816 build 3dsolid-wla.s --no-project --dialect wla -o 3dsolid.bin
; (The same file builds with the real `wla-65816` and `wlalink`.)
;
; What the language does here: .MEMORYMAP puts the program at $2000; .ENUM lays out the direct
; page; .MACRO with \1, \2 writes the work that repeats; .FUNCTION, .REPEAT ... INDEX and .IF build
; the corners, the faces and the whole sine table while assembling; .ASSERT checks the size;
; `+` and `-` labels do the short jumps inside a macro; and .ACCU and .INDEX tell the assembler the
; register widths after each REP and SEP, which WLA does not follow by itself (a label reached by a
; branch needs its width written where the branch had a different one). The native, asar and ca65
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
; Zero Page / Direct Page Variables ($00 - $59)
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

; Edge walker: one projected edge, and how far along it we are
    line_x0    dw
    line_y0    dw
    line_x1    dw
    line_y1    dw
    dx         dw
    dy         dw
    sx         dw
    err        dw
    last_row   dw

; Face drawing
    draw_col   dw              ; Colour index of the face (1-6)
    col_byte   dw              ; The colour in both nibbles of a byte (two pixels)
    face_i     dw              ; Offset of the current face in FaceVerts (4 per face)
    edge_n     dw              ; Which of the face's four edges
    ymin       dw              ; Topmost and bottommost scanlines of the face
    ymax       dw
    row        dw              ; Scanline being filled
    va_x       dw              ; First three projected corners of the face...
    va_y       dw
    vb_x       dw
    vb_y       dw
    vc_x       dw
    vc_y       dw
    e1x        dw              ; ...and the two edges between them
    e1y        dw
    e2x        dw
    e2y        dw
    mul_a      dw              ; MulS working registers
    mul_b      dw
    prod_a     dw
    mask_l     dw              ; Which nibbles of the first and last byte of a run are painted
    mask_r     dw
    pmask      dw
    old        dw

; ----------------------------------------------------------------------------
; Macro: FetchPoint
; Y = offset into FaceVerts of a corner; fetch its projected position.
; ----------------------------------------------------------------------------
.ENDE
.MACRO FetchPoint
    lda.w FaceVerts,y
    and #$00FF
    asl a
    tax
    lda.w ProjX,x
    sta \1
    lda.w ProjY,x
    sta \2
.ENDM

; ----------------------------------------------------------------------------
; Macros (all 16-bit unless it says otherwise)
; ----------------------------------------------------------------------------
.MACRO neg              ; A = -A
    eor #$FFFF
    inc a
.ENDM

.MACRO asl_n            ; shift A left `count` times
    .REPEAT \1
        asl a
    .ENDR
.ENDM

.MACRO asr              ; shift A right, keeping the sign
    cmp #$8000
    ror a
.ENDM

.MACRO abs16            ; var = |var|
    lda \1
    bpl +
    neg
    sta \1
+
.ENDM

.MACRO mul16            ; A = value * trig / 256 (trig is 8.8 fixed point)
    lda \1
    ldx \2
    jsr Mul16
.ENDM

.MACRO product          ; A = lhs * rhs (low 16 bits)
    lda \1
    ldx \2
    jsr MulS
.ENDM

.MACRO minus            ; A = lhs - rhs
    lda \1
    sec
    sbc \2
.ENDM

.MACRO diff             ; dest = lhs - rhs
    minus \2,\3
    sta \1
.ENDM

.MACRO swap_words       ; exchange two words of memory
    ldx \1
    lda \2
    sta \1
    stx \2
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
    diff tmp_a,tmp_a,tmp_b       ; tmp_a = the new u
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
    .ACCU 8
_WaitVBL1:
    lda.l RDVBLBAR
    bmi _WaitVBL1                ; Wait until VBL ends if currently in VBL
_WaitVBL2:
    lda.l RDVBLBAR
    bpl _WaitVBL2                ; Wait until next VBL starts

    ; 3. Wipe the screen and paint the visible faces
    jsr ClearScreen
    jsr DrawFaces

    ; 4. Check for keypress to exit cleanly back to ProDOS
    sep #$20
    .ACCU 8
    lda.l KBD
    bmi _Exit

    ; 5. Update angles & occasionally randomize rotation speeds
    jsr UpdateRotation
    bra MainLoop

_Exit:
    sta.l KBDSTRB
    jsr CleanupSHR               ; Restore classic text mode & exit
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

    ; Set Palette 0 colors 0-6 (Format: $0RGB, 4 bits per channel)
    ldx #$0000
_Palette:
    lda.w PaletteData,x
    sta.l SHR_PAL,x
    inx
    inx
    cpx #14
    bcc _Palette
    jmp ClearScreen

; ============================================================================
; ClearScreen: Fill the 32,000-byte pixel buffer ($E12000 - $E19CFF) with colour 0
; ============================================================================
ClearScreen:
    rep #$30
    .ACCU 16
    .INDEX 16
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
; InitSpans: Every scanline starts empty: left end beyond the right edge of
; the screen, right end at 0 (SpanL > SpanR means "nothing here")
; ============================================================================
InitSpans:
    rep #$30
    .ACCU 16
    .INDEX 16
    ldx #398                     ; Last of 200 words
    lda #$FFFF
_Empty:
    sta.w SpanL,x
    stz.w SpanR,x
    dex
    dex
    bpl _Empty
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
    bne _Done_UpdateRotation

    ; Pick new random angular velocities between -4 and +3
    new_velocity vel_x
    new_velocity vel_y
    new_velocity vel_z
    rep #$20                     ; 16-bit A on this path too, as on the branch to @Done
    .ACCU 16

_Done_UpdateRotation:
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

    ; --- Rotate around X-axis (y and z) ---
    rotate ang_x,cur_y,cur_z

    ; --- Rotate around Y-axis (z and x) ---
    rotate ang_y,cur_z,cur_x

    ; --- Rotate around Z-axis (x and y) ---
    rotate ang_z,cur_x,cur_y

    ; --- Weak Perspective Projection ---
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

; Mul16: Signed 16-bit * 8.8 Fixed-Point Multiply -> (A * X) >> 8
; Preserves Y and every variable but mul_a / mul_b. Input: A = coord, X = trig (8.8
; fixed, |X| <= 256). Output: A = result
Mul16:
    phy
    sta mul_a                    ; Save multiplicand
    stx mul_b                    ; Save multiplier
    ; Determine sign of result
    eor mul_b
    php                          ; Save N flag (sign of product)
    abs16 mul_a
    abs16 mul_b
    lda #$0000                   ; Accumulator
    ldy #9                       ; The multiplier has at most 9 bits (|X| <= 256)
_MulLoop:
    lsr mul_b                    ; Next multiplier bit into Carry
    bcc _NoAdd_Mul16
    clc
    adc mul_a
_NoAdd_Mul16:
    asl mul_a
    dey
    bne _MulLoop
    xba                          ; The product is below 65536: divide it by 256 by
    and #$00FF                   ; keeping only its high byte
    ; Restore sign
    plp
    bpl _DoneMul
    neg
_DoneMul:
    ply
    rts

; ============================================================================
; DrawFaces: Paint every face that points towards the viewer
; ============================================================================
DrawFaces:
    rep #$30
    .ACCU 16
    .INDEX 16
    ldy #$0000                   ; Offset of the face in FaceVerts (0, 4, 8 ... 20)
_Face:
    sty face_i

    ; Back-face culling. Take the first three corners A, B, C of the face
    ; (listed counter-clockwise as seen from outside the cube), and the
    ; edges e1 = B - A and e2 = C - B. Seen from the front the turn from
    ; e1 to e2 is clockwise on the screen (the Y axis points down), so
    ; the cross product e1.x*e2.y - e1.y*e2.x is positive. A face turned
    ; away has a negative one, and a face seen edge-on has zero.
    FetchPoint va_x,va_y
    iny
    FetchPoint vb_x,vb_y
    iny
    FetchPoint vc_x,vc_y

    diff e1x,vb_x,va_x
    diff e1y,vb_y,va_y
    diff e2x,vc_x,vb_x
    diff e2y,vc_y,vb_y

    product e1x,e2y
    sta prod_a
    product e1y,e2x
    sta tmp_a
    minus prod_a,tmp_a           ; A = cross product (small enough not to overflow)
    beq _Hidden
    bmi _Hidden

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
_Edge:
    lda face_i
    clc
    adc edge_n
    tay
    FetchPoint line_x0,line_y0   ; Start of the edge
    lda edge_n
    inc a
    and #$0003                   ; The edge from the fourth corner goes back to the first
    clc
    adc face_i
    tay
    FetchPoint line_x1,line_y1   ; End of the edge
    jsr AddEdge
    inc edge_n
    lda edge_n
    cmp #4
    bcc _Edge

    jsr FillSpans
_Hidden:
    lda face_i
    clc
    adc #4
    tay
    cpy #24
    bcs _AllDone
    jmp _Face                    ; (too far for a branch)
_AllDone:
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
_Bit:
    lsr mul_b                    ; Next bit of the multiplier into Carry
    bcc _NoAdd_MulS
    clc
    adc mul_a
_NoAdd_MulS:
    asl mul_a
    dex
    bne _Bit
    rts

; ============================================================================
; AddEdge: Walk the edge (line_x0, line_y0) - (line_x1, line_y1) one scanline at
; a time (Bresenham), widening SpanL / SpanR of each scanline it crosses.
; Also widens ymin / ymax.
; ============================================================================
AddEdge:
    lda line_y1
    cmp line_y0
    bcs _Ordered
    swap_words line_x0,line_x1   ; Swap the ends so that the edge runs downwards
    swap_words line_y0,line_y1
_Ordered:
    lda line_y0
    cmp ymin
    bcs _TopKnown
    sta ymin
_TopKnown:
    lda line_y1
    cmp ymax
    bcc _BottomKnown
    sta ymax
_BottomKnown:
    sec
    sbc line_y0
    sta dy                       ; Scanlines to cross
    lda line_y1
    asl a
    sta last_row                 ; Word offset of the last scanline

    ; dx = abs(x1 - x0), sx = direction in which x moves
    lda line_x1
    sec
    sbc line_x0
    bpl _Rightwards
    eor #$FFFF
    inc a
    sta dx
    lda #$FFFF
    bra _StoreSx
_Rightwards:
    sta dx
    lda #$0001
_StoreSx:
    sta sx
    stz err
    lda line_y0
    asl a
    tay                          ; Y = word offset of the current scanline
_Scanline:
    jsr RecordX
    cpy last_row
    beq _LastRow
    lda err
    clc
    adc dx
_Shift:
    cmp dy                       ; Moved across a whole pixel of x yet?
    bcc _Shifted
    sbc dy
    sta err
    lda line_x0
    clc
    adc sx
    sta line_x0
    jsr RecordX                  ; A run of pixels on one scanline all count
    lda err
    bra _Shift
_Shifted:
    sta err
    iny
    iny
    bra _Scanline
_LastRow:
    lda line_x1                  ; Always finish exactly on the end point
    sta line_x0
    ; (falls into RecordX)

; RecordX: Widen the span of the scanline at word offset Y to include line_x0
RecordX:
    lda line_x0
    cmp SpanL,y
    bcs _LeftKnown
    sta.w SpanL,y
_LeftKnown:
    cmp SpanR,y
    bcc _RightKnown
    sta.w SpanR,y
_RightKnown:
    rts

; ============================================================================
; FillSpans: Paint scanlines ymin..ymax from the span tables, emptying the
; tables again as it goes
; ============================================================================
FillSpans:
    lda ymin
    sta row
_Row:
    asl a
    tay
    lda.w SpanL,y
    sta line_x0
    lda.w SpanR,y
    sta line_x1
    lda #$FFFF
    sta.w SpanL,y
    lda #$0000
    sta.w SpanR,y
    lda line_x1
    cmp line_x0
    bcc _NextRow                 ; Nothing on this scanline
    jsr PaintSpan
_NextRow:
    inc row
    lda row
    cmp ymax
    bcc _Row
    beq _Row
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
    lsr a                        ; Carry = 1 if the run starts on a right-hand pixel
    php
    clc
    adc tmp_a
    sta tmp_b
    plp
    lda #$00FF
    bcc _LeftMask
    lda #$000F
_LeftMask:
    sta mask_l

    ; tmp_a = offset of the last byte; mask_r = which of its nibbles to paint
    lda line_x1
    lsr a                        ; Carry = 1 if the run ends on a right-hand pixel
    php
    clc
    adc tmp_a
    sta tmp_a
    plp
    lda #$00FF
    bcs _RightMask
    lda #$00F0
_RightMask:
    sta mask_r

    ldx tmp_b
    sep #$20
    .ACCU 8
    cpx tmp_a
    bne _Several
    lda mask_l                   ; The whole run is inside one byte
    and mask_r
    sta pmask
    jsr PaintByte
    bra _Done_PaintSpan
_Several:
    lda mask_l
    sta pmask
    jsr PaintByte                ; First byte
    inx
    lda col_byte
_Middle:
    cpx tmp_a
    beq _LastByte
    sta.l SHR_BASE,x ; Long addressing into Bank $E1
    inx
    bra _Middle
_LastByte:
    lda mask_r
    sta pmask
    jsr PaintByte
_Done_PaintSpan:
    rep #$20
    .ACCU 16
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
; ---- data ----
; The 8 corners of a cube centred on (0,0,0), numbered by their bits: bit 0 (shifted by one: corners
; 1, 2, 5, 6 are right) is x, bit 1 is y, bit 2 is z. `-HALF_SIZE` for 0, `+HALF_SIZE` for 1.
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

; 6 Faces: four vertex indices each, counter-clockwise seen from outside the cube
FaceVerts:
    .DB 4, 5, 6, 7              ; front  (+Z)  red
    .DB 0, 3, 2, 1              ; back   (-Z)  green
    .DB 0, 4, 7, 3              ; left   (-X)  blue
    .DB 1, 2, 6, 5              ; right  (+X)  yellow
    .DB 0, 1, 5, 4              ; top    (-Y)  magenta
    .DB 3, 7, 6, 2              ; bottom (+Y)  cyan

; Palette 0, colours 0-6 ($0RGB): black, red, green, blue, yellow, magenta, cyan
.FUNCTION RGB(r, g, b) (((r) << 8) | ((g) << 4) | (b))
PaletteData:
    .DW RGB(0, 0, 0), RGB(15, 0, 0), RGB(0, 15, 0), RGB(0, 0, 15)
    .DW RGB(15, 15, 0), RGB(15, 0, 15), RGB(0, 15, 15)

; 256-entry Signed 8.8 Fixed-Point Sine Table: sin(i * 2*pi / 256) * 256, worked out by the
; assembler's own sin(). `round` goes to the nearest whole number, which is what the hand-made
; tables of the ca65 and asar versions hold (ca65 has no sin, and asar's cuts the fraction off).
SinTable:
    .REPEAT 256 INDEX i
        .DW round(sin(i * 2 * 3.14159265358979 / 256) * 256)
    .ENDR
ProgramEnd:
.ENDS
.DEFINE ProjX $2701   ; 16 bytes, not in the file (the native version's .bss)
.DEFINE ProjY $2711   ; 16 bytes, not in the file (the native version's .bss)
.DEFINE SpanL $2721   ; 400 bytes, not in the file (the native version's .bss)
.DEFINE SpanR $28B1   ; 400 bytes, not in the file (the native version's .bss)
.ASSERT ProgramEnd == $2701
