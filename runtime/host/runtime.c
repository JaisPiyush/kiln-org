/* Kiln runtime for `kiln test` on the host.
 *
 * Output goes to stdout, a panic prints its message and exits with status 101, and registers are
 * a small model: a write is remembered, a read gives the last value written (0 before that).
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
} mock[MOCK_MAX];
static uint32_t mock_len;

uint32_t kn_mock_read(uint32_t addr, uint32_t bits)
{
    for (uint32_t i = 0; i < mock_len; i++) {
        if (mock[i].addr == addr) {
            return bits == 32 ? mock[i].value : mock[i].value & ((1u << bits) - 1u);
        }
    }
    return 0;
}

void kn_mock_write(uint32_t addr, uint32_t bits, uint32_t value)
{
    if (bits < 32) {
        value &= (1u << bits) - 1u;
    }
    for (uint32_t i = 0; i < mock_len; i++) {
        if (mock[i].addr == addr) {
            mock[i].value = value;
            return;
        }
    }
    if (mock_len == MOCK_MAX) {
        kn_panic("the register model is full");
    }
    mock[mock_len].addr = addr;
    mock[mock_len].value = value;
    mock_len++;
}

/* `every` blocks do not run on the host. */
void kn_rt_timer_start(void) {}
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
