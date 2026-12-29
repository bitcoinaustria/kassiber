//! What headers and row labels mean, in English and German.
use super::*;

/// Lower-case words of a header or label: `Gebühr (EUR)` is `gebuehr eur`,
/// `OrderDate` is `order date`.
pub(super) fn split(raw: &str) -> Vec<String> {
    let mut spaced = String::new();
    // `mBTC` is one word, not `m` and `BTC`. A unit is spelled as its code,
    // and one that is not known keeps a mark ([`odd_unit`]).
    let raw = &raw
        .split_inclusive(|c: char| !c.is_alphanumeric())
        .map(|part| {
            let word = part.trim_end_matches(|c: char| !c.is_alphanumeric());
            match values::ticker(word) {
                Some(code) if values::bitcoin(&code) && word.len() > 3 => {
                    format!(" {} {}", code.to_lowercase(), &part[word.len()..])
                }
                None if values::odd_unit(word) => {
                    format!(" {ODD}{} {}", word.to_lowercase(), &part[word.len()..])
                }
                _ => part.to_owned(),
            }
        })
        .collect::<String>();
    let mut lower = false;
    for c in raw.chars() {
        if lower && c.is_uppercase() {
            spaced.push(' ');
        }
        lower = c.is_lowercase();
        spaced.push(c);
    }
    for (symbol, code) in [
        ('€', " eur "),
        ('$', " usd "),
        ('£', " gbp "),
        ('₿', " btc "),
    ] {
        spaced = spaced.replace(symbol, code);
    }
    let folded = kassiber_pytext::casefold(&spaced)
        .replace('ä', "ae")
        .replace('ö', "oe")
        .replace('ü', "ue")
        .replace("tx-id", "txid")
        .replace("tx id", "txid")
        .replace("l-btc", "lbtc");
    let mut words = Vec::new();
    for word in folded
        .split(|c: char| !c.is_alphanumeric() && c != '#')
        .filter(|w| !w.is_empty())
    {
        // Keep the entire denomination for amounts, fees and price denominators.
        // The first pass has already normalized the word "Bitcoin" to "btc".
        match (words.last_mut(), word) {
            (Some(previous), "sats") if previous == "1m" => *previous = "1m sats".into(),
            (Some(previous), "btc") if previous == "liquid" => *previous = "lbtc".into(),
            _ => words.push(word.to_owned()),
        }
    }
    words
}

/// Marks a word that counts bitcoin in an unknown way.
const ODD: &str = "odd";
/// Whether a header counts bitcoin in a way Kassiber does not know: a word
/// like `nBTC`, or a known unit with a factor beside it (`Tsd. Sats`).
pub(super) fn odd_unit(words: &[String]) -> bool {
    let factor = "k|m|u|n|tsd|thousand|tausend|mio|million|millionen|milli|micro|mikro|kilo|mega|\
        x10|x100|x1000|10|100|1000|1000000";
    words.iter().any(|w| w.starts_with(ODD) && w.len() > 5)
        || words
            .iter()
            .any(|w| values::ticker(w).is_some_and(|code| values::bitcoin(&code)))
            && words.iter().any(|w| factor.split('|').any(|f| f == w))
}
/// Header phrases, best first. `*` stands for the rest of a compound word
/// (`*gebuehr*`); every other word must match whole. `=in` is a whole header.
const HEADERS: &[(Field, u8, &str)] = &[
    (
        Field::Date,
        95,
        "executed|ausgefuehrt|trade date|transaction date|handelstag|\
            ausfuehrung*|kaufdatum",
    ),
    (
        Field::Date,
        90,
        "date|datum|zeitpunkt|timestamp|datetime|time stamp",
    ),
    (
        Field::Date,
        80,
        "completed|abgeschlossen|buchungstag|buchungsdatum|*datum|*zeitpunkt|\
            time|zeit",
    ),
    (
        Field::Date,
        60,
        "created|erstellt|=tag|=day|when|wann|valuta|settled|updated",
    ),
    (Field::Time, 90, "time|uhrzeit|zeit|clock"),
    // An explicit economic event is more informative than inbound/outbound.
    (Field::Type, 100, "=kind"),
    (
        Field::Type,
        90,
        "type|typ|art|side|vorgang*|*typ|*art|transaktionstyp|aktion|action|\
            richtung|direction",
    ),
    (
        Field::Type,
        70,
        "kind|category|kategorie|operation|event|transaktion|transaction|\
            vorgangsart|=flow|in out|bezeichnung|buchung|description|beschreibung|\
            label",
    ),
    (
        Field::Amount,
        95,
        "filled|executed amount|executed qty|ausgefuehrte menge|stueck|\
            stueckzahl|menge|quantity|qty",
    ),
    (
        Field::Amount,
        85,
        "amount|betrag|change|units|einheiten|anzahl|volume|volumen|vol|=size|\
            coins|nominal*|crypto amount|kryptobetrag",
    ),
    (
        Field::Amount,
        65,
        "btc|bitcoin|sats|sat|satoshi|satoshis|lbtc|xbt|mbtc|bits|ksats|msat|odd*",
    ),
    (
        Field::Received,
        95,
        "received|received amount|amount received|received quantity|buy amount|\
            erhalten|empfangen|incoming amount|eingang|zugang",
    ),
    (
        Field::Received,
        75,
        "bought|gekauft|credit|gutschrift|=haben|incoming|deposit amount|=in",
    ),
    (
        Field::Sent,
        95,
        "sent|sent amount|amount sent|sent quantity|sell amount|gesendet|\
            outgoing amount|ausgang|abgang",
    ),
    (
        Field::Sent,
        75,
        "sold|verkauft|debit|belastung|=soll|outgoing|withdrawal amount|=out",
    ),
    (
        Field::ReceivedAsset,
        98,
        "received asset|received currency|received coin|buy asset|buy currency|\
            buy cur|currency received|incoming asset|incoming currency|credit asset|\
            credit currency|erhaltene waehrung|waehrung eingang",
    ),
    (
        Field::SentAsset,
        98,
        "sent asset|sent currency|sent coin|sell asset|sell currency|sell cur|\
            currency sent|outgoing asset|outgoing currency|debit asset|\
            debit currency|gesendete waehrung|waehrung ausgang",
    ),
    (
        Field::Asset,
        90,
        "asset|coin|crypto|krypto|ticker|kryptowaehrung|cryptocurrency|\
            base currency|=base",
    ),
    (
        Field::Asset,
        70,
        "symbol|currency|waehrung|unit|einheit|produkt|product|instrument",
    ),
    (Field::Pair, 95, "pair|market|markt|*paar|paar"),
    (Field::Pair, 80, "symbol|instrument|product|produkt"),
    (
        Field::Price,
        95,
        "price|preis|kurs|avg price|unit price|stueckpreis|ausfuehrungskurs|\
            =spot|*preis|*kurs",
    ),
    (Field::Price, 80, "rate|exchange rate|wechselkurs"),
    (
        Field::Total,
        97,
        "kurswert|gegenwert|fiat value|fiat amount|total value|quote amount|\
            gesamtbetrag|gesamtpreis|price total|total price|purchase price|\
            kaufpreis",
    ),
    (
        Field::Total,
        90,
        "total|gesamt|summe|value|wert|*wert|subtotal|zwischensumme|proceeds|\
            erloes|endbetrag|*betrag",
    ),
    (
        Field::Total,
        75,
        "cost|funds|notional|umsatz|turnover|amount|betrag|paid|bezahlt",
    ),
    (
        Field::Currency,
        90,
        "fiat currency|quote currency|cash currency|fiat|native currency|=quote",
    ),
    (Field::Currency, 80, "currency|waehrung|ccy"),
    (
        Field::Fee,
        98,
        "fee|fees|*gebuehr*|entgelt|provision|commission|spesen|trading fee|\
            network fee|miner fee",
    ),
    (
        Field::FeeAsset,
        99,
        "fee currency|fee asset|fee coin|fee cur|commission asset|\
            gebuehrenwaehrung|gebuehr waehrung|waehrung gebuehr",
    ),
    (
        Field::Txid,
        95,
        "txid|tx hash|transaction hash|hash|transaction id|transaktions id|\
            txhash|=tx",
    ),
    (
        Field::Note,
        80,
        "note|notes|notiz|comment|kommentar|memo|verwendungszweck|bemerkung|\
            betreff",
    ),
    (Field::Note, 60, "description|beschreibung|label"),
    (
        Field::Counterparty,
        80,
        "counterparty|gegenpartei|exchange|boerse|platform|plattform|payee|\
            empfaenger|broker",
    ),
];
/// Headers that never name a figure to book.
const QUIET: &str =
    "balance*|*balance|saldo*|*saldo|kontostand*|*kontostand|=id|=nr|=no|=#|order id|remaining|\
            steuer|tax|gain|gewinn|pnl";

fn word_matches(pattern: &str, word: &str) -> bool {
    match (pattern.strip_prefix('*'), pattern.strip_suffix('*')) {
        (Some(p), Some(_)) => word.contains(p.trim_end_matches('*')),
        (Some(p), None) => word.ends_with(p),
        (None, Some(p)) => word.starts_with(p),
        _ => pattern == word,
    }
}
fn phrase(pattern: &str, words: &[String]) -> bool {
    if let Some(whole) = pattern.strip_prefix('=') {
        return words.len() == 1 && words[0] == whole;
    }
    if !pattern.contains(' ') {
        return words.iter().any(|w| word_matches(pattern, w));
    }
    let parts: Vec<&str> = pattern.split(' ').collect();
    words
        .windows(parts.len())
        .any(|w| parts.iter().zip(w).all(|(p, w)| word_matches(p, w)))
}
fn any(list: &str, words: &[String]) -> bool {
    list.split('|').any(|p| phrase(p, words))
}
/// How well a header names `field`: 0 for not at all. A phrase that covers
/// the whole header beats the same phrase inside a longer one.
/// Strip units once per column, even when comparing every possible role.
pub(super) fn header(words: &[String]) -> impl Fn(Field) -> i32 + '_ {
    let units = |w: &&String| values::ticker(w).is_none();
    let bare: Vec<String> = words.iter().filter(units).cloned().collect();
    let hit = |field: Field, list: &[String]| {
        HEADERS
            .iter()
            .filter(|(f, ..)| *f == field)
            .flat_map(|(_, score, patterns)| patterns.split('|').map(move |p| (*score, p)))
            .filter(|(_, p)| phrase(p, list))
            .map(|(score, p)| {
                let extra = list.len().saturating_sub(p.split(' ').count());
                i32::from(score) - 3 * extra.min(5) as i32
            })
            .max()
            .unwrap_or(0)
    };
    move |field| {
        let score = hit(field, words);
        if bare.len() == words.len() {
            score
        } else {
            score.max(hit(field, &bare))
        }
    }
}
pub(super) fn quiet(words: &[String]) -> bool {
    any(QUIET, words)
}
/// An asset class is a guard on the ticker, never the ticker itself.
pub(super) fn asset_class(words: &[String]) -> bool {
    matches!(words, [a, b] if a == "asset" && (b == "class" || b == "type"))
        || matches!(words, [s] if s == "anlageklasse")
}

/// The coin or currency a header names (`Betrag BTC`, `Fee (EUR)`).
pub(super) fn unit(words: &[String]) -> Option<String> {
    if odd_unit(words) {
        return None;
    }
    // A price can name both its quote and its denominator in either order.
    let mut units = words.iter().rev().filter_map(|w| values::ticker(w));
    let last = units.next()?;
    if values::bitcoin(&last) {
        if let Some(quote) = units.find(|code| values::fiat(code)) {
            if header(words)(Field::Price) > 0 {
                return Some(quote);
            }
        }
    }
    Some(last)
}
/// Whether a header says its totals leave the fee out or have it in them.
pub(super) fn fee_in_total(words: &[String]) -> Option<bool> {
    let any = |list| any(list, words);
    if any("excl*|exkl*|ohne|before|vor|net of|zzgl") {
        Some(false)
    } else if any("incl*|inkl*|after|nach|mit|endbetrag") {
        Some(true)
    } else if any("total|gesamt*") {
        None
    } else {
        any("kurswert|subtotal|zwischensumme|gegenwert|marktwert|value|wert").then_some(false)
    }
}

/// What a row's label says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Label {
    /// Exactly this ledger Type.
    Is(&'static str),
    /// A movement without a direction; a signed amount gives it.
    Transfer,
    /// A trade without a side; signed coins against money give it.
    Trade,
    /// A gift, sent or received.
    Gift,
    /// Probably this Type, which the user confirms.
    Maybe(&'static str),
    Unknown,
}
const LABELS: &[(Label, &str)] = &[
    (
        Label::Is("Buy"),
        "buy|bought|kauf|ankauf|einkauf|gekauft|kaufen|purchase|purchased|\
            trade buy|buy trade|kauforder",
    ),
    (
        Label::Is("Sell"),
        "sell|sold|verkauf|abverkauf|verkauft|verkaufen|trade sell|sell trade|\
            verkaufsorder",
    ),
    (
        Label::Is("Deposit"),
        "deposit|deposited|receive|received|in|incoming|inbound|credit|\
            einzahlung|eingang|empfang|empfangen|erhalten|einlieferung|zugang|\
            gutschrift|transfer in",
    ),
    (
        Label::Is("Withdrawal"),
        "withdrawal|withdraw|withdrawn|send|sent|out|outgoing|outbound|debit|\
            auszahlung|ausgang|gesendet|senden|versand|auslieferung|abgang|\
            transfer out",
    ),
    (Label::Is("Spend"), "spend|ausgabe"),
    (Label::Is("Income"), "income|einkommen"),
    (Label::Is("Salary"), "salary|wages|gehalt|lohn"),
    (Label::Is("Mining"), "mining|mining reward"),
    (
        Label::Is("Staking"),
        "staking|staking reward|staking rewards",
    ),
    (Label::Is("Interest"), "interest|zins|zinsen"),
    (Label::Is("Lending interest"), "lending interest"),
    (Label::Is("Airdrop"), "airdrop"),
    (Label::Is("Fork"), "fork|hard fork"),
    (
        Label::Is("Gift received"),
        "gift received|geschenk erhalten",
    ),
    (Label::Is("Gift sent"), "gift sent|geschenk gesendet"),
    (Label::Is("Donation"), "donation|spende"),
    (Label::Is("Lost"), "lost|verloren"),
    (Label::Is("Stolen"), "stolen|gestohlen"),
    (
        Label::Transfer,
        "transfer|umbuchung|ueberweisung|uebertrag|internal transfer|\
            interne ueberweisung|bewegung",
    ),
    (
        Label::Trade,
        "trade|handel|tausch|umtausch|conversion|convert|exchange|swap|fill|match",
    ),
    (Label::Gift, "gift|geschenk|schenkung"),
    (Label::Maybe("Buy"), "b|sparplan|savings plan|savings|dca"),
    (Label::Maybe("Sell"), "s"),
    (
        Label::Maybe("Spend"),
        "payment|zahlung|bezahlung|card payment|kartenzahlung",
    ),
    (
        Label::Maybe("Income"),
        "reward|rewards|belohnung|bonus|cashback|referral|praemie|empfehlung",
    ),
];
/// Words that say how or in what, not which kind of row.
const NOISE: &str = "btc|xbt|bitcoin|crypto|krypto|market|limit|instant|recurring|spot|order|\
            onchain|lightning";

pub(super) fn label(raw: &str) -> Label {
    let words = split(raw);
    let find = |text: &str| {
        LABELS
            .iter()
            .find(|(_, list)| list.split('|').any(|known| known == text))
            .map(|(label, _)| *label)
    };
    find(&words.join(" "))
        .or_else(|| {
            let kept: Vec<_> = words
                .iter()
                .map(String::as_str)
                .filter(|w| !NOISE.split('|').any(|noise| noise == *w))
                .collect();
            find(&kept.join(" "))
        })
        .unwrap_or(Label::Unknown)
}

/// What a status says about its row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
    /// It happened.
    Final,
    /// It did not, or not yet.
    Not,
    Unknown,
}
/// Every word must say so: `not completed` and `completed, refunded` do not.
const FINAL: &str = "completed|complete|confirmed|done|executed|filled|success|successful|\
    successfully|succeeded|settled|closed|ok|paid|finished|final|finalized|processed|credited|\
    abgeschlossen|ausgefuehrt|bestaetigt|erfolgreich|erledigt|gebucht|verbucht|bezahlt|\
    durchgefuehrt|fertig|gutgeschrieben";
const NOT_FINAL: &str = "cancel*|fail*|reject*|expire*|pending|declined|storn*|abgebrochen|\
    abgelehnt|fehlgeschlagen|ausstehend|offen|open|abgelaufen|unfilled|revers*|refund*|error|\
    fehler*|processing|bearbeitung|progress|await*|wait*|warten*|wartend|hold|held|queued|\
    scheduled|geplant|submitted|draft|entwurf|chargeback|disput*|unpaid|unbezahlt|void|voided|\
    deleted|geloescht|erstatt*|zurueck*|rueck*|unconfirmed|unbestaetigt|incomplete|\
    unvollstaendig|not|nicht|no|kein*|abort*|denied|invalid|ungueltig|blocked|gesperrt";
pub(super) fn state(status: &str) -> State {
    let words = split(status);
    let last = |word: &String| FINAL.split('|').any(|known| known == word);
    if any(NOT_FINAL, &words) {
        State::Not
    } else if !words.is_empty() && words.iter().all(last) {
        State::Final
    } else {
        State::Unknown
    }
}
pub(super) fn status_header(words: &[String]) -> bool {
    any("*status*|state|zustand", words)
}
/// A closing line (`Summe`, `Total`) is no transaction.
pub(super) fn sum_line(cell: &str) -> bool {
    const SUMS: &str = "total|totals|sum|summe|gesamt|gesamtsumme|saldo|balance|endsaldo|\
        subtotal|zwischensumme";
    split(cell)
        .first()
        .is_some_and(|word| SUMS.split('|').any(|sum| sum == word))
}
