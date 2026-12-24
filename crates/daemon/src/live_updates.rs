//! `ui.wallets.live_updates`: which wallets can have live updates, and which of
//! them the desktop's switches say are on. Without `on` it only lists. With
//! `on` the standing connections cover exactly those wallets, so an empty list
//! switches everything off. Changes and lost connections arrive as events; on a
//! change the desktop runs its normal checked sync.
use super::*;
use kassiber_wallets::live::{Event, Sink};
use std::collections::BTreeMap;

pub(crate) const KIND: &str = "ui.wallets.live_updates";
/// `{"wallets": [ids], "state": "live" | "connecting"}`: `live` asks for a
/// sync of these wallets now.
const EVENT: &str = "ui.wallets.live_updates.changed";

/// Kinds that can leave the book, its wallets, their servers or online mode
/// other than the switches were set for. The desktop names its switched-on
/// wallets again afterwards.
pub(crate) fn ends(kind: &str) -> bool {
    matches!(
        kind,
        "ui.backends.delete"
            | "ui.backends.update"
            | "ui.freshness.pause"
            | "ui.network.offline.set"
            | "ui.onboarding.complete"
            | "ui.profiles.create"
            | "ui.profiles.reset_data"
            | "ui.profiles.separate"
            | "ui.profiles.switch"
            | "ui.projects.create"
            | "ui.projects.select"
            | "ui.wallets.delete"
            | "ui.wallets.merge"
            | "ui.wallets.update"
            | "ui.workspace.create"
            | "ui.workspace.delete"
    )
}

fn report(output: &Output, event: Event) -> bool {
    let (state, wallets) = match event {
        Event::Changed(wallets) => ("live", wallets),
        Event::Lost(wallets) => ("connecting", wallets),
    };
    let wallets = wallets.iter().map(|id| s(id.as_str())).collect();
    let data = dict([("wallets", Value::List(wallets)), ("state", s(state))]);
    output.event(EVENT, data).is_ok()
}

/// Ends the connections before a request that [`ends`] them. The desktop hears
/// of it even if that request then fails, and names its wallets again.
pub(crate) fn stop(daemon: &mut Daemon) {
    let wallets = daemon.live_updates.stop();
    if !wallets.is_empty() {
        report(&daemon.output, Event::Lost(wallets));
    }
}

/// `[{"wallet", "binding"}]`: every wallet with its switch on, and the consent
/// it was switched on for.
fn switched_on(args: Option<&Value>) -> Result<Option<BTreeMap<String, String>>, AppError> {
    let invalid = || AppError::new("validation", "Invalid live updates request");
    let Some(args) = args.filter(|args| !matches!(args, Value::Null)) else {
        return Ok(None);
    };
    let Value::Dict(pairs) = args else {
        return Err(invalid());
    };
    match pairs.as_slice() {
        [] => Ok(None),
        [(key, Value::List(wallets))] if *key == Key::from("on") => wallets
            .iter()
            .map(|wallet| {
                let text = |key| match get(wallet, key) {
                    Some(Value::Str(text)) => text.as_str().map(str::to_owned),
                    _ => None,
                };
                text("wallet").zip(text("binding")).ok_or_else(invalid)
            })
            .collect::<Result<_, _>>()
            .map(Some),
        _ => Err(invalid()),
    }
}

/// The binding of a sync that a live update asks for, while it still covers
/// the wallet and server the switch was turned on for.
pub(crate) fn granted(
    book: &mut dyn Book,
    wallet: Option<&Value>,
    binding: &Value,
) -> Result<String, AppError> {
    let offer = book.live_updates()?;
    offer
        .targets
        .iter()
        .find(|target| {
            wallet == Some(&s(target.wallet.as_str())) && *binding == s(target.binding.as_str())
        })
        .map(|target| target.binding.clone())
        .ok_or_else(kassiber_wallets::live::changed)
}

pub(crate) fn handle(daemon: &mut Daemon, args: Option<&Value>, id: &RequestId) -> Handled {
    let on = switched_on(args)?;
    if let Some(locked) = daemon.open_lazily(id)? {
        return Ok((Some(locked), false));
    }
    let output = daemon.output.clone();
    let sink: Sink = Arc::new(move |event| report(&output, event));
    let Daemon {
        book, live_updates, ..
    } = daemon;
    let book = book.as_mut().expect("opened above");
    let offer = book.live_updates()?;
    if let Some(on) = on {
        live_updates.apply(&offer, &on, &sink)?;
    }
    let wallets = offer
        .targets
        .iter()
        .map(|target| {
            dict([
                ("wallet", s(target.wallet.as_str())),
                ("binding", s(target.binding.as_str())),
                ("backend", s(target.backend_name.as_str())),
                ("state", s(live_updates.state(&target.wallet))),
            ])
        })
        .collect();
    Ok((
        Some(with_request_id(
            success(KIND, dict([("wallets", Value::List(wallets))])),
            id,
        )),
        false,
    ))
}
