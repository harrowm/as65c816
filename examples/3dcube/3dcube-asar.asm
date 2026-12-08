; ============================================================================
; Apple IIgs 3D Wireframe Cube Demo (Asar / 65c816 with Macros)
; ============================================================================
; Assemble directly into a ProDOS BIN file ($06, load address $2000):
;   asar cube.asm CUBE#062000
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
; Zero Page / Direct Page Variables ($00 - $2C)
; ----------------------------------------------------------------------------
ang_x       = $00           ; 1 byte: 3D Rotation Angles (0-255)
ang_y       = $01           ; 1 byte
ang_z       = $02           ; 1 byte

vel_x       = $03           ; 1 byte: Angular Velocities (signed 8-bit)
vel_y       = $04           ; 1 byte
vel_z       = $05           ; 1 byte

frame_cnt   = $06           ; 2 bytes: Frame counter
rng_seed    = $08           ; 2 bytes: PRNG state

cur_x       = $0A           ; 2 bytes: 3D Math Working Registers
cur_y       = $0C           ; 2 bytes
cur_z       = $0E           ; 2 bytes
tmp_a       = $10           ; 2 bytes
tmp_b       = $12           ; 2 bytes
sin_val     = $14           ; 2 bytes
cos_val     = $16           ; 2 bytes

line_x0     = $18           ; 2 bytes: Bresenham Line Variables
line_y0     = $1A           ; 2 bytes
line_x1     = $1C           ; 2 bytes
line_y1     = $1E           ; 2 bytes
dx          = $20           ; 2 bytes
dy          = $22           ; 2 bytes
sx          = $24           ; 2 bytes
sy          = $26           ; 2 bytes
err         = $28           ; 2 bytes
e2          = $2A           ; 2 bytes
draw_col    = $2C           ; 1 byte: Color index (0-15)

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

; CalcSHROffset: Computes Bank $E1 byte offset for (x, y) into X register
;   Sets Carry = 1 if X is odd (right nibble), 0 if X is even (left nibble)
macro CalcSHROffset(x_var, y_var)
        lda <y_var>
        asl a
        asl a
        asl a
        asl a
        asl a               ; y * 32
        sta tmp_a
        asl a
        asl a               ; y * 128
        clc
        adc tmp_a           ; y * 160
        sta tmp_a

        lda <x_var>
        lsr a               ; Carry = X & 1
        php
        clc
        adc tmp_a
        tax
        plp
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
        lda #$02
        sta vel_x
        lda #$03
        sta vel_y
        lda #$01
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
.WaitVBL1:
        lda RDVBLBAR
        bmi .WaitVBL1       ; Wait until VBL ends if currently in VBL
.WaitVBL2:
        lda RDVBLBAR
        bpl .WaitVBL2       ; Wait until next VBL starts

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
        lda #$01
        sta draw_col
        jsr DrawCube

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
        rep #$30
        ldx #$0000
        lda #$0000
.ClearSCB:
        sta SHR_SCB,x
        inx
        inx
        cpx.w #200
        bcc .ClearSCB

        ; Set Palette 0 Colors (Format: $0RGB, 4 bits per channel)
        lda #$0000          ; Color 0: Black (Background)
        sta SHR_PAL
        lda #$03EF          ; Color 1: Bright Cyan (Cube Wireframe)
        sta SHR_PAL+2

        ; Clear the 32,000-byte pixel buffer ($E12000 - $E19CFF)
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
; Preserves Y and every variable but dx / dy (the line drawing variables, idle
; while projecting). Input: A = coord, X = trig (8.8 fixed, |X| <= 256).
; Output: A = result
Mul16:
        phy
        sta dx
        stx dy

        eor dy
        php                 ; Save N flag (sign of product)

        %Abs16(dx)
        %Abs16(dy)

        lda #$0000
        ldy.w #9            ; The multiplier has at most 9 bits (|X| <= 256)
.MulLoop:
        lsr dy              ; Next multiplier bit into Carry
        bcc .NoAdd
        clc
        adc dx
.NoAdd:
        asl dx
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
; DrawCube: Iterate through all 12 edges and draw lines
; ============================================================================
DrawCube:
        rep #$30
        ldy #$0000          ; Edge index (0..11)

.EdgeLoop:
        lda EdgeStart,y
        and #$00FF
        asl a
        tax
        lda ProjX,x
        sta line_x0
        lda ProjY,x
        sta line_y0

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
        cpy.w #12
        bcc .EdgeLoop
        rts

; ============================================================================
; DrawLine: 16-bit Bresenham Line Algorithm for 320x200 (4bpp) SHR Buffer
; ============================================================================
DrawLine:
        rep #$30

        lda line_x1
        sec
        sbc line_x0
        bpl .DxPos
        %Neg16()
        sta dx
        lda #$FFFF          ; sx = -1
        sta sx
        bra .CalcDy
.DxPos:
        sta dx
        lda #$0001          ; sx = 1
        sta sx

.CalcDy:
        lda line_y1
        sec
        sbc line_y0
        bpl .DyPos
        sta dy              ; Already negative
        lda #$FFFF          ; sy = -1
        sta sy
        bra .InitErr
.DyPos:
        %Neg16()
        sta dy              ; Make negative
        lda #$0001          ; sy = 1
        sta sy

.InitErr:
        lda dx
        clc
        adc dy
        sta err

.PixelLoop:
        jsr PlotPixel

        lda line_x0
        cmp line_x1
        bne .Step
        lda line_y0
        cmp line_y1
        beq .LineDone

.Step:
        lda err
        asl a
        sta e2

        sec
        sbc dy
        bmi .CheckY
        lda err
        clc
        adc dy
        sta err
        lda line_x0
        clc
        adc sx
        sta line_x0

.CheckY:
        lda dx
        sec
        sbc e2
        bmi .PixelLoop
        lda err
        clc
        adc dx
        sta err
        lda line_y0
        clc
        adc sy
        sta line_y0
        bra .PixelLoop

.LineDone:
        rts

; ============================================================================
; PlotPixel: Plot pixel at (line_x0, line_y0) with color draw_col
; ============================================================================
PlotPixel:
        lda line_x0
        cmp.w #320
        bcs .SkipPixel
        lda line_y0
        cmp.w #200
        bcs .SkipPixel

        %CalcSHROffset(line_x0, line_y0)
        sep #$20
        bcs .OddPixel

.EvenPixel:
        lda draw_col
        asl a
        asl a
        asl a
        asl a
        sta tmp_b
        lda.l SHR_BASE,x    ; Explicitly 24-bit long addressing into Bank $E1
        and #$0F
        ora tmp_b
        sta.l SHR_BASE,x
        rep #$20
        rts

.OddPixel:
        lda.l SHR_BASE,x
        and #$F0
        ora draw_col
        sta.l SHR_BASE,x
        rep #$20
.SkipPixel:
        rts

; ============================================================================
; Data Tables (Cube Geometry, Projected Buffer, 256-entry Sine Table)
; ============================================================================
CubeX:  dw -45,  45,  45, -45, -45,  45,  45, -45
CubeY:  dw -45, -45,  45,  45, -45, -45,  45,  45
CubeZ:  dw -45, -45, -45, -45,  45,  45,  45,  45

EdgeStart: db 0, 1, 2, 3,  4, 5, 6, 7,  0, 1, 2, 3
EdgeEnd:   db 1, 2, 3, 0,  5, 6, 7, 4,  4, 5, 6, 7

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
