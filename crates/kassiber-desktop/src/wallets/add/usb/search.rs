//! One local search, only on the user's request. A Ledger answers without a
//! prompt whether its Bitcoin app is ready, so the user learns it before
//! waiting for a read. No key is kept or shown.
use super::{Device, Problem, device, hid, serial, trezor};
use async_hwi::{HWI, bitbox, ledger};
use std::{sync::mpsc, time::Duration};

/// A Ledger that does not answer in this time is listed as connected.
const ANSWER: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// The model cannot tell more without a prompt.
    Connected,
    /// A serial chip that Jades use, and other hardware too.
    Possible,
    Ready,
    App,
    Busy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub model: Device,
    pub count: usize,
    pub state: State,
}

pub fn devices() -> Vec<Found> {
    let list = hid::devices();
    super::DEVICES
        .iter()
        .filter_map(|&model| {
            let count = match model {
                Device::BitBox => list
                    .as_ref()?
                    .device_list()
                    .filter(|d| bitbox::is_bitbox02(d))
                    .count(),
                Device::Coldcard => hid::coldcards()?.1.len(),
                Device::Ledger => ledger::Ledger::enumerate(list.as_ref()?).count(),
                Device::Jade | Device::Specter => serial::ports(model).len(),
                Device::Trezor => trezor::devices().len(),
            };
            (count > 0).then(|| Found {
                model,
                count,
                state: match model {
                    Device::Ledger if count == 1 => ledger_state(),
                    Device::Jade => State::Possible,
                    _ => State::Connected,
                },
            })
        })
        .collect()
}

// A blocking device read cannot be cancelled, so it gets its own thread, which
// keeps the session until the Ledger answers. Only the Bitcoin app answers this
// command. The result is dropped.
fn ledger_state() -> State {
    let (send, rx) = mpsc::channel();
    std::thread::spawn(move || {
        // An earlier request is still open: the Ledger is there, no more is known.
        let Some(_open) = device::Session::begin(Device::Ledger, Duration::ZERO) else {
            return;
        };
        let answer = device::runtime().and_then(|rt| {
            rt.block_on(async {
                device::open_ledger()?.get_master_fingerprint().await?;
                Ok(())
            })
        });
        let _ = send.send(match answer {
            Ok(()) => State::Ready,
            Err(Problem::App) => State::App,
            Err(Problem::Busy) => State::Busy,
            Err(_) => State::Connected,
        });
    });
    rx.recv_timeout(ANSWER).unwrap_or(State::Connected)
}
