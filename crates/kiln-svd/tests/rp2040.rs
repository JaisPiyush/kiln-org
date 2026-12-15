#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use kiln_svd::{Access, parse};

fn rp2040() -> kiln_svd::Device {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../chips/rp2040/RP2040.svd");
    let xml = std::fs::read_to_string(path).expect("RP2040.svd is checked in");
    parse(&xml).expect("RP2040.svd parses")
}

#[test]
fn blinky_registers_have_the_documented_addresses() {
    let dev = rp2040();
    assert_eq!(dev.name, "RP2040");
    let sio = dev.peripheral("SIO").expect("SIO");
    assert_eq!(sio.base, 0xd000_0000);
    // GPIO_OE_SET at 0x24, GPIO_OUT_XOR at 0x1c (RP2040 datasheet, 2.3.1.7).
    assert_eq!(sio.register("GPIO_OE_SET").map(|r| r.offset), Some(0x24));
    assert_eq!(sio.register("GPIO_OUT_XOR").map(|r| r.offset), Some(0x1c));
    let io = dev.peripheral("IO_BANK0").expect("IO_BANK0");
    assert_eq!(io.base, 0x4001_4000);
    let ctrl = io.register("GPIO25_CTRL").expect("GPIO25_CTRL");
    assert_eq!(ctrl.offset, 0xcc);
    let funcsel = ctrl
        .fields
        .iter()
        .find(|f| f.name == "FUNCSEL")
        .expect("FUNCSEL");
    assert_eq!((funcsel.bit_offset, funcsel.bit_width), (0, 5));
}

#[test]
fn derived_peripherals_are_expanded() {
    let dev = rp2040();
    let uart1 = dev.peripheral("UART1").expect("UART1");
    assert_eq!(uart1.base, 0x4003_8000);
    assert!(uart1.register("UARTDR").is_some());
}

#[test]
fn access_kinds_are_carried_to_fields() {
    let dev = rp2040();
    let uart0 = dev.peripheral("UART0").expect("UART0");
    let fr = uart0.register("UARTFR").expect("UARTFR");
    // Raspberry Pi's SVD states access on fields, so the field is the authority, not the register.
    assert!(!fr.fields.is_empty());
    assert!(fr.fields.iter().all(|f| f.access == Access::ReadOnly));
}

#[test]
fn parsing_twice_gives_the_same_device() {
    assert_eq!(rp2040(), rp2040());
}
