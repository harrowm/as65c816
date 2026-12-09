; ============================================================================
; Toolbox: the smallest well-behaved Apple IIgs application (as65c816 native syntax)
; ============================================================================
; Asks the Memory Manager for a user ID, beeps, gives the ID back and quits through GS/OS. It is
; the skeleton every IIgs program starts from, and shows the `iigs` package:
;   as65c816 build toolbox-as65c816.s --omf -o toolbox.s16
;
; The tool calls take their parameters on the stack, and give their result back there:
;   tool_space 1      makes room for a one-word result (a push of zero);
;   push_word ...     pushes a parameter;
;   tool _Call        loads the call number into X and does `jsl $E10000`;
;   pla               takes the result.
; The test runs on the CPU model, with a stand-in for the toolbox that is only there when it is
; asked for:   as65c816 test toolbox-as65c816.s -D test_only=1
; ============================================================================

        setcpu "65816"
        macpack iigs

        segment "CODE"
        test "a program starts up, beeps, shuts down, and leaves the stack as it found it"
start:
        phk                         ; the data bank is the program's bank
        plb
        clc                         ; native mode, 16-bit registers
        xce
        rep #$30

        tool_space 1                ; MMStartUp(): the user ID of this program comes back
        tool _MMStartUp
        pla
        sta user_id

        tool _SysBeep               ; no parameters, no result

        lda user_id                 ; MMShutDown(userID)
        pha
        tool _MMShutDown

        expect mem16, user_id, $1000    ; the ID the stand-in gave
        expect s, $01FF                 ; every push has its pull
        endtest

        gsos GS_Quit, quit_params   ; back to whatever started this program
        brk 0                       ; (not reached)

user_id:      word 0
quit_params:  word 2                ; two parameters follow:
              dword 0               ; a pathname (none: go back to the launcher)
              word 0                ; flags


; ---- a stand-in for the toolbox, for the test only ----------------------------------------------
; It answers MMStartUp with the user ID $1000, and takes MMShutDown's parameter off the stack as the
; real tool locator does.
        if defined(test_only)
            org $E10000
            rep #$30                    ; (the caller's widths are not known here)
            cpx #_MMStartUp
            bne not_startup
            lda #$1000
            sta 4,s                     ; the result space, past the three bytes of the return address
            rtl
not_startup:
            cpx #_MMShutDown
            bne done
            ply                         ; the return address: low word, then the bank
            sep #$20
            pla
            rep #$20
            pla                         ; the parameter, taken away
            sep #$20
            pha
            rep #$20
            phy                         ; put it back, without the parameter
            rtl                         ; (this return and the next leave the stack differently)
done:   rtl
        endif
