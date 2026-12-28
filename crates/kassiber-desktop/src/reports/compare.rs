//! An explicit local file picker. No book read, PDF viewer, daemon call or URL.
//! The selected file and any labels stay out of logs and notification history.
use crate::app::App;
use crate::i18n::t;
use kassiber_verify::pdf::{compare_pdf, embedded_code};
use rune::{El, Tx, col, text};
use std::io::Read;
use std::path::Path;

pub(super) type Job = std::thread::JoinHandle<Outcome>;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Match,
    PickExport(Companion),
    Proven(Box<Proven>),
    InvalidProof,
    /// The check did not end, for want of memory or a folder.
    Unfinished,
    UnreadableLayout,
    NewerProof,
    NoProver,
    Different,
    Missing,
    Unreadable,
    TooLarge,
}

/// What a checked proof says, in the words of its result.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Proven {
    /// The key that approved the program.
    signed_by: Option<String>,
    claim: Claim,
    test_network: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Claim {
    Report {
        /// Proceeds, cost basis and gain, already compared with the report.
        figures: [String; 3],
        /// Gains from paid fees, which a report leaves out of the three.
        fees: Option<String>,
        /// Germany's form, one line for each year.
        forms: Vec<Form>,
        rows_checked: bool,
        unit: Option<String>,
    },
    /// Austria's tax form of one year.
    Form { form: Form, compared: bool },
    Funds {
        deposit: String,
        sats: u64,
        transactions: u64,
        origins: u64,
        stated: u64,
        open: u64,
        since: Option<u64>,
        held: Option<Held>,
    },
}

/// Every coin was in a wallet that signed `message`, before the day `before`.
#[derive(Debug, PartialEq, Eq)]
struct Held {
    before: Option<String>,
    message: String,
}

/// A year of a tax form: the name and the amount of each field.
#[derive(Debug, PartialEq, Eq)]
struct Form {
    year: i64,
    fields: Vec<(String, String)>,
}

impl Form {
    fn field(&self, name: &str) -> Option<&str> {
        let mut fields = self.fields.iter();
        fields
            .find(|(known, _)| known == name)
            .map(|(_, amount)| amount.as_str())
    }
}

/// The bundled command-line program checks the proof, its signature and the figures in one go. It
/// opens no book and no connection.
fn check(companion: &[u8], original: &[u8]) -> Outcome {
    use kassiber_verify::{carried, helper, proof};
    let carried = if companion.is_empty() {
        carried::open_pdf(original).map(|(_, proof)| proof)
    } else {
        proof::Proof::parse(companion)
    };
    match carried {
        Err(proof::NEWER) => return Outcome::NewerProof,
        Err(_) => return Outcome::InvalidProof,
        Ok(_) if helper::find().is_none() => return Outcome::NoProver,
        Ok(_) => {}
    }
    let input = [
        &(companion.len() as u32).to_le_bytes()[..],
        companion,
        original,
    ]
    .concat();
    let checked = crate::native::cli::kassiber_command().ok().and_then(|cmd| {
        crate::native::update::run_cli_json(
            &cmd.program,
            &cmd.cwd,
            &[std::ffi::OsStr::new("--verify-report-worker")],
            None,
            &[("KASSIBER_NO_EGRESS".into(), "1".into())],
            std::time::Duration::from_secs(60),
            Some(input),
        )
        .ok()
    });
    match checked.and_then(|answer| serde_json::from_slice(&answer).ok()) {
        Some(answer) => outcome(&answer),
        None => Outcome::Unfinished,
    }
}

fn outcome(answer: &serde_json::Value) -> Outcome {
    if answer["unfinished"] == true {
        if answer["unreadable_layout"] == true {
            return Outcome::UnreadableLayout;
        }
        return Outcome::Unfinished;
    }
    proven(answer).map_or(Outcome::InvalidProof, |proven| {
        Outcome::Proven(Box::new(proven))
    })
}

fn proven(answer: &serde_json::Value) -> Option<Proven> {
    let (claim, result) = (&answer["claim"], &answer["result"]);
    let number = |key: &str| result[key].as_u64();
    let signed_by = match &answer["signed_by"] {
        serde_json::Value::Null => None,
        key => Some(key.as_str()?.to_owned()),
    };
    if answer["checked"]["file"] != true {
        return None;
    }
    let network = claim["chain"]["network"].as_str();
    let claim = match claim["kind"].as_str()? {
        "report" if !claim["year"].is_null() => {
            let checked = &answer["checked"];
            let [form] = <[Form; 1]>::try_from(forms(checked)?).ok()?;
            if claim["year"] != form.year {
                return None;
            }
            Claim::Form {
                form,
                compared: checked["compared"] != false,
            }
        }
        "report" => {
            let checked = &answer["checked"];
            let (figures, unit) = figures(checked)?;
            let fees = match &checked["fees"] {
                serde_json::Value::Null => None,
                fees => Some(plain(fees.as_str()?)?),
            };
            Claim::Report {
                figures,
                fees,
                forms: forms(checked)?,
                rows_checked: checked["pdf_render"] == true
                    && checked["financial_rows"]["scope"] == 1
                    && checked["financial_rows"]["realized"] == 1
                    && checked["financial_rows"]["holdings"] == 1,
                unit,
            }
        }
        "funds" => {
            // Explorers and wallets show the bytes of an id in reverse.
            let id = kassiber_verify::proof::hash(claim["deposit"].as_str()?).ok()?;
            let id: Vec<u8> = id.into_iter().rev().collect();
            Claim::Funds {
                deposit: kassiber_verify::proof::hex(&id),
                sats: number("sats")?,
                transactions: number("transactions")?,
                origins: number("origins")?,
                stated: number("stated")?,
                open: number("open")?,
                since: number("since"),
                held: match claim.get("signed") {
                    None => None,
                    Some(signed) => {
                        let deposit = claim["deposit"].as_str()?;
                        let on = signed["on"].as_str()?;
                        let before = signed.get("before").map(serde_json::Value::as_str);
                        let before = before.map(|day| day.map(str::to_owned));
                        Some(Held {
                            before: before.map_or(Some(None), |day| day.map(Some))?,
                            // This text comes from the checker, not the sender.
                            message: kassiber_verify::proof::message(deposit, on).ok()?,
                        })
                    }
                },
            }
        }
        _ => return None,
    };
    Some(Proven {
        signed_by,
        claim,
        test_network: network.is_some_and(|name| name != "mainnet"),
    })
}

fn plain(amount: &str) -> Option<String> {
    let fine = |c: char| c.is_ascii_digit() || ".,\u{2212}".contains(c);
    (!amount.is_empty() && amount.len() <= 128 && amount.chars().all(fine))
        .then(|| amount.to_owned())
}

/// An amount of the checker, which writes English numbers, as the reports of
/// the app's language print it.
fn local(amount: &str) -> String {
    let separators = match crate::i18n::lang() {
        crate::i18n::Lang::En => return amount.to_owned(),
        crate::i18n::Lang::DeCh => ['\u{2019}', '.'],
        _ => ['.', ','],
    };
    let swap = |c| match c {
        ',' => separators[0],
        '.' => separators[1],
        other => other,
    };
    amount.chars().map(swap).collect()
}

/// The tax forms the checker names. None at all is fine, a damaged one is not.
fn forms(checked: &serde_json::Value) -> Option<Vec<Form>> {
    let Some(years) = checked["forms"].as_array() else {
        return Some(vec![]);
    };
    let form = |form: &serde_json::Value| {
        let fields: Vec<(String, String)> = serde_json::from_value(form["fields"].clone()).ok()?;
        let fine = !fields.is_empty() && fields.iter().all(|(_, amount)| plain(amount).is_some());
        Some(Form {
            year: form["year"].as_i64()?,
            fields: fine.then_some(fields)?,
        })
    };
    years.iter().map(form).collect()
}

/// The proven figures, and the currency of the report if the checker found
/// the same ones in it.
fn figures(checked: &serde_json::Value) -> Option<([String; 3], Option<String>)> {
    let amounts: [String; 3] = serde_json::from_value(checked["amounts"].clone()).ok()?;
    if checked["decimal_places"] != 2 || amounts.iter().any(|amount| plain(amount).is_none()) {
        return None;
    }
    if checked["compared"] == false {
        return Some((amounts, None));
    }
    let unit = checked["source"]["unit_label"].as_str()?;
    let compared = checked["calculated_fields"]
        == serde_json::json!(["realized_proceeds", "realized_cost_basis", "realized_gain"]);
    (compared && unit.len() == 3 && unit.bytes().all(|c| c.is_ascii_uppercase()))
        .then(|| (amounts, Some(unit.to_owned())))
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Companion {
    code: String,
    folder: bool,
    /// The proof the image carries, empty for a plain code.
    proof: Vec<u8>,
}

impl Companion {
    fn compare(self, path: &Path) -> Outcome {
        if !self.proof.is_empty() {
            return match read(path, 16 * 1024 * 1024) {
                Ok(bytes) => check(&self.proof, &bytes),
                Err(outcome) => outcome,
            };
        }
        match kassiber_verify::local::compare_code(&self.code, path) {
            Ok(()) => Outcome::Match,
            Err("export mismatch") => Outcome::Different,
            Err("export too large") => Outcome::TooLarge,
            Err(_) => Outcome::Unreadable,
        }
    }
}

// Only the original grayscale companion. Bound both the PNG decoder and
// the scanner before allocating pixels. Never follow the decoded link.
fn scan(bytes: &[u8]) -> Option<String> {
    const LIMIT: usize = 4 * 1024 * 1024;
    let decoder =
        png::Decoder::new_with_limits(std::io::Cursor::new(bytes), png::Limits { bytes: LIMIT });
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    if info.width != info.height
        || !(21..=2048).contains(&info.width)
        || info.color_type != png::ColorType::Grayscale
        || info.bit_depth != png::BitDepth::Eight
        || info.animation_control.is_some()
    {
        return None;
    }
    let mut pixels = vec![0; reader.output_buffer_size()?.min(LIMIT)];
    let frame = reader.next_frame(&mut pixels).ok()?;
    reader.finish().ok()?;
    kassiber_verify::decode_qr(frame.width as usize, frame.height as usize, &pixels).ok()
}

fn companion(bytes: &[u8]) -> Outcome {
    use kassiber_verify::{
        carried,
        export::ExportCheck,
        proof::{NEWER, Proof},
    };
    let Ok(raw) = carried::png_proof(bytes) else {
        return Outcome::InvalidProof;
    };
    // The writer puts either IDAT or kaPR immediately after IHDR. A damaged
    // or displaced proof must never be treated as an unsigned companion.
    let start = 33 + if raw.is_empty() { 0 } else { raw.len() + 12 };
    let Some(image) = bytes.get(start..) else {
        return Outcome::InvalidProof;
    };
    if image.len() < 24
        || image.get(4..8) != Some(b"IDAT")
        || u32::from_be_bytes(image[..4].try_into().unwrap()) as usize != image.len() - 24
        || image.get(image.len() - 8..image.len() - 4) != Some(b"IEND")
    {
        return Outcome::InvalidProof;
    }
    let Some(code) = scan(bytes) else {
        return Outcome::Missing;
    };
    let Ok(check) = ExportCheck::parse(&code) else {
        return Outcome::Missing;
    };
    // The proof must be about the very code the image shows.
    if !raw.is_empty() {
        match Proof::parse(&raw) {
            Ok(proof) if proof.statement.code() == code => {}
            Err(NEWER) => return Outcome::NewerProof,
            _ => return Outcome::InvalidProof,
        }
    }
    Outcome::PickExport(Companion {
        code,
        folder: check.folder(),
        proof: raw,
    })
}

fn read(path: &Path, limit: u64) -> Result<Vec<u8>, Outcome> {
    let meta = path.symlink_metadata().map_err(|_| Outcome::Unreadable)?;
    if !meta.is_file() {
        return Err(Outcome::Unreadable);
    }
    if meta.len() > limit {
        return Err(Outcome::TooLarge);
    }
    let file = std::fs::File::open(path).map_err(|_| Outcome::Unreadable)?;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Outcome::Unreadable)?;
    if bytes.len() as u64 > limit {
        return Err(Outcome::TooLarge);
    }
    Ok(bytes)
}

fn compare(path: &Path) -> Outcome {
    let bytes = match read(path, 128 * 1024 * 1024) {
        Ok(bytes) => bytes,
        Err(outcome) => return outcome,
    };
    if kassiber_verify::carried::is_export_pdf(&bytes) {
        return check(&[], &bytes);
    }
    if bytes.starts_with(b"\x89PNG") {
        return companion(&bytes);
    }
    let Ok(code) = embedded_code(&bytes) else {
        return Outcome::Missing;
    };
    if compare_pdf(&code, &bytes).is_ok() {
        Outcome::Match
    } else {
        Outcome::Different
    }
}

/// Asks for a file and checks it. That needs no book, so the menu offers it on
/// the start and the lock screen too.
pub(super) fn pick(app: &mut App, tx: &mut Tx) {
    if app.reports.comparison.is_some() {
        return;
    }
    clear(app);
    let options = rune::FileDialogOptions {
        title: t("chrome:notifications.feedback.choosePdf"),
        ..Default::default()
    }
    .filter("PDF / PNG", &["pdf", "png"]);
    let scope = scope(app);
    tx.open_file(options, move |app: &mut App, answer, _tx| {
        if scope != self::scope(app) || app.reports.comparison.is_some() {
            return;
        }
        match answer {
            Ok(Some(path)) => start(app, move || compare(&path)),
            Err(_) => notify(app, Outcome::Unreadable),
            Ok(None) => {}
        }
    });
}

fn start(app: &mut App, check: impl FnOnce() -> Outcome + Send + 'static) {
    app.reports.comparison_scope = scope(app);
    let thread = std::thread::Builder::new().name("kassiber-compare".into());
    match thread.spawn(check) {
        Ok(job) => app.reports.comparison = Some(job),
        Err(_) => notify(app, Outcome::Unreadable),
    }
}

pub(super) fn poll(app: &mut App, tx: &mut Tx) -> bool {
    if app.reports.comparison_scope != scope(app) {
        app.reports.comparison_scope = scope(app);
        let changed = app.reports.comparison.is_some() || app.reports.comparison_result.is_some();
        clear(app);
        return changed;
    }
    let Some(job) = app.reports.comparison.take() else {
        return false;
    };
    if !job.is_finished() {
        app.reports.comparison = Some(job);
        tx.wake_after(std::time::Duration::from_millis(32));
        return false;
    }
    match job.join().unwrap_or(Outcome::Unreadable) {
        Outcome::PickExport(companion) => {
            let folder = companion.folder;
            let opts = rune::FileDialogOptions {
                title: t("chrome:notifications.feedback.chooseOriginal"),
                ..Default::default()
            };
            let scope = scope(app);
            let answer = move |app: &mut App, result: rune::FileDialogResult, _: &mut Tx| {
                if scope != self::scope(app) || app.reports.comparison.is_some() {
                    return;
                }
                if let Ok(Some(path)) = result {
                    start(app, move || companion.compare(&path));
                }
            };
            if folder {
                tx.open_folder(opts, answer);
            } else {
                tx.open_file(opts, answer);
            }
        }
        other => notify(app, other),
    }
    true
}

/// SYNTHETIC: the result of a checked report, for the scenes.
pub(super) fn scene(app: &mut App, claim: serde_json::Value, result: serde_json::Value) {
    let mut answer = serde_json::json!({"claim": claim, "result": result,
        "signed_by": "SHA256:example",
        "checked": {"file": true, "decimal_places": 2, "source": {"unit_label": "EUR"},
            "amounts": ["28,932.19", "13,633.43", "15,298.76"],
            "calculated_fields": ["realized_proceeds", "realized_cost_basis", "realized_gain"]}});
    if let Some(year) = answer["claim"]["year"].as_i64() {
        answer["checked"]["forms"] = serde_json::json!([{"year": year,
            "fields": [["172", "420.00"], ["174", "5,639.57"], ["176", "0.00"]]}]);
    }
    if answer["claim"]["kind"] == "report" && answer["claim"]["year"].is_null() {
        answer["checked"]["pdf_render"] = true.into();
        answer["checked"]["financial_rows"] =
            serde_json::json!({"scope":1,"realized":1,"holdings":1});
    }
    let outcome = outcome(&answer);
    notify(app, outcome);
}

/// Locking, unlocking and opening other books end a check with its result.
fn scope(app: &App) -> (u64, bool) {
    (app.session, app.locked)
}

pub(super) fn notify(app: &mut App, outcome: Outcome) {
    app.reports.comparison_scope = scope(app);
    app.reports.comparison_result = Some(outcome);
}

pub(super) fn clear(app: &mut App) {
    app.reports.comparison = None;
    app.reports.comparison_result = None;
}

pub(super) fn dialog(app: &App, tk: &crate::theme::Tk, layer: &mut Vec<El>) {
    use super::books::kit;
    let Some(outcome) = &app.reports.comparison_result else {
        return;
    };
    if app.reports.comparison_scope != scope(app) {
        return;
    }
    let label = |key: &str| t(&format!("chrome:notifications.feedback.{key}"));
    let (heading, detail) = match outcome {
        Outcome::PickExport(..) => return,
        Outcome::Proven(proven) => (
            "proofHolds",
            match proven.claim {
                Claim::Report { .. } | Claim::Form { .. } => "proofBasisReport",
                Claim::Funds { stated: 0, .. } => "proofBasisFunds",
                Claim::Funds { .. } => "proofBasisPartly",
            },
        ),
        Outcome::Match => ("pdfMatch", "pdfLimits"),
        Outcome::InvalidProof => ("proofInvalid", "checkOriginal"),
        Outcome::Unfinished => ("proofUnfinished", "proofAgain"),
        Outcome::UnreadableLayout => ("proofUnfinished", "proofLayout"),
        Outcome::NewerProof => ("proofNewer", "proofUpdate"),
        Outcome::NoProver => ("proofNoProgram", "proofUpdate"),
        Outcome::Different => ("pdfDifferent", "checkOriginal"),
        Outcome::Missing => ("pdfMissing", "checkOriginal"),
        Outcome::Unreadable => ("pdfUnreadable", "checkOriginal"),
        Outcome::TooLarge => ("pdfTooLarge", "checkOriginal"),
    };
    let title = label(heading);
    let description = label(detail);
    let mut content =
        col()
            .w_full()
            .gap(tk.r(1.))
            .child(kit::dialog_header(tk, &title, &description));
    if let Outcome::Proven(proven) = outcome {
        let hidden = app.prefs.hide_sensitive();
        content = content.children(facts(proven, hidden).into_iter().map(|fact| fact.row(tk)));
    }
    kit::dialog_scroll(
        app,
        tk,
        layer,
        "rep-proof-result",
        &title,
        &description,
        tk.r(32.),
        content,
        clear,
    );
}

/// One line of the result: what holds, and what that means here.
struct Fact {
    holds: bool,
    title: String,
    lines: Vec<String>,
}

impl Fact {
    fn row(self, tk: &crate::theme::Tk) -> El {
        use crate::icons as I;
        let (icon, color) = if self.holds {
            (&I::CHECK, tk.primary)
        } else {
            (&I::TRIANGLE_ALERT, tk.warn.text)
        };
        rune::row()
            .w_full()
            .gap(tk.r(0.75))
            .child(crate::ui::ic(icon, tk.r(1.), color).mt(tk.r(0.125)))
            .child(
                col()
                    .grow(1.)
                    .gap(tk.r(0.25))
                    .child(text(self.title).font(tk.tsm(500.)).color(tk.fg).wrap())
                    .children(
                        self.lines
                            .into_iter()
                            .map(|line| text(line).font(tk.txs(400.)).color(tk.muted_fg).wrap()),
                    ),
            )
    }
}

fn facts(proven: &Proven, hidden: bool) -> Vec<Fact> {
    use crate::i18n::tr;
    let say = |key: &str| t(&format!("chrome:notifications.feedback.{key}"));
    let with = |key: &str, values: &[(&str, &str)]| {
        tr(&format!("chrome:notifications.feedback.{key}"), values)
    };
    let fact = |holds: bool, title: &str, lines: Vec<String>| Fact {
        holds,
        title: say(title),
        lines,
    };
    let mut facts = vec![match &proven.signed_by {
        Some(_) => fact(true, "proofSigned", vec![]),
        None => fact(false, "proofUnsigned", vec![say("proofUnsignedBy")]),
    }];
    let bitcoin = |sats: u64| {
        if hidden {
            say("totalsHidden")
        } else {
            local(&format!(
                "{}.{:08} BTC",
                sats / 100_000_000,
                sats % 100_000_000
            ))
        }
    };
    // The app compared every figure below with the file.
    let matches = |compared: bool| match compared {
        true => vec![say("proofMatches")],
        false => vec![],
    };
    match &proven.claim {
        Claim::Form { form, compared } => {
            // The form's own order. A field for old speculative sales is
            // empty for nearly everyone.
            let fields = form.fields.iter();
            let used = fields.filter(|(code, amount)| code != "801" || amount != "0.00");
            let mut lines = matches(*compared);
            lines.push(format!("E 1kv   {}", form.year));
            if hidden {
                lines.push(say("totalsHidden"));
            } else {
                lines.extend(
                    used.map(|(code, amount)| format!("KZ {code}   {} EUR", local(amount))),
                );
            }
            facts.push(fact(true, "proofFigures", lines));
            if !compared {
                facts.push(fact(false, "proofCompare", vec![say("proofUnread")]));
            }
        }
        Claim::Report {
            figures,
            fees,
            forms,
            rows_checked,
            unit,
        } => {
            let currency = unit.as_ref().map(|unit| format!(" {unit}"));
            let currency = currency.unwrap_or_default();
            let mut lines = matches(unit.is_some());
            if hidden {
                lines.push(say("totalsHidden"));
            } else {
                let labels = ["checkedProceeds", "checkedBasis", "checkedGain"];
                let figures = labels.into_iter().zip(figures);
                lines
                    .extend(figures.map(|(key, amount)| {
                        format!("{}   {}{currency}", say(key), local(amount))
                    }));
            }
            facts.push(fact(true, "proofFigures", lines));
            if *rows_checked {
                facts.push(fact(true, "proofRows", vec![say("proofInputs")]));
            }
            if let Some(fees) = fees.as_ref().filter(|_| !hidden) {
                let amount = format!("{}{currency}", local(fees));
                facts.push(fact(false, "proofFees", vec![amount]));
            }
            let gain = |form: &Form| {
                let gain = form.field("gain_loss")?;
                let mut line = format!("{}   {} EUR", form.year, local(gain));
                if let Some(services) = form.field("services").filter(|sum| *sum != "0.00") {
                    line += &with("proofServices", &[("amount", &local(services))]);
                }
                Some(line)
            };
            let lines: Vec<String> = forms.iter().filter_map(gain).collect();
            if !lines.is_empty() && !hidden {
                let title = match unit {
                    Some(_) => "proofAnlage",
                    // Nobody compared these with the file.
                    None => "proofAnlageCalculated",
                };
                facts.push(fact(true, title, lines));
            }
            if unit.is_none() {
                facts.push(fact(false, "proofCompare", vec![say("proofUnread")]));
            }
        }
        Claim::Funds {
            deposit,
            sats,
            transactions,
            origins,
            stated,
            open,
            since,
            held,
        } => {
            let count = transactions.to_string();
            let mut lines = vec![match since {
                Some(year) => with(
                    "proofPathSince",
                    &[("count", &count), ("year", &year.to_string())],
                ),
                None => with("proofPath", &[("count", &count)]),
            }];
            if *origins > 1 {
                lines.push(with("proofOrigins", &[("count", &origins.to_string())]));
            }
            lines.push(format!("{}   {}", say("proofDeposit"), bitcoin(*sats)));
            if !hidden {
                lines.push(deposit.clone());
            }
            // The report around the proof could be about another payment.
            lines.push(say("proofSameDeposit"));
            facts.push(fact(true, "proofChain", lines));
            if let Some(Held { before, message }) = held {
                let day = before.as_deref().map(|day| {
                    let date = crate::format::Day::parse(day).map(crate::format::Day::long_ui);
                    let date = date.unwrap_or_else(|| day.to_owned());
                    with("proofHeldBefore", &[("date", &date)])
                });
                let mut lines: Vec<String> = day.into_iter().collect();
                lines.push(with("proofMessage", &[("message", message)]));
                facts.push(fact(true, "proofHeld", lines));
            }
            // What the blockchain does not show stands on its own line.
            let gaps = [("proofStated", stated), ("proofUnexplained", open)];
            let gaps: Vec<String> = gaps
                .into_iter()
                .filter(|(_, count)| **count > 0)
                .map(|(key, count)| with(key, &[("count", &count.to_string())]))
                .collect();
            if !gaps.is_empty() {
                facts.push(fact(false, "proofGaps", gaps));
            }
        }
    }
    if proven.test_network {
        facts.push(fact(false, "proofTestNetwork", vec![]));
    }
    facts
}

#[cfg(test)]
mod tests {
    use super::*;
    use kassiber_verify::export::ExportCheck;

    fn answer(kind: &str) -> serde_json::Value {
        let (claim, result) = match kind {
            "report" => (
                serde_json::json!({"kind":"report","code":"x"}),
                serde_json::json!({"years":[]}),
            ),
            _ => (
                serde_json::json!({"kind":"funds","code":"x","vout":0,
                    "deposit":format!("ab{}", "00".repeat(31)),"chain":{"network":"mainnet"}}),
                serde_json::json!({"transactions":12,"origins":2,"stated":1,"open":0,
                    "since":2019,"sats":50_000_000}),
            ),
        };
        serde_json::json!({"version":1,"claim":claim,"result":result,
            "signed_by":"SHA256:x",
            "checked":{"file":true,"pdf_render":true,"decimal_places":2,
                "source":{"unit_label":"EUR"},"amounts":["37.04","49.38","\u{2212}12.34"],
                "calculated_fields":["realized_proceeds","realized_cost_basis","realized_gain"]}})
    }

    #[test]
    fn only_a_replayed_full_pdf_reports_checked_rows() {
        let mut report = answer("report");
        let checked = |r: &serde_json::Value| {
            matches!(
                proven(r).unwrap().claim,
                Claim::Report {
                    rows_checked: true,
                    ..
                }
            )
        };
        assert!(!checked(&report));
        report["checked"]["financial_rows"] =
            serde_json::json!({"scope":1,"realized":1,"holdings":1});
        assert!(checked(&report));
        report["checked"]["pdf_render"] = false.into();
        assert!(!checked(&report));
    }

    #[test]
    fn only_compared_figures_are_shown_and_a_hidden_amount_stays_hidden() {
        let mut report = answer("report");
        let shown = facts(&proven(&report).unwrap(), false);
        assert!(shown[1].lines[3].ends_with("\u{2212}12.34 EUR"));
        let masked = facts(&proven(&report).unwrap(), true);
        assert!(
            masked
                .iter()
                .flat_map(|f| &f.lines)
                .all(|l| !l.contains("12.34"))
        );
        // What the three totals leave out stands beside them, as a warning.
        report["checked"]["fees"] = "1.47".into();
        let fees = facts(&proven(&report).unwrap(), false);
        assert!(!fees[2].holds && fees[2].lines == ["1.47 EUR"]);
        // Figures nobody compared are never shown as right.
        for (field, value) in [
            ("calculated_fields", serde_json::json!([])),
            ("file", false.into()),
        ] {
            let mut other = report.clone();
            other["checked"][field] = value;
            assert_eq!(outcome(&other), Outcome::InvalidProof);
        }
        // A file from another version, which this one cannot read: the reader
        // compares, and hidden amounts stay hidden.
        let mut unread = answer("report");
        unread["checked"] = serde_json::json!({"file":true,"compared":false,"decimal_places":2,
            "amounts":["37.04","49.38","\u{2212}12.34"]});
        let shown = facts(&proven(&unread).unwrap(), false);
        assert!(shown[1].lines[2].ends_with("\u{2212}12.34") && !shown[2].holds);
        let masked = facts(&proven(&unread).unwrap(), true);
        assert!(!masked[2].holds);
        assert!(
            masked
                .iter()
                .flat_map(|f| &f.lines)
                .all(|l| !l.contains("12.34"))
        );
        assert_eq!(
            outcome(&serde_json::json!({"unfinished": true})),
            Outcome::Unfinished
        );
        assert_eq!(
            outcome(&serde_json::json!({"unfinished": true, "unreadable_layout": true})),
            Outcome::UnreadableLayout
        );
        // Without a signature the first line warns.
        let mut unsigned = answer("report");
        assert!(facts(&proven(&unsigned).unwrap(), false)[0].holds);
        unsigned["signed_by"] = serde_json::Value::Null;
        assert!(!facts(&proven(&unsigned).unwrap(), false)[0].holds);
    }

    /// A recipient may have no book, or a locked one. The answer goes with
    /// the state of the app it was asked in.
    #[test]
    fn a_check_needs_no_book_and_ends_with_a_lock_or_an_unlock() {
        let mut app = crate::app::tests::quiet_app();
        let wait = |app: &mut App| {
            for _ in 0..500 {
                if poll(app, &mut Tx::default()) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            panic!("the check never ended");
        };
        for locked in [false, true] {
            app.locked = locked;
            start(&mut app, || Outcome::Match);
            wait(&mut app);
            assert_eq!(app.reports.comparison_result, Some(Outcome::Match));
            app.locked = !locked;
            assert!(poll(&mut app, &mut Tx::default()));
            assert_eq!(app.reports.comparison_result, None);
        }
        start(&mut app, || Outcome::Match);
        app.session += 1;
        wait(&mut app);
        assert!(app.reports.comparison.is_none() && app.reports.comparison_result.is_none());
    }

    #[test]
    fn a_tax_form_shows_its_fields_and_only_for_its_own_year() {
        let mut form = answer("report");
        form["claim"]["year"] = 2025.into();
        form["checked"] = serde_json::json!({"file":true,"decimal_places":2,"forms":[
            {"year":2025,"fields":[["172","420.00"],["174","5,639.57"],["176","0.00"],["801","0.00"]]}]});
        let shown = facts(&proven(&form).unwrap(), false);
        assert_eq!(shown.len(), 2);
        assert_eq!(
            shown[1].lines,
            [
                "Matches the file",
                "E 1kv   2025",
                "KZ 172   420.00 EUR",
                "KZ 174   5,639.57 EUR",
                "KZ 176   0.00 EUR"
            ]
        );
        let masked = facts(&proven(&form).unwrap(), true);
        assert!(
            masked
                .iter()
                .flat_map(|f| &f.lines)
                .all(|line| !line.contains("5,639"))
        );
        form["checked"]["compared"] = false.into();
        assert!(!facts(&proven(&form).unwrap(), false)[2].holds);
        form["claim"]["year"] = 2024.into();
        assert_eq!(outcome(&form), Outcome::InvalidProof);
        // The reader compares it with a report in their own language.
        form["claim"]["year"] = 2025.into();
        form["checked"]["compared"] = serde_json::Value::Null;
        for (lang, amount) in [
            (crate::i18n::Lang::De, "5.639,57"),
            (crate::i18n::Lang::DeCh, "5\u{2019}639.57"),
        ] {
            crate::i18n::set_lang(lang);
            let shown = facts(&proven(&form).unwrap(), false);
            crate::i18n::set_lang(crate::i18n::Lang::En);
            assert_eq!(shown[1].lines[3], format!("KZ 174   {amount} EUR"));
        }
        // Germany's form stands in the full report, beside its three totals.
        let mut german = answer("report");
        german["checked"]["forms"] = serde_json::json!([
            {"year":2024,"fields":[["gain_loss","1,990.00"],["services","0.00"]]},
            {"year":2025,"fields":[["gain_loss","\u{2212}5.00"],["services","12.00"]]}]);
        let lines = &facts(&proven(&german).unwrap(), false)[2].lines;
        assert_eq!(lines[0], "2024   1,990.00 EUR");
        // Nobody compared these with the file, so the heading does not say so.
        let title = |german: &serde_json::Value| {
            let shown = facts(&proven(german).unwrap(), false);
            shown[2].title.clone()
        };
        assert_eq!(title(&german), "Anlage SO verified");
        german["checked"]["compared"] = false.into();
        german["checked"].as_object_mut().unwrap().remove("source");
        assert_eq!(title(&german), "Anlage SO calculated");
        assert!(lines[1].starts_with("2025   \u{2212}5.00 EUR") && lines[1].contains("12.00"));
    }

    #[test]
    fn a_stated_link_and_a_test_network_are_never_shown_as_proven() {
        let mut funds = answer("funds");
        let found = proven(&funds).unwrap();
        let Claim::Funds { deposit, .. } = &found.claim else {
            panic!("a payment path")
        };
        assert!(deposit.ends_with("ab"), "ids read as in an explorer");
        let warnings = |answer: &serde_json::Value| {
            let shown = facts(&proven(answer).unwrap(), false);
            shown.iter().filter(|fact| !fact.holds).count()
        };
        assert_eq!(warnings(&funds), 1);
        funds["claim"]["chain"]["network"] = "regtest".into();
        assert_eq!(warnings(&funds), 2);
        funds["result"]["stated"] = 0.into();
        assert_eq!(warnings(&funds), 1);
        // The day all coins were there, and the message as the checker builds it.
        funds["claim"]["signed"] = serde_json::json!({"on": "2026-12-25", "before": "2021-03-01"});
        let shown = facts(&proven(&funds).unwrap(), true);
        let held = &shown[2];
        assert!(held.holds && held.lines[0].contains("Mar 1, 2021"));
        assert!(held.lines[1].ends_with("Kassiber Proof 2026-12-25, deposit 000000000000"));
        funds["claim"]["signed"] = serde_json::json!({"on": "approved by the tax office"});
        assert!(proven(&funds).is_none());
        funds["claim"]["kind"] = "later".into();
        assert!(proven(&funds).is_none());
    }

    fn select(image: &Path) -> Companion {
        let Outcome::PickExport(selected) = compare(image) else {
            panic!("expected an original export picker");
        };
        selected
    }

    #[test]
    fn unsigned_companions_check_files_and_folders_without_claiming_a_proof() {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("export.verify-qr.png");
        let folder = dir.path().join("renamed");
        std::fs::create_dir(&folder).unwrap();
        let file = folder.join("sheet.csv");
        for is_folder in [false, true] {
            std::fs::write(&file, b"example").unwrap();
            let mut check =
                ExportCheck::create(is_folder, &[7; 16], "de|full-report|1.0|abcdef0").unwrap();
            check.update(b"example");
            check
                .end_file(if is_folder { "sheet.csv" } else { "" })
                .unwrap();
            let png = crate::check_image::render(&check.finish().unwrap(), None).unwrap();
            std::fs::write(&image, png).unwrap();
            let selected = select(&image);
            assert_eq!(selected.folder, is_folder);
            let original = if is_folder { &folder } else { &file };
            assert_eq!(selected.compare(original), Outcome::Match);
            std::fs::write(&file, b"changed").unwrap();
            assert_eq!(select(&image).compare(original), Outcome::Different);
            if is_folder {
                std::fs::write(&file, b"example").unwrap();
                std::fs::rename(&file, folder.join("other.csv")).unwrap();
                assert_eq!(select(&image).compare(original), Outcome::Different);
            }
        }
    }

    #[test]
    fn a_proof_must_name_the_code_its_image_shows() {
        use kassiber_verify::proof::{Proof, Statement};
        let code = |nonce: u8| {
            let mut check = ExportCheck::create(false, &[nonce; 16], "|||").unwrap();
            check.update(b"file");
            check.end_file("").unwrap();
            check.finish().unwrap()
        };
        let proof = Proof {
            statement: Statement::Report {
                code: code(7),
                year: None,
            },
            program: vec![1],
            programs: kassiber_verify::proof::PROGRAMS.into(),
            signature: vec![],
            output: vec![0],
            proof: vec![1],
        };
        let bytes = proof.to_bytes().unwrap();
        let image = |code: &str, proof: &[u8]| {
            crate::check_image::render(code, Some(proof.to_vec())).unwrap()
        };
        let mut png = image(&code(7), &bytes);
        assert!(matches!(companion(&png), Outcome::PickExport(_)));
        assert_eq!(companion(&image(&code(8), &bytes)), Outcome::InvalidProof);
        let mut newer = bytes.clone();
        newer[15] = b'3';
        assert_eq!(companion(&image(&code(7), &newer)), Outcome::NewerProof);
        png[50] ^= 1;
        assert_eq!(companion(&png), Outcome::InvalidProof);
    }

    #[test]
    fn compares_a_selected_pdf_without_opening_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.pdf");
        assert_eq!(compare(&path), Outcome::Unreadable);
        let mut bytes = vec![b' '; kassiber_verify::pdf::SLOT + 60];
        bytes[..5].copy_from_slice(b"%PDF-");
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(compare(&path), Outcome::Missing);
        let check = kassiber_verify::export::ExportCheck::create(false, &[4; 16], "|||").unwrap();
        kassiber_verify::pdf::fill_slot(&mut bytes, 50, check, false).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(compare(&path), Outcome::Match);
        bytes[30] ^= 1;
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(compare(&path), Outcome::Different);
    }
}
