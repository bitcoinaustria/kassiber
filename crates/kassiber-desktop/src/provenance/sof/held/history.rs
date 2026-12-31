//! The local signing worksheet. Keep one edit per key and show just the
//! selected one, including when a wallet has many cosigners.
use super::*;
use serde::Deserialize;

#[derive(Deserialize)]
pub(super) struct History {
    wallets: Vec<Wallet>,
    stated: bool,
    unknown: bool,
    message: String,
    signed_on: String,
    #[serde(skip)]
    selected: usize,
    #[serde(skip)]
    expanded: bool,
}

#[derive(Deserialize)]
struct Wallet {
    label: String,
    required: usize,
    first: bool,
    last: bool,
    keys: Vec<Key>,
}

#[derive(Deserialize)]
struct Key {
    key_id: String,
    address: String,
    path: Option<String>,
    #[serde(skip)]
    signature: TextEdit,
}

impl Key {
    fn entered(&self) -> bool {
        !self.signature.text.trim().is_empty()
    }
}

impl Wallet {
    fn entered(&self) -> usize {
        self.keys.iter().filter(|key| key.entered()).count()
    }

    fn partial(&self) -> bool {
        (1..self.required).contains(&self.entered())
    }

    fn role(&self) -> String {
        label(match (self.first, self.last) {
            (true, true) => "both",
            (true, false) => "origin",
            (false, true) => "deposit",
            _ => "intermediate",
        })
    }

    fn key_name(&self, n: usize) -> String {
        let mut name = format!("{} · {}", self.label, self.role());
        if self.keys.len() > 1 {
            let key = tr("sourceFunds:held.key", &[("n", &(n + 1).to_string())]);
            name = format!("{key} · {name}");
        }
        if self.keys[n].entered() {
            name = format!("{} · {name}", label("entered"));
        }
        name
    }
}

fn current(a: &mut App) -> Option<&mut History> {
    let c = a.provenance.sof.case.as_mut()?;
    c.held.history.as_mut()
}

fn edit(a: &mut App) -> &mut TextEdit {
    let history = current(a).expect("wallet history");
    let key = history
        .wallets
        .iter_mut()
        .flat_map(|w| &mut w.keys)
        .nth(history.selected)
        .expect("selected key");
    &mut key.signature
}

impl History {
    pub(super) fn read(value: &Value) -> Option<Self> {
        let mut history: Self = serde_json::from_value(value.clone()).ok()?;
        let mut known = HashSet::new();
        if history.wallets.is_empty()
            || history.message.is_empty()
            || crate::format::Day::parse(&history.signed_on).is_none()
            || history.wallets.iter().any(|w| {
                !(1..=w.keys.len()).contains(&w.required)
                    || w.keys.iter().any(|k| {
                        k.key_id.is_empty() || k.address.is_empty() || !known.insert(&k.key_id)
                    })
            })
        {
            return None;
        }
        history.wallets.sort_by_key(|w| (!w.first, w.last));
        Some(history)
    }

    fn keys(&self) -> impl Iterator<Item = (&Wallet, usize, &Key)> {
        self.wallets
            .iter()
            .flat_map(|w| w.keys.iter().enumerate().map(move |(n, k)| (w, n, k)))
    }

    pub(super) fn scene(&mut self) {
        self.expanded = true;
        let selected = self
            .keys()
            .position(|(wallet, _, _)| wallet.required > 1)
            .unwrap_or(0);
        self.selected = selected;
    }

    pub(super) fn select_rejected(&mut self, id: &str) -> bool {
        let position = self
            .keys()
            .position(|(_, _, k)| k.key_id == id && k.entered());
        let Some(index) = position else { return false };
        self.selected = index;
        self.expanded = true;
        true
    }

    pub(super) fn disclosure(&self) -> Disclosure {
        Disclosure::History {
            dated: self.keys().any(|(_, _, key)| key.entered()),
            partial: self.wallets.iter().any(Wallet::partial),
        }
    }

    pub(super) fn sign(&self, args: &mut Value) {
        args["wallet_history"] = true.into();
        let signed: Vec<_> = self
            .keys()
            .filter(|(_, _, k)| k.entered())
            .map(|(_, _, k)| {
                let text: String = k.signature.text.split_whitespace().collect();
                format!("{}={text}", k.key_id)
            })
            .collect();
        if !signed.is_empty() {
            args["signed_on"] = json!(self.signed_on);
            args["signatures"] = json!(signed);
        }
    }

    pub(super) fn view(&self, app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
        let note = |s: String| text(s).font(tk.txs(400.)).color(tk.muted_fg).wrap();
        let mut out = col()
            .w_full()
            .min_w(0.)
            .gap(tk.r(0.75))
            .child(note(label("historyAbout")));
        if self.stated || self.unknown {
            out = out.child(note(label("gaps")));
        }
        if app.prefs.hide_sensitive() {
            return out.child(note(label("hidden")));
        }
        let count = self.wallets.iter().map(Wallet::entered).sum::<usize>();
        let title = if count == 0 {
            label("signatures")
        } else {
            tr(
                "sourceFunds:held.included",
                &[("count", &count.to_string())],
            )
        };
        out = out.child(kit::summary(
            tk,
            "sof-history-keys",
            self.expanded,
            &title,
            tk.tsm(500.),
            tk.fg,
            |a| {
                if let Some(history) = current(a) {
                    history.expanded = !history.expanded;
                }
            },
        ));
        if !self.expanded {
            return out;
        }
        let options = self
            .keys()
            .enumerate()
            .map(|(i, (wallet, n, _))| (i.to_string(), wallet.key_name(n), false))
            .collect();
        let name = label("signingKey");
        let select = kit::select(
            app,
            tk,
            layer,
            "history-key",
            &name,
            options,
            &self.selected.to_string(),
            "",
            tk.r(2.25),
            |a, key| {
                if let Some(history) = current(a)
                    && let Ok(index) = key.parse::<usize>()
                    && index < history.keys().count()
                {
                    history.selected = index;
                }
            },
        );
        let (wallet, n, key) = self.keys().nth(self.selected).expect("selected key");
        out = out
            .child(note(label("instructions")))
            .child(line(
                app,
                tk,
                "sof-history-message",
                &label("message"),
                &self.message,
            ))
            .child(kit::field(tk, &name, select));
        if wallet.keys.len() > 1 {
            out = out.child(note(tr(
                "sourceFunds:held.threshold",
                &[
                    ("required", &wallet.required.to_string()),
                    ("total", &wallet.keys.len().to_string()),
                ],
            )));
        }
        let address = match &key.path {
            Some(path) => format!("{} · {path}", label("address")),
            None => label("address"),
        };
        let name = label("signature");
        out.child(line(
            app,
            tk,
            &format!("sof-history-address-{}", self.selected),
            &address,
            &key.address,
        ))
        .child(kit::field(
            tk,
            &name,
            kit::textarea(
                tk,
                &format!("sof-history-signature-{}", self.selected),
                &key.signature,
                &format!("{name} · {}", wallet.key_name(n)),
                edit,
            ),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer() -> Value {
        let wallet = |id: &str, required: u32, total: usize| {
            let keys = (1..=total).map(|n| {
                json!({"key_id":format!("{id}#{n}"),
                "path": "m/48'/1'/0'/2'/0/0", "address":format!("address-{id}-{n}")})
            });
            json!({"label":id, "first":id=="first", "last":id=="last",
                "required":required, "keys":keys.collect::<Vec<_>>()})
        };
        json!({"wallets": [], "history": {
            "message":"Kassiber wallet history 2026-12-29, mainnet deposit a:2",
            "signed_on":"2026-12-29", "stated":false, "unknown":false,
            "wallets": [wallet("last",2,3), wallet("old",1,1), wallet("first",1,1)]
        }})
    }

    fn args(held: &Held) -> Value {
        let mut args = json!({"proof":true});
        held.sign("deposit", &mut args);
        args
    }

    #[test]
    fn only_the_chosen_proof_uses_edits_and_an_empty_key_is_an_omission() {
        let mut held = Held::default().about("deposit");
        held.update(&answer());
        let plain = json!({"proof":true});
        assert_eq!(args(&held), plain);
        held.mode = Mode::History;
        assert!(!held.waits("deposit"));
        assert_eq!(
            held.disclosure("deposit"),
            Some(Disclosure::History {
                dated: false,
                partial: false
            })
        );
        assert_eq!(args(&held), json!({"proof":true,"wallet_history":true}));
        let history = held.history.as_mut().unwrap();
        assert_eq!(history.wallets[0].label, "first");
        assert_eq!(history.wallets[2].label, "last");
        history.wallets[0].keys[0].signature = TextEdit::new(" Ab \n c= ");
        history.wallets[1].keys[0].signature = TextEdit::new("  ");
        history.wallets[2].keys[2].signature = TextEdit::new(" Def=");
        let signed = json!({"proof":true,"wallet_history":true,"signed_on":"2026-12-29",
            "signatures":["first#1=Abc=","last#3=Def="]});
        assert_eq!(args(&held), signed);
        assert_eq!(
            held.disclosure("deposit"),
            Some(Disclosure::History {
                dated: true,
                partial: true
            })
        );
        assert_eq!(held.disclosure("other"), Some(Disclosure::Path));
        held.mode = Mode::Path;
        assert_eq!(args(&held), plain);
        assert_eq!(held.disclosure("deposit"), Some(Disclosure::Path));
        held.mode = Mode::History;
        held.outdated();
        assert_eq!(held.disclosure("deposit"), None);
        assert!(held.waits("deposit"));
        assert_eq!(args(&held), plain);
        held.stale = false;
        held.failed = true;
        assert!(held.waits("deposit"));
        held.update(&answer());
        assert_eq!(args(&held), signed, "a refresh keeps the edits");
        let mut other = answer();
        other["history"]["wallets"][0]["keys"][2]["address"] = "changed".into();
        held.update(&other);
        assert!(held.waits("deposit"), "a changed proof needs a new choice");
        assert_eq!(args(&held), plain);
        held.mode = Mode::History;
        assert_eq!(args(&held), json!({"proof":true,"wallet_history":true}));
    }

    #[test]
    fn turning_off_a_proof_or_finishing_an_export_discards_wallet_details() {
        for withdraw in [true, false] {
            let mut app = crate::app::tests::quiet_app();
            let mut case = Case::new(&Draft::default(), "deposit");
            case.held = Held::default().about("deposit");
            case.held.update(&answer());
            case.held.mode = Mode::History;
            let history = case.held.history.as_mut().unwrap();
            history.wallets[0].keys[0].signature = TextEdit::new("first");
            assert!(args(&case.held)["signatures"].is_array());
            case.proof = withdraw;
            app.provenance.sof.case = Some(case);
            if withdraw {
                toggle_proof(&mut app);
                assert!(app.sent.is_empty());
            } else {
                app.provenance.sof.case.as_mut().unwrap().exporting =
                    Some((false, "current".into(), None));
                assert!(end_export(&mut app, "earlier").is_none());
                assert!(end_export(&mut app, "current").is_some());
            }
            let case = app.provenance.sof.case.as_mut().unwrap();
            assert!(!case.proof && case.held.history.is_none());
            case.held.deposit = "deposit".into();
            case.held.update(&answer());
            assert_eq!(args(&case.held), json!({"proof":true}));
            case.held.mode = Mode::History;
            assert_eq!(
                args(&case.held),
                json!({"proof":true,"wallet_history":true})
            );
        }
    }

    #[test]
    fn partial_disclosure_depends_on_each_wallet_threshold() {
        let mut history = History::read(&answer()["history"]).unwrap();
        let wallet = &mut history.wallets[2];
        assert!(!wallet.partial());
        wallet.keys[0].signature = TextEdit::new("one");
        wallet.keys[1].signature = TextEdit::new("  ");
        assert!(wallet.partial());
        wallet.keys[2].signature = TextEdit::new("two");
        assert!(!wallet.partial());
        history.wallets[0].keys[0].signature = TextEdit::new("one");
        assert!(!history.wallets.iter().any(Wallet::partial));
    }

    #[test]
    fn a_rejected_signature_reopens_only_its_own_key_and_keeps_the_others() {
        let mut held = Held::default().about("deposit");
        held.update(&answer());
        held.mode = Mode::History;
        let history = held.history.as_mut().unwrap();
        history.wallets[0].keys[0].signature = TextEdit::new("first");
        history.wallets[2].keys[2].signature = TextEdit::new("wrong");
        let before = args(&held);
        let rejected = |id| json!({"code":"proof_signature_invalid","details":{"key_id":id}});
        let error = rejected("last#3");
        assert!(!held.correct_signature("other", &error));
        assert!(!held.correct_signature("deposit", &rejected("last#2")));
        assert!(!held.correct_signature("deposit", &rejected("foreign")));
        assert!(!held.history.as_ref().unwrap().expanded);
        assert!(held.correct_signature("deposit", &error));
        let history = held.history.as_ref().unwrap();
        assert!(history.expanded);
        assert_eq!(
            history.keys().nth(history.selected).unwrap().2.key_id,
            "last#3"
        );
        assert_eq!(args(&held), before);
        held.outdated();
        assert!(!held.correct_signature("deposit", &error));
    }

    #[test]
    fn a_failed_export_reopens_the_same_worksheet_without_resubmitting() {
        let mut app = crate::app::tests::quiet_app();
        app.route = crate::app::Route(ROUTE.into());
        let mut case = Case::new(&Draft::default(), "deposit");
        case.held = Held::default().about("deposit");
        case.held.update(&answer());
        case.held.mode = Mode::History;
        let history = case.held.history.as_mut().unwrap();
        history.wallets[0].keys[0].signature = TextEdit::new("first");
        history.wallets[2].keys[2].signature = TextEdit::new("wrong");
        let submitted = args(&case.held);
        let sof = &mut app.provenance.sof;
        sof.preview.current = preview_args(&case).to_string();
        sof.preview.cache.insert(
            sof.preview.current.clone(),
            json!({"target":{"transaction_id":"deposit"},"review_fingerprint":"fresh"}),
        );
        sof.case = Some(case);
        let recipe = recipe_key(&app);
        let sof = &mut app.provenance.sof;
        sof.case.as_mut().unwrap().exporting = Some((false, recipe.clone(), None));
        sof.exports
            .push_back((false, recipe, json!({"id":"saved"})));
        let failure = Reply {
            kind: "ui.source_funds.export_pdf".into(),
            data: Value::Null,
            error: Some("invalid signature".into()),
            error_detail: json!({"code":"proof_signature_invalid","details":{"key_id":"last#3"}}),
            elapsed: Default::default(),
        };
        on_exported(&mut app, &failure);
        let sof = &app.provenance.sof;
        let case = sof.case.as_ref().unwrap();
        assert!(case.proof && case.exporting.is_none());
        assert!(sof.saves.is_empty() && sof.exports.is_empty());
        assert_eq!(args(&case.held), submitted);
        let history = case.held.history.as_ref().unwrap();
        assert!(history.expanded);
        assert_eq!(
            history.keys().nth(history.selected).unwrap().2.key_id,
            "last#3"
        );
    }

    #[test]
    fn a_malformed_signing_request_cannot_be_chosen() {
        let mut history = answer()["history"].clone();
        history["wallets"][0]["keys"][0]["key_id"] = "first#1".into();
        assert!(History::read(&history).is_none());
        let mut history = answer()["history"].clone();
        history["wallets"][1]["required"] = 2.into();
        assert!(History::read(&history).is_none());
    }
}
