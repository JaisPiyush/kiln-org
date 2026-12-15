# ADR 0017: `app`, `task` and `every` in v0

Status: Proposed

## Problem

The spec lowers event blocks to interrupt handlers and async tasks, with the core asleep between events. v0 has no board layer (pin typestates, `Peripherals`), no priorities and no async, but blinky must be an `app` with `every 500.ms { … }`.

## Decisions

1. **One timer: SysTick, 1 ms.** `kn_rt_timer_start` sets it up and its handler counts milliseconds in a volatile counter. The runtime of each target provides `kn_rt_timer_start`, `kn_rt_millis` and `kn_rt_wfi` (`WFI`) and puts the handler in the vector table.
2. **The task ends in a scheduler loop.** `every` statements at the top of the `main` task, plus `every` blocks written directly in the `app`, become one `for (;;)` loop: run each block whose time has come, then `WFI`. The bodies sit in the task's own C scope, so they see its variables, and they never run at the same time. Because only one block runs at a time and the handler touches only the counter, no locking is needed. A block that takes longer than another's interval delays it.
3. **Intervals** must be written quantities in whole milliseconds (E0391); nothing may follow the `every` blocks in a task (E0391). `return` inside a block ends the task, and so the program under QEMU.
4. **Clocks:** QEMU's `microbit` is assumed to run at 16 MHz. The RP2040 start-up code switches the system clock to the Pico's 12 MHz crystal (ADR 0020), so intervals there are exact if the board has that crystal.
5. **One `app` per program, one `main` task with no parameters.** `task main(p: Peripherals)` and pin typestates need the board layer and are E0260.

## Not done

`on` and `after` blocks, `shared` variables and priorities, several tasks, nested `every`, the `board.*` modules, and the eight-line blinky of the syntax tour. `examples/blinky.kn` is the same program with its register setup written out.

## Consequences

- Tests: `tests/run/every.kn` (QEMU: two blocks, shared locals, order of events), failing programs in `tests/codegen/fail/`. The RP2040 build tests cover the new vector table and size.
- Nothing about RP2040 timing is measured; there is no board here.
