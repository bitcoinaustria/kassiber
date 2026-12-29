//! `ui.wallets.live_updates`: which wallets can have live updates, and which of
//! them the desktop's switches say are on. Without `on` it only lists. With
//! `on`, each such wallet and the binding it was switched on for, the standing
//! connections cover exactly those wallets, so an empty list
//! switches everything off. Changes and lost connections arrive as events; on a
//! change the desktop runs its normal checked sync.
//!
//! The answer also names the wallets that are `due`: Kassiber syncs them the
//! same quiet way, one after the other (`kassiber_wallets::upkeep`).
use super::*;
use kassiber_envelope::py_str;
use kassiber_wallets::live::{Event, Sink};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const KIND: &str = "ui.wallets.live_updates";
/// `{"wallets": [ids], "state": "live" | "connecting"}`: `live` asks for a
/// sync of these wallets now. A `message` says why an attempt failed.
const EVENT: &str = "ui.wallets.live_updates.changed";

fn report(output: &Output, event: Event) -> bool {
    let (state, wallets, why) = match event {
        Event::Changed(wallets) => ("live", wallets, None),
        Event::Lost(wallets, why) => ("connecting", wallets, why),
    };
    let wallets = wallets.iter().map(|id| s(id.as_str())).collect();
    let mut data = vec![("wallets", Value::List(wallets)), ("state", s(state))];
    data.extend(why.map(|why| ("message", s(why))));
    let data = dict(data);
    output.event(EVENT, data).is_ok()
}

impl Daemon {
    /// Ends every connection, before the book closes or changes and in offline
    /// mode. The desktop names its wallets again afterwards.
    pub(crate) fn end_live_updates(&mut self) {
        let lost = self.live_updates.recheck(None);
        self.report_lost(lost);
    }

    /// After a request that can change a wallet, its server or the book: ends
    /// the connections whose consent no longer covers them.
    pub(crate) fn recheck_live_updates(&mut self) {
        if self.live_updates.is_empty() {
            return;
        }
        let offer = self.book.as_mut().and_then(|book| book.live_updates().ok());
        let lost = self.live_updates.recheck(offer.as_ref());
        self.report_lost(lost);
    }

    fn report_lost(&self, lost: BTreeSet<String>) {
        if !lost.is_empty() {
            report(&self.output, Event::Lost(lost, None));
        }
    }
}

/// Refuses a sync nobody asked for once neither the wallet's switch nor its
/// being due covers this wallet on this server any more. A `full` one only a
/// wallet that is due gets.
pub(crate) fn granted(
    book: &mut dyn Book,
    wallet: Option<&Value>,
    binding: &Value,
    full: bool,
) -> Result<(), AppError> {
    let wallet = wallet.map(py_str).unwrap_or_default();
    let binding = py_str(binding);
    if !full && book.live_updates()?.covers(&wallet, &binding)
        || (book.wallets_due()?.iter()).any(|due| due.wallet == wallet && due.binding == binding)
    {
        return Ok(());
    }
    Err(AppError::new(
        "stale_context",
        "The wallet or its server changed since this sync was planned",
    ))
}

pub(crate) fn handle(daemon: &mut Daemon, args: Option<&Value>, id: &RequestId) -> Handled {
    let on = match crate::wallets::json_args(args.unwrap_or(&dict::<&str>([])))?.get("on") {
        None => None,
        Some(on) => Some(
            serde_json::from_value::<BTreeMap<String, String>>(on.clone())
                .map_err(|_| AppError::new("validation", "Invalid live updates request"))?,
        ),
    };
    if let Some(locked) = daemon.open_lazily(id)? {
        return Ok((Some(locked), false));
    }
    if on.is_some() {
        // It may be for a wallet that is switched off now.
        daemon.end_unattended_sync()?;
    }
    let due = daemon.book_mut()?.wallets_due()?;
    let due = due
        .iter()
        .map(|due| {
            dict([
                ("wallet", s(due.wallet.as_str())),
                ("binding", s(due.binding.as_str())),
                ("full", Value::Bool(due.full)),
            ])
        })
        .collect();
    let output = daemon.output.clone();
    let sink: Sink = Arc::new(move |event| report(&output, event));
    let Daemon {
        book, live_updates, ..
    } = daemon;
    let offer = book.as_mut().expect("opened above").live_updates()?;
    if let Some(on) = on {
        live_updates.apply(&offer, &on, &sink);
    }
    let wallets = offer
        .targets
        .iter()
        .map(|target| {
            dict([
                ("wallet", s(target.wallet.as_str())),
                ("binding", s(target.binding.as_str())),
                ("backend", s(target.backend_name.as_str())),
                ("state", s(live_updates.state(target))),
            ])
        })
        .collect();
    Ok((
        Some(with_request_id(
            success(
                KIND,
                dict([("wallets", Value::List(wallets)), ("due", Value::List(due))]),
            ),
            id,
        )),
        false,
    ))
}
