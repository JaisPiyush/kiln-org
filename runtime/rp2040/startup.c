/* Kiln runtime for the Raspberry Pi RP2040 (Cortex-M0+).
 *
 * Startup and the output and panic hooks the generated C expects. The arithmetic and memory
 * routines are in runtime/common/support.c. Freestanding: no libc.
 *
 * The system clock runs from the Pico's 12 MHz crystal. `println` and panic messages go out of
 * UART0 (GP0) at 115200 baud, which is what a Pico probe's serial port listens to. None of this
 * has run on a board yet; it follows the RP2040 datasheet and the SVD addresses.
 */
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

extern int kn_program_main(void);

/* ---- clocks ----------------------------------------------------------------------------- */

#define REG(a) (*(volatile uint32_t *)(uintptr_t)(a))

/* The Pico's 12 MHz crystal drives the system clock directly, so timing is exact. Without this
 * the chip runs on its ring oscillator, which is about 6.5 MHz and not accurate. The PLL is left
 * off: 12 MHz is slow but needs no tuning, and a clock solver is future work. */
#define XOSC_CTRL 0x40024000u
#define XOSC_STATUS 0x40024004u
#define XOSC_STARTUP 0x4002400cu
#define CLK_REF_CTRL 0x40008030u
#define CLK_REF_SELECTED 0x40008038u
#define CLK_SYS_CTRL 0x4000803cu
#define CLK_SYS_SELECTED 0x40008044u
#define CLK_PERI_CTRL 0x40008048u

static void clocks_init(void)
{
    REG(XOSC_CTRL) = 0xAA0u;   /* frequency range 1 to 15 MHz */
    REG(XOSC_STARTUP) = 47u;   /* about 1 ms at 12 MHz, in units of 256 cycles */
    REG(XOSC_CTRL) |= 0xFAB000u; /* enable */
    while ((REG(XOSC_STATUS) & 0x80000000u) == 0) {
    }
    REG(CLK_REF_CTRL) = 2u; /* source: the crystal */
    while (REG(CLK_REF_SELECTED) != 4u) {
    }
    REG(CLK_SYS_CTRL) = 0u; /* source: clk_ref */
    while (REG(CLK_SYS_SELECTED) != 1u) {
    }
    REG(CLK_PERI_CTRL) = 1u << 11; /* the UART's clock, from clk_sys */
}

/* ---- output: UART0 on GP0 (TX) and GP1 (RX), 115200 baud 8N1 ---------------------------- */

#define RESETS_RESET 0x4000c000u
#define RESETS_DONE 0x4000c008u
#define IO_GPIO0_CTRL 0x40014004u
#define IO_GPIO1_CTRL 0x4001400cu
#define UART0 0x40034000u

static bool uart_ready;

static void uart_init(void)
{
    /* Take UART0 (bit 22), IO_BANK0 (5) and PADS_BANK0 (8) out of reset. */
    const uint32_t blocks = (1u << 22) | (1u << 5) | (1u << 8);
    REG(RESETS_RESET) &= ~blocks;
    while ((REG(RESETS_DONE) & blocks) != blocks) {
    }
    REG(IO_GPIO0_CTRL) = 2u; /* function 2: UART */
    REG(IO_GPIO1_CTRL) = 2u;
    REG(UART0 + 0x24u) = 6u;    /* integer baud divisor: 12 MHz / (16 * 115200) = 6.51 */
    REG(UART0 + 0x28u) = 33u;   /* fractional part: 0.51 * 64, rounded */
    REG(UART0 + 0x2cu) = 0x70u; /* 8 data bits, FIFOs on */
    REG(UART0 + 0x30u) = 0x301u; /* enable the UART and its transmitter and receiver */
    uart_ready = true;
}

void kn_putc(char c)
{
    if (!uart_ready) {
        uart_init();
    }
    if (c == '\n') {
        kn_putc('\r');
    }
    while ((REG(UART0 + 0x18u) & (1u << 5)) != 0) { /* transmit FIFO full */
    }
    REG(UART0) = (uint32_t)(uint8_t)c;
}

void kn_flush(void)
{
    if (uart_ready) {
        while ((REG(UART0 + 0x18u) & (1u << 3)) != 0) { /* still sending */
        }
    }
}

/* ---- panic ------------------------------------------------------------------------------ */

__attribute__((noreturn)) static void stop(void)
{
    for (;;) {
        __asm__ volatile("wfi");
    }
}

extern void kn_print_cstr(const char *s);
extern void kn_print_bytes(const uint8_t *p, uint32_t n);
extern void kn_print_nl(void);

__attribute__((noreturn)) void kn_panic(const char *msg)
{
    kn_print_cstr("panic: ");
    kn_print_cstr(msg);
    kn_print_nl();
    kn_flush();
    stop();
}

__attribute__((noreturn)) void kn_panic_bytes(const uint8_t *p, uint32_t n)
{
    kn_print_cstr("panic: ");
    kn_print_bytes(p, n);
    kn_print_nl();
    kn_flush();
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
    clocks_init();
    (void)kn_program_main();
    stop();
}

__attribute__((noreturn)) static void fault(void)
{
    stop();
}

#define KN_CPU_HZ 12000000u /* see clocks_init */

/* ---- timer: SysTick counts milliseconds; `every` blocks sleep with WFI between ticks ------ */

#define SYST_CSR (*(volatile uint32_t *)0xE000E010u)
#define SYST_RVR (*(volatile uint32_t *)0xE000E014u)
#define SYST_CVR (*(volatile uint32_t *)0xE000E018u)

static volatile uint32_t kn_ticks;

void kn_systick(void) { kn_ticks++; }

uint32_t kn_rt_millis(void) { return kn_ticks; }

static bool kn_timer_on;

void kn_rt_timer_start(void)
{
    if (kn_timer_on) {
        return;
    }
    kn_timer_on = true;
    SYST_RVR = (KN_CPU_HZ / 1000u) - 1u;
    SYST_CVR = 0;
    SYST_CSR = 7u; /* enable, interrupt, processor clock */
}

/* `delay(d)`: whole milliseconds sleep on the tick (never shorter than asked, up to a tick
 * longer); the rest spins on SysTick's down-counter. */
void kn_rt_delay_us(uint32_t us)
{
    kn_rt_timer_start();
    uint32_t ms = us / 1000u;
    us %= 1000u;
    if (ms != 0) {
        uint32_t end = kn_ticks + ms + 1u;
        while ((int32_t)(kn_ticks - end) < 0) {
            __asm__ volatile("wfi");
        }
    }
    const uint32_t period = SYST_RVR + 1u;
    uint32_t need = us * (KN_CPU_HZ / 1000000u);
    uint32_t last = SYST_CVR;
    uint32_t done = 0;
    while (done < need) {
        uint32_t now = SYST_CVR;
        done += (now <= last) ? last - now : last + period - now;
        last = now;
    }
}

void kn_rt_wfi(void) { __asm__ volatile("wfi"); }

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
    kn_systick,              /* SysTick */
};
