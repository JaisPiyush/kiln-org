//! Register maps from CMSIS-SVD files (`import svd`).
//!
//! The vendor file is parsed once into the small, ordered model below, so later stages never see
//! `svd-parser` types. Everything is sorted by address then name, which keeps generated output
//! deterministic. Derived peripherals, clusters and register arrays are already expanded.

use std::collections::BTreeSet;

/// How a register or field may be accessed. Fields inherit the register's access when the SVD
/// does not say, and registers inherit the device's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    ReadOnly,
    WriteOnly,
    ReadWrite,
    /// Read, and clear a bit by writing one to it (`w1c`).
    WriteOneToClear,
}

impl Access {
    pub fn can_read(self) -> bool {
        !matches!(self, Access::WriteOnly)
    }
    pub fn can_write(self) -> bool {
        !matches!(self, Access::ReadOnly)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub bit_offset: u32,
    pub bit_width: u32,
    pub access: Access,
    /// Named values (`enumeratedValues`), sorted by value.
    pub values: Vec<(String, u64)>,
}

impl Field {
    pub fn mask(&self) -> u64 {
        if self.bit_width >= 64 {
            u64::MAX
        } else {
            ((1u64 << self.bit_width) - 1) << self.bit_offset
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Register {
    pub name: String,
    /// Offset from the peripheral's base address, cluster offsets already added.
    pub offset: u64,
    pub size: u32,
    pub access: Access,
    pub reset_value: u64,
    pub fields: Vec<Field>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peripheral {
    pub name: String,
    pub base: u64,
    pub registers: Vec<Register>,
}

impl Peripheral {
    pub fn register(&self, name: &str) -> Option<&Register> {
        self.registers.iter().find(|r| r.name == name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    pub peripherals: Vec<Peripheral>,
}

impl Device {
    pub fn peripheral(&self, name: &str) -> Option<&Peripheral> {
        self.peripherals.iter().find(|p| p.name == name)
    }
}

/// Why an SVD file could not be turned into a [`Device`].
#[derive(Debug)]
pub struct SvdError(pub String);

impl std::fmt::Display for SvdError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SvdError {}

fn access(a: Option<svd_parser::svd::Access>) -> Option<Access> {
    use svd_parser::svd::Access as A;
    Some(match a? {
        A::ReadOnly => Access::ReadOnly,
        A::WriteOnly | A::WriteOnce => Access::WriteOnly,
        A::ReadWrite | A::ReadWriteOnce => Access::ReadWrite,
    })
}

/// Parses SVD text. Peripheral and register order follow address, then name.
pub fn parse(xml: &str) -> Result<Device, SvdError> {
    let config = svd_parser::Config::default()
        .expand(true)
        .ignore_enums(false);
    let dev = svd_parser::parse_with_config(xml, &config).map_err(|e| SvdError(e.to_string()))?;
    let dev_access = access(dev.default_register_properties.access).unwrap_or(Access::ReadWrite);
    let dev_size = dev.default_register_properties.size.unwrap_or(32);
    let dev_reset = dev.default_register_properties.reset_value.unwrap_or(0);

    let mut peripherals = Vec::new();
    for p in &dev.peripherals {
        let p_access = access(p.default_register_properties.access).unwrap_or(dev_access);
        let p_size = p.default_register_properties.size.unwrap_or(dev_size);
        let p_reset = p
            .default_register_properties
            .reset_value
            .unwrap_or(dev_reset);
        let mut registers = Vec::new();
        for r in p.all_registers() {
            let r_access = access(r.properties.access).unwrap_or(p_access);
            let mut fields = Vec::new();
            for f in r.fields() {
                let mut values: Vec<(String, u64)> = f
                    .enumerated_values
                    .iter()
                    .flat_map(|e| e.values.iter())
                    .filter_map(|v| Some((v.name.clone(), v.value?)))
                    .collect();
                values.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
                values.dedup();
                let w1c = matches!(
                    f.modified_write_values,
                    Some(svd_parser::svd::ModifiedWriteValues::OneToClear)
                );
                let mut f_access = access(f.access).unwrap_or(r_access);
                if w1c {
                    f_access = Access::WriteOneToClear;
                }
                fields.push(Field {
                    name: f.name.clone(),
                    bit_offset: f.bit_offset(),
                    bit_width: f.bit_width(),
                    access: f_access,
                    values,
                });
            }
            fields.sort_by(|a, b| {
                a.bit_offset
                    .cmp(&b.bit_offset)
                    .then_with(|| a.name.cmp(&b.name))
            });
            registers.push(Register {
                name: r.name.clone(),
                offset: r.address_offset as u64,
                size: r.properties.size.unwrap_or(p_size),
                access: r_access,
                reset_value: r.properties.reset_value.unwrap_or(p_reset),
                fields,
            });
        }
        registers.sort_by(|a, b| a.offset.cmp(&b.offset).then_with(|| a.name.cmp(&b.name)));
        peripherals.push(Peripheral {
            name: p.name.clone(),
            base: p.base_address,
            registers,
        });
    }
    peripherals.sort_by(|a, b| a.base.cmp(&b.base).then_with(|| a.name.cmp(&b.name)));

    let mut seen = BTreeSet::new();
    for p in &peripherals {
        if !seen.insert(&p.name) {
            return Err(SvdError(format!(
                "peripheral `{}` is defined twice",
                p.name
            )));
        }
    }
    Ok(Device {
        name: dev.name,
        peripherals,
    })
}
