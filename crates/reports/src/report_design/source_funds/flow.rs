//! Where the funds came from: every source category enters the declared
//! amount at one scale. The template only places what is counted here.
use super::*;

/// One source category as the statement prints it.
#[derive(Clone, Debug)]
pub struct Origin {
    pub name: String,
    pub detail: String,
    pub known: bool,
    /// Its part of all sources, from 0 to 1.
    pub share: f64,
}

#[derive(Clone, Debug)]
pub struct Flow {
    pub origins: Vec<Origin>,
    /// The holder's wallets between the sources and the amount, and a caption.
    pub wallets: Option<(String, String)>,
    pub amount: String,
    pub caption: String,
    pub date: String,
    /// Fees or another recorded difference, and their share.
    pub deducted: Option<(String, f64)>,
}

/// Exact quantities, and nothing unless they add up. More categories than the
/// page can name fall back to the table.
pub(super) fn draw(
    mut flow: Flow,
    amounts: &[&Value],
    target: &Value,
    deducted: impl Fn(u64) -> String,
) -> Option<Flow> {
    const MOST: usize = 5;
    let msat = |v: &Value| match v {
        Value::Int(n) => u64::try_from(n.clone()).ok().filter(|v| *v > 0),
        _ => None,
    };
    let amounts = amounts
        .iter()
        .map(|v| msat(v))
        .collect::<Option<Vec<_>>>()?;
    let gross = amounts
        .iter()
        .try_fold(0u64, |sum, v| sum.checked_add(*v))?;
    let rest = gross.checked_sub(msat(target)?)?;
    if amounts.is_empty() || amounts.len() > MOST || amounts.len() != flow.origins.len() {
        return None;
    }
    for (origin, amount) in flow.origins.iter_mut().zip(&amounts) {
        origin.share = *amount as f64 / gross as f64;
    }
    flow.deducted = (rest > 0).then(|| (deducted(rest), rest as f64 / gross as f64));
    Some(flow)
}

/// Whether the recorded way leads only through the holder's wallets, and how
/// many transfers it takes. A shared transaction, a declared gap or an
/// unresolved boundary is more than that and says so elsewhere.
pub(super) fn own_transfers(graph: &Value) -> Option<usize> {
    let nodes: std::collections::BTreeMap<_, _> = list(graph, "nodes")
        .iter()
        .filter(|n| text(n, "node_type") == "transaction")
        .map(|n| (text(n, "id"), n))
        .collect();
    let mut any = false;
    let mut transfers = 0;
    for edge in list(graph, "edges") {
        let (from, to) = (text(edge, "from"), text(edge, "to"));
        let Some(from) = nodes.get(&from) else {
            continue;
        };
        let to = nodes.get(&to)?;
        if truthy(value(edge, "shared_transaction"))
            || truthy(value(edge, "deferred_privacy_hop"))
            || !matches!(
                text(edge, "link_type").as_str(),
                "self_transfer" | "exchange_transfer"
            )
            // An ungraded link may be a declared gap.
            || !matches!(
                text(edge, "evidence_grade").as_str(),
                "proven" | "owner_confirmed"
            )
            || !truthy(value(from, "wallet"))
        {
            return None;
        }
        any = true;
        // Received and sent on by one wallet is a stay, not a transfer.
        let stay = text(from, "wallet") == text(to, "wallet")
            && text(from, "direction") == "inbound"
            && text(to, "direction") == "outbound";
        transfers += usize::from(!stay);
    }
    any.then_some(transfers)
}

impl Flow {
    pub(in crate::report_design) fn data(&self) -> Value {
        let pair = |text: &str, detail: Value| Value::List(vec![s(text), detail]);
        obj([
            ("t", s("flow")),
            (
                "origins",
                Value::List(
                    self.origins
                        .iter()
                        .map(|o| {
                            obj([
                                ("name", s(&o.name)),
                                ("detail", s(&o.detail)),
                                ("known", Value::Bool(o.known)),
                                ("share", n(o.share)),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "wallets",
                self.wallets
                    .as_ref()
                    .map_or(Value::Null, |(name, detail)| pair(name, s(detail))),
            ),
            ("amount", s(&self.amount)),
            ("caption", s(&self.caption)),
            ("date", s(&self.date)),
            (
                "deducted",
                self.deducted
                    .as_ref()
                    .map_or(Value::Null, |(name, share)| pair(name, n(*share))),
            ),
        ])
    }
}
