//! The evaluator on small programs: values it must produce and errors it must report.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use kiln_comptime::{Value, evaluate};

fn run(src: &str) -> kiln_comptime::Comptime {
    let parsed = kiln_syntax::parse(src);
    assert!(parsed.diags.is_empty(), "{:?}", parsed.diags);
    let checked = kiln_check::check(&parsed);
    assert!(checked.diags.is_empty(), "{:?}", checked.diags);
    evaluate(&parsed, &checked)
}

fn only_value(src: &str) -> Value {
    let ct = run(src);
    assert!(ct.diags.is_empty(), "{:?}", ct.diags);
    ct.values.values().next_back().cloned().expect("a value")
}

fn only_code(src: &str) -> &'static str {
    let ct = run(src);
    assert_eq!(ct.diags.len(), 1, "{:?}", ct.diags);
    ct.diags[0].code
}

#[test]
fn arithmetic_and_calls() {
    let v =
        only_value("fun sq(x: u32): u32 { return x * x }\nval A: u32 = comptime { sq(12) + 1 }\n");
    assert_eq!(v, Value::Int(145));
}

#[test]
fn loops_and_arrays() {
    let v = only_value(
        "val T: Array<u8, 4> = comptime {\n    var t: Array<u8, 4>\n    var i: usize = 0\n    while i < 4 {\n        t[i] = (i * 3) as u8\n        i += 1\n    }\n    t\n}\n",
    );
    assert_eq!(
        v,
        Value::Array(vec![
            Value::Int(0),
            Value::Int(3),
            Value::Int(6),
            Value::Int(9)
        ])
    );
}

#[test]
fn casts_wrap_like_the_running_program() {
    let v = only_value("val A: u8 = comptime { 300 as u8 }\n");
    assert_eq!(v, Value::Int(44));
}

#[test]
fn overflow_is_an_error() {
    assert_eq!(only_code("val A: u8 = comptime { 200 + 100 }\n"), "E0381");
}

#[test]
fn division_by_zero_is_an_error() {
    assert_eq!(
        only_code("fun f(d: u32): u32 { return 10 / d }\nval A: u32 = comptime f(0)\n"),
        "E0381"
    );
}

#[test]
fn index_out_of_range_is_an_error() {
    assert_eq!(
        only_code("val A: u8 = comptime {\n    val t: Array<u8, 2> = [1, 2]\n    t[2]\n}\n"),
        "E0381"
    );
}

#[test]
fn an_endless_loop_stops() {
    assert_eq!(
        only_code("val A: u32 = comptime {\n    loop { }\n    1\n}\n"),
        "E0381"
    );
}

#[test]
fn run_time_values_are_not_available() {
    assert_eq!(
        only_code("fun f(x: u32): u32 {\n    return comptime x\n}\n"),
        "E0380"
    );
}
