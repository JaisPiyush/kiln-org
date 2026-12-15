/* Kiln runtime for `kiln test` on the host.
 *
 * Output goes to stdout, a panic prints its message and exits with status 101, and registers are
 * a model: a write is remembered, a read gives the last value written (the reset value before
 * that), and every write is counted and numbered so a test can check their order.
 * The runner starts this program once per test: `host --list` prints the names, `host N` runs
 * test N.
 */
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

extern const uint32_t kn_test_count;
extern const char *const kn_test_names[];
extern void kn_test_run(uint32_t i);

void kn_print_bytes(const uint8_t *p, uint32_t n) { fwrite(p, 1, n, stdout); }
void kn_print_cstr(const char *s) { fputs(s, stdout); }
void kn_print_nl(void) { fputc('\n', stdout); }

void kn_print_u64(uint64_t v, uint32_t base, uint32_t width, char fill, bool upper)
{
    char buf[72];
    uint32_t n = 0;
    do {
        uint32_t d = (uint32_t)(v % base);
        buf[n++] = (char)(d < 10 ? '0' + d : (upper ? 'A' : 'a') + d - 10);
        v /= base;
    } while (v != 0);
    for (uint32_t i = n; i < width; i++) {
        fputc(fill, stdout);
    }
    while (n > 0) {
        fputc(buf[--n], stdout);
    }
}

void kn_print_i64(int64_t v, uint32_t width, char fill)
{
    char buf[24];
    int n = snprintf(buf, sizeof buf, "%lld", (long long)v);
    for (int i = n; i < (int)width; i++) {
        fputc(fill, stdout);
    }
    fputs(buf, stdout);
}

void kn_print_bool(bool b) { fputs(b ? "true" : "false", stdout); }

__attribute__((noreturn)) void kn_panic(const char *msg)
{
    fflush(stdout);
    fprintf(stderr, "panic: %s\n", msg);
    exit(101);
}

__attribute__((noreturn)) void kn_panic_bytes(const uint8_t *p, uint32_t n)
{
    fflush(stdout);
    fprintf(stderr, "panic: %.*s\n", (int)n, (const char *)p);
    exit(101);
}

/* ---- registers ---------------------------------------------------------------------------- */

#define MOCK_MAX 4096u
static struct {
    uint32_t addr;
    uint32_t value;
    bool written;    /* false: the register still has its reset value */
    uint32_t reads;  /* how many reads (peek does not count) */
    uint32_t writes; /* how many writes */
    uint32_t last;   /* place of the last write among all writes, from 1 */
} mock[MOCK_MAX];
static uint32_t mock_len;
static uint32_t mock_seq;

static uint32_t mask(uint32_t value, uint32_t bits)
{
    return bits == 32 ? value : value & ((1u << bits) - 1u);
}

/* The slot of a register, or -1 if nobody has written it (and `create` is false). */
static int find(uint32_t addr, bool create)
{
    for (uint32_t i = 0; i < mock_len; i++) {
        if (mock[i].addr == addr) {
            return (int)i;
        }
    }
    if (!create) {
        return -1;
    }
    if (mock_len == MOCK_MAX) {
        kn_panic("the register model is full");
    }
    mock[mock_len].addr = addr;
    mock[mock_len].value = 0;
    mock[mock_len].written = false;
    mock[mock_len].reads = 0;
    mock[mock_len].writes = 0;
    mock[mock_len].last = 0;
    return (int)mock_len++;
}

/* A register nobody wrote has its reset value. */
uint32_t kn_mock_peek(uint32_t addr, uint32_t bits, uint32_t reset)
{
    int i = find(addr, false);
    return mask(i < 0 || !mock[i].written ? reset : mock[i].value, bits);
}

/* What the program's own reads use: like a peek, and counted. */
uint32_t kn_mock_read(uint32_t addr, uint32_t bits, uint32_t reset)
{
    int i = find(addr, true);
    mock[i].reads++;
    return mask(mock[i].written ? mock[i].value : reset, bits);
}

uint32_t kn_mock_reads(uint32_t addr)
{
    int i = find(addr, false);
    return i < 0 ? 0 : mock[i].reads;
}

void kn_mock_write(uint32_t addr, uint32_t bits, uint32_t value)
{
    int i = find(addr, true);
    mock[i].value = mask(value, bits);
    mock[i].written = true;
    mock[i].writes++;
    mock[i].last = ++mock_seq;
}

uint32_t kn_mock_writes(uint32_t addr)
{
    int i = find(addr, false);
    return i < 0 ? 0 : mock[i].writes;
}

uint32_t kn_mock_last_write(uint32_t addr)
{
    int i = find(addr, false);
    return i < 0 ? 0 : mock[i].last;
}

/* `every` blocks do not run on the host. */
void kn_rt_timer_start(void) {}
void kn_rt_delay_us(uint32_t us) { (void)us; } /* tests do not wait */
uint32_t kn_rt_millis(void) { return 0; }
void kn_rt_wfi(void) {}

int main(int argc, char **argv)
{
    if (argc == 2 && strcmp(argv[1], "--list") == 0) {
        for (uint32_t i = 0; i < kn_test_count; i++) {
            puts(kn_test_names[i]);
        }
        return 0;
    }
    if (argc == 2) {
        kn_test_run((uint32_t)atoi(argv[1]));
        fflush(stdout);
        return 0;
    }
    return 2;
}
