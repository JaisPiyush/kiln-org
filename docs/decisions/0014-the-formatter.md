# ADR 0014: How `kiln fmt` formats

Status: Proposed

## Problem

The guide promises "one canonical format, no options, like `gofmt`", idempotent, and a refusal to touch a file that does not parse. Kiln makes that harder than usual: a newline can end a statement (Grammar tab, "Newlines end statements"), so a formatter that joins or splits lines can change what a program means.

## Decisions

1. **Line breaks are the author's.** The formatter never joins, splits or wraps lines. It decides indentation, the space between tokens, blank lines and the alignment of trailing comments. A lexer change to the newline rule cannot make the formatter unsafe, because of decision 2.
2. **Every run proves it kept the program.** The output is lexed again and must give exactly the tokens of the input, including the lexer's inserted statement ends (a statement end right before the end of the file is ignored, since adding a final newline creates one). Otherwise the result is an internal error (exit 101) and nothing is written.
3. **A file that does not parse is refused**, with its diagnostics, and left alone. `kiln fmt` still formats the other files and exits 1.
4. **Indentation is 4 spaces per level.** A level is one earlier line that opened a bracket still open, so `f(g(` on one line indents the body once. A statement that continues on a new line (`.method()`, `?:`, a line after an operator) is indented one more, except that `else` and `catch` after a `}` line up with the `}`. A comment on its own line takes the indent of the code after it, one deeper before a closing bracket.
5. **Spacing:** one space around binary operators, `=`, `->` and after `,`, `:` and `;`; none inside `( )` and `[ ]`, none before `,` and `:`, none around `.`. `{ x }` is padded, `{}` and import sets (`import a.{B, C}`) are not.
6. **Where the token stream cannot say, the author's spacing stays.** `<` and `>` are generics or comparison, `..` is a range, `!` is `E!T` or `!x`, and `@` and `?:` are written both ways. Keeping the author's choice is idempotent and never wrong. The parser could decide these, at the cost of a formatter that depends on it; that is future work.
7. **Blank lines:** at most one in a row, none at the start or end of a file, right after `{` or right before a closer. One final newline. Trailing whitespace goes. CRLF input becomes LF.
8. **Trailing comments** on consecutive lines align at two spaces past the longest line. Comments and the text inside strings are never changed.
9. **`kiln fmt [--check] [file…]`** formats the named files, or every `.kn` file below `src/` of the project. `--check` writes nothing and exits 1 if any file would change, for CI.

## Consequences

- `examples/blinky.kn` and the files `kiln new` writes are formatted, and a test keeps them so.
- Tests: a corpus test over every `.kn` file in the repository (it formats, formatting twice equals once, and the syntax tree is unchanged), cases for each rule, a sweep over truncated programs that must never panic, and the binary's exit codes in `crates/kiln-cli/tests/fmt.rs`.
- Not done: wrapping long lines, sorting imports, and formatting inside string interpolations.
