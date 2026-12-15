/* Kiln runtime for the QEMU `microbit` machine (Cortex-M0).
 *
 * Startup code, the memory routines clang may call, and output over ARM semihosting.
 * Freestanding: no libc. The generated program provides `kn_program_main`.
 */
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

extern int kn_program_main(void);

/* ---- 64-bit arithmetic -------------------------------------------------------------------
 *
 * The Cortex-M0 has no divide instruction and only a 32-bit multiply, and this build links no
 * compiler-rt. The generated C never uses 64-bit `*`, `/` or `%` directly: it calls these.
 * Shift-and-subtract is slow but small and obviously correct. Nothing here may use a 64-bit
 * `*`, `/` or `%` itself, or the compiler would call the routine being defined.
 */

uint64_t kn_udivmod64(uint64_t n, uint64_t d, uint64_t *rem)
{
    uint64_t q = 0;
    uint64_t r = 0;
    for (int i = 63; i >= 0; i--) {
        r = (r << 1) | ((n >> i) & 1u);
        if (r >= d) {
            r -= d;
            q |= (uint64_t)1 << i;
        }
    }
    *rem = r;
    return q;
}

uint64_t kn_udiv64(uint64_t n, uint64_t d)
{
    uint64_t r;
    return kn_udivmod64(n, d, &r);
}

uint64_t kn_urem64(uint64_t n, uint64_t d)
{
    uint64_t r;
    kn_udivmod64(n, d, &r);
    return r;
}

/* Signed division through magnitudes, so INT64_MIN needs no special case until the quotient. */
int64_t kn_sdiv64(int64_t a, int64_t b)
{
    uint64_t ua = a < 0 ? 0 - (uint64_t)a : (uint64_t)a;
    uint64_t ub = b < 0 ? 0 - (uint64_t)b : (uint64_t)b;
    uint64_t q = kn_udiv64(ua, ub);
    return ((a < 0) != (b < 0)) ? (int64_t)(0 - q) : (int64_t)q;
}

int64_t kn_srem64(int64_t a, int64_t b)
{
    uint64_t ua = a < 0 ? 0 - (uint64_t)a : (uint64_t)a;
    uint64_t ub = b < 0 ? 0 - (uint64_t)b : (uint64_t)b;
    uint64_t r = kn_urem64(ua, ub);
    return a < 0 ? (int64_t)(0 - r) : (int64_t)r;
}

/* 32 x 32 -> 64 from 16-bit pieces: the M0 multiplier gives only the low 32 bits. */
static uint64_t mul32x32(uint32_t a, uint32_t b)
{
    uint32_t al = a & 0xFFFFu, ah = a >> 16;
    uint32_t bl = b & 0xFFFFu, bh = b >> 16;
    uint32_t p0 = al * bl, p1 = al * bh, p2 = ah * bl, p3 = ah * bh;
    uint32_t mid = (p0 >> 16) + (p1 & 0xFFFFu) + (p2 & 0xFFFFu);
    uint32_t lo = (p0 & 0xFFFFu) | (mid << 16);
    uint32_t hi = p3 + (p1 >> 16) + (p2 >> 16) + (mid >> 16);
    return ((uint64_t)hi << 32) | lo;
}

/* Unsigned multiply that reports overflow. Returns true if the product does not fit. */
bool kn_umul64(uint64_t a, uint64_t b, uint64_t *out)
{
    uint32_t al = (uint32_t)a, ah = (uint32_t)(a >> 32);
    uint32_t bl = (uint32_t)b, bh = (uint32_t)(b >> 32);
    if (ah != 0 && bh != 0) {
        *out = 0;
        return true;
    }
    uint64_t low = mul32x32(al, bl);
    uint64_t cross = mul32x32(ah, bl) + mul32x32(al, bh); /* one term is zero */
    bool overflow = (cross >> 32) != 0;
    uint64_t shifted = cross << 32;
    uint64_t sum = low + shifted;
    if (sum < low) {
        overflow = true;
    }
    *out = sum;
    return overflow;
}

/* ---- compiler support routines ---------------------------------------------------------- */

uint64_t __aeabi_lmul(uint64_t a, uint64_t b)
{
    uint32_t al = (uint32_t)a, ah = (uint32_t)(a >> 32);
    uint32_t bl = (uint32_t)b, bh = (uint32_t)(b >> 32);
    return mul32x32(al, bl) + ((uint64_t)(al * bh + ah * bl) << 32);
}

uint64_t __aeabi_llsl(uint64_t v, int n)
{
    uint32_t lo = (uint32_t)v, hi = (uint32_t)(v >> 32);
    if (n >= 32) {
        hi = lo << (n - 32);
        lo = 0;
    } else if (n > 0) {
        hi = (hi << n) | (lo >> (32 - n));
        lo <<= n;
    }
    return ((uint64_t)hi << 32) | lo;
}

uint64_t __aeabi_llsr(uint64_t v, int n)
{
    uint32_t lo = (uint32_t)v, hi = (uint32_t)(v >> 32);
    if (n >= 32) {
        lo = hi >> (n - 32);
        hi = 0;
    } else if (n > 0) {
        lo = (lo >> n) | (hi << (32 - n));
        hi >>= n;
    }
    return ((uint64_t)hi << 32) | lo;
}

int64_t __aeabi_lasr(int64_t v, int n)
{
    uint32_t lo = (uint32_t)v;
    int32_t hi = (int32_t)(v >> 32);
    if (n >= 32) {
        lo = (uint32_t)(hi >> (n - 32 > 31 ? 31 : n - 32));
        hi = hi < 0 ? -1 : 0;
    } else if (n > 0) {
        lo = (lo >> n) | ((uint32_t)hi << (32 - n));
        hi >>= n;
    }
    return (int64_t)(((uint64_t)(uint32_t)hi << 32) | lo);
}

/* 32-bit division: `n / d` and `n % d` call these. They return quotient in r0, remainder in r1,
 * which is how a 64-bit return value (low word, high word) is laid out. */
static uint64_t udivmod32(uint32_t n, uint32_t d)
{
    uint32_t q = 0, r = 0;
    for (int i = 31; i >= 0; i--) {
        r = (r << 1) | ((n >> i) & 1u);
        if (r >= d) {
            r -= d;
            q |= (uint32_t)1 << i;
        }
    }
    return ((uint64_t)r << 32) | q;
}

uint32_t __aeabi_uidiv(uint32_t n, uint32_t d)
{
    return (uint32_t)udivmod32(n, d);
}

uint64_t __aeabi_uidivmod(uint32_t n, uint32_t d)
{
    return udivmod32(n, d);
}

static uint64_t idivmod32(int32_t n, int32_t d)
{
    uint32_t un = n < 0 ? 0u - (uint32_t)n : (uint32_t)n;
    uint32_t ud = d < 0 ? 0u - (uint32_t)d : (uint32_t)d;
    uint64_t both = udivmod32(un, ud);
    uint32_t q = (uint32_t)both, r = (uint32_t)(both >> 32);
    if ((n < 0) != (d < 0)) {
        q = 0u - q;
    }
    if (n < 0) {
        r = 0u - r;
    }
    return ((uint64_t)r << 32) | q;
}

int32_t __aeabi_idiv(int32_t n, int32_t d)
{
    return (int32_t)(uint32_t)idivmod32(n, d);
}

uint64_t __aeabi_idivmod(int32_t n, int32_t d)
{
    return idivmod32(n, d);
}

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

/* ---- memory routines the compiler may emit calls to ------------------------------------- */

void *memcpy(void *dst, const void *src, size_t n);
void *memset(void *dst, int c, size_t n);
void __aeabi_memcpy(void *d, const void *s, size_t n) { memcpy(d, s, n); }
void __aeabi_memcpy4(void *d, const void *s, size_t n) { memcpy(d, s, n); }
void __aeabi_memcpy8(void *d, const void *s, size_t n) { memcpy(d, s, n); }
void __aeabi_memset(void *d, size_t n, int c) { memset(d, c, n); }
void __aeabi_memset4(void *d, size_t n, int c) { memset(d, c, n); }
void __aeabi_memset8(void *d, size_t n, int c) { memset(d, c, n); }
void __aeabi_memclr(void *d, size_t n) { memset(d, 0, n); }
void __aeabi_memclr4(void *d, size_t n) { memset(d, 0, n); }
void __aeabi_memclr8(void *d, size_t n) { memset(d, 0, n); }


void *memcpy(void *dst, const void *src, size_t n)
{
    uint8_t *d = dst;
    const uint8_t *s = src;
    while (n-- != 0) {
        *d++ = *s++;
    }
    return dst;
}

void *memmove(void *dst, const void *src, size_t n)
{
    uint8_t *d = dst;
    const uint8_t *s = src;
    if (d < s) {
        while (n-- != 0) {
            *d++ = *s++;
        }
    } else {
        d += n;
        s += n;
        while (n-- != 0) {
            *--d = *--s;
        }
    }
    return dst;
}

void *memset(void *dst, int c, size_t n)
{
    uint8_t *d = dst;
    while (n-- != 0) {
        *d++ = (uint8_t)c;
    }
    return dst;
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

typedef void (*vector_fn)(void);

__attribute__((section(".vectors"), used)) static const vector_fn vectors[] = {
    (vector_fn)&__stack_top, /* initial stack pointer */
    kn_reset,                /* reset */
    fault,                   /* NMI */
    fault,                   /* HardFault */
};
