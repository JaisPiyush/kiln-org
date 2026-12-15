//! `import c` against `tests/c/mock.h`. Needs libclang; without it the tests say so and pass,
//! unless `KILN_REQUIRE_TOOLS` is set.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use kiln_cimport::{CModule, CType, Options, import};
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// libclang finds `stdint.h` through clang's resource directory, which the caller supplies.
pub fn resource_dir() -> Option<String> {
    for c in [
        "clang",
        "/opt/homebrew/opt/llvm/bin/clang",
        "/usr/local/opt/llvm/bin/clang",
    ] {
        if let Ok(o) = Command::new(c).arg("-print-resource-dir").output()
            && o.status.success()
        {
            return Some(String::from_utf8_lossy(&o.stdout).trim().to_string());
        }
    }
    None
}

fn load() -> Option<CModule> {
    let Some(res) = resource_dir() else {
        assert!(
            std::env::var_os("KILN_REQUIRE_TOOLS").is_none(),
            "clang is required"
        );
        eprintln!("SKIPPED: clang not found");
        return None;
    };
    let opts = Options {
        extra_args: vec!["-resource-dir".into(), res],
        ..Options::default()
    };
    match import(&root().join("tests/c/mock.h"), &opts) {
        Ok(m) => Some(m),
        Err(e) if e.contains("cannot load libclang") => {
            assert!(std::env::var_os("KILN_REQUIRE_TOOLS").is_none(), "{e}");
            eprintln!("SKIPPED: {e}");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

fn u32t() -> CType {
    CType::Int {
        signed: false,
        bits: 32,
    }
}

#[test]
fn functions_get_kiln_shaped_types() {
    let Some(m) = load() else { return };
    let add = m.function("mock_add").unwrap();
    assert_eq!(add.ret, u32t());
    assert_eq!(add.params.len(), 2);
    assert_eq!(add.params[0].name, "a");
    assert_eq!(add.params[0].ty, u32t());

    let fill = m.function("mock_fill").unwrap();
    assert_eq!(fill.ret, CType::Void);
    assert_eq!(
        fill.params[0].ty,
        CType::Ptr {
            to: Box::new(CType::Int {
                signed: false,
                bits: 8
            }),
            mutable: true
        }
    );

    let sum = m.function("mock_sum").unwrap();
    assert_eq!(
        sum.ret,
        CType::Int {
            signed: true,
            bits: 32
        }
    );
    assert_eq!(
        sum.params[0].ty,
        CType::Ptr {
            to: Box::new(CType::Int {
                signed: false,
                bits: 8
            }),
            mutable: false
        },
        "`const` pointee means a read-only pointer"
    );
    assert_eq!(m.function("mock_is_even").unwrap().ret, CType::Bool);
}

#[test]
fn opaque_structs_and_enums() {
    let Some(m) = load() else { return };
    let open = m.function("mock_open").unwrap();
    assert!(matches!(&open.ret, CType::Ptr { to, .. } if **to == CType::Opaque("mock_dev".into())));
    // An enum used as a type is its underlying integer for now.
    assert_eq!(m.function("mock_check").unwrap().ret, u32t());
    assert_eq!(m.constant("MOCK_FAIL").unwrap().value, 2);
    assert_eq!(m.constant("MOCK_OK").unwrap().value, 0);
}

#[test]
fn integer_macros_become_constants() {
    let Some(m) = load() else { return };
    assert_eq!(m.constant("MOCK_MAX").unwrap().value, 255);
    assert_eq!(m.constant("MOCK_NEG").unwrap().value, -4);
    assert_eq!(m.constant("MOCK_HEX").unwrap().value, 16);
    // Nothing from <stdint.h> leaks in, and the include guard is not a constant.
    assert!(m.constant("MOCK_H").is_none());
    assert!(m.constant("INT32_MAX").is_none());
}

#[test]
fn what_cannot_be_imported_is_listed_with_a_reason() {
    let Some(m) = load() else { return };
    let why = |n: &str| {
        m.skipped
            .iter()
            .find(|(name, _)| name == n)
            .unwrap_or_else(|| panic!("`{n}` should be listed as skipped: {:?}", m.skipped))
            .1
            .clone()
    };
    assert!(why("mock_printf").contains("variadic"));
    assert!(why("mock_half").contains("floating"));
    assert!(why("mock_on_event").contains("function pointer"));
    assert!(why("mock_pair_sum").contains("by value"));
    assert!(why("MOCK_SQUARE").contains("function-like"));
    assert!(why("MOCK_NAME").contains("integer"));
    assert!(m.function("mock_printf").is_none());
}

#[test]
fn output_is_sorted_and_repeatable() {
    let Some(a) = load() else { return };
    let b = load().unwrap();
    assert_eq!(a, b);
    let names: Vec<_> = a.functions.iter().map(|f| f.name.clone()).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted);
}

#[test]
fn a_missing_header_is_an_error_not_a_crash() {
    let Some(res) = resource_dir() else { return };
    let opts = Options {
        extra_args: vec!["-resource-dir".into(), res],
        ..Options::default()
    };
    if let Err(e) = import(&root().join("tests/c/none.h"), &opts) {
        assert!(!e.is_empty());
    } else {
        panic!("a missing header must not import");
    }
}
