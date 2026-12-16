# Getting started: checking Kiln by hand in the Renode simulator

You will write small Kiln programs yourself, build them for the Raspberry Pi Pico's chip (RP2040), run them in the Renode simulator, and check that what happens is what the program says should happen. Along the way each exercise doubles as a lesson you can turn into a tutorial later. At the end there is a section on measuring speed with the Embench benchmarks.

**Please read this first (honesty box).**

- **I have not run any of this in Renode.** I downloaded Renode 1.17.1 and read its files, but I was not able to start it in the session that wrote this guide. The platform description in step 3 and the commands in step 4 are written from Renode's own bundled examples and from the Kiln runtime source. Expect to fix small things. Section 9 lists what to try when something does not work, and every fix you make is a finding worth writing down.
- **Renode 1.17.1 has no Raspberry Pi Pico model.** The list of platforms it ships (I checked) has no `rp2040`. So step 3 has you describe a very small RP2040 yourself: processor, memory, the serial port, and just enough fake clock and pin blocks for Kiln's start-up code to get through. This is a *useful* test too, because it makes you see exactly which chip registers Kiln touches.
- **What this proves and what it does not.** Renode runs the real machine code Kiln generates, on a model of the Cortex-M0+ processor. It shows that the program logic, the output, the interrupts and the timing in *simulated* time are right. It does not prove the real chip's clock start-up, boot2, or pin electronics work: your fake blocks agree with the program by construction. The real board is still the final test (see `v0-verification-plan.md`, section 8).

You will need about two hours for steps 1–5 and the first four labs.

## 0. What you need

| You need | Why |
| --- | --- |
| A computer with `cargo` (Rust) | to build `kiln` |
| clang 17 or newer and lld | Kiln uses them to build your program |
| Renode 1.17.1 | the simulator |
| A text editor | to write the programs |
| Optional: Python 3 with Robot Framework | only for the automated checks in section 7 |

## 1. Install the tools

### 1.1 Build Kiln

```sh
cd kiln-core
cargo build --release
export PATH="$PWD/target/release:$PATH"
kiln --help | head -3
```

You should see the `usage: kiln new <name> ...` text. If `kiln build` later complains that it cannot find clang or lld, install them (`brew install llvm lld` on macOS, `apt install clang lld` on Linux). The message tells you which one is missing.

### 1.2 Install Renode

There is no Homebrew cask for Renode. Download it yourself from the Renode releases page (`github.com/renode/renode/releases`), version 1.17.1:

- macOS on Apple Silicon: `renode-1.17.1.osx-arm64-portable.dmg`
- Linux: `renode-1.17.1.linux-portable.tar.gz`
- Windows: `renode-1.17.1.windows-portable.zip`

On macOS, open the disk image and drag `Renode.app` somewhere you own, such as `~/tools`. The first time you start it macOS may refuse because it was downloaded from the internet. That is your decision to make: if you trust the download, allow it in System Settings, Privacy & Security. Then give the program a short name:

```sh
alias renode="$HOME/tools/Renode.app/Contents/MacOS/renode"
renode --version
```

You should see `Renode v1.17.1...`. The same folder holds `renode-test`, which you need only in section 7.

### 1.3 Make a work folder

```sh
mkdir -p ~/kiln-lab/sim && cd ~/kiln-lab
```

Everything you write goes here, not in the repository.

## 2. Your first program, built for the Pico

Create `~/kiln-lab/hello.kn` with a text editor:

```kotlin
fun main() {
    println("hello from Kiln")
}
```

Build it for the RP2040 chip:

```sh
kiln build --target rp2040 hello.kn -o hello
ls -l hello.elf hello.uf2
```

**You should see:** `built hello.elf` and `built hello.uf2`, and the ELF is a few hundred bytes to a couple of kilobytes. The `.uf2` is what you would copy to a real Pico; Renode loads the `.elf`.

Look at what Kiln made, because the next steps depend on it:

```sh
kiln emit-c hello.kn | head -30
```

You will see ordinary C: your `main` becomes a function named `kn_main`, and `println` becomes calls to a print routine. `println` ends up writing bytes to the chip's first serial port, UART0 (the pins GP0 and GP1), at 115200 baud. In Renode we watch that serial port.

## 3. Describe the board to Renode

Renode needs a text file that says what hardware exists. Create `~/kiln-lab/sim/rp2040-minimal.repl` with exactly this content. The comments explain each block, because this file is the lesson: it is the list of everything Kiln's start-up code touches.

```text
// The processor. The RP2040 has two Cortex-M0+ cores; Kiln uses one.
cpu: CPU.CortexM @ sysbus
    cpuType: "cortex-m0+"
    nvic: nvic

// The interrupt controller, which also holds the SysTick timer that `every` and `delay` use.
// Kiln runs the chip at 12 MHz, so SysTick counts at 12 MHz.
nvic: IRQControllers.NVIC @ sysbus 0xE000E000
    priorityMask: 0xC0
    systickFrequency: 12000000
    IRQ -> cpu@0

// 2 MB of flash (execute in place) and 264 KB of RAM, at the RP2040's addresses.
flash: Memory.MappedMemory @ sysbus 0x10000000
    size: 0x200000

sram: Memory.MappedMemory @ sysbus 0x20000000
    size: 0x42000

// UART0 is an ARM PL011, the same design Renode already models. Its interrupt line is 20.
uart0: UART.PL011 @ sysbus 0x40034000
    -> nvic@20

// Blocks Kiln's start-up code writes to and reads back. Plain memory is enough: we pre-load
// the "ready" answers in the run script (section 4) so the waiting loops finish at once.
xosc: Memory.MappedMemory @ sysbus 0x40024000
    size: 0x1000

clocks: Memory.MappedMemory @ sysbus 0x40008000
    size: 0x1000

resets: Memory.MappedMemory @ sysbus 0x4000C000
    size: 0x1000

io_bank0: Memory.MappedMemory @ sysbus 0x40014000
    size: 0x1000

pads_bank0: Memory.MappedMemory @ sysbus 0x4001C000
    size: 0x1000

// The single-cycle IO block (SIO): the LED pin is switched through it. Plain memory cannot
// do "set", "clear" and "toggle" registers, so this one is a small script.
sio: Python.PythonPeripheral @ sysbus 0xD0000000
    size: 0x1000
    initable: true
    script: '''
if request.IsInit:
    out = 0
    oe = 0
elif request.IsRead:
    off = request.Offset
    if off == 0x04:
        request.Value = out         # GPIO_IN: pins read back what is driven
    elif off == 0x10:
        request.Value = out         # GPIO_OUT
    elif off == 0x20:
        request.Value = oe          # GPIO_OE
    else:
        request.Value = 0
elif request.IsWrite:
    off = request.Offset
    v = request.Value
    if off == 0x10:
        out = v
    elif off == 0x14:
        out = out | v               # GPIO_OUT_SET
    elif off == 0x18:
        out = out & ~v              # GPIO_OUT_CLR
    elif off == 0x1C:
        out = out ^ v               # GPIO_OUT_XOR
    elif off == 0x20:
        oe = v
    elif off == 0x24:
        oe = oe | v                 # GPIO_OE_SET
    elif off == 0x28:
        oe = oe & ~v                # GPIO_OE_CLR
    elif off == 0x2C:
        oe = oe ^ v                 # GPIO_OE_XOR
    out = out & 0xFFFFFFFF
    oe = oe & 0xFFFFFFFF
'''
```

**Where these addresses and values come from** (so you can check them yourself): `runtime/rp2040/startup.c` in the repository lists them. The start-up code writes the crystal oscillator (`0x40024000`), waits for bit 31 of its status; switches the reference and system clocks (`0x40008000` block) and waits for them to report the new source; takes the UART, pin and pad blocks out of reset (`0x4000C000`) and waits for the "done" register; sets the UART baud divisors; then calls your program. The SIO addresses (`0xD0000010` and friends) come from `chips/rp2040/RP2040.svd`.

## 4. The run script

Create `~/kiln-lab/sim/run.resc`:

```text
$elf?=@hello.elf

mach create "pico"
machine LoadPlatformDescription @rp2040-minimal.repl

# Show UART0 as a terminal window, so you see what the program prints.
showAnalyzer sysbus.uart0

macro reset
"""
    sysbus LoadELF $elf
    # Kiln's vector table sits right after the 256-byte boot2 block.
    cpu VectorTableOffset 0x10000100
    # The answers the start-up code waits for.
    sysbus WriteDoubleWord 0x40024004 0x80000000
    sysbus WriteDoubleWord 0x40008038 0x4
    sysbus WriteDoubleWord 0x40008044 0x1
    sysbus WriteDoubleWord 0x4000C008 0xFFFFFFFF
"""
runMacro $reset
```

Those four `WriteDoubleWord` lines are the fake hardware answers: the crystal is stable (bit 31 of `XOSC_STATUS`), the reference clock reports source 4 (`CLK_REF_SELECTED`), the system clock reports source 1 (`CLK_SYS_SELECTED`), and every peripheral has finished its reset (`RESET_DONE`).

Run it:

```sh
cd ~/kiln-lab/sim
renode --console run.resc
```

At the `(pico)` prompt type:

```text
start
```

**You should see:** a window (or, with `--console`, text in the terminal) titled `sysbus.uart0` showing

```text
hello from Kiln
```

and the program then sits quiet (Kiln's runtime stops with a `wfi` after `main` returns). Type `quit` to leave.

**It worked if** the line is exactly `hello from Kiln`. **That is your first end-to-end proof:** Kiln source, generated C, clang, lld, the RP2040 start-up code, the clock set-up and the UART driver all ran on a simulated Cortex-M0+.

Useful monitor commands for the rest of this guide:

| Command | What it does |
| --- | --- |
| `start` / `pause` | run / stop simulated time |
| `emulation RunFor "0.5"` | run exactly half a second of *simulated* time, then stop |
| `machine Reset` then `runMacro $reset` | restart the program from the beginning |
| `sysbus ReadDoubleWord 0xD0000010` | read the pins' output register (bit 25 is the LED) |
| `sysbus.cpu PC` | where the processor is now |
| `sysbus.cpu ExecutedInstructions` | how many instructions have run (used for benchmarks) |
| `logLevel -1` | show everything Renode logs (use when something is wrong) |

## 5. Labs: you write the program, Renode says whether you were right

Each lab has a **Goal**, a **Write** instruction in words (not code: you do that), the **Expected result**, and **What this proves**. Build with `kiln build --target rp2040 labN.kn -o labN`, then run with `renode --console run.resc` after editing the first line of the script to `$elf?=@labN.elf`, or pass it on the command line: `renode --console -e '$elf=@labN.elf; include @run.resc; start'`.

If Kiln rejects your program with an error, that is part of the lesson: read the message, run `kiln explain E0xxx` with the code it printed, and fix it.

### Language gotchas (so you do not lose time)

These are things I tripped over while writing sample programs. They are all as designed or known bugs, not mistakes on your side:

- Enum variants are separated by commas on one line or several: `enum Light { Red, Green, Yellow }`.
- `after` is a reserved word (a future `after 30.s { }` block). Do not use it as a variable name.
- Kiln has saturating operators (`+|`, `-|`) but **no wrapping operators**. To wrap on purpose use a cast: `x as u8`.
- A function call used as a statement whose `catch` produces a value that is then thrown away, for example `f() catch e { println("x"); 0 }` on its own line, fails with a C compiler error (`variable 'kn_t4' set but not used`). **This is a compiler bug I found**; I have not fixed it. Workaround: use the value, for example `val _r = f() catch ...` and print `_r`, or make the handler's function return `void`. If you hit it, record it as a defect.
- Registers and pins are used with `import svd "..." as name` and `import board.rp2040.Peripherals`. Programs with `app` and `task main` need the `board` import only if `main` takes `p: Peripherals`.

### Lab 1: arithmetic that cannot silently go wrong

- **Goal:** see checked, saturating and cast behaviour on the chip.
- **Write:** a `main` that prints, one per line: `250 + 5` as a `u8` addition; `250 +| 10` (saturating, `u8`); `3 -| 5` (saturating, `u8`); `300 as u8`; `-1 as u32` from an `i32` variable.
- **Expected output:** `255`, `255`, `0`, `44`, `4294967295`.
- **Then:** change the first line to add `6` instead of `5`.
- **Expected result:** the program prints `panic: ` followed by an overflow message and then stops; nothing after the panic prints. Check the processor is parked: `sysbus.cpu PC` stays the same across two reads, and no further text arrives.
- **Proves:** overflow checks are in the machine code and the panic path reaches the UART.

### Lab 2: structs, methods and `inout`

- **Goal:** values change in place only when you pass `&x`.
- **Write:** a `Point` struct with two `i32` fields, a method that returns the square of the length, a `mut fun` that multiplies both fields, and a function that takes `inout Point`. Print the point at three stages: created as (3, 4); after the `inout` function doubles it; after the `mut fun` doubles it again.
- **Expected output:** (3, 4) and length squared 25; then (6, 8); then (12, 16).
- **Also try:** pass the point without `&`. **Expected:** a compile error, no ELF. (This needs no Renode.)
- **Proves:** value semantics and `inout` lower correctly.

### Lab 3: errors and `defer`

- **Goal:** see cleanup run on both the success and the failure path.
- **Write:** an error set with two variants; a function returning that error type that fails for input 0 and otherwise returns the input doubled; a second function that calls it with `try`, uses `defer println("cleanup")` and prints what it is doing. Call the second function once with 5 and once with 0 (handle the failure with `catch`, printing the error's name).
- **Expected output:** the 5 case prints its work line, `cleanup`, then the value 10; the 0 case prints its work line, `cleanup`, then the error name. `cleanup` appears exactly once per call, **after** the work line and **before** the result line.
- **Proves:** `defer` runs on every path; errors are values.

### Lab 4: units

- **Goal:** units are typed, and at run time they are plain integers in a base unit.
- **Write:** print `500.ms + 1.s` as a number (`as u32`); `48.MHz` as a number; `3.3.V / 10.kOhm` as a number; `2.s / 500.ms`; `115200.baud` as a number.
- **Expected output:** `1500000`, `48000000`, `330`, `4`, `115200` (microseconds, hertz, microamps, a plain count, baud).
- **Then:** write `delay(500)` and build. **Expected:** compile error E0302. Write `1.s + 1.Hz`. **Expected:** E0371.
- **Proves:** the type system catches unit mistakes; the numbers are exact.

### Lab 5: a table built at compile time

- **Goal:** `comptime` runs on the compiler, not the chip.
- **Write:** a function that builds the 256-entry CRC-32 table for polynomial `0xEDB88320`; a constant set with `comptime` from it; a function that computes the CRC-32 of a byte array using the table; print the CRC-32 of the nine bytes `"123456789"` (49 to 57), and print table entries 0, 1 and 255.
- **Expected output:** table entries `0`, `1996959894`, `755167117`; CRC `3421780262`.
- **Check the claim:** `kiln emit-c lab5.kn | grep -c kn_ct` should be non-zero, and the generated C contains the numbers of the table, not a loop that computes them.
- **Then in Renode:** run `sysbus.cpu ExecutedInstructions` after the program finishes. Note the number: it is small because no table is built at run time. (Compare in lab 11.)
- **Proves:** compile-time evaluation and correct code for a real algorithm.

### Lab 6: timed events with `every`

- **Goal:** check that interrupts and timing work in *simulated* time.
- **Write:** an `app` with a `task main` containing an `every 100.ms` block that prints a counter and stops the program after 5 ticks.
- **Run:** `machine Reset`, `runMacro $reset`, then step simulated time and count printed lines:
  1. `emulation RunFor "0.35"`. **Expected: 3 lines** printed (ticks at 100, 200 and 300 ms).
  2. `emulation RunFor "0.2"`. **Expected: 5 lines in total**, and nothing more afterwards (the program has stopped).
- **Expected output:** the counter values `1` to `5`, one per line.
- **Proves:** SysTick, the interrupt handler, `every` scheduling and `wfi` sleeping agree with the 12 MHz clock the runtime assumes. If the counts are off, the runtime's `KN_CPU_HZ` or the platform's `systickFrequency` disagree: change one and re-run (a useful experiment in itself).

### Lab 7: the LED pin

- **Goal:** watch a pin change through the chip's registers.
- **Write:** an `app` that takes `p: Peripherals`, makes GP25 an output, and toggles it in an `every 250.ms` block, for ever. The `import board.rp2040.Peripherals` line is required.
- **Run with:** `start`, then step the simulated clock and read the pin register:
  ```text
  emulation RunFor "0.3"
  sysbus ReadDoubleWord 0xD0000010
  emulation RunFor "0.25"
  sysbus ReadDoubleWord 0xD0000010
  emulation RunFor "0.25"
  sysbus ReadDoubleWord 0xD0000010
  ```
- **Expected:** `0x02000000` (bit 25 set), then `0x00000000`, then `0x02000000`: the bit alternates every 250 ms. Also `sysbus ReadDoubleWord 0xD0000020` (output-enable) reads `0x02000000` once the program has set the pin up.
- **Proves:** the pin driver writes the right registers in the right order, and `every` keeps time. (This exercises the same register addresses a real Pico needs.)

### Lab 8: timing a delay

- **Goal:** `delay` waits as long as it says.
- **Write:** a program that prints `start`, calls `delay(2.s)`, and prints `end`.
- **Run:** `start`, `emulation RunFor "1.9"`: only `start` should have printed. `emulation RunFor "0.2"`: `end` appears.
- **Proves:** delay is not too short. (It may be up to one millisecond tick too long: that is by design.)

### Lab 9: the panic path and exit

- **Goal:** failures are visible and stop the program.
- **Write:** a program that indexes an array out of bounds (use a variable index computed at run time so the compiler cannot reject it), and another that divides by a variable that is zero.
- **Expected:** `panic:` followed by a message naming the failure; nothing printed afterwards; the processor loops in `wfi` (its PC stays within a few bytes across reads).
- **Proves:** bounds and division checks exist in the machine code, not just in the C text.

### Lab 10: your own idea

Write any small program (a state machine, a checksum, a fixed-size queue). Predict the output on paper first, then check it in Renode. This is the lab that tends to find bugs, because you will use combinations the sample tests do not.

### Lab 11: compare with C (the beginning of the benchmark work)

- **Goal:** the same algorithm in Kiln and in C, same simulated chip, instruction counts side by side.
- **Write:** the CRC-32 of 9 bytes done *without* a table in Kiln (8 shifts per byte), and the same in C. See section 8 for how to build and measure the C version.
- **Measure:** run each to completion, then read `sysbus.cpu ExecutedInstructions`. Subtract the count of an empty `main` built the same way (the baseline) so start-up cost does not count.
- **Expected:** both give the same CRC, `3421780262`. The Kiln count is higher in this release because v0 builds with overflow and bounds checks always on; record the ratio.
- **Proves:** correctness, and gives you the first number for section 8.

## 6. Checking more than the output

Renode lets you look under the program. Three checks worth doing once:

1. **Single stepping.** `pause`, then `sysbus.cpu Step 1` repeatedly and `sysbus.cpu PC`. From a reset, the first instruction must be at the address stored in word 1 of the vector table (`sysbus ReadDoubleWord 0x10000104`, with bit 0 cleared). Then `sysbus.cpu PC` should reach the `kn_reset` function. Find its address with `kiln build ... ; llvm-objdump -t hello.elf | grep kn_reset` (or `nm`).
2. **Breakpoints by symbol.** `sysbus.cpu AddHook \`sysbus GetSymbolAddress "kn_main"\` "self.Log(LogLevel.Info, 'main reached')"` (backticks run a command and use its result). Run; the log should say `main reached` exactly once, after the clock set-up.
3. **Where the time goes.** `sysbus.cpu ExecutedInstructions` before and after a function, using `pause` at known points, tells you how expensive each part of your program is.

## 7. Automating a lab (optional)

Once a lab passes by hand, you can freeze it as a repeatable test with Renode's Robot Framework runner. Create `~/kiln-lab/sim/lab1.robot`:

```text
*** Settings ***
Suite Setup       Setup
Suite Teardown    Teardown
Test Setup        Reset Emulation
Test Teardown     Test Teardown
Resource          ${RENODEKEYWORDS}

*** Variables ***
${UART}           sysbus.uart0
${ELF}            ${CURDIR}/../lab1.elf

*** Test Cases ***
Lab 1 Prints The Arithmetic
    Execute Command    mach create "pico"
    Execute Command    machine LoadPlatformDescription @${CURDIR}/rp2040-minimal.repl
    Execute Command    sysbus LoadELF @${ELF}
    Execute Command    cpu VectorTableOffset 0x10000100
    Execute Command    sysbus WriteDoubleWord 0x40024004 0x80000000
    Execute Command    sysbus WriteDoubleWord 0x40008038 0x4
    Execute Command    sysbus WriteDoubleWord 0x40008044 0x1
    Execute Command    sysbus WriteDoubleWord 0x4000C008 0xFFFFFFFF
    Create Terminal Tester    ${UART}    endLineOption=TreatCarriageReturnAsEndLine
    Start Emulation
    Wait For Line On Uart    255
    Wait For Line On Uart    4294967295
```

Run it with `renode-test lab1.robot` (the first run installs Python packages Robot Framework needs; read what it asks before agreeing). The runner prints `PASS` or a failure with the line it was still waiting for. Kiln sends `\r\n` at the end of each line, which is why the tester is told to treat carriage return as a line end.

Each lab is one `Test Case`. Keeping them in `sim/` gives you a regression suite you wrote yourself.

## 8. Embench: speed and size benchmarks

[Embench IoT](https://github.com/embench/embench-iot) is a suite of about twenty small C programs for comparing embedded compilers and chips. It is the right tool to answer "is Kiln's output as fast and as small as C?", which the design claims ("output speed matches C").

### 8.1 Read this before you start

- **Licence.** Embench is mostly GPL-3.0, with some benchmark files under other licences. Kiln's repository is MIT or Apache-2.0. **A Kiln port of a benchmark is a derived work.** Keep Embench and your ports in a folder *outside* the repository (`~/kiln-lab/embench`) and do not commit them, unless the owner decides otherwise. Writing your own implementation of the same algorithm (CRC-32, matrix multiply, prime counting) is fine to commit.
- **What Kiln v0 can run.** The generated C has no floating point yet, so the integer benchmarks are the candidates: `crc32`, `matmult-int`, `primecount`, `tarai`, `ud`, `aha-mont64`, `md5sum`, `nettle-sha256`, `nettle-aes`, `edn`, `huffbench`, `nsichneu`, `statemate`, `slre`, `sglib-combined`, `qrduino`, `picojpeg`, `wikisort`. Skip `cubic`, `minver`, `nbody`, `st` (floating point). Start with the first three; they are small.
- **Kiln v0 is not a fair speed contest.** It has one build mode (`debug`): overflow, bounds and division checks are always on. The design's `release-fast` and `release-small` modes do not exist yet. Expect Kiln to be slower than the C reference, and report both numbers; the gap is the price of the checks. Do not draw a "Kiln is slower than C" conclusion for v1 from v0 results.
- **What Renode measures.** It counts instructions exactly, but it does not model the Cortex-M0+'s memory wait states or flash cache, so instruction count is a *proxy* for cycles, not cycles. Use it to compare two builds of the same algorithm on the same model. Do not publish it as the Pico's speed.

### 8.2 Get the benchmark and build the C reference

```sh
cd ~/kiln-lab
git clone https://github.com/embench/embench-iot.git embench
ls embench/src
```

Each benchmark is a folder (for example `embench/src/crc32/crc_32.c`) with `initialise_benchmark`, `benchmark_body`, `verify_benchmark`. Embench's own harness (`support/main.c`) calls them and times with a board-specific hook. You will not use that harness. Write your own small C driver file `bench_main.c` that:

1. calls `initialise_benchmark()`;
2. calls `benchmark_body(1)` once (the local scale factor of one is enough to compare);
3. calls `verify_benchmark(result)` and prints `PASS` or `FAIL` over the UART;
4. then stops in an infinite loop.

Build the C reference with the same compiler and chip settings Kiln uses, so the comparison is fair. The flags Kiln passes are in `crates/kiln-cli/src/toolchain.rs`; for a Cortex-M0+ they are roughly:

```sh
clang --target=thumbv6m-none-eabi -mcpu=cortex-m0plus -Os -ffreestanding -nostdlib \
      -c embench/src/crc32/crc_32.c bench_main.c
```

You also need start-up code and a linker script for the Pico. Reuse Kiln's own so both sides share them: `runtime/rp2040/startup.c`, `runtime/rp2040/link.ld`, the boot2 build. Easiest route: make a one-function Kiln program that only calls your C driver through `import c`, so `kiln build --target rp2040` does the linking and gives you a ready UF2 and ELF of the C benchmark. (Check `[c]` in a project's `kiln.toml` for adding C sources.)

### 8.3 The Kiln version

Write the same algorithm in Kiln yourself. Keep the data identical (the same input bytes and sizes) so that the result matches the C version. The verify step is simple: the Kiln program prints the result, and you compare it with the number the C reference prints.

### 8.4 Measure

For each of the Kiln build, the C build and an empty-`main` baseline:

```text
renode --console -e '$elf=@NAME.elf; include @run.resc; start'
```

When the UART shows `PASS` (or the result), `pause`, then:

```text
sysbus.cpu ExecutedInstructions
```

Record: instructions executed, minus the baseline's; flash size (`llvm-size NAME.elf`, the `text` + `data` columns); RAM (`data` + `bss`). Repeat three times; the count should be identical every time, because the simulation is deterministic. If it is not, something in your platform file (an uninitialised register) is leaking randomness: that is itself a finding.

### 8.5 Report

| Benchmark | C instructions | Kiln instructions | Ratio | C flash | Kiln flash | Same result? |
| --- | --- | --- | --- | --- | --- | --- |
| crc32 | | | | | | |
| matmult-int | | | | | | |
| primecount | | | | | | |

Also note the clang version, whether you used `-Os` or `-O2` on the C side, and that Kiln was in its `debug` mode.

## 9. When something does not work

| Symptom | Probably | Try |
| --- | --- | --- |
| `Could not find a platform description` or a parse error in `rp2040-minimal.repl` | a typo, or Renode 1.17.1 wants different words than I used | read the error line, compare with `platforms/cpus/stm32f0.repl` inside `Renode.app/Contents/MacOS/platforms/cpus/` (open it as text) |
| `Unknown type` for a peripheral | my guess of a model name is wrong | search the same folder for a similar line, for example `grep -rn PL011 platforms/cpus` |
| The UART window stays empty | the program is stuck in the start-up code | `pause`, then `sysbus.cpu PC`. Look the address up in `llvm-objdump -d hello.elf`. If it is in a `while` loop in `clocks_init`, one of the four preloaded values in `run.resc` is wrong; compare with `startup.c` |
| The window shows garbage or nothing but the program ran | baud settings are not modelled, so this is unlikely; check the UART address `0x40034000` and that `showAnalyzer sysbus.uart0` used the name you gave | `logLevel -1` and look for writes to unimplemented registers |
| The program prints `hello` and then Renode reports an exception | a fault (HardFault) | `sysbus.cpu PC` and `logLevel -1`; a read of an unmodelled register address will be named in the log. Add a `MappedMemory` block for it, and write down which register it was |
| `every` never fires | SysTick not running | `sysbus ReadDoubleWord 0xE000E010` should have its lowest three bits set (7) once the program has started the timer; check `systickFrequency` |
| Lab 6 counts are off by one | the first tick time depends on when SysTick started | note it, and check with a longer run; the *spacing* of ticks must be 100 ms |
| `renode-test` cannot find Python packages | first-time set-up | run it once and follow its prompts; use a virtual environment |
| Kiln says `E0xxx` | a mistake in your program | `kiln explain E0xxx` |
| `kiln build --target rp2040` says clang or lld is missing | tools | install them as in step 1.1 |

When you fix anything in `rp2040-minimal.repl` or `run.resc`, keep the corrected files. They are the beginning of a proper Renode platform for the Pico, and the owner may want them added to the repository (they would go in a `renode/` folder with an ADR).

## 10. What to send back

1. The final `rp2040-minimal.repl` and `run.resc` that worked.
2. For each lab: pass or fail, the output you saw (copy the UART text), and any number you measured.
3. The benchmark table from section 8.5.
4. Every compiler error you did not expect, with the program that caused it. (These are the most valuable findings.)
5. Anything in this guide that was wrong or unclear: please fix the guide itself.
