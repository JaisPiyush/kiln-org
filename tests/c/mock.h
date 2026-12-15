/* A made-up C library for the `import c` tests. */
#ifndef MOCK_H
#define MOCK_H

#include <stdbool.h>
#include <stdint.h>

#define MOCK_MAX 255
#define MOCK_NEG (-4)
#define MOCK_HEX 0x10u
#define MOCK_NAME "text"
#define MOCK_SQUARE(x) ((x) * (x))
#define MOCK_FLAG

typedef struct mock_dev mock_dev;
typedef enum { MOCK_OK = 0, MOCK_FAIL = 2 } mock_status;

static inline uint32_t mock_add(uint32_t a, uint32_t b) { return a + b; }
static inline void mock_fill(uint8_t *buf, uint32_t n, uint8_t v)
{
    for (uint32_t i = 0; i < n; i++) {
        buf[i] = v;
    }
}
static inline int32_t mock_sum(const uint8_t *buf, uint32_t n)
{
    int32_t s = 0;
    for (uint32_t i = 0; i < n; i++) {
        s += buf[i];
    }
    return s;
}
static inline void mock_store(uint32_t *out, uint32_t v) { *out = v; }
static inline bool mock_is_even(uint32_t v) { return (v & 1u) == 0; }
static inline mock_status mock_check(int32_t v) { return v < 0 ? MOCK_FAIL : MOCK_OK; }

mock_dev *mock_open(int id);
mock_status mock_close(mock_dev *d);
int mock_printf(const char *fmt, ...);
double mock_half(double x);
void mock_on_event(void (*handler)(int));
struct mock_pair { int a; int b; };
int mock_pair_sum(struct mock_pair p);

#endif
