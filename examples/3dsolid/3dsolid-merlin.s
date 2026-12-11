* ============================================================================
* Apple IIgs 3D Solid Cube Demo (Merlin 32 syntax)
* ============================================================================
* A rotating cube with six differently coloured solid faces. Faces that point away from the viewer
* are not drawn (back-face culling: the sign of the 2D cross product of two edges of the projected
* face tells which way it faces). Each visible face is filled with horizontal runs of pixels, one
* per scanline.
*
*   as65c816 build 3dsolid-merlin.s --no-project --dialect merlin -o out.bin
* (The same file builds with the real merlin32.) A ProDOS BIN image: load address $2000, direct
* page at $00.
*
* What the language does here: columns say what is a label, an opcode and an operand; DUM names the
* direct page; MAC macros with ]1, ]2 arguments, nested, and ]LABELS that belong to the macro;
* :labels belong to the label above them; LUP repeats code; REP and SEP set the register widths as
* Merlin reads them in order (so a label reached by a branch gets an MX line where the branch had
* a different width); and `>` takes a long address. Merlin has no precedence and no functions, so
* the corners, the edges and the sine table were worked out beforehand and are written as data
* (sin(i * 2pi/256) * 256, to the nearest whole number). The native, asar, ca65 and WLA-DX
* versions assemble to the same bytes.
* ============================================================================

* ----------------------------------------------------------------------------
* Hardware Registers & Memory Map
* ----------------------------------------------------------------------------
KBD      EQU   $E0C000
KBDSTRB  EQU   $E0C010
RDVBLBAR EQU   $E0C019
NEWVIDEO EQU   $E0C029
SHADOW   EQU   $E0C035
SHR_BASE EQU   $E12000
SHR_SCB  EQU   $E19D00
SHR_PAL  EQU   $E19E00

CENTRE_X EQU   160                      ; The middle of the 320 x 200 screen
CENTRE_Y EQU   100
HALF_SIZE EQU   45                      ; Half the width of the cube

* ----------------------------------------------------------------------------
* Zero Page / Direct Page Variables ($00 - $59)
* ----------------------------------------------------------------------------
         DUM   $00                      ; the direct page

* 3D Rotation Angles (0-255 represents 0-360 degrees)
ang_x    DS    1
ang_y    DS    1
ang_z    DS    1

* Angular Velocities (signed 8-bit)
vel_x    DS    1
vel_y    DS    1
vel_z    DS    1

* Frame counter & PRNG state
frame_cnt DS    2
rng_seed DS    2

* 3D Math Working Registers (16-bit)
cur_x    DS    2
cur_y    DS    2
cur_z    DS    2
tmp_a    DS    2
tmp_b    DS    2
sin_val  DS    2
cos_val  DS    2

* Edge walker: one projected edge, and how far along it we are
line_x0  DS    2
line_y0  DS    2
line_x1  DS    2
line_y1  DS    2
dx       DS    2
dy       DS    2
sx       DS    2
errv     DS    2
last_row DS    2

* Face drawing
draw_col DS    2                        ; Colour index of the face (1-6)
col_byte DS    2                        ; The colour in both nibbles of a byte (two pixels)
face_i   DS    2                        ; Offset of the current face in FaceVerts (4 per face)
edge_n   DS    2                        ; Which of the face's four edges
ymin     DS    2                        ; Topmost and bottommost scanlines of the face
ymax     DS    2
row      DS    2                        ; Scanline being filled
va_x     DS    2                        ; First three projected corners of the face...
va_y     DS    2
vb_x     DS    2
vb_y     DS    2
vc_x     DS    2
vc_y     DS    2
e1x      DS    2                        ; ...and the two edges between them
e1y      DS    2
e2x      DS    2
e2y      DS    2
mul_a    DS    2                        ; MulS working registers
mul_b    DS    2
prod_a   DS    2
mask_l   DS    2                        ; Which nibbles of the first and last byte of a run are painted
mask_r   DS    2
pmask    DS    2
old      DS    2

* ----------------------------------------------------------------------------
* Macro: FetchPoint
* Y = offset into FaceVerts of a corner; fetch its projected position.
* ----------------------------------------------------------------------------
         DEND
FETCHPOINT MAC
         LDA   FaceVerts,y
         AND   #$00FF
         ASL
         TAX
         LDA   ProjX,x
         STA   ]1
         LDA   ProjY,x
         STA   ]2
         <<<

* ----------------------------------------------------------------------------
* Macros (all 16-bit unless it says otherwise)
* ----------------------------------------------------------------------------
NEG      MAC                            ; A = -A
         EOR   #$FFFF
         INC
         <<<

ASL_N    MAC                            ; shift A left `count` times
         LUP   ]1
         ASL
         --^
         <<<

ASR      MAC                            ; shift A right, keeping the sign
         CMP   #$8000
         ROR
         <<<

ABS16    MAC                            ; var = |var|
         LDA   ]1
         BPL   *+8
         NEG
         STA   ]1
         <<<

MUL16    MAC                            ; A = value * trig / 256 (trig is 8.8 fixed point)
         LDA   ]1
         LDX   ]2
         JSR   Mul16
         <<<

PRODUCT  MAC                            ; A = lhs * rhs (low 16 bits)
         LDA   ]1
         LDX   ]2
         JSR   MulS
         <<<

MINUS    MAC                            ; A = lhs - rhs
         LDA   ]1
         SEC
         SBC   ]2
         <<<

DIFF     MAC                            ; dest = lhs - rhs
         MINUS ]2;]3
         STA   ]1
         <<<

SWAP_WORDS MAC                          ; exchange two words of memory
         LDX   ]1
         LDA   ]2
         STA   ]1
         STX   ]2
         <<<

CLEAR_WORDS MAC                         ; fill `bytes` bytes at dest (in bank $E1) with 0
         LDX   #$0000
         LDA   #$0000
]LOOP    STA   >]1,x
         INX
         INX
         CPX   #]2
         BCC   ]LOOP
         <<<

* Turn (u, v) by `angle`:  u' = u cos - v sin,  v' = u sin + v cos
ROTATE   MAC
         LDA   ]1
         AND   #$00FF
         JSR   GetSinCos                ; sin_val and cos_val (8.8 fixed point)
         MUL16 ]2;cos_val
         STA   tmp_a
         MUL16 ]3;sin_val
         STA   tmp_b
         DIFF  tmp_a;tmp_a;tmp_b        ; tmp_a = the new u
         MUL16 ]2;sin_val
         STA   tmp_b
         MUL16 ]3;cos_val
         CLC
         ADC   tmp_b
         STA   ]3                       ; v = the new v
         LDA   tmp_a
         STA   ]2
         <<<

* Weak perspective: dest[Y] = centre + coord + (coord * cur_z) / 512
PROJECT  MAC
         LDA   cur_z
         ASL                            ; Scale Z to 8.8 fraction for perspective factor
         TAX
         LDA   ]1
         JSR   Mul16                    ; A = (coord * cur_z * 2) >> 8 = (coord * cur_z) / 128
         ASR                            ; Divide by 4 for subtle depth foreshortening
         ASR
         CLC
         ADC   ]1
         CLC
         ADC   #]2
         STA   ]3,y
         <<<

* Add an angular velocity to an angle (8-bit)
ADVANCE  MAC
         LDA   ]1
         CLC
         ADC   ]2
         STA   ]1
         <<<

* A new random angular velocity between -4 and +3 (8-bit)
NEW_VELOCITY MAC
         JSR   NextRand
         SEP   #$20
         AND   #$07
         SEC
         SBC   #$04
         STA   ]1
         <<<

* ----------------------------------------------------------------------------
* Program Code (Loaded at $002000)
* ----------------------------------------------------------------------------
         ORG   $2000

Start
         CLC
         XCE                            ; Switch from 6502 emulation to native 65c816 mode
         REP   #$30                     ; 16-bit A, X, Y

* Set up clean stack and Direct Page
         LDA   #$01FF
         TCS
         LDA   #$0000
         TCD

* Initialize variables
         STZ   ang_x
         STZ   ang_y
         STZ   frame_cnt
         LDA   #$ACE1                   ; Non-zero seed for LFSR PRNG
         STA   rng_seed

         SEP   #$20                     ; 8-bit A
         LDA   #2
         STA   vel_x
         LDA   #3
         STA   vel_y
         LDA   #1
         STA   vel_z

* Enable Super Hi-Res Mode, then empty the span tables
         JSR   InitSHR
         JSR   InitSpans

* ----------------------------------------------------------------------------
* Main Animation Loop
* ----------------------------------------------------------------------------
MainLoop
* 1. Rotate and project the eight corners while the screen is still showing
* the previous frame
         JSR   ProjectVertices

* 2. Wait for Vertical Blank (prevents flicker & caps at 60 FPS)
         SEP   #$20
:WaitVBL1
         LDA   >RDVBLBAR
         BMI   :WaitVBL1                ; Wait until VBL ends if currently in VBL
:WaitVBL2
         LDA   >RDVBLBAR
         BPL   :WaitVBL2                ; Wait until next VBL starts

* 3. Wipe the screen and paint the visible faces
         JSR   ClearScreen
         JSR   DrawFaces

* 4. Check for keypress to exit cleanly back to ProDOS
         SEP   #$20
         LDA   >KBD
         BMI   :Exit

* 5. Update angles & occasionally randomize rotation speeds
         JSR   UpdateRotation
         BRA   MainLoop

:Exit
         STA   >KBDSTRB
         JSR   CleanupSHR               ; Restore classic text mode & exit
         SEC
         XCE                            ; Back to 6502 emulation mode
         JSR   $BF00                    ; ProDOS 8: QUIT, back to the program that started this one
         DFB   $65
         DA    QuitParms
QuitParms
         DFB   4,0,0,0,0,0,0

* ============================================================================
* InitSHR: Enable 320x200 Super Hi-Res Graphics & Set Palette
* ============================================================================
InitSHR
         SEP   #$20
* Enable SHR display ($80) and Linearize SHR memory ($40) -> $C0
         LDA   #$C0
         STA   >NEWVIDEO

* Ensure Bank $E1 shadowing is enabled (clear bit 3 of SHADOW)
         LDA   >SHADOW
         AND   #$F7
         STA   >SHADOW

* Set all 200 Scanline Control Bytes (SCB) to $00
* ($00 = 320 mode, 16 colors, palette 0, no fill, no interrupt)
         REP   #$30
         CLEAR_WORDS SHR_SCB;200

* Set Palette 0 colors 0-6 (Format: $0RGB, 4 bits per channel)
         LDX   #$0000
:Palette
         LDA   PaletteData,x
         STA   >SHR_PAL,x
         INX
         INX
         CPX   #14
         BCC   :Palette
         JMP   ClearScreen

* ============================================================================
* ClearScreen: Fill the 32,000-byte pixel buffer ($E12000 - $E19CFF) with colour 0
* ============================================================================
ClearScreen
         REP   #$30
         CLEAR_WORDS SHR_BASE;32000
         RTS

* ============================================================================
* CleanupSHR: Turn off SHR and return to Text Mode
* ============================================================================
CleanupSHR
         SEP   #$20
         LDA   #$01                     ; Standard Apple II video mode
         STA   >NEWVIDEO
         RTS

* ============================================================================
* InitSpans: Every scanline starts empty: left end beyond the right edge of
* the screen, right end at 0 (SpanL > SpanR means "nothing here")
* ============================================================================
InitSpans
         REP   #$30
         LDX   #398                     ; Last of 200 words
         LDA   #$FFFF
:Empty
         STA   SpanL,x
         STZ   SpanR,x
         DEX
         DEX
         BPL   :Empty
         RTS

* ============================================================================
* UpdateRotation: Advance angles and randomize velocities every 128 frames
* ============================================================================
UpdateRotation
         SEP   #$20
         ADVANCE ang_x;vel_x
         ADVANCE ang_y;vel_y
         ADVANCE ang_z;vel_z

         REP   #$20
         INC   frame_cnt
         LDA   frame_cnt
         AND   #$007F                   ; Every 128 frames (~2.1 seconds)
         BNE   :Done

* Pick new random angular velocities between -4 and +3
         NEW_VELOCITY vel_x
         NEW_VELOCITY vel_y
         NEW_VELOCITY vel_z
         REP   #$20                     ; 16-bit A on this path too, as on the branch to @Done

:Done
         RTS

* 16-bit Galois LFSR Pseudo-Random Number Generator
NextRand
         REP   #$20
         LDA   rng_seed
         LSR
         BCC   :NoXor
         EOR   #$B400
:NoXor
         STA   rng_seed
         RTS

* ============================================================================
* ProjectVertices: Rotate all 8 cube vertices around X, Y, Z and project to 2D
* ============================================================================
ProjectVertices
         REP   #$30
         LDY   #$0000                   ; Vertex index * 2 (0, 2, 4 ... 14)

:VertexLoop
* Load initial vertex (X, Y, Z)
         LDA   CubeX,y
         STA   cur_x
         LDA   CubeY,y
         STA   cur_y
         LDA   CubeZ,y
         STA   cur_z

* --- Rotate around X-axis (y and z) ---
         ROTATE ang_x;cur_y;cur_z

* --- Rotate around Y-axis (z and x) ---
         ROTATE ang_y;cur_z;cur_x

* --- Rotate around Z-axis (x and y) ---
         ROTATE ang_z;cur_x;cur_y

* --- Weak Perspective Projection ---
* ScreenX = 160 + cur_x + (cur_x * cur_z) / 512
* ScreenY = 100 + cur_y + (cur_y * cur_z) / 512
         PROJECT cur_x;CENTRE_X;ProjX
         PROJECT cur_y;CENTRE_Y;ProjY
         INY
         INY
         CPY   #16
         BCS   :DoneProj
         JMP   :VertexLoop
:DoneProj
         RTS

* GetSinCos: Input A = angle (0..255), Output sin_val & cos_val (signed 16-bit)
GetSinCos
         PHY
         ASL                            ; Word index
         TAX
         LDA   SinTable,x
         STA   sin_val
         TXA
         CLC
         ADC   #128                     ; +64 entries (90 degrees) for cosine
         AND   #$01FE
         TAX
         LDA   SinTable,x
         STA   cos_val
         PLY
         RTS

* Mul16: Signed 16-bit * 8.8 Fixed-Point Multiply -> (A * X) >> 8
* Preserves Y and every variable but mul_a / mul_b. Input: A = coord, X = trig (8.8
* fixed, |X| <= 256). Output: A = result
Mul16
         PHY
         STA   mul_a                    ; Save multiplicand
         STX   mul_b                    ; Save multiplier
* Determine sign of result
         EOR   mul_b
         PHP                            ; Save N flag (sign of product)
         ABS16 mul_a
         ABS16 mul_b
         LDA   #$0000                   ; Accumulator
         LDY   #9                       ; The multiplier has at most 9 bits (|X| <= 256)
:MulLoop
         LSR   mul_b                    ; Next multiplier bit into Carry
         BCC   :NoAdd
         CLC
         ADC   mul_a
:NoAdd
         ASL   mul_a
         DEY
         BNE   :MulLoop
         XBA                            ; The product is below 65536: divide it by 256 by
         AND   #$00FF                   ; keeping only its high byte
* Restore sign
         PLP
         BPL   :DoneMul
         NEG
:DoneMul
         PLY
         RTS

* ============================================================================
* DrawFaces: Paint every face that points towards the viewer
* ============================================================================
DrawFaces
         REP   #$30
         LDY   #$0000                   ; Offset of the face in FaceVerts (0, 4, 8 ... 20)
:Face
         STY   face_i

* Back-face culling. Take the first three corners A, B, C of the face
* (listed counter-clockwise as seen from outside the cube), and the
* edges e1 = B - A and e2 = C - B. Seen from the front the turn from
* e1 to e2 is clockwise on the screen (the Y axis points down), so
* the cross product e1.x*e2.y - e1.y*e2.x is positive. A face turned
* away has a negative one, and a face seen edge-on has zero.
         FETCHPOINT va_x;va_y
         INY
         FETCHPOINT vb_x;vb_y
         INY
         FETCHPOINT vc_x;vc_y

         DIFF  e1x;vb_x;va_x
         DIFF  e1y;vb_y;va_y
         DIFF  e2x;vc_x;vb_x
         DIFF  e2y;vc_y;vb_y

         PRODUCT e1x;e2y
         STA   prod_a
         PRODUCT e1y;e2x
         STA   tmp_a
         MINUS prod_a;tmp_a             ; A = cross product (small enough not to overflow)
         BEQ   :Hidden
         BMI   :Hidden

* Face number + 1 is its colour (1-6); col_byte holds it in both nibbles
         LDA   face_i
         LSR
         LSR
         INC
         STA   draw_col
         ASL_N 4
         ORA   draw_col
         STA   col_byte

* Walk the four edges, noting for each scanline how far left and right
* the face reaches
         LDA   #$7FFF
         STA   ymin
         STZ   ymax
         STZ   edge_n
:Edge
         LDA   face_i
         CLC
         ADC   edge_n
         TAY
         FETCHPOINT line_x0;line_y0     ; Start of the edge
         LDA   edge_n
         INC
         AND   #$0003                   ; The edge from the fourth corner goes back to the first
         CLC
         ADC   face_i
         TAY
         FETCHPOINT line_x1;line_y1     ; End of the edge
         JSR   AddEdge
         INC   edge_n
         LDA   edge_n
         CMP   #4
         BCC   :Edge

         JSR   FillSpans
:Hidden
         LDA   face_i
         CLC
         ADC   #4
         TAY
         CPY   #24
         BCS   :AllDone
         JMP   :Face                    ; (too far for a branch)
:AllDone
         RTS

* ============================================================================
* MulS: A = A * X (signed 16-bit; the low 16 bits of a product are the same
* whether the operands are signed or not). Preserves Y.
* ============================================================================
MulS
         STA   mul_a
         STX   mul_b
         LDA   #$0000
         LDX   #16
:Bit
         LSR   mul_b                    ; Next bit of the multiplier into Carry
         BCC   :NoAdd
         CLC
         ADC   mul_a
:NoAdd
         ASL   mul_a
         DEX
         BNE   :Bit
         RTS

* ============================================================================
* AddEdge: Walk the edge (line_x0, line_y0) - (line_x1, line_y1) one scanline at
* a time (Bresenham), widening SpanL / SpanR of each scanline it crosses.
* Also widens ymin / ymax.
* ============================================================================
AddEdge
         LDA   line_y1
         CMP   line_y0
         BCS   :Ordered
         SWAP_WORDS line_x0;line_x1     ; Swap the ends so that the edge runs downwards
         SWAP_WORDS line_y0;line_y1
:Ordered
         LDA   line_y0
         CMP   ymin
         BCS   :TopKnown
         STA   ymin
:TopKnown
         LDA   line_y1
         CMP   ymax
         BCC   :BottomKnown
         STA   ymax
:BottomKnown
         SEC
         SBC   line_y0
         STA   dy                       ; Scanlines to cross
         LDA   line_y1
         ASL
         STA   last_row                 ; Word offset of the last scanline

* dx = abs(x1 - x0), sx = direction in which x moves
         LDA   line_x1
         SEC
         SBC   line_x0
         BPL   :Rightwards
         EOR   #$FFFF
         INC
         STA   dx
         LDA   #$FFFF
         BRA   :StoreSx
:Rightwards
         STA   dx
         LDA   #$0001
:StoreSx
         STA   sx
         STZ   errv
         LDA   line_y0
         ASL
         TAY                            ; Y = word offset of the current scanline
:Scanline
         JSR   RecordX
         CPY   last_row
         BEQ   :LastRow
         LDA   errv
         CLC
         ADC   dx
:Shift
         CMP   dy                       ; Moved across a whole pixel of x yet?
         BCC   :Shifted
         SBC   dy
         STA   errv
         LDA   line_x0
         CLC
         ADC   sx
         STA   line_x0
         JSR   RecordX                  ; A run of pixels on one scanline all count
         LDA   errv
         BRA   :Shift
:Shifted
         STA   errv
         INY
         INY
         BRA   :Scanline
:LastRow
         LDA   line_x1                  ; Always finish exactly on the end point
         STA   line_x0
* (falls into RecordX)

* RecordX: Widen the span of the scanline at word offset Y to include line_x0
RecordX
         LDA   line_x0
         CMP   SpanL,y
         BCS   :LeftKnown
         STA   SpanL,y
:LeftKnown
         CMP   SpanR,y
         BCC   :RightKnown
         STA   SpanR,y
:RightKnown
         RTS

* ============================================================================
* FillSpans: Paint scanlines ymin..ymax from the span tables, emptying the
* tables again as it goes
* ============================================================================
FillSpans
         LDA   ymin
         STA   row
:Row
         ASL
         TAY
         LDA   SpanL,y
         STA   line_x0
         LDA   SpanR,y
         STA   line_x1
         LDA   #$FFFF
         STA   SpanL,y
         LDA   #$0000
         STA   SpanR,y
         LDA   line_x1
         CMP   line_x0
         BCC   :NextRow                 ; Nothing on this scanline
         JSR   PaintSpan
:NextRow
         INC   row
         LDA   row
         CMP   ymax
         BCC   :Row
         BEQ   :Row
         RTS

* ============================================================================
* PaintSpan: Paint pixels line_x0 .. line_x1 (inclusive) of scanline `row` with
* col_byte. SHR 320-mode layout: 160 bytes per scanline, 2 pixels per byte
* (left pixel in the high nibble). The first and last byte of the run may be
* half painted; the bytes between are stored whole.
* ============================================================================
PaintSpan
* tmp_a = row * 160 = (row * 128) + (row * 32)
         LDA   row
         ASL_N 5
         STA   tmp_a
         ASL_N 2
         CLC
         ADC   tmp_a
         STA   tmp_a

* tmp_b = offset of the first byte; mask_l = which of its nibbles to paint
         LDA   line_x0
         LSR                            ; Carry = 1 if the run starts on a right-hand pixel
         PHP
         CLC
         ADC   tmp_a
         STA   tmp_b
         PLP
         LDA   #$00FF
         BCC   :LeftMask
         LDA   #$000F
:LeftMask
         STA   mask_l

* tmp_a = offset of the last byte; mask_r = which of its nibbles to paint
         LDA   line_x1
         LSR                            ; Carry = 1 if the run ends on a right-hand pixel
         PHP
         CLC
         ADC   tmp_a
         STA   tmp_a
         PLP
         LDA   #$00FF
         BCS   :RightMask
         LDA   #$00F0
:RightMask
         STA   mask_r

         LDX   tmp_b
         SEP   #$20
         CPX   tmp_a
         BNE   :Several
         LDA   mask_l                   ; The whole run is inside one byte
         AND   mask_r
         STA   pmask
         JSR   PaintByte
         BRA   :Done
:Several
         LDA   mask_l
         STA   pmask
         JSR   PaintByte                ; First byte
         INX
         LDA   col_byte
:Middle
         CPX   tmp_a
         BEQ   :LastByte
         STA   >SHR_BASE,x              ; Long addressing into Bank $E1
         INX
         BRA   :Middle
:LastByte
         LDA   mask_r
         STA   pmask
         JSR   PaintByte
:Done
         REP   #$20
         RTS

* PaintByte: In the byte at SHR_BASE + X, the nibbles selected by pmask become col_byte's
PaintByte
         LDA   >SHR_BASE,x
         STA   old
         EOR   col_byte
         AND   pmask
         EOR   old
         STA   >SHR_BASE,x
         RTS

* ============================================================================
* Data Tables (Cube Geometry, Faces, Palette, 256-entry Sine Table)
* ============================================================================
* ---- data ----
* (Worked out beforehand: the native version makes these with .repeat and sin().)
* The 8 corners of a cube centred on (0,0,0), numbered by their bits: bit 0 (shifted by one: corners
* 1, 2, 5, 6 are right) is x, bit 1 is y, bit 2 is z. `-HALF_SIZE` for 0, `+HALF_SIZE` for 1.

CubeX
         DA    $FFD3,$002D,$002D,$FFD3,$FFD3,$002D,$002D,$FFD3
CubeY
         DA    $FFD3,$FFD3,$002D,$002D,$FFD3,$FFD3,$002D,$002D
CubeZ
         DA    $FFD3,$FFD3,$FFD3,$FFD3,$002D,$002D,$002D,$002D

* 6 Faces: four vertex indices each, counter-clockwise seen from outside the cube
FaceVerts
         DFB   4,5,6,7                  ; front  (+Z)  red
         DFB   0,3,2,1                  ; back   (-Z)  green
         DFB   0,4,7,3                  ; left   (-X)  blue
         DFB   1,2,6,5                  ; right  (+X)  yellow
         DFB   0,1,5,4                  ; top    (-Y)  magenta
         DFB   3,7,6,2                  ; bottom (+Y)  cyan

* Palette 0, colours 0-6 ($0RGB): black, red, green, blue, yellow, magenta, cyan
PaletteData
         DA    $000,$F00,$0F0,$00F
         DA    $FF0,$F0F,$0FF

* 256-entry Signed 8.8 Fixed-Point Sine Table: sin(i * 2*pi / 256) * 256, worked out by the
* assembler's own sin(). `round` goes to the nearest whole number, which is what the hand-made
* tables of the ca65 and asar versions hold (ca65 has no sin, and asar's cuts the fraction off).
SinTable
         DA    $0000,$0006,$000D,$0013,$0019,$001F,$0026,$002C
         DA    $0032,$0038,$003E,$0044,$004A,$0050,$0056,$005C
         DA    $0062,$0068,$006D,$0073,$0079,$007E,$0084,$0089
         DA    $008E,$0093,$0098,$009D,$00A2,$00A7,$00AC,$00B1
         DA    $00B5,$00B9,$00BE,$00C2,$00C6,$00CA,$00CE,$00D1
         DA    $00D5,$00D8,$00DC,$00DF,$00E2,$00E5,$00E7,$00EA
         DA    $00ED,$00EF,$00F1,$00F3,$00F5,$00F7,$00F8,$00FA
         DA    $00FB,$00FC,$00FD,$00FE,$00FF,$00FF,$0100,$0100
         DA    $0100,$0100,$0100,$00FF,$00FF,$00FE,$00FD,$00FC
         DA    $00FB,$00FA,$00F8,$00F7,$00F5,$00F3,$00F1,$00EF
         DA    $00ED,$00EA,$00E7,$00E5,$00E2,$00DF,$00DC,$00D8
         DA    $00D5,$00D1,$00CE,$00CA,$00C6,$00C2,$00BE,$00B9
         DA    $00B5,$00B1,$00AC,$00A7,$00A2,$009D,$0098,$0093
         DA    $008E,$0089,$0084,$007E,$0079,$0073,$006D,$0068
         DA    $0062,$005C,$0056,$0050,$004A,$0044,$003E,$0038
         DA    $0032,$002C,$0026,$001F,$0019,$0013,$000D,$0006
         DA    $0000,$FFFA,$FFF3,$FFED,$FFE7,$FFE1,$FFDA,$FFD4
         DA    $FFCE,$FFC8,$FFC2,$FFBC,$FFB6,$FFB0,$FFAA,$FFA4
         DA    $FF9E,$FF98,$FF93,$FF8D,$FF87,$FF82,$FF7C,$FF77
         DA    $FF72,$FF6D,$FF68,$FF63,$FF5E,$FF59,$FF54,$FF4F
         DA    $FF4B,$FF47,$FF42,$FF3E,$FF3A,$FF36,$FF32,$FF2F
         DA    $FF2B,$FF28,$FF24,$FF21,$FF1E,$FF1B,$FF19,$FF16
         DA    $FF13,$FF11,$FF0F,$FF0D,$FF0B,$FF09,$FF08,$FF06
         DA    $FF05,$FF04,$FF03,$FF02,$FF01,$FF01,$FF00,$FF00
         DA    $FF00,$FF00,$FF00,$FF01,$FF01,$FF02,$FF03,$FF04
         DA    $FF05,$FF06,$FF08,$FF09,$FF0B,$FF0D,$FF0F,$FF11
         DA    $FF13,$FF16,$FF19,$FF1B,$FF1E,$FF21,$FF24,$FF28
         DA    $FF2B,$FF2F,$FF32,$FF36,$FF3A,$FF3E,$FF42,$FF47
         DA    $FF4B,$FF4F,$FF54,$FF59,$FF5E,$FF63,$FF68,$FF6D
         DA    $FF72,$FF77,$FF7C,$FF82,$FF87,$FF8D,$FF93,$FF98
         DA    $FF9E,$FFA4,$FFAA,$FFB0,$FFB6,$FFBC,$FFC2,$FFC8
         DA    $FFCE,$FFD4,$FFDA,$FFE1,$FFE7,$FFED,$FFF3,$FFFA

ProjX    EQU   $2701                    ; 16 bytes, not in the file
ProjY    EQU   $2711                    ; 16 bytes, not in the file
SpanL    EQU   $2721                    ; 400 bytes, not in the file
SpanR    EQU   $28B1                    ; 400 bytes, not in the file
