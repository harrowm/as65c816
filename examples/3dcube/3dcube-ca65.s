; ============================================================================
; Apple IIgs 3D Wireframe Cube Demo (ca65 / 65c816)
; ============================================================================
; Assemble & Link (a ProDOS BIN file: load address $2000, direct page at $00):
;   ca65 --cpu 65816 3dcube-ca65.s -o cube.o
;   ld65 -C 3dcube.cfg cube.o -o CUBE#062000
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
; Zero Page / Direct Page Variables ($00 - $7F)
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

; Bresenham Line Drawing Variables
line_x0:    .res 2
line_y0:    .res 2
line_x1:    .res 2
line_y1:    .res 2
dx:         .res 2
dy:         .res 2
sx:         .res 2
sy:         .res 2
err:        .res 2
e2:         .res 2
draw_col:   .res 1          ; Color index (0-15)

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

        ; Enable Super Hi-Res Mode
        jsr InitSHR

        ; The first pass round the loop erases the previous cube: give it one to erase (ProjX and
        ; ProjY are not in the file, so they hold whatever the machine had there)
        jsr ProjectVertices

; ----------------------------------------------------------------------------
; Main Animation Loop
; ----------------------------------------------------------------------------
MainLoop:
        ; 1. Wait for Vertical Blank (prevents flicker & caps at 60 FPS)
        sep #$20
        .a8
@WaitVBL1:
        lda RDVBLBAR
        bmi @WaitVBL1       ; Wait until VBL ends if currently in VBL
@WaitVBL2:
        lda RDVBLBAR
        bpl @WaitVBL2       ; Wait until next VBL starts

        ; 2. Erase previous cube (draw in black = color 0)
        lda #$00
        sta draw_col
        jsr DrawCube

        ; 3. Update angles & occasionally randomize rotation speeds
        jsr UpdateRotation

        ; 4. Project 8 vertices from 3D space to 2D screen coordinates
        jsr ProjectVertices

        ; 5. Draw new cube (draw in bright cyan = color 1)
        sep #$20
        .a8
        lda #$01
        sta draw_col
        jsr DrawCube

        ; 6. Check for keypress to exit cleanly back to ProDOS
        sep #$20
        .a8
        lda KBD
        bpl MainLoop
        sta KBDSTRB

        ; Restore classic text mode & exit
        jsr CleanupSHR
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

        ; Set Palette 0 Colors (Format: $0RGB, 4 bits per channel)
        lda #$0000          ; Color 0: Black (Background)
        sta SHR_PAL
        lda #$03EF          ; Color 1: Bright Cyan (Cube Wireframe)
        sta SHR_PAL+2

        ; Clear the 32,000-byte pixel buffer ($E12000 - $E19CFF)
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
; Preserves Y and every variable but dx / dy (the line drawing variables, idle
; while projecting). Input: A = coord, X = trig (8.8 fixed, |X| <= 256).
; Output: A = result
Mul16:
        phy
        sta dx              ; Save multiplicand
        stx dy              ; Save multiplier
        ; Determine sign of result
        eor dy
        php                 ; Save N flag (sign of product)
        ; Abs(A)
        lda dx
        bpl @PosA
        eor #$FFFF
        inc a
        sta dx
@PosA:
        ; Abs(X)
        lda dy
        bpl @PosX
        eor #$FFFF
        inc a
        sta dy
@PosX:
        lda #$0000          ; Accumulator
        ldy #9              ; The multiplier has at most 9 bits (|X| <= 256)
@MulLoop:
        lsr dy              ; Next multiplier bit into Carry
        bcc @NoAdd
        clc
        adc dx
@NoAdd:
        asl dx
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
        .a16
        .i16
        ldy #$0000          ; Edge index (0..11)
@EdgeLoop:
        ; Get Start Vertex Index
        lda EdgeStart,y
        and #$00FF
        asl a
        tax
        lda ProjX,x
        sta line_x0
        lda ProjY,x
        sta line_y0
        ; Get End Vertex Index
        lda EdgeEnd,y
        and #$00FF
        asl a
        tax
        lda ProjX,x
        sta line_x1
        lda ProjY,x
        sta line_y1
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
        .a16
        .i16
        ; dx = abs(x1 - x0), sx = (x0 < x1) ? 1 : -1
        lda line_x1
        sec
        sbc line_x0
        bpl @DxPos
        eor #$FFFF
        inc a
        sta dx
        lda #$FFFF          ; sx = -1
        sta sx
        bra @CalcDy
@DxPos:
        sta dx
        lda #$0001          ; sx = 1
        sta sx
@CalcDy:
        ; dy = -abs(y1 - y0), sy = (y0 < y1) ? 1 : -1
        lda line_y1
        sec
        sbc line_y0
        bpl @DyPos
        sta dy              ; Already negative!
        lda #$FFFF          ; sy = -1
        sta sy
        bra @InitErr
@DyPos:
        eor #$FFFF
        inc a
        sta dy              ; Make negative
        lda #$0001          ; sy = 1
        sta sy
@InitErr:
        lda dx
        clc
        adc dy
        sta err
@PixelLoop:
        jsr PlotPixel
        ; Check if x0 == x1 && y0 == y1
        lda line_x0
        cmp line_x1
        bne @Step
        lda line_y0
        cmp line_y1
        beq @LineDone
@Step:
        lda err
        asl a
        sta e2              ; e2 = 2 * err
        ; if (e2 >= dy) { err += dy; x0 += sx; }
        ; Signed comparison: e2 - dy >= 0
        sec
        sbc dy
        bmi @CheckY
        lda err
        clc
        adc dy
        sta err
        lda line_x0
        clc
        adc sx
        sta line_x0
@CheckY:
        ; if (e2 <= dx) { err += dx; y0 += sy; }
        ; Signed comparison: dx - e2 >= 0
        lda dx
        sec
        sbc e2
        bmi @PixelLoop
        lda err
        clc
        adc dx
        sta err
        lda line_y0
        clc
        adc sy
        sta line_y0
        bra @PixelLoop
@LineDone:
        rts


; ============================================================================
; PlotPixel: Plot pixel at (line_x0, line_y0) with color draw_col
; SHR 320-mode layout: 160 bytes per scanline, 2 pixels per byte (high/low nibble)
; ============================================================================
PlotPixel:
        ; Bounds check (0 <= x < 320, 0 <= y < 200)
        lda line_x0
        cmp #320
        bcs @SkipPixel
        lda line_y0
        cmp #200
        bcs @SkipPixel
        ; Calculate Y offset = line_y0 * 160 = (y * 128) + (y * 32)
        lda line_y0
        asl a
        asl a
        asl a
        asl a
        asl a               ; A = y * 32
        sta tmp_a
        asl a
        asl a               ; A = y * 128
        clc
        adc tmp_a           ; A = y * 160
        sta tmp_a
        ; Add X / 2
        lda line_x0
        lsr a               ; Carry = X & 1 (0 = even/left pixel, 1 = odd/right pixel)
        php                 ; Save Carry
        clc
        adc tmp_a
        tax                 ; X = byte offset in Bank $E1 ($2000 + offset)
        plp                 ; Restore Carry (odd/even pixel)
        sep #$20
        .a8
        bcs @OddPixel
@EvenPixel:
        ; Left pixel is high nibble ($F0)
        lda draw_col
        asl a
        asl a
        asl a
        asl a
        sta tmp_b
        lda f:SHR_BASE,x    ; Long addressing into Bank $E1
        and #$0F
        ora tmp_b
        sta f:SHR_BASE,x
        rep #$20
        .a16
        rts
@OddPixel:
        .a8                 ; reached by a branch while the accumulator is 8 bits
        ; Right pixel is low nibble ($0F)
        lda f:SHR_BASE,x
        and #$F0
        ora draw_col
        sta f:SHR_BASE,x
        rep #$20
        .a16
@SkipPixel:
        rts


; ============================================================================
; Data Tables (Cube Geometry, Projected Buffer, 256-entry Sine Table)
; ============================================================================
.rodata
; 8 Vertices of a cube centered at (0,0,0) with half-width = 45
CubeX:  .word $FFD3,  45,  45, $FFD3, $FFD3,  45,  45, $FFD3
CubeY:  .word $FFD3, $FFD3,  45,  45, $FFD3, $FFD3,  45,  45
CubeZ:  .word $FFD3, $FFD3, $FFD3, $FFD3,  45,  45,  45,  45
; 12 Edges connecting vertex indices (0..7)
EdgeStart: .byte 0, 1, 2, 3,  4, 5, 6, 7,  0, 1, 2, 3
EdgeEnd:   .byte 1, 2, 3, 0,  5, 6, 7, 4,  4, 5, 6, 7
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

;---
;
;### How It Works
;
;1. **Native 65c816 Mode & SHR Hardware (`InitSHR`)**:
;   * Executes `clc` / `xce` to switch from 6502 emulation mode into native 16-bit 65c816 mode.
;   * Writes `$C0` to `$E0C029` (`NEWVIDEO`) to activate Super Hi-Res mode and linearize memory mapping in Bank `$E1`.
;   * Initializes the 200 Scanline Control Bytes (`$E19D00`) to `320×200` 16-color mode and sets Palette 0 colors (`$0000` black background, `$03EF` bright cyan lines).
;2. **3D Rotation & Projection (`ProjectVertices`)**:
;   * Uses a 256-entry **8.8 fixed-point sine table** (`256 = 1.0`) and a signed shift-and-add multiplier (`Mul16`) to rotate all 8 vertices around the X, Y, and Z axes in sequence.
;   * Applies weak perspective projection (`x + (x * z) / 512`) so closer edges appear larger than distant ones.
;3. **Random Axis Rotation (`UpdateRotation`)**:
;   * Uses a 16-bit Galois LFSR pseudo-random number generator (`NextRand`) to periodically pick new angular velocities (from `-4` to `+3` steps/frame) for each of the three axes every ~2 seconds.
;4. **Flicker-Free Rendering (`MainLoop` & `DrawLine`)**:
;   * Synchronizes to the Vertical Blank (`$E0C019`), erases the previous wireframe in color `0`, calculates the new frame, and draws the 12 edges using a 16-bit Bresenham line routine writing directly to Bank `$E1` via 24-bit long addressing (`sta f:SHR_BASE,x`).
;   * Pressing any key restores standard video mode and exits cleanly.
;
;---
;
;### Building & Running
;
;You can assemble and link this into a standard ProDOS `BIN` file (`$06`, load address `$2000`) using `ca65` and `ld65`:
;
;```bash
;ca65 --cpu 65816 cube.s -o cube.o
;ld65 -t none cube.o -o CUBE#062000
;Place CUBE#062000 onto a ProDOS disk image (using CiderPress, AppleCommander, or ac), boot your Apple IIgs or emulator (such as GSplus, KEGS, or MAME), and run BRUN CUBE from BASIC.
               