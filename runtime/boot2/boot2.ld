/* boot2 is copied by the boot ROM into SRAM at 0x20041f00 and run from there. */
MEMORY { SRAM (rwx) : ORIGIN = 0x20041f00, LENGTH = 256 }
SECTIONS {
    .text : { *(.text*) } > SRAM
    /DISCARD/ : { *(.ARM.exidx*) *(.comment) }
}
