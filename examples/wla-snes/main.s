; A minimal SNES program in WLA-DX's language: it makes the screen red and stops.
; Build:  as65c816 build examples/wla-snes/main.s --no-project --dialect wla -o red.sfc
; (The same file builds with the real `wla-65816` and `wlalink`.)

.MEMORYMAP
    SLOTSIZE $8000
    DEFAULTSLOT 0
    SLOT 0 $8000
.ENDME

.ROMBANKSIZE $8000
.ROMBANKS 2

.SNESHEADER
    ID            "WLAX"
    NAME          "WLA RED SCREEN"
    LOROM
    SLOWROM
    CARTRIDGETYPE $00
    ROMSIZE       $08
    SRAMSIZE      $00
    COUNTRY       $01
    LICENSEECODE  $00
    VERSION       $00
.ENDSNES

.SNESEMUVECTOR
    RESET Start
.ENDEMUVECTOR

.DEFINE INIDISP $2100
.DEFINE CGADD   $2121
.DEFINE CGDATA  $2122

; Write a 15-bit colour to the palette entry 0.
.MACRO set_backdrop ARGS red, green, blue
    stz CGADD
    lda #(red | (green << 5)) & $FF
    sta CGDATA
    lda #((green >> 3) | (blue << 2)) & $FF
    sta CGDATA
.ENDM

.BANK 0 SLOT 0
.SECTION "Main" FORCE ORG $0000
Start:
    sei
    clc
    xce                 ; native mode
    sep #$20            ; 8-bit accumulator
    set_backdrop 31, 0, 0
    lda #$0F
    sta INIDISP         ; screen on, full brightness
Forever:
    bra Forever
.ENDS
