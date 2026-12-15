//! `kiln.toml`: the project file (developer guide, "Project file"). Pure parsing and checking of
//! text; finding and reading the file is `kiln-cli`'s job.
//!
//! A mistake in this file is the user's, not a bug: it is reported with the key's name and, where
//! possible, the line, and the command exits with status 2.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use serde::Deserialize;
use std::collections::BTreeMap;

/// The chips and targets `kiln build` knows how to build for.
pub const CHIPS: &[&str] = &["rp2040", "qemu-m0"];

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub name: String,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default)]
    pub license: Option<String>,
}

fn default_version() -> String {
    "0.1.0".into()
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    /// A bare chip: a generic board with no named pins. Set this or `board`, not both.
    #[serde(default)]
    pub chip: Option<String>,
    /// A board from `boards/<name>/board.kn`, which names its chip and pins.
    #[serde(default)]
    pub board: Option<String>,
    #[serde(default = "auto")]
    pub probe: String,
}

fn auto() -> String {
    "auto".into()
}

/// The `[c]` section: C sources built with the program, and what they and `import c` see.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CConfig {
    /// Files or patterns such as `vendor/fatfs/*.c`; `*` stands for any part of the last name.
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub include: Vec<String>,
    /// Values are integers or strings.
    #[serde(default)]
    pub defines: BTreeMap<String, toml::Value>,
}

/// The `[budget]` section: the most flash and RAM the program may use, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    #[serde(default, deserialize_with = "size")]
    pub flash: Option<u64>,
    #[serde(default, deserialize_with = "size")]
    pub ram: Option<u64>,
}

fn size<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    use serde::de::Error;
    let text = String::deserialize(d)?;
    parse_size(&text).map(Some).map_err(D::Error::custom)
}

/// `"128 KB"`, `"1.5 KB"`, `"2 MB"` or `"900 B"`: a number and a unit (`KB` is 1024 bytes).
pub fn parse_size(text: &str) -> Result<u64, String> {
    let t = text.trim();
    let split = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(t.len());
    let (num, unit) = t.split_at(split);
    let n: f64 = num
        .parse()
        .map_err(|_| format!("`{text}` is not a size: write a number and a unit, like \"128 KB\""))?;
    let mult = match unit.trim() {
        "B" => 1.0,
        "KB" | "KiB" => 1024.0,
        "MB" | "MiB" => 1024.0 * 1024.0,
        other => {
            return Err(format!(
                "`{text}` has unit `{other}`: use B, KB or MB"
            ));
        }
    };
    let bytes = (n * mult).round();
    if !(0.0..=4_294_967_296.0).contains(&bytes) {
        return Err(format!("`{text}` is out of range"));
    }
    Ok(bytes as u64)
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub package: Package,
    pub target: Target,
    #[serde(default)]
    pub c: CConfig,
    #[serde(default)]
    pub budget: Budget,
    /// Accepted so a project written for a later version still loads; v0 does not act on them.
    #[serde(default)]
    pub build: Option<toml::Table>,
    #[serde(default)]
    pub deps: Option<toml::Table>,
}

/// Parses and checks a `kiln.toml`.
pub fn parse(text: &str) -> Result<Manifest, String> {
    let m: Manifest = toml::from_str(text).map_err(|e| e.to_string().trim_end().to_string())?;
    let name = &m.package.name;
    let ok = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !name.starts_with(|c: char| c.is_ascii_digit() || c == '-');
    if !ok {
        return Err(format!(
            "package.name `{name}` must start with a letter or `_` and use only letters, digits, `-` and `_`"
        ));
    }
    match (&m.target.chip, &m.target.board) {
        (Some(_), Some(_)) => {
            return Err("set target.board or target.chip, not both".into());
        }
        (None, None) => {
            return Err("[target] needs `board = \"rp2040-pico\"` or `chip = \"rp2040\"`".into());
        }
        (Some(chip), None) if !CHIPS.contains(&chip.as_str()) => {
            return Err(format!(
                "target.chip `{chip}` is not supported; the chips are {}",
                CHIPS.join(", ")
            ));
        }
        _ => {}
    }
    for (k, v) in &m.c.defines {
        if !matches!(v, toml::Value::Integer(_) | toml::Value::String(_)) {
            return Err(format!("c.defines.{k} must be an integer or a string"));
        }
    }
    for s in m.c.sources.iter().chain(&m.c.include) {
        if std::path::Path::new(s).is_absolute() || s.split(['/', '\\']).any(|p| p == "..") {
            return Err(format!(
                "`{s}` must be a path inside the project (no absolute paths, no `..`)"
            ));
        }
    }
    Ok(m)
}

impl CConfig {
    /// `-D` style definitions: `(NAME, value)`, in name order.
    pub fn define_list(&self) -> Vec<(String, Option<String>)> {
        self.defines
            .iter()
            .map(|(k, v)| {
                let v = match v {
                    toml::Value::Integer(i) => Some(i.to_string()),
                    toml::Value::String(s) => Some(s.clone()),
                    _ => None,
                };
                (k.clone(), v)
            })
            .collect()
    }
}

/// Expands one `sources` entry against a list of project-relative file paths (with `/`
/// separators). Only the last path segment may contain `*`. The result is sorted.
pub fn match_sources(pattern: &str, files: &[String]) -> Vec<String> {
    let (dir, name) = match pattern.rsplit_once('/') {
        Some((d, n)) => (d, n),
        None => ("", pattern),
    };
    let mut out: Vec<String> = files
        .iter()
        .filter(|f| {
            let (fd, fname) = match f.rsplit_once('/') {
                Some((d, n)) => (d, n),
                None => ("", f.as_str()),
            };
            fd == dir && wildcard(name, fname)
        })
        .cloned()
        .collect();
    out.sort();
    out
}

fn wildcard(pat: &str, s: &str) -> bool {
    match pat.split_once('*') {
        None => pat == s,
        Some((head, rest)) => {
            let Some(after) = s.strip_prefix(head) else {
                return false;
            };
            if !rest.contains('*') {
                return after.ends_with(rest) && after.len() >= rest.len();
            }
            (0..=after.len()).any(|i| after.is_char_boundary(i) && wildcard(rest, &after[i..]))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"
[package]
name = "blinky"

[target]
chip = "rp2040"
"#;

    #[test]
    fn a_minimal_file_loads_with_defaults() {
        let m = parse(GOOD).unwrap();
        assert_eq!(m.package.version, "0.1.0");
        assert_eq!(m.target.probe, "auto");
        assert!(m.c.sources.is_empty());
    }

    #[test]
    fn the_c_section_loads() {
        let m = parse(&format!(
            "{GOOD}\n[c]\nsources = [\"vendor/*.c\"]\ninclude = [\"vendor\"]\ndefines = {{ LWIP_NOSYS = 1, NAME = \"x\" }}\n"
        ))
        .unwrap();
        assert_eq!(m.c.sources, ["vendor/*.c"]);
        assert_eq!(
            m.c.define_list(),
            [
                ("LWIP_NOSYS".into(), Some("1".into())),
                ("NAME".into(), Some("x".into()))
            ]
        );
    }

    #[test]
    fn mistakes_are_reported_in_the_users_terms() {
        let e = parse("[package]\nname = \"a\"\n").unwrap_err();
        assert!(e.contains("target"), "{e}");
        let e = parse(&GOOD.replace("rp2040", "avr")).unwrap_err();
        assert!(e.contains("avr") && e.contains("rp2040"), "{e}");
        let e = parse(&GOOD.replace("blinky", "9lives")).unwrap_err();
        assert!(e.contains("package.name"), "{e}");
        let e = parse(&format!("{GOOD}\n[c]\nsorces = []\n")).unwrap_err();
        assert!(e.contains("sorces"), "a typo in a key is an error: {e}");
        let e = parse(&format!("{GOOD}\n[c]\nsources = [\"../x.c\"]\n")).unwrap_err();
        assert!(e.contains("inside the project"), "{e}");
        let e = parse(&format!("{GOOD}\n[c]\ndefines = {{ A = true }}\n")).unwrap_err();
        assert!(e.contains("c.defines.A"), "{e}");
    }

    #[test]
    fn source_patterns_match_one_folder() {
        let files: Vec<String> = ["a.c", "v/x.c", "v/y.c", "v/y.h", "v/sub/z.c"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(match_sources("v/*.c", &files), ["v/x.c", "v/y.c"]);
        assert_eq!(match_sources("a.c", &files), ["a.c"]);
        assert_eq!(match_sources("v/y.*", &files), ["v/y.c", "v/y.h"]);
        assert!(match_sources("nothing/*.c", &files).is_empty());
    }

    #[test]
    fn sizes_have_units() {
        assert_eq!(parse_size("128 KB"), Ok(131_072));
        assert_eq!(parse_size("1.5 KB"), Ok(1536));
        assert_eq!(parse_size("2MB"), Ok(2_097_152));
        assert_eq!(parse_size("900 B"), Ok(900));
        assert!(parse_size("12").is_err());
        assert!(parse_size("KB").is_err());
        let m = parse(&format!("{GOOD}\n[budget]\nflash = \"128 KB\"\n")).unwrap();
        assert_eq!(m.budget.flash, Some(131_072));
        assert_eq!(m.budget.ram, None);
    }
}
