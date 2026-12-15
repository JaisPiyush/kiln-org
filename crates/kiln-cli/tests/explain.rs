#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[test]
fn explain_prints_the_page_for_a_code() {
    let page = kiln_cli::explain("e0302").unwrap();
    assert!(page.starts_with("# E0302: "));
    assert!(kiln_cli::explain("E9999").is_none());
}

#[test]
fn every_page_on_disk_is_embedded() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/errors");
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(code) = name.strip_suffix(".md").filter(|c| *c != "README") {
            assert!(kiln_cli::explain(code).is_some(), "{code} is not embedded");
        }
    }
}
