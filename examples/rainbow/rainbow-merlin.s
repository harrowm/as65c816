* ============================================================================
* Apple IIgs: 256 colours at once, a spectrum that changes palette down the screen (Merlin 32)
* ============================================================================
*   as65c816 build rainbow-merlin.s --no-project --dialect merlin -o rainbow.bin
* (The same file builds with the real merlin32.) A ProDOS BIN image: load address $2000. Super
* Hi-Res has 16 palettes of 16 colours, and a control byte for each of the 200 scanlines says which
* palette that line is drawn with. Here the screen is 16 columns of colour 0 to 15, and each band
* of 13 lines uses a different palette: colour c of palette p is hue c at brightness p. So the
* screen is a grid of all 16 x 16 = 256 colours. Every second frame the hues move one step along,
* so the spectrum slides sideways. Press a key to quit.
*
* What the language does here: REP and SEP set the register widths as Merlin reads them, so the
* immediates take the right size by themselves; DUM names the direct page; LUP with a ]variable makes the
* two small tables; and `>` forces a long address. Merlin has no precedence and no functions, so
* the colour wheel (see the formula below) was worked out beforehand and written as data. The
* native, asar, ca65 and WLA-DX versions assemble to the same bytes.
* ============================================================================

         ORG   $2000

KBD      EQU   $E0C000                  ; keyboard data (bit 7: a key is waiting)
KBDSTRB  EQU   $E0C010                  ; keyboard strobe: any access clears the key
RDVBLBAR EQU   $E0C019                  ; bit 7 is 0 during the vertical blank
NEWVIDEO EQU   $E0C029                  ; video mode: bit 7 super hi-res on, bit 6 linearise
SHADOW   EQU   $E0C035                  ; which memory is shadowed into the screen
SHROFFS  EQU   $E12000                  ; the pixels of the screen, in bank $E1
SHRSCB   EQU   $E19D00                  ; one scan-line control byte per line (200)
SHRPAL   EQU   $E19E00

BAND     EQU   13                       ; scanlines to a palette: 200 / 13 = 15.4, so 16 palettes

         DUM   $00                      ; the direct page
FRAME    DS    2                        ; counts the frames; the hues move every second one
HUE      DS    2                        ; where on the colour wheel to start: 2 bytes a step
ROW      DS    2                        ; the brightness: which row of COLOURTABLE (64 bytes a row)
STEP     DS    2                        ; the hue of the colour being set: 4 bytes a colour
         DEND

START    CLC
         XCE                            ; native mode
         REP   #$30
         LDA   #$01FF
         TCS
         LDA   #0
         TCD
         PHK
         PLB                            ; data bank 0
         STZ   FRAME
         JSR   INITSHR

MAINLOOP SEP   #$20
:LOW     LDAL  RDVBLBAR                 ; wait for the start of the blank
         BMI   :LOW
:HIGH    LDAL  RDVBLBAR
         BPL   :HIGH
         JSR   SETCOLOURS
         REP   #$30
         INC   FRAME
         SEP   #$20
         LDAL  KBD
         BPL   MAINLOOP
         STAL  KBDSTRB
         LDA   #$01                     ; back to text
         STAL  NEWVIDEO
         SEC
         XCE
         JSR   $BF00                    ; ProDOS 8: QUIT, back to the program that started this one
         DFB   $65
         DA    QUITPARMS
QUITPARMS DFB  4,0,0,0,0,0,0

* ---- Super Hi-Res on, 16 columns of pixels, the palette of each band -----------
INITSHR  SEP   #$20
         LDA   #$C0
         STAL  NEWVIDEO
         LDAL  SHADOW
         AND   #$F7
         STAL  SHADOW
         REP   #$30
         LDX   #0                       ; where in the screen (bank $E1) the next word goes
:LINE    LDY   #0                       ; the same 160 bytes on every line: column 0 to 15, 20 pixels each
:PIXELS  LDA   |COLUMNLINE,Y
         STAL  SHROFFS,X
         INX
         INX
         INY
         INY
         CPY   #160
         BCC   :PIXELS
         CPX   #32000
         BCC   :LINE
         SEP   #$20
         LDX   #0
:SCB     LDA   |SCBTABLE,X              ; the palette (0..15) that scanline x is drawn with
         STAL  SHRSCB,X
         INX
         CPX   #200
         BCC   :SCB
         RTS

* ---- every colour of every palette: hue c, brightness p ---------------------
SETCOLOURS REP #$30
         LDA   FRAME
         AND   #$003E                   ; the hue to start from, two bytes to a step, every second frame
         STA   HUE
         LDX   #0                       ; where palette p, colour c is: p * 32 + c * 2
         STZ   ROW
:PALETTE STZ   STEP
:COLOUR  LDA   STEP
         CLC
         ADC   HUE
         AND   #$003F                   ; round the 32 hues of the wheel
         CLC
         ADC   ROW
         TAY
         LDA   |COLOURTABLE,Y
         STAL  SHRPAL,X
         INX
         INX
         LDA   STEP
         CLC
         ADC   #4                       ; two hues on for each colour: 16 colours go round the wheel
         STA   STEP
         CMP   #64
         BCC   :COLOUR
         LDA   ROW
         CLC
         ADC   #64
         STA   ROW
         CPX   #16*32
         BCC   :PALETTE
         RTS

* ---- tables ---------------------------------------------------------------------------------
* One line of pixels: 16 columns of 20 pixels (10 bytes) in colours 0 to 15.
COLUMNLINE
]N       =     0
         LUP   160
         DFB   ]N/10*17
]N       =     ]N+1
         --^

* The palette of each scanline: 13 lines of palette 0, 13 of palette 1 ...
SCBTABLE
]N       =     0
         LUP   200
         DFB   ]N/BAND
]N       =     ]N+1
         --^

* A colour wheel of 32 steps ($0RGB), 16 rows from full brightness to one sixteenth. For hue h
* each channel is a ramp up, a plateau and a ramp down: with p = h*6 (red), h*6+128 (green) or
* h*6+64 (blue), v = abs(p mod 192 - 96), the channel is (v-32)*15/32 cut to 0..15; a row at
* level n shows channel*(16-n)/16 of it.
COLOURTABLE
         DA    $0F00,$0F20,$0F50,$0F80,$0FB0,$0FE0,$0DF0,$0AF0
         DA    $07F0,$04F0,$01F0,$00F0,$00F3,$00F6,$00F9,$00FC
         DA    $00FF,$00CF,$009F,$006F,$003F,$000F,$010F,$040F
         DA    $070F,$0A0F,$0D0F,$0F0E,$0F0B,$0F08,$0F05,$0F02
         DA    $0E00,$0E10,$0E40,$0E70,$0EA0,$0ED0,$0CE0,$09E0
         DA    $06E0,$03E0,$00E0,$00E0,$00E2,$00E5,$00E8,$00EB
         DA    $00EE,$00BE,$008E,$005E,$002E,$000E,$000E,$030E
         DA    $060E,$090E,$0C0E,$0E0D,$0E0A,$0E07,$0E04,$0E01
         DA    $0D00,$0D10,$0D40,$0D70,$0D90,$0DC0,$0BD0,$08D0
         DA    $06D0,$03D0,$00D0,$00D0,$00D2,$00D5,$00D7,$00DA
         DA    $00DD,$00AD,$007D,$005D,$002D,$000D,$000D,$030D
         DA    $060D,$080D,$0B0D,$0D0C,$0D09,$0D07,$0D04,$0D01
         DA    $0C00,$0C10,$0C40,$0C60,$0C80,$0CB0,$0AC0,$08C0
         DA    $05C0,$03C0,$00C0,$00C0,$00C2,$00C4,$00C7,$00C9
         DA    $00CC,$009C,$007C,$004C,$002C,$000C,$000C,$030C
         DA    $050C,$080C,$0A0C,$0C0B,$0C08,$0C06,$0C04,$0C01
         DA    $0B00,$0B10,$0B30,$0B60,$0B80,$0BA0,$09B0,$07B0
         DA    $05B0,$03B0,$00B0,$00B0,$00B2,$00B4,$00B6,$00B9
         DA    $00BB,$009B,$006B,$004B,$002B,$000B,$000B,$030B
         DA    $050B,$070B,$090B,$0B0A,$0B08,$0B06,$0B03,$0B01
         DA    $0A00,$0A10,$0A30,$0A50,$0A70,$0A90,$08A0,$06A0
         DA    $04A0,$02A0,$00A0,$00A0,$00A2,$00A4,$00A6,$00A8
         DA    $00AA,$008A,$006A,$004A,$002A,$000A,$000A,$020A
         DA    $040A,$060A,$080A,$0A09,$0A07,$0A05,$0A03,$0A01
         DA    $0900,$0910,$0930,$0950,$0960,$0980,$0890,$0690
         DA    $0490,$0290,$0090,$0090,$0091,$0093,$0095,$0097
         DA    $0099,$0079,$0059,$0039,$0019,$0009,$0009,$0209
         DA    $0409,$0609,$0809,$0908,$0906,$0905,$0903,$0901
         DA    $0800,$0810,$0820,$0840,$0860,$0870,$0780,$0580
         DA    $0380,$0280,$0080,$0080,$0081,$0083,$0085,$0086
         DA    $0088,$0068,$0058,$0038,$0018,$0008,$0008,$0208
         DA    $0308,$0508,$0708,$0807,$0806,$0804,$0802,$0801
         DA    $0700,$0710,$0720,$0740,$0750,$0770,$0670,$0570
         DA    $0370,$0270,$0070,$0070,$0071,$0073,$0074,$0076
         DA    $0077,$0067,$0047,$0037,$0017,$0007,$0007,$0207
         DA    $0307,$0507,$0607,$0707,$0705,$0704,$0702,$0701
         DA    $0600,$0600,$0620,$0630,$0640,$0660,$0560,$0460
         DA    $0360,$0160,$0060,$0060,$0061,$0062,$0063,$0065
         DA    $0066,$0056,$0036,$0026,$0016,$0006,$0006,$0106
         DA    $0306,$0406,$0506,$0606,$0604,$0603,$0602,$0600
         DA    $0500,$0500,$0510,$0530,$0540,$0550,$0450,$0350
         DA    $0250,$0150,$0050,$0050,$0051,$0052,$0053,$0054
         DA    $0055,$0045,$0035,$0025,$0015,$0005,$0005,$0105
         DA    $0205,$0305,$0405,$0505,$0504,$0503,$0501,$0500
         DA    $0400,$0400,$0410,$0420,$0430,$0440,$0440,$0340
         DA    $0240,$0140,$0040,$0040,$0040,$0041,$0042,$0043
         DA    $0044,$0034,$0024,$0014,$0004,$0004,$0004,$0104
         DA    $0204,$0304,$0404,$0404,$0403,$0402,$0401,$0400
         DA    $0300,$0300,$0310,$0320,$0320,$0330,$0330,$0230
         DA    $0130,$0130,$0030,$0030,$0030,$0031,$0032,$0033
         DA    $0033,$0033,$0023,$0013,$0003,$0003,$0003,$0103
         DA    $0103,$0203,$0303,$0303,$0302,$0302,$0301,$0300
         DA    $0200,$0200,$0200,$0210,$0220,$0220,$0220,$0120
         DA    $0120,$0020,$0020,$0020,$0020,$0021,$0021,$0022
         DA    $0022,$0022,$0012,$0012,$0002,$0002,$0002,$0002
         DA    $0102,$0102,$0202,$0202,$0202,$0201,$0200,$0200
         DA    $0100,$0100,$0100,$0110,$0110,$0110,$0110,$0110
         DA    $0010,$0010,$0010,$0010,$0010,$0010,$0011,$0011
         DA    $0011,$0011,$0011,$0001,$0001,$0001,$0001,$0001
         DA    $0001,$0101,$0101,$0101,$0101,$0101,$0100,$0100
         DA    $0000,$0000,$0000,$0000,$0000,$0000,$0000,$0000
         DA    $0000,$0000,$0000,$0000,$0000,$0000,$0000,$0000
         DA    $0000,$0000,$0000,$0000,$0000,$0000,$0000,$0000
         DA    $0000,$0000,$0000,$0000,$0000,$0000,$0000,$0000
