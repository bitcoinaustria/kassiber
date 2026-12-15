//! Annotate the daemon's bytes in Bitcoin wire order. Offsets are zero-based
//! byte positions in the full transaction, never character offsets in a page.
use super::*;
use bitcoin::{Address, Network, Transaction, VarInt};
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Header,
    Input(usize),
    Output(usize),
    Witness(usize),
}

pub(super) struct Field {
    pub bytes: Range<usize>,
    group: Group,
    name: &'static str,
    value: String,
}

impl Field {
    pub fn color(&self, tk: &Tk) -> rune::Color {
        match self.name {
            "connections:txHex.marker"
            | "connections:txHex.scriptSigLength"
            | "connections:txHex.scriptLength"
            | "connections:txHex.witnessLength" => return tk.muted_fg,
            "connections:txHex.flag"
            | "connections:txHex.vout"
            | "connections:txHex.sighash"
            | "connections:txHex.witnessCount" => return tk.fg,
            _ => {}
        }
        match self.group {
            Group::Header => tk.kb_accent_text,
            Group::Input(_) => tk.sky.text,
            Group::Output(_) => tk.good.text,
            Group::Witness(_) => tk.warn.text,
        }
    }

    pub fn related(&self, other: &Self) -> bool {
        use Group::*;
        match (self.group, other.group) {
            (Input(i) | Witness(i), Input(j) | Witness(j)) | (Output(i), Output(j)) => i == j,
            _ => self.bytes == other.bytes,
        }
    }

    pub fn description(&self) -> String {
        let prefix = match self.group {
            Group::Header => String::new(),
            Group::Input(i) | Group::Witness(i) => {
                format!("{} #{i} · ", t("connections:txHex.input"))
            }
            Group::Output(i) => format!("{} #{i} · ", t("connections:txHex.output")),
        };
        let mut label = format!("{prefix}{}", t(self.name));
        if !self.value.is_empty() {
            label.push_str(if self.value.len() >= 40 { "\n" } else { " · " });
            label.push_str(&self.value);
        }
        let start = self.bytes.start;
        if self.bytes.len() == 1 {
            format!("{label}\nByte {start}")
        } else {
            format!(
                "{label}\nBytes {start}–{} · {} B",
                self.bytes.end - 1,
                self.bytes.len()
            )
        }
    }
}

// Recognize standard encodings only. An observed transaction can also
// contain arbitrary witness items, including Taproot script paths.
fn witness_kind(data: &[u8], count: usize, index: usize) -> (&'static str, Option<String>) {
    if count == 1
        && let Ok(sig) = bitcoin::taproot::Signature::from_slice(data)
    {
        (
            "connections:txHex.schnorr",
            (data.len() == 65).then(|| sig.sighash_type.to_string()),
        )
    } else if count == 2 && index == 1 && bitcoin::PublicKey::from_slice(data).is_ok() {
        ("connections:txHex.publicKey", None)
    } else if count > 2 && index + 1 == count && bitcoin::Script::from_bytes(data).is_multisig() {
        ("connections:txHex.witnessScript", None)
    } else if let Ok(sig) = bitcoin::ecdsa::Signature::from_slice(data) {
        (
            "connections:txHex.ecdsa",
            Some(sig.sighash_type.to_string()),
        )
    } else {
        ("connections:txHex.witnessData", None)
    }
}

pub(super) fn annotate(
    tx: &Transaction,
    network: Option<Network>,
    len: usize,
) -> Option<Vec<Field>> {
    use Group::*;
    let mut fields = Vec::new();
    let mut offset = 0;
    let mut add = |group, size, name, value| {
        if size > 0 {
            fields.push(Field {
                bytes: offset..offset + size,
                group,
                name,
                value,
            });
            offset += size;
        }
    };
    let compact = |n: usize| VarInt(n as u64).size();
    add(
        Header,
        4,
        "connections:txHex.version",
        tx.version.0.to_string(),
    );
    let segwit = tx.input.iter().any(|input| !input.witness.is_empty());
    if segwit {
        add(Header, 1, "connections:txHex.marker", "00".into());
        add(Header, 1, "connections:txHex.flag", "01".into());
    }
    add(
        Header,
        compact(tx.input.len()),
        "connections:txHex.inputs",
        tx.input.len().to_string(),
    );
    for (i, input) in tx.input.iter().enumerate() {
        let prev = input.previous_output;
        add(
            Input(i),
            32,
            "connections:txHex.previous",
            prev.txid.to_string(),
        );
        add(Input(i), 4, "connections:txHex.vout", prev.vout.to_string());
        let n = input.script_sig.len();
        add(
            Input(i),
            compact(n),
            "connections:txHex.scriptSigLength",
            format!("{n} B"),
        );
        add(Input(i), n, "connections:txHex.scriptSig", String::new());
        let signal = if input.sequence.is_rbf() {
            "connections:draft.withRbf"
        } else {
            "connections:draft.withoutRbf"
        };
        add(
            Input(i),
            4,
            "connections:txHex.sequence",
            format!("{} · {}", input.sequence.to_consensus_u32(), t(signal)),
        );
    }
    add(
        Header,
        compact(tx.output.len()),
        "connections:txHex.outputs",
        tx.output.len().to_string(),
    );
    for (i, output) in tx.output.iter().enumerate() {
        add(
            Output(i),
            8,
            "connections:txHex.amount",
            sats(output.value.to_sat()),
        );
        let script = &output.script_pubkey;
        let n = script.len();
        add(
            Output(i),
            compact(n),
            "connections:txHex.scriptLength",
            format!("{n} B"),
        );
        let target = network
            .and_then(|network| Address::from_script(script, network).ok())
            .map(|address| match address.address_type() {
                Some(kind) => format!("{} · {address}", kind.to_string().to_uppercase()),
                None => address.to_string(),
            })
            .unwrap_or_default();
        add(Output(i), n, "connections:txHex.script", target);
    }
    // In a mixed transaction every input has a count, even an empty stack.
    if segwit {
        // A block-sized observation can contain millions of tiny items.
        // Keep oversized stacks as one range instead of allocating a label
        // and a value per byte. The full bytes remain available for export.
        let mut item_budget = 100_000usize;
        for (i, input) in tx.input.iter().enumerate() {
            let count = input.witness.len();
            add(
                Witness(i),
                compact(count),
                "connections:txHex.witnessCount",
                count.to_string(),
            );
            if count > item_budget {
                add(
                    Witness(i),
                    input.witness.size() - compact(count),
                    "connections:txHex.witnessData",
                    String::new(),
                );
                continue;
            }
            item_budget -= count;
            for (j, item) in input.witness.iter().enumerate() {
                let n = item.len();
                add(
                    Witness(i),
                    compact(n),
                    "connections:txHex.witnessLength",
                    format!("#{j} · {n} B"),
                );
                let (kind, sighash) = witness_kind(item, count, j);
                add(
                    Witness(i),
                    n - usize::from(sighash.is_some()),
                    kind,
                    format!("#{j}"),
                );
                if let Some(flag) = sighash {
                    add(Witness(i), 1, "connections:txHex.sighash", flag);
                }
            }
        }
    }
    let lock = tx.lock_time;
    let name = if lock == bitcoin::absolute::LockTime::ZERO {
        "connections:txHex.unlocked"
    } else if lock.is_block_height() {
        "connections:txHex.height"
    } else {
        "connections:txHex.time"
    };
    add(Header, 4, name, lock.to_consensus_u32().to_string());
    (offset == len).then_some(fields)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitcoin::{Amount, ScriptBuf, Sequence, TxIn, TxOut, Witness, consensus::serialize};

    #[test]
    fn mixed_inputs_keep_the_empty_count_and_bound_large_witness_stacks() {
        let tx = Transaction {
            version: bitcoin::transaction::Version::TWO,
            lock_time: bitcoin::absolute::LockTime::ZERO,
            input: vec![
                TxIn {
                    script_sig: ScriptBuf::from_bytes(vec![1, 42]),
                    ..Default::default()
                },
                TxIn {
                    witness: Witness::from_slice(&[[0u8; 0]; 100_001]),
                    ..Default::default()
                },
            ],
            output: vec![TxOut {
                value: Amount::from_sat(1),
                script_pubkey: ScriptBuf::new(),
            }],
        };
        let raw = serialize(&tx);
        let fields = annotate(&tx, None, raw.len()).unwrap();
        let tail = &fields[fields.len() - 4..];
        assert_eq!(tail[0].name, "connections:txHex.witnessCount");
        assert_eq!(&raw[tail[0].bytes.clone()], &[0]);
        assert_eq!(tail[1].value, "100001");
        assert_eq!(tail[2].name, "connections:txHex.witnessData");
        assert_eq!(tail[2].bytes.len(), 100_001);
        assert_eq!(tail[3].bytes, raw.len() - 4..raw.len());
        assert!(fields.len() < 30);
    }

    #[test]
    fn wire_ranges_cover_compact_sizes_scripts_and_witnesses_without_gaps() {
        let txid = "0123456789abcdef".repeat(4);
        let mut signature = vec![0x30, 6, 2, 1, 1, 2, 1, 1, 1];
        let mut multisig = Witness::new();
        multisig.push([]);
        multisig.push(&signature);
        signature[7] = 2;
        multisig.push(&signature);
        multisig.push([0x51; 253]);
        let address = Address::from_script(
            &ScriptBuf::from_bytes([vec![0, 20], vec![7; 20]].concat()),
            Network::Signet,
        )
        .unwrap();
        let tx = Transaction {
            version: bitcoin::transaction::Version::TWO,
            lock_time: bitcoin::absolute::LockTime::from_height(876543).unwrap(),
            input: vec![
                TxIn {
                    previous_output: format!("{txid}:42").parse().unwrap(),
                    sequence: Sequence::ENABLE_RBF_NO_LOCKTIME,
                    witness: multisig,
                    ..Default::default()
                },
                TxIn {
                    witness: Witness::from_slice(&[[1u8; 64]]),
                    ..Default::default()
                },
            ],
            output: vec![
                TxOut {
                    value: Amount::from_sat(123456),
                    script_pubkey: address.script_pubkey()
                };
                253
            ],
        };
        let raw = serialize(&tx);
        assert!(annotate(&tx, None, raw.len() - 1).is_none());
        let fields = annotate(&tx, Some(Network::Signet), raw.len()).unwrap();
        let mut end = 0;
        for f in &fields {
            assert_eq!(f.bytes.start, end);
            assert!(!f.bytes.is_empty());
            end = f.bytes.end;
        }
        assert_eq!(end, raw.len());
        let find = |name| fields.iter().find(|f| f.name == name).unwrap();
        let prev = find("connections:txHex.previous");
        assert_eq!(prev.value, txid);
        assert_eq!(prev.bytes, 7..39);
        assert_eq!(raw[7], 0xef);
        assert_eq!(find("connections:txHex.vout").value, "42");
        assert!(
            find("connections:txHex.sequence")
                .value
                .contains("4294967293")
        );
        assert_eq!(find("connections:txHex.outputs").bytes, 89..92);
        assert_eq!(&raw[89..92], &[0xfd, 0xfd, 0]);
        let amount = find("connections:txHex.amount");
        assert_eq!(&raw[amount.bytes.clone()], &123456u64.to_le_bytes());
        assert_eq!(
            find("connections:txHex.script").value,
            format!("P2WPKH · {address}")
        );
        assert!(amount.related(find("connections:txHex.script")));
        assert!(!amount.related(prev));
        assert!(prev.related(find("connections:txHex.ecdsa")));
        let flag = find("connections:txHex.sighash");
        assert_eq!(flag.value, "SIGHASH_ALL");
        assert_eq!(&raw[flag.bytes.clone()], &[1]);
        assert_eq!(find("connections:txHex.schnorr").bytes.len(), 64);
        assert!(!prev.related(find("connections:txHex.schnorr")));
        let script = find("connections:txHex.witnessData");
        assert_eq!(&raw[script.bytes.clone()], &[0x51; 253]);
        assert_eq!(
            &raw[script.bytes.start - 3..script.bytes.start],
            &[0xfd, 0xfd, 0]
        );
        assert_eq!(find("connections:txHex.height").value, "876543");
    }
}
