# ADR 0015: Quantities and units in v0

Status: Proposed

## Problem

The spec says `delay(500)` must not compile and `delay(500.ms)` must, that `ms` and `us` mix by compile-time conversion, and that at run time units are plain integers. It describes `ms` as a comptime prelude function. v0 has no comptime evaluator for user functions yet (that comes later in this phase), and no generic dimension algebra.

## Decisions

1. **Seven built-in dimensions**, each a type with a fixed base unit: `Duration` (microseconds), `Frequency` (hertz), `Resistance` (ohms), `Voltage` (millivolts), `Current` (microamperes), `DataSize` (bytes), `Baud` (baud). At run time each is a `u32`.
2. **`n.unit` on a literal is a quantity**: `ns us ms s min`, `Hz kHz MHz GHz`, `Ohm kOhm MOhm`, `mV V`, `uA mA A`, `B KB MB`, `baud`. The checker computes the base-unit count while checking. It must be a whole number that fits in 32 bits (E0370): `1500.ns` is rejected, `3.3.V` is 3300. `KB` and `MB` are 1024 and 1 048 576.
3. **Operators:** `+ - +| -|` and comparisons need the same dimension on both sides. Quantity `* /` a `u32` gives a quantity (the integer may be written on either side of `*`). Quantity `/` the same quantity gives a `u32`. Ohm's law is built in: `Voltage / Resistance` and `Voltage / Current` give `Current` and `Resistance`, and `Current * Resistance` gives `Voltage`, rescaled by 1000 because the base units are mV, uA and ohm (`3.3.V / 10.kOhm` is 330 uA, which is 0.33 mA). Everything else is E0371. A bare number is never a quantity: `delay(500)` is an ordinary type mismatch (E0302).
4. **`q as u32`** gives the base-unit count, for printing and for hardware that wants a raw count. There is no cast the other way in v0.
5. **Not done:** other derived units, units on non-literals (`n.ms` for a variable `n`), `Duration` over about 71 minutes, run-time overflow checks beyond the usual `u32` ones, and user-defined units.
6. `bit` and `kbit` are not units in v0; they stay reserved for the integer `bit` method.

7. **`delay(d: Duration)` is a built-in function**, as the spec's example needs. Whole milliseconds sleep on the SysTick tick (never shorter than asked, up to a tick longer); the remainder spins on SysTick's counter. Under `kiln test` it returns at once.

## Consequences

- No new run-time code: quantities use the existing `u32` helpers, so the same overflow checks apply.
- Tests: `tests/run/units.kn` (QEMU), `tests/check/pass/units.kn`, six failing programs in `tests/check/fail/unit_*.kn`.
