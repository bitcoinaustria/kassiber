use crate::cases::{Book, Row};
use crate::Result;
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path, process::Command};
use tempfile::TempDir;

pub struct Fixture<'a> {
    cli: &'a Path,
    home: TempDir,
}

fn units(msat: i64) -> String {
    format!("{}.{:011}", msat / 100_000_000_000, msat % 100_000_000_000)
}

fn csv(row: &Row) -> String {
    let Row {
        date,
        asset,
        signed,
        fee,
        note,
        ..
    } = row;
    if *signed > 0 {
        format!("Deposit,{date},{},{asset},,,,,{note}\n", units(*signed))
    } else {
        let cost = if *fee == 0 {
            ",".into()
        } else {
            format!("{},{asset}", units(*fee))
        };
        format!(
            "Withdrawal,{date},,,{},{asset},{cost},{note}\n",
            units(-signed)
        )
    }
}

impl<'a> Fixture<'a> {
    fn invoke(&self, args: &[&str]) -> Result<Vec<u8>> {
        let mut cmd = Command::new(self.cli);
        let root = self.home.path();
        cmd.env_clear().current_dir(root);
        for key in ["SystemRoot", "SystemDrive", "WINDIR"] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        for key in [
            "HOME",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "XDG_DATA_HOME",
            "XDG_CONFIG_HOME",
            "XDG_STATE_HOME",
            "XDG_CACHE_HOME",
            "TMP",
            "TEMP",
            "TMPDIR",
        ] {
            cmd.env(key, root);
        }
        let output = cmd
            .env("KASSIBER_NO_EGRESS", "1")
            .env("KASSIBER_DISABLE_UPDATE_CHECK", "1")
            .arg("--data-root")
            .arg(root.join("data"))
            .arg("--machine")
            .args(args)
            .output()?;
        // Never echo a provider response, stderr or a book dump on failure.
        if !output.status.success() {
            return Err(format!("{} failed ({})", args[0], output.status).into());
        }
        Ok(output.stdout)
    }

    pub fn version(&self) -> Result<String> {
        Ok(String::from_utf8(self.invoke(&["--version"])?)?
            .trim()
            .to_owned())
    }

    fn command(&self, args: &[&str]) -> Result<Value> {
        let mut result: Value = serde_json::from_slice(&self.invoke(args)?)?;
        if result["kind"] == "error" || result["data"].is_null() {
            return Err(format!("{} returned no data", args[0]).into());
        }
        Ok(result["data"].take())
    }

    pub fn create(cli: &'a Path, book: &Book) -> Result<Self> {
        let fixture = Self {
            cli,
            home: tempfile::tempdir()?,
        };
        fixture.command(&["init"])?;
        fixture.command(&["workspaces", "create", "Demo"])?;
        fixture.command(&["profiles", "create", "Main"])?;
        for label in &book.labels {
            fixture.command(&["wallets", "create", "--label", label, "--kind", "custom"])?;
            let mut rows = book.rows.iter().filter(|r| r.wallet == *label).peekable();
            if rows.peek().is_none() {
                continue;
            }
            let mut ledger = String::from("Type,Date,Received Amount,Received Asset,Sent Amount,Sent Asset,Fee Amount,Fee Asset,Note\n");
            for row in rows {
                ledger.push_str(&csv(row));
            }
            fs::write(fixture.home.path().join("ledger.csv"), ledger)?;
            fixture.command(&[
                "wallets",
                "import-ledger",
                "--wallet",
                label,
                "--file",
                "ledger.csv",
                "--amount-includes-fee",
                "false",
            ])?;
        }
        fixture.command(&["journals", "process"])?;
        fixture.verify(book)?;
        Ok(fixture)
    }

    fn verify(&self, book: &Book) -> Result<()> {
        let wallets = self.command(&["wallets", "list"])?;
        let labels = wallets.as_array().ok_or("missing wallets")?;
        assert_eq!(labels.len(), book.labels.len());
        for label in &book.labels {
            assert!(labels.iter().any(|w| w["label"] == *label));
        }
        let transactions = self.command(&["transactions", "list"])?;
        let rows = transactions.as_array().ok_or("missing observations")?;
        assert_eq!(rows.len(), book.rows.len());
        for r in &book.rows {
            let at = format!("{}T00:00:00Z", r.date);
            let dir = if r.signed > 0 { "inbound" } else { "outbound" };
            assert_eq!(
                rows.iter()
                    .filter(|t| t["wallet"] == r.wallet
                        && t["occurred_at"] == at
                        && t["description"] == r.note
                        && t["asset"] == r.asset
                        && t["direction"] == dir
                        && t["amount_msat"] == r.signed.abs()
                        && t["fee_msat"] == r.fee
                        && t["pricing_quality"] == "missing"
                        && t["excluded"] == false)
                    .count(),
                1,
                "fixture mismatch for {} on {}",
                r.wallet,
                r.date
            );
        }
        let q = self.command(&["journals", "quarantine", "groups", "--counts-only"])?;
        assert_eq!(q["counts_current"], true);
        assert_eq!(q["count"], rows.len());
        assert_eq!(
            q["by_reason"],
            json!([{"reason":"missing_spot_price","count":rows.len()}])
        );

        // Independently check the model's target against Kassiber's exact
        // monthly wallet deltas, including fees on the outbound side.
        let summary = self.command(&[
            "transactions",
            "list",
            "--asset",
            "BTC",
            "--view",
            "summary",
            "--group-by",
            "month",
        ])?;
        let mut monthly = BTreeMap::new();
        for group in summary["groups"]
            .as_array()
            .ok_or("missing monthly groups")?
        {
            let month = group["month"].as_str().ok_or("missing UTC month")?;
            let delta = group["walletDelta"]
                .as_str()
                .ok_or("missing wallet delta")?;
            let (whole, fraction) = delta.split_once('.').unwrap_or((delta, ""));
            if fraction.len() > 11 {
                return Err("unexpected sub-msat delta".into());
            }
            *monthly.entry(month).or_insert(0_i64) +=
                format!("{whole}{fraction:0<11}").parse::<i64>()?;
        }
        let key = book
            .cases()
            .into_iter()
            .find(|c| c.id.ends_with("-monthly"))
            .unwrap()
            .key;
        assert_eq!(json!(monthly.into_values().collect::<Vec<_>>()), key);
        Ok(())
    }

    pub fn trial(&self, port: u16, model: &str) -> Result<Self> {
        let copy = Self {
            cli: self.cli,
            home: tempfile::tempdir()?,
        };
        let source = self.home.path().join("data");
        let target = copy.home.path().join("data");
        fs::create_dir(&target)?;
        let file = "kassiber.sqlite3";
        if source.join("kassiber.sqlite3-wal").exists() {
            return Err("uncheckpointed fixture".into());
        }
        fs::copy(source.join(file), target.join(file))?;
        copy.command(&[
            "ai",
            "providers",
            "create",
            "bench",
            "--kind",
            "local",
            "--base-url",
            &format!("http://127.0.0.1:{port}/v1"),
            "--api-format",
            "chat-completions",
            "--default-model",
            model,
            "--agent-access",
            "full",
        ])?;
        Ok(copy)
    }

    pub fn chat(&self, prompt: &str) -> Result<Value> {
        self.command(&[
            "chat",
            "--incognito",
            "--provider",
            "bench",
            "--permission-mode",
            "approval",
            "--tool-profile",
            "scoped",
            "--timeout",
            "120",
            "--tool-loop-max-iterations",
            "12",
            "--max-tokens",
            "2048",
            "--prompt",
            prompt,
        ])
    }
}
