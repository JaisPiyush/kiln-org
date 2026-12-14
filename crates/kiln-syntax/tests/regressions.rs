//! One test per bug found by fuzzing or mutation, so it cannot come back.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use kiln_syntax::parse;

/// `Foo<Bar>>` closes only one generic list; the spare `>` must not stay pending forever.
#[test]
fn stray_second_half_of_shr_does_not_hang() {
    let parsed = parse("type Handles =andle<Packet>>\n");
    assert!(!parsed.diags.is_empty());
}
