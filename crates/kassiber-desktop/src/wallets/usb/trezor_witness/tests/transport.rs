//! Exercise the real trezor-client message codec in both directions. The
//! simulated device only replays signatures from the public two-input fixture.
use super::*;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use trezor_client::{
    Model, TrezorMessage,
    client::trezor_with_transport,
    protos::tx_request::{TxRequestDetailsType, TxRequestSerializedType},
    transport::{ProtoMessage, Transport, error::Error},
};

#[derive(Default)]
struct Replay {
    sent: Arc<Mutex<Vec<ProtoMessage>>>,
    replies: VecDeque<ProtoMessage>,
}

impl Replay {
    fn reply<M: TrezorMessage>(&mut self, message: M) {
        self.replies.push_back(ProtoMessage::new(
            M::MESSAGE_TYPE,
            message.write_to_bytes().unwrap(),
        ));
    }
}

impl Transport for Replay {
    fn session_begin(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn session_end(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn write_message(&mut self, message: ProtoMessage) -> Result<(), Error> {
        self.sent.lock().unwrap().push(message);
        Ok(())
    }
    fn read_message(&mut self) -> Result<ProtoMessage, Error> {
        Ok(self.replies.pop_front().expect("unexpected device request"))
    }
}

fn unpack<M: TrezorMessage>(message: ProtoMessage) -> M {
    assert_eq!(message.message_type(), M::MESSAGE_TYPE);
    message.into_message().unwrap()
}

fn ask(kind: RequestType, index: u32, prev: Option<&bitcoin::Transaction>) -> protos::TxRequest {
    let mut msg = protos::TxRequest::new();
    msg.set_request_type(kind);
    let mut details = TxRequestDetailsType::new();
    details.set_request_index(index);
    if let Some(tx) = prev {
        details.set_tx_hash(utils::to_rev_bytes(tx.compute_txid().as_raw_hash()).to_vec());
    }
    msg.details = Some(details).into();
    msg
}

fn public_key(xpub: bitcoin::bip32::Xpub) -> protos::PublicKey {
    let mut msg = protos::PublicKey::new();
    msg.set_xpub(xpub.to_string());
    let mut node = protos::HDNodeType::new();
    node.set_depth(u32::from(xpub.depth));
    node.set_child_num(xpub.child_number.into());
    node.set_fingerprint(u32::from_be_bytes(xpub.parent_fingerprint.to_bytes()));
    node.set_chain_code(xpub.chain_code.to_bytes().to_vec());
    node.set_public_key(xpub.public_key.serialize().to_vec());
    msg.node = Some(node).into();
    msg
}

#[test]
fn two_inputs_funding_transaction_explicit_outputs_and_button_ack() {
    let signed = example();
    for (finger, xpub) in KEYS {
        let fp = finger.parse().unwrap();
        let mut p = signed.clone();
        let mut replay = Replay::default();
        replay.reply(public_key(xpub.parse().unwrap()));
        // Out-of-order current inputs, then a request for the funding
        // transaction with its own indices. The two inputs share that tx.
        replay.reply(ask(RequestType::TXINPUT, 1, None));
        replay.reply(ask(RequestType::TXINPUT, 0, None));
        let prev = p.inputs[0].non_witness_utxo.as_ref().unwrap();
        replay.reply(ask(RequestType::TXMETA, 0, Some(prev)));
        replay.reply(ask(RequestType::TXINPUT, 0, Some(prev)));
        replay.reply(ask(RequestType::TXOUTPUT, 1, Some(prev)));
        replay.reply(ask(RequestType::TXOUTPUT, 0, None));
        replay.reply(ask(RequestType::TXOUTPUT, 1, None));
        replay.reply(protos::ButtonRequest::new());
        for (index, input) in p.inputs.iter_mut().enumerate() {
            let pk = *input
                .bip32_derivation
                .iter()
                .find(|(_, (f, _))| *f == fp)
                .unwrap()
                .0;
            let sig = input
                .partial_sigs
                .remove(&bitcoin::PublicKey::new(pk))
                .unwrap();
            let mut chunk = TxRequestSerializedType::new();
            chunk.set_signature_index(index as u32);
            chunk.set_signature(sig.signature.serialize_der().to_vec());
            let mut message = ask(
                if index == 0 {
                    RequestType::TXINPUT
                } else {
                    RequestType::TXFINISHED
                },
                1,
                None,
            );
            message.serialized = Some(chunk).into();
            replay.reply(message);
        }
        let log = replay.sent.clone();
        let mut dev = trezor_with_transport(Model::Trezor, Box::new(replay));
        let Some(Output::Signed(bytes)) =
            sign(&mut dev, Network::Signet, p, fp, 2, &AtomicBool::new(true))
        else {
            panic!("valid multisig exchange refused");
        };
        assert_eq!(Psbt::deserialize(&bytes).unwrap(), signed);
        let mut sent = std::mem::take(&mut *log.lock().unwrap()).into_iter();
        let get: protos::GetPublicKey = unpack(sent.next().unwrap());
        assert_eq!(get.address_n, account(&signed, fp).unwrap().to_u32_vec());
        assert_eq!(get.coin_name(), "Signet");
        let start: protos::SignTx = unpack(sent.next().unwrap());
        assert_eq!((start.inputs_count(), start.outputs_count()), (2, 2));
        assert_eq!(start.coin_name(), "Signet");
        assert_eq!(
            start.lock_time(),
            signed.unsigned_tx.lock_time.to_consensus_u32()
        );
        for index in [1, 0] {
            let ack: protos::TxAck = unpack(sent.next().unwrap());
            let input = &ack.tx.inputs[0];
            assert_eq!(
                input.prev_index(),
                signed.unsigned_tx.input[index].previous_output.vout
            );
            assert_eq!(input.multisig.m(), 2);
            assert_eq!(input.multisig.pubkeys.len(), 2);
            assert_eq!(input.script_type(), protos::InputScriptType::SPENDWITNESS);
            assert_eq!(
                input.address_n,
                signed.inputs[index]
                    .bip32_derivation
                    .values()
                    .find(|(f, _)| *f == fp)
                    .unwrap()
                    .1
                    .to_u32_vec()
            );
        }
        let meta: protos::TxAck = unpack(sent.next().unwrap());
        assert_eq!((meta.tx.inputs_cnt(), meta.tx.outputs_cnt()), (1, 2));
        let funding: protos::TxAck = unpack(sent.next().unwrap());
        assert!(funding.tx.inputs[0].multisig.is_none());
        let funding: protos::TxAck = unpack(sent.next().unwrap());
        assert_eq!(
            funding.tx.bin_outputs[0].amount(),
            signed.inputs[0].non_witness_utxo.as_ref().unwrap().output[1]
                .value
                .to_sat()
        );
        for expected in &signed.unsigned_tx.output {
            let ack: protos::TxAck = unpack(sent.next().unwrap());
            let out = &ack.tx.outputs[0];
            assert_eq!(out.amount(), expected.value.to_sat());
            assert!(out.address_n.is_empty());
            assert_eq!(
                out.address(),
                bitcoin::Address::from_script(&expected.script_pubkey, Network::Signet)
                    .unwrap()
                    .to_string()
            );
        }
        let _: protos::ButtonAck = unpack(sent.next().unwrap());
        let final_input: protos::TxAck = unpack(sent.next().unwrap());
        assert_eq!(final_input.tx.inputs[0].multisig.m(), 2);
        assert!(sent.next().is_none());
    }
}
