//! One local search, only on the user's request. For devices that answer
//! without a prompt it also asks whether they are ready, so a locked device
//! says so before the user waits for a read. No key is kept or shown.
use super::{Device, Problem, hid};
use async_hwi::{HWI, bitbox, jade, ledger, specter};
use std::{sync::mpsc, time::Duration};

/// A device that does not answer in this time is listed without a state.
const ANSWER: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Connected; the model cannot tell more without a prompt.
    Connected,
    Ready,
    Locked,
    App,
    NotSetUp,
    Busy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub model: Device,
    pub count: usize,
    pub state: State,
}

/// Serial ports are candidates only. Never use Trezor's UDP emulator discovery.
pub fn devices() -> Vec<Found> {
    use trezor_client::transport::webusb::WebUsbTransport;
    let list = hid::devices();
    let mut found: Vec<_> = super::DEVICES
        .iter()
        .filter_map(|&model| {
            let count = match model {
                Device::Ledger => ledger::Ledger::enumerate(list.as_ref()?).count(),
                Device::BitBox => list
                    .as_ref()?
                    .device_list()
                    .filter(|d| bitbox::is_bitbox02(d))
                    .count(),
                Device::Trezor => WebUsbTransport::find_devices(false).ok()?.len(),
                Device::Coldcard => hid::coldcards()?.1.len(),
                Device::Jade => jade::SerialTransport::enumerate_potential_ports()
                    .ok()?
                    .len(),
                Device::Specter => specter::SerialTransport::enumerate_potential_ports()
                    .ok()?
                    .len(),
            };
            (count > 0).then_some(Found {
                model,
                count,
                state: State::Connected,
            })
        })
        .collect();
    // Blocking device reads cannot be cancelled, so each gets its own thread.
    let answers: Vec<_> = found
        .iter()
        .map(|f| (f.count == 1).then(|| ask(f.model)).flatten())
        .collect();
    let end = std::time::Instant::now() + ANSWER;
    for (device, answer) in found.iter_mut().zip(answers) {
        if let Some(state) = answer.and_then(|rx| {
            rx.recv_timeout(end.saturating_duration_since(std::time::Instant::now()))
                .ok()
        }) {
            device.state = state;
        }
    }
    found
}

fn ask(model: Device) -> Option<mpsc::Receiver<State>> {
    if !matches!(model, Device::Ledger | Device::Trezor | Device::Jade) {
        return None;
    }
    let (send, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let answer = match model {
            Device::Trezor => trezor(),
            _ => tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|_| Problem::Other)
                .and_then(|rt| {
                    rt.block_on(async {
                        if model == Device::Ledger {
                            ledger().await
                        } else {
                            jade().await
                        }
                    })
                }),
        };
        let _ = send.send(answer.unwrap_or_else(state));
    });
    Some(rx)
}

fn state(problem: Problem) -> State {
    match problem {
        Problem::Locked => State::Locked,
        Problem::App => State::App,
        Problem::NotSetUp => State::NotSetUp,
        Problem::Busy => State::Busy,
        _ => State::Connected,
    }
}

// Only the Bitcoin app answers this command. The result is dropped.
async fn ledger() -> Result<State, Problem> {
    let api = hid::devices().ok_or(Problem::Other)?;
    let info = super::single(ledger::Ledger::enumerate(&api))?;
    let device = ledger::Ledger::connect(&api, info).map_err(|_| Problem::Busy)?;
    device.get_master_fingerprint().await?;
    Ok(State::Ready)
}

async fn jade() -> Result<State, Problem> {
    super::jade_state(&super::open_jade()?).await?;
    Ok(State::Ready)
}

fn trezor() -> Result<State, Problem> {
    let mut device = super::open_trezor()?;
    device.init_device(None)?;
    let features = device.features().ok_or(Problem::Other)?;
    Ok(if !features.initialized() {
        State::NotSetUp
    } else if features.pin_protection() && features.has_unlocked() && !features.unlocked() {
        State::Locked
    } else {
        State::Ready
    })
}
