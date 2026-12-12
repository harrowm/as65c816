; ============================================================================
; Apple IIgs: 256 colours at once, a spectrum that changes palette down the screen (asar)
; ============================================================================

; Conventional operator priority, as asar 1.90 has it.
asar 1.90
; Assemble directly into a ProDOS BIN file ($06, load address $2000):
;   asar rainbow-asar.asm RAINBOW#062000
; Super Hi-Res has 16 palettes of 16 colours, and a control byte for each of the 200 scanlines says
; which palette that line is drawn with. Here the screen is 16 columns of colour 0 to 15, and each
; band of 13 lines uses a different palette: colour c of palette p is hue c at brightness p. So the
; screen is a grid of all 16 x 16 = 256 colours, the most the hardware can show without timing
; tricks. Every second frame the hues move one step along, so the spectrum slides sideways. Press a
; key to quit. The same program, byte for byte, as rainbow-as65c816.s.
; ============================================================================

norom
org $002000
optimize dp always
optimize address mirrors

!NEWVIDEO   = $E0C029
!SHADOW     = $E0C035
!RDVBLBAR   = $E0C019
!KBD        = $E0C000
!KBDSTRB    = $E0C010
!SHR_OFFSET = $E12000               ; the pixels of the screen, in bank $E1
!SHR_SCB    = $E19D00
!SHR_PAL    = $E19E00

!BAND = 13                          ; scanlines to a palette: 200 / 13 = 15.4, so 16 palettes

; ---- direct page: a struct, fields are addresses from $00 ---------------------
struct DP $00
.frame: skip 2                      ; counts the frames; the hues move every second one
.hue:   skip 2                      ; where on the colour wheel to start: 2 bytes a step
.row:   skip 2                      ; the brightness: which row of ColourTable (64 bytes a row)
.step:  skip 2                      ; the hue of the colour being set: 4 bytes a colour
endstruct

macro mode16()
        rep #$30
endmacro

macro mode8()
        sep #$20
endmacro

Start:
        clc
        xce                         ; native mode
        %mode16()
        lda.w #$01FF
        tcs
        lda.w #0
        tcd
        phk
        plb                         ; data bank 0
        stz DP.frame
        jsr InitSHR

MainLoop:
        %mode8()
.low:   lda !RDVBLBAR               ; wait for the start of the blank
        bmi .low
.high:  lda !RDVBLBAR
        bpl .high
        jsr SetColours
        %mode16()
        inc DP.frame
        %mode8()
        lda !KBD
        bpl MainLoop
        sta !KBDSTRB
        lda #$01                    ; back to text
        sta !NEWVIDEO
        sec
        xce
        jsr $BF00                   ; ProDOS 8: QUIT, back to the program that started this one
        db $65
        dw QuitParms
QuitParms:
        db 4, 0, 0, 0, 0, 0, 0

; ---- Super Hi-Res on, 16 columns of pixels, the palette of each band -----------
InitSHR:
        %mode8()
        lda #$C0
        sta !NEWVIDEO
        lda !SHADOW
        and #$F7
        sta !SHADOW
        %mode16()
        ldx.w #0                    ; where in the screen (bank $E1) the next word goes
.line:  ldy.w #0                    ; the same 160 bytes on every line: column 0 to 15, 20 pixels each
.pixels: lda.w ColumnLine,y
        sta.l !SHR_OFFSET,x
        inx
        inx
        iny
        iny
        cpy.w #160
        bcc .pixels
        cpx.w #32000
        bcc .line
        %mode8()
        ldx.w #0
.scb:   lda.w ScbTable,x            ; the palette (0..15) that scanline x is drawn with
        sta.l !SHR_SCB,x
        inx
        cpx.w #200
        bcc .scb
        rts

; ---- every colour of every palette: hue c, brightness p ---------------------
SetColours:
        %mode16()
        lda DP.frame
        and.w #$003E                ; the hue to start from, two bytes to a step, every second frame
        sta DP.hue
        ldx.w #0                    ; where palette p, colour c is: p * 32 + c * 2
        stz DP.row
.palette: stz DP.step
.colour: lda DP.step
        clc
        adc DP.hue
        and.w #$003F                ; round the 32 hues of the wheel
        clc
        adc DP.row
        tay
        lda.w ColourTable,y
        sta.l !SHR_PAL,x
        inx
        inx
        lda DP.step
        clc
        adc.w #4                    ; two hues on for each colour: 16 colours go round the wheel
        sta DP.step
        cmp.w #64
        bcc .colour
        lda DP.row
        clc
        adc.w #64
        sta DP.row
        cpx.w #16*32
        bcc .palette
        rts

; ---- tables, made while assembling ---------------------------------------------------

; One line of pixels: 16 columns of 20 pixels (10 bytes) in colours 0 to 15.
ColumnLine:
for c = 0..16
        for k = 0..10
                db (!c<<4)|!c
        endfor
endfor

; The palette of each scanline: 13 lines of palette 0, 13 of palette 1 ...
ScbTable:
for line = 0..200
        db floor(!line/!BAND)
endfor

; A colour wheel of 32 steps ($0RGB): each channel is a ramp up, a plateau and a ramp down.
function channel(phase) = clamp((max(phase%192-96,96-phase%192)-32)*15/32,0,15)
; The channel at a brightness: 16 rows from full at the top to one sixteenth.
function dim(value, level) = floor(floor(value)*(16-level)/16)

; 16 rows (brightness) of the 32 hues of the wheel.
ColourTable:
for level = 0..16
        for h = 0..32
                dw (dim(channel(!h*6), !level)<<8)|(dim(channel(!h*6+128), !level)<<4)|dim(channel(!h*6+64), !level)
        endfor
endfor
