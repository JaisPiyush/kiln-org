/* RP2040: 2 MB of QSPI flash executed in place at 0x10000000, 256 KB of SRAM at 0x20000000.
 *
 * Flash layout: the 256-byte boot2 (assembled, checksummed and linked in by `kiln build`),
 * then the vector table at 0x10000100, which boot2 points VTOR at, then code. Initialised data
 * lives in flash and is copied to SRAM by `kn_reset`. */
MEMORY
{
    FLASH (rx)  : ORIGIN = 0x10000000, LENGTH = 2M
    RAM   (rwx) : ORIGIN = 0x20000000, LENGTH = 256K
}

ENTRY(kn_reset)

SECTIONS
{
    .boot2 : {
        KEEP(*(.boot2))
    } > FLASH

    .text : {
        . = ORIGIN(FLASH) + 0x100;
        KEEP(*(.vectors))
        *(.text*)
        *(.rodata*)
        . = ALIGN(4);
    } > FLASH

    __data_load = LOADADDR(.data);
    .data : {
        __data_start = .;
        *(.data*)
        . = ALIGN(4);
        __data_end = .;
    } > RAM AT > FLASH

    .bss (NOLOAD) : {
        __bss_start = .;
        *(.bss*)
        *(COMMON)
        . = ALIGN(4);
        __bss_end = .;
    } > RAM

    __stack_top = ORIGIN(RAM) + LENGTH(RAM);

    /DISCARD/ : { *(.ARM.exidx*) *(.comment) }
}
