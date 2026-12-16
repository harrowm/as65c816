* ============================================================================
* Apple IIgs 3D Wireframe Cube Demo (Merlin 32 syntax)
* ============================================================================
* A rotating wireframe cube on the Super Hi-Res screen, redrawn every frame, until a key.
*
*   as65c816 build 3dcube-merlin.s --no-project --dialect merlin -o out.bin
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
* Direct Page Variables: a struct whose offsets are the addresses ($00 - $7F)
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

* Bresenham Line Drawing Variables
line_x0  DS    2
line_y0  DS    2
line_x1  DS    2
line_y1  DS    2
dx       DS    2
dy       DS    2
sx       DS    2
sy       DS    2
errv     DS    2
e2       DS    2
draw_col DS    1                        ; Color index (0-15)
         DEND

* ----------------------------------------------------------------------------
* Macros (all 16-bit unless it says otherwise)
* ----------------------------------------------------------------------------
ASL_N    MAC                            ; shift A left `count` times
         LUP   ]1
         ASL
         --^
         <<<

ASR      MAC                            ; shift A right, keeping the sign
         CMP   #$8000
         ROR
         <<<

MUL16    MAC                            ; A = value * trig / 256 (trig is 8.8 fixed point)
         LDA   ]1
         LDX   ]2
         JSR   Mul16
         <<<

MINUS    MAC                            ; A = lhs - rhs
         LDA   ]1
         SEC
         SBC   ]2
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
         MINUS tmp_a;tmp_b
         STA   tmp_a                    ; tmp_a = the new u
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

* Wait for Vertical Blank (prevents flicker & caps at 60 FPS)
WAIT_FOR_VBL MAC
         SEP   #$20
]IN_VBL
         LDA   >RDVBLBAR
         BMI   ]IN_VBL                  ; Wait until VBL ends if currently in VBL
]WAIT
         LDA   >RDVBLBAR
         BPL   ]WAIT                    ; Wait until next VBL starts
         <<<

DRAW_IN  MAC                            ; draw the cube in this colour (0 erases it); 8-bit A
         LDA   #]1
         STA   draw_col
         JSR   DrawCube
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

* The projected position of a corner of an edge: edge table[Y] -> (x, y)
FETCH_END MAC
         LDA   ]1,y
         AND   #$00FF
         ASL
         TAX
         LDA   ProjX,x
         STA   ]2
         LDA   ProjY,x
         STA   ]3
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

* Enable Super Hi-Res Mode
         JSR   InitSHR

* The first pass round the loop erases the previous cube: give it one to erase (ProjX and
* ProjY are not in the file, so they hold whatever the machine had there)
         JSR   ProjectVertices

* ----------------------------------------------------------------------------
* Main Animation Loop
* ----------------------------------------------------------------------------
MainLoop
         WAIT_FOR_VBL                   ; 1. wait for the screen
         DRAW_IN 0                      ; 2. erase the previous cube (colour 0 is black)
         JSR   UpdateRotation           ; 3. update angles & occasionally randomize speeds
         JSR   ProjectVertices          ; 4. project the 8 vertices to 2D screen coordinates
         SEP   #$20
         DRAW_IN 1                      ; 5. draw the new cube (colour 1 is bright cyan)

* 6. Check for keypress to exit cleanly back to ProDOS
         SEP   #$20
         LDA   >KBD
         BPL   MainLoop
         STA   >KBDSTRB

* Restore classic text mode & exit
         JSR   CleanupSHR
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

* Set Palette 0 Colors (Format: $0RGB, 4 bits per channel)
         LDA   #$000                    ; Color 0: Black (Background)
         STA   >SHR_PAL
         LDA   #$3EF                    ; Color 1: Bright Cyan (Cube Wireframe)
         STA   >SHR_PAL+2

* Clear the 32,000-byte pixel buffer ($E12000 - $E19CFF)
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

         ROTATE ang_x;cur_y;cur_z       ; around the X axis (Y and Z turn)
         ROTATE ang_y;cur_z;cur_x       ; around the Y axis (Z and X turn)
         ROTATE ang_z;cur_x;cur_y       ; around the Z axis (X and Y turn)

* Weak Perspective Projection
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
* The turn is done for every corner of every frame, so it has a budget: `cycles_max` is the most the
* code from a label to its `rts` can take (the fewest is `cycles`). Over it, the build stops.
* (the native version asserts here: GetSinCos has got slower)

* Mul16: Signed 16-bit * 8.8 Fixed-Point Multiply -> (A * X) >> 8
* Preserves Y and every variable but dx / dy (the line drawing variables, idle
* while projecting). Input: A = coord, X = trig (8.8 fixed, |X| <= 256).
* Output: A = result
Mul16
         PHY
         STA   dx                       ; Save multiplicand
         STX   dy                       ; Save multiplier
* Determine sign of result
         EOR   dy
         PHP                            ; Save N flag (sign of product)
* Abs(A)
         LDA   dx
         BPL   :PosA
         EOR   #$FFFF
         INC
         STA   dx
:PosA
* Abs(X)
         LDA   dy
         BPL   :PosX
         EOR   #$FFFF
         INC
         STA   dy
:PosX
         LDA   #$0000                   ; Accumulator
         LDY   #9                       ; The multiplier has at most 9 bits (|X| <= 256)
:MulLoop
         LSR   dy                       ; Next multiplier bit into Carry
         BCC   :NoAdd
         CLC
         ADC   dx
:NoAdd
         ASL   dx
         DEY
         BNE   :MulLoop
         XBA                            ; The product is below 65536: divide it by 256 by
         AND   #$00FF                   ; keeping only its high byte
* Restore sign
         PLP
         BPL   :DoneMul
         EOR   #$FFFF
         INC
:DoneMul
         PLY
         RTS

* ============================================================================
* DrawCube: Iterate through all 12 edges and draw lines
* ============================================================================
DrawCube
         REP   #$30
         LDY   #$0000                   ; Edge index (0..11)
:EdgeLoop
         FETCH_END EdgeStart;line_x0;line_y0 ; Get Start Vertex
         FETCH_END EdgeEnd;line_x1;line_y1 ; Get End Vertex
         PHY
         JSR   DrawLine
         PLY
         INY
         CPY   #12
         BCC   :EdgeLoop
         RTS

* ============================================================================
* DrawLine: 16-bit Bresenham Line Algorithm for 320x200 (4bpp) SHR Buffer
* ============================================================================
DrawLine
         REP   #$30
* dx = abs(x1 - x0), sx = (x0 < x1) ? 1 : -1
         LDA   line_x1
         SEC
         SBC   line_x0
         BPL   :DxPos
         EOR   #$FFFF
         INC
         STA   dx
         LDA   #$FFFF                   ; sx = -1
         STA   sx
         BRA   :CalcDy
:DxPos
         STA   dx
         LDA   #$0001                   ; sx = 1
         STA   sx
:CalcDy
* dy = -abs(y1 - y0), sy = (y0 < y1) ? 1 : -1
         LDA   line_y1
         SEC
         SBC   line_y0
         BPL   :DyPos
         STA   dy                       ; Already negative!
         LDA   #$FFFF                   ; sy = -1
         STA   sy
         BRA   :InitErr
:DyPos
         EOR   #$FFFF
         INC
         STA   dy                       ; Make negative
         LDA   #$0001                   ; sy = 1
         STA   sy
:InitErr
         LDA   dx
         CLC
         ADC   dy
         STA   errv
:PixelLoop
         JSR   PlotPixel
* Check if x0 == x1 && y0 == y1
         LDA   line_x0
         CMP   line_x1
         BNE   :Step
         LDA   line_y0
         CMP   line_y1
         BEQ   :LineDone
:Step
         LDA   errv
         ASL
         STA   e2                       ; e2 = 2 * err
* if (e2 >= dy) { err += dy; x0 += sx; }
* Signed comparison: e2 - dy >= 0
         SEC
         SBC   dy
         BMI   :CheckY
         LDA   errv
         CLC
         ADC   dy
         STA   errv
         LDA   line_x0
         CLC
         ADC   sx
         STA   line_x0
:CheckY
* if (e2 <= dx) { err += dx; y0 += sy; }
* Signed comparison: dx - e2 >= 0
         LDA   dx
         SEC
         SBC   e2
         BMI   :PixelLoop
         LDA   errv
         CLC
         ADC   dx
         STA   errv
         LDA   line_y0
         CLC
         ADC   sy
         STA   line_y0
         BRA   :PixelLoop
:LineDone
         RTS

* ============================================================================
* PlotPixel: Plot pixel at (line_x0, line_y0) with color draw_col
* SHR 320-mode layout: 160 bytes per scanline, 2 pixels per byte (high/low nibble)
* ============================================================================
PlotPixel
* Bounds check (0 <= x < 320, 0 <= y < 200)
         LDA   line_x0
         CMP   #320
         BCS   :SkipPixel
         LDA   line_y0
         CMP   #200
         BCS   :SkipPixel
* Calculate Y offset = line_y0 * 160 = (y * 128) + (y * 32)
         LDA   line_y0
         ASL_N 5                        ; A = y * 32
         STA   tmp_a
         ASL_N 2                        ; A = y * 128
         CLC
         ADC   tmp_a                    ; A = y * 160
         STA   tmp_a
* Add X / 2
         LDA   line_x0
         LSR                            ; Carry = X & 1 (0 = even/left pixel, 1 = odd/right pixel)
         PHP                            ; Save Carry
         CLC
         ADC   tmp_a
         TAX                            ; X = byte offset in Bank $E1 ($2000 + offset)
         PLP                            ; Restore Carry (odd/even pixel)
         SEP   #$20
         BCS   :OddPixel
* Left pixel is high nibble ($F0)
         LDA   draw_col
         ASL_N 4
         STA   tmp_b
         LDA   >SHR_BASE,x              ; Long addressing into Bank $E1
         AND   #$0F
         ORA   tmp_b
         STA   >SHR_BASE,x
         REP   #$20
         RTS
:OddPixel
         MX    %10
* Right pixel is low nibble ($0F)
         LDA   >SHR_BASE,x
         AND   #$F0
         ORA   draw_col
         STA   >SHR_BASE,x
         REP   #$20
:SkipPixel
         RTS

* ============================================================================
* Data Tables (Cube Geometry, Projected Buffer, 256-entry Sine Table)
* ============================================================================
* ---- data ----
* (Worked out beforehand: the native version makes these with .repeat and sin().)
* The 8 corners of a cube centred on (0,0,0), numbered by their bits: x is bit 0 (shifted by one:
* corners 1, 2, 5, 6 are right), y is bit 1, z is bit 2. -HALF_SIZE for a 0 bit, +HALF_SIZE for a 1.

CubeX
         DA    $FFD3,$002D,$002D,$FFD3,$FFD3,$002D,$002D,$FFD3
CubeY
         DA    $FFD3,$FFD3,$002D,$002D,$FFD3,$FFD3,$002D,$002D
CubeZ
         DA    $FFD3,$FFD3,$FFD3,$FFD3,$002D,$002D,$002D,$002D

* The 12 edges, as pairs of corners (0..7): the bottom square (0-3), the top square (4-7) and the
* four pillars between them. Corner i + 1 follows corner i round a square.
EdgeStart
         DFB   0,1,2,3,4,5,6,7
         DFB   0,1,2,3
EdgeEnd
         DFB   1,2,3,0,5,6,7,4
         DFB   4,5,6,7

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

* (the native version asserts here: the program has grown into the buffers)

ProjX    EQU   $25B3                    ; 16 bytes, not in the file
ProjY    EQU   $25C3                    ; 16 bytes, not in the file
