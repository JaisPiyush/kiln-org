/* Kiln runtime for the QEMU `microbit` machine (Cortex-M0).
 *
 * Startup code and output over ARM semihosting. The arithmetic and memory routines are in
 * runtime/common/support.c.
 * Freestanding: no libc. The generated program provides `kn_program_main`.
 */
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

extern int kn_program_main(void);
extern uint64_t kn_udivmod64(uint64_t n, uint64_t d, uint64_t *rem); /* runtime/common/support.c */

/* ---- semihosting ------------------------------------------------------------------------ */

static int32_t semihost(int32_t op, const void *arg)
{
    register int32_t r0 __asm__("r0") = op;
    register const void *r1 __asm__("r1") = arg;
    __asm__ volatile("bkpt 0xAB" : "+r"(r0) : "r"(r1) : "memory");
    return r0;
}

__attribute__((noreturn)) static void halt(int32_t code)
{
    /* SYS_EXIT_EXTENDED: {reason = ADP_Stopped_ApplicationExit, status}. */
    const uint32_t block[2] = {0x20026u, (uint32_t)code};
    semihost(0x20, block);
    for (;;) {
    }
}

/* Output is buffered and flushed with SYS_WRITE0, which wants a NUL-terminated string. */
static char out_buf[64];
static uint32_t out_len;

void kn_flush(void)
{
    if (out_len != 0) {
        out_buf[out_len] = '\0';
        semihost(0x04, out_buf);
        out_len = 0;
    }
}

void kn_putc(char c)
{
    out_buf[out_len++] = c;
    if (out_len == sizeof(out_buf) - 1 || c == '\n') {
        kn_flush();
    }
}

void kn_print_bytes(const uint8_t *p, uint32_t n)
{
    for (uint32_t i = 0; i < n; i++) {
        kn_putc((char)p[i]);
    }
}

void kn_print_cstr(const char *s)
{
    while (*s != '\0') {
        kn_putc(*s++);
    }
}

void kn_print_nl(void)
{
    kn_putc('\n');
}

static void pad(uint32_t used, uint32_t width, char fill)
{
    for (; used < width; used++) {
        kn_putc(fill);
    }
}

void kn_print_u64(uint64_t v, uint32_t base, uint32_t width, char fill, bool upper)
{
    char digits[64];
    uint32_t n = 0;
    const char *table = upper ? "0123456789ABCDEF" : "0123456789abcdef";
    do {
        uint64_t rem;
        v = kn_udivmod64(v, base, &rem);
        digits[n++] = table[(uint32_t)rem];
    } while (v != 0);
    pad(n, width, fill);
    while (n != 0) {
        kn_putc(digits[--n]);
    }
}

void kn_print_i64(int64_t v, uint32_t width, char fill)
{
    uint64_t mag = (uint64_t)v;
    uint32_t sign = 0;
    if (v < 0) {
        mag = 0 - mag;
        sign = 1;
    }
    char digits[24];
    uint32_t n = 0;
    do {
        uint64_t rem;
        mag = kn_udivmod64(mag, 10, &rem);
        digits[n++] = (char)('0' + (uint32_t)rem);
    } while (mag != 0);
    if (fill == '0') {
        if (sign != 0) {
            kn_putc('-');
        }
        pad(n + sign, width, '0');
    } else {
        pad(n + sign, width, ' ');
        if (sign != 0) {
            kn_putc('-');
        }
    }
    while (n != 0) {
        kn_putc(digits[--n]);
    }
}

void kn_print_bool(bool b)
{
    kn_print_cstr(b ? "true" : "false");
}

/* ---- panic and exit --------------------------------------------------------------------- */

__attribute__((noreturn)) void kn_panic(const char *msg)
{
    kn_print_cstr("panic: ");
    kn_print_cstr(msg);
    kn_print_nl();
    kn_flush();
    halt(101);
}

__attribute__((noreturn)) void kn_panic_bytes(const uint8_t *p, uint32_t n)
{
    kn_print_cstr("panic: ");
    kn_print_bytes(p, n);
    kn_print_nl();
    kn_flush();
    halt(101);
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
    int code = kn_program_main();
    kn_flush();
    halt(code);
}

__attribute__((noreturn)) static void fault(void)
{
    kn_print_cstr("fault\n");
    kn_flush();
    halt(102);
}

/* QEMU's microbit machine does not say what its clock is; ticks are only as exact as that. */
#define KN_CPU_HZ 16000000u

/* ---- timer: SysTick counts milliseconds; `every` blocks sleep with WFI between ticks ------ */

#define SYST_CSR (*(volatile uint32_t *)0xE000E010u)
#define SYST_RVR (*(volatile uint32_t *)0xE000E014u)
#define SYST_CVR (*(volatile uint32_t *)0xE000E018u)

static volatile uint32_t kn_ticks;

void kn_systick(void) { kn_ticks++; }

uint32_t kn_rt_millis(void) { return kn_ticks; }

void kn_rt_timer_start(void)
{
    SYST_RVR = (KN_CPU_HZ / 1000u) - 1u;
    SYST_CVR = 0;
    SYST_CSR = 7u; /* enable, interrupt, processor clock */
}

void kn_rt_wfi(void) { __asm__ volatile("wfi"); }

typedef void (*vector_fn)(void);

__attribute__((section(".vectors"), used)) static const vector_fn vectors[] = {
    (vector_fn)&__stack_top, /* initial stack pointer */
    kn_reset,                /* reset */
    fault,                   /* NMI */
    fault,                   /* HardFault */
    0, 0, 0, 0, 0, 0, 0,     /* reserved */
    fault,                   /* SVCall */
    0, 0,                    /* reserved */
    fault,                   /* PendSV */
    kn_systick,              /* SysTick */
};
