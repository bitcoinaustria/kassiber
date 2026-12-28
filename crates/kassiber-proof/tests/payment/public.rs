use bitcoin::hex::FromHex;
use kassiber_proof::{
    payment::{Payment, Request, Window},
    verify::Schedules,
};
use kassiber_verify::proof::hash;
use serde_json::Value;
use std::path::PathBuf;

pub const TIP: &str = "ebf37cd982ac31a3ad531bcb64534941531e01c860d55424df726a2a8fdc9057";

pub fn bytes(v: &Value) -> Vec<u8> {
    Vec::from_hex(v.as_str().unwrap()).unwrap()
}

fn fixture() -> Value {
    serde_json::from_str(include_str!("../data/payment-request.json")).unwrap()
}

pub fn headers() -> [[u8; 80]; 16] {
    let v = fixture();
    std::array::from_fn(|i| bytes(&v["headers"][i]).try_into().unwrap())
}

pub fn question(case: usize) -> (Window, Request) {
    let v = fixture();
    let window = Window::new(111, hash(TIP).unwrap(), &headers()).unwrap();
    let q = window
        .parse(&bytes(&v["requests"][case]["question"]))
        .unwrap();
    assert_eq!(q.message(), v["requests"][case]["message"]);
    (window, q)
}

pub fn directory() -> PathBuf {
    std::env::var_os("KASSIBER_PAYMENT_DEMO")
        .expect("payment demo directory")
        .into()
}
pub fn guest() -> Payment {
    Payment::new(
        &std::fs::read(directory().join("payment.elf")).unwrap(),
        Schedules::open(&directory().join("tables")).unwrap(),
    )
    .unwrap()
}
