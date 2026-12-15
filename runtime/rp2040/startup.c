/* Kiln runtime for the Raspberry Pi RP2040 (Cortex-M0+).
 *
 * Startup and the output and panic hooks the generated C expects. The arithmetic and memory
 * routines are in runtime/common/support.c. Freestanding: no libc.
 *
 * Output is not wired up yet: `println` compiles and does nothing until the RTT and UART work
 * arrives with the `kiln` tool. A panic stops the core.
 */
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

extern int kn_program_main(void);

/* ---- output (no-ops for now) ------------------------------------------------------------ */

void kn_print_bytes(const uint8_t *p, uint32_t n) { (void)p; (void)n; }
void kn_print_cstr(const char *s) { (void)s; }
void kn_print_nl(void) {}
void kn_print_u64(uint64_t v, uint32_t base, uint32_t width, char fill, bool upper)
{
    (void)v; (void)base; (void)width; (void)fill; (void)upper;
}
void kn_print_i64(int64_t v, uint32_t width, char fill) { (void)v; (void)width; (void)fill; }
void kn_print_bool(bool b) { (void)b; }

/* ---- panic ------------------------------------------------------------------------------ */

__attribute__((noreturn)) static void stop(void)
{
    for (;;) {
        __asm__ volatile("wfi");
    }
}

__attribute__((noreturn)) void kn_panic(const char *msg)
{
    (void)msg;
    stop();
}

__attribute__((noreturn)) void kn_panic_bytes(const uint8_t *p, uint32_t n)
{
    (void)p;
    (void)n;
    stop();
}

/* ---- startup ---------------------------------------------------------------------------- */

extern uint32_t __data_load, __data_start, __data_end, __bss_start, __bss_end, __stack_top;

__attribute__((noreturn)) void kn_reset(void)
{
    const uint32_t *src = &__data_load;
    for (uint32_t *dst = &__data_start; dst < &__data_end;) {
        *dst++ = *src++;
    }
    for (uint32_t *dst = &__bss_start; dst < &__bss_end;) {
        *dst++ = 0;
    }
    (void)kn_program_main();
    stop();
}

__attribute__((noreturn)) static void fault(void)
{
    stop();
}

typedef void (*vector_fn)(void);

/* The Cortex-M0+ vector table: stack pointer, then 15 exception slots. Reserved slots are 0. */
__attribute__((section(".vectors"), used)) static const vector_fn vectors[] = {
    (vector_fn)&__stack_top, /* initial stack pointer */
    kn_reset,                /* reset */
    fault,                   /* NMI */
    fault,                   /* HardFault */
    0, 0, 0, 0, 0, 0, 0,     /* reserved */
    fault,                   /* SVCall */
    0, 0,                    /* reserved */
    fault,                   /* PendSV */
    fault,                   /* SysTick */
};
