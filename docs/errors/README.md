# Kiln error codes

Every error and warning has a stable code. `kiln explain E0302` prints the page for a code. Codes are never reused: a retired code keeps its page with a note.

| Range | Area |
| --- | --- |
| E0001–E0005 | Lexer: strings, numbers, characters, comments |
| E0100–E0105 | Parser: syntax and limits |
| E0201–E0203 | Names: duplicate definitions, an SVD file or C header that cannot be loaded |
| E0250 | Features the v0 compiler does not implement yet |
| E0260–E0261 | The C backend: forms it cannot generate yet, a missing or wrong `main` |
| E0301–E0317 | Type checking: types, calls, operators, control flow, errors and optionals |
| E0320–E0321 | Methods and fields |
| E0330–E0331 | Parameter conventions (`inout`) |
| E0340–E0345 | Mutability |
| E0350–E0351 | Indexing and struct literals |
| E0360–E0365 | Registers from `import svd`, names from `import c` |
| E0370–E0371 | Quantities: `500.ms`, `48.MHz`, `3.3.V` |
| E0380–E0381 | `comptime` evaluation |
| E0390 | `embed` |
| E0391 | `every` blocks |
| E0392 | `@test` functions |
| E0394–E0396 | The board layer: pins and `Peripherals` |
| E0397 | `@export` |
| E0398 | `into_alt` |
| E0412 | A pin used twice |

## All codes

- [E0001](E0001.md): A string, comment or interpolation is never closed
- [E0002](E0002.md): Unexpected character
- [E0003](E0003.md): Bad number
- [E0004](E0004.md): Bad escape, character or brace
- [E0005](E0005.md): Empty interpolation
- [E0100](E0100.md): Too many errors
- [E0101](E0101.md): Unexpected token
- [E0102](E0102.md): Nested too deeply
- [E0103](E0103.md): Chained comparison
- [E0104](E0104.md): `&` outside a call
- [E0105](E0105.md): Import after a declaration
- [E0201](E0201.md): Defined twice
- [E0202](E0202.md): The SVD file could not be loaded
- [E0203](E0203.md): The C header could not be read
- [E0250](E0250.md): Not supported in v0
- [E0260](E0260.md): Not supported by the C backend yet
- [E0261](E0261.md): Missing or wrong `main`
- [E0301](E0301.md): Unknown type, or not a type
- [E0302](E0302.md): Mismatched types
- [E0303](E0303.md): Unknown name
- [E0304](E0304.md): Number does not fit
- [E0305](E0305.md): Cannot work out the type
- [E0306](E0306.md): Wrong arguments
- [E0307](E0307.md): Not something you can call
- [E0308](E0308.md): No such field, method or variant
- [E0309](E0309.md): Operator does not apply
- [E0310](E0310.md): Cannot convert with `as`
- [E0311](E0311.md): Condition is not a bool
- [E0312](E0312.md): `return`, `break` or `continue` in the wrong place
- [E0313](E0313.md): Function may end without returning a value
- [E0314](E0314.md): `when` is not exhaustive, or a pattern does not fit
- [E0315](E0315.md): Misuse of `try`, `catch` or `errdefer`
- [E0316](E0316.md): Error cannot be returned from this function
- [E0317](E0317.md): Optional used as a plain value
- [E0320](E0320.md): Name hides a field
- [E0321](E0321.md): `mut` or `consuming` outside a method
- [E0330](E0330.md): `inout` argument needs `&`
- [E0331](E0331.md): `&` on a parameter that is not `inout`
- [E0340](E0340.md): Cannot change a `val`
- [E0341](E0341.md): Cannot change a borrowed parameter
- [E0342](E0342.md): Method changes fields but is not `mut`
- [E0343](E0343.md): `static` that is not `static mut`
- [E0344](E0344.md): Cannot assign to this expression
- [E0345](E0345.md): Cannot write through a read-only `Slice`
- [E0350](E0350.md): Bad index or slice
- [E0351](E0351.md): Wrong fields in a struct literal
- [E0360](E0360.md): No such peripheral, register, field or method
- [E0361](E0361.md): A register or field cannot be read
- [E0362](E0362.md): A field cannot be written this way
- [E0364](E0364.md): A register method got the wrong kind of argument
- [E0365](E0365.md): No such function or constant in the C header
- [E0370](E0370.md): A quantity cannot be written exactly
- [E0371](E0371.md): An operator does not work on these quantities
- [E0380](E0380.md): This cannot be evaluated at compile time
- [E0381](E0381.md): A comptime computation failed
- [E0390](E0390.md): `embed` cannot read the file
- [E0391](E0391.md): This `every` block cannot be scheduled
- [E0392](E0392.md): A `@test` function has the wrong shape
- [E0394](E0394.md): There is no such board, pin or pin method
- [E0395](E0395.md): A pin method does not fit the pin's mode
- [E0396](E0396.md): `Peripherals.take()` outside a test
- [E0397](E0397.md): This function cannot be exported to C
- [E0398](E0398.md): `into_alt` needs a function number
- [E0412](E0412.md): A pin is already used
