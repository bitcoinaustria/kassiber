use super::*;
use minicbor::{data::Tag, Encoder};

const DESCRIPTOR: &str = "wpkh([37b5eed4/84h/0h/0h]xpub6BkU445MSEBXbPjD3g2c2ch6mn8yy1SXXQUM7EwjgYiq6Wt1NDwDZ45npqWcV8uQC5oi2gHuVukoCoZZyT4HKq8EpotPMqGqxdZRuapCQ23/<0;1>/*)";

/// The published account example as an animation, `count` frames of it.
fn animation(count: usize) -> Vec<String> {
    let code = include_str!("vectors.txt")
        .lines()
        .find(|l| l.starts_with("ur:crypto-account/"))
        .unwrap();
    let (_, cbor) = ::ur::decode(code).unwrap();
    let mut encoder = ::ur::Encoder::new(&cbor, 120, "crypto-account").unwrap();
    (0..count).map(|_| encoder.next_part().unwrap()).collect()
}

fn account() -> String {
    let single = include_str!("vectors.txt");
    let mut lines = single.lines();
    lines.find(|l| l.starts_with("ur:crypto-account/")).unwrap();
    lines.next().unwrap().to_owned()
}

fn wrapped(name: &str, write: impl FnOnce(&mut Encoder<&mut Vec<u8>>)) -> String {
    let mut cbor = Vec::new();
    write(&mut Encoder::new(&mut cbor));
    ::ur::try_encode(&cbor, &::ur::Type::Custom(name)).unwrap()
}

fn bytes(payload: &[u8]) -> String {
    wrapped("bytes", |e| {
        e.bytes(payload).unwrap();
    })
}

#[test]
fn published_registry_examples_decode_to_their_descriptors() {
    let vectors: Vec<&str> = include_str!("vectors.txt")
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    let (pairs, rest) = vectors.as_chunks::<2>();
    assert!(rest.is_empty() && pairs.len() == 12);
    for [code, expected] in pairs {
        let expected = match Refusal::from_code(expected) {
            Some(refusal) => Err(refusal),
            None => Ok((*expected).to_owned()),
        };
        assert_eq!(read(code), expected, "{code}");
        assert_eq!(read(&code.to_ascii_uppercase()), expected, "{code}");
    }
}

#[test]
fn frames_count_up_in_any_order_and_repeats_change_nothing() {
    let frames = animation(8);
    let count = frames.iter().filter(|f| f.contains("-7/")).count();
    assert_eq!(count, 8, "{:?}", frames[0]);
    let mut collector = Collector::default();
    assert_eq!(collector.progress(), None);
    for (known, i) in [6, 2, 0, 5, 3, 1].into_iter().enumerate() {
        assert_eq!(collector.push(&frames[i]), Ok(None));
        assert_eq!(collector.push(&frames[i]), Ok(None));
        assert_eq!(collector.progress(), Some((known + 1, 7)));
    }
    assert_eq!(collector.push(&frames[4]), Ok(Some(account())));
    let mut all = frames[..7].join("\n");
    assert_eq!(read(&all), Ok(account()));
    // A second round of the same animation in the file.
    all = format!("{all}\n{all}");
    assert_eq!(read(&all), Ok(account()));
    assert_eq!(read(&frames[1..7].join("\n")), Err(Refusal::Incomplete));
}

#[test]
fn a_missed_frame_is_recovered_from_mixed_ones() {
    let mut collector = Collector::default();
    let frames = animation(60);
    let done = frames
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != 3)
        .find_map(|(_, f)| collector.push(f).unwrap());
    assert_eq!(done, Some(account()));
}

#[test]
fn surplus_frames_change_nothing_and_are_not_collected_without_end() {
    let frames = animation(400);
    assert_eq!(read(&frames.join("\n")), Ok(account()));
    // With as many frames and nothing complete, the export is given up.
    let mut collector = Collector {
        shared: Some((Format::Ur(ur::Kind::Account), 7)),
        frames: (100..192).map(|n| (n, String::new())).collect(),
        ..Collector::default()
    };
    assert_eq!(collector.push(&frames[0]), Err(Refusal::Unreadable));
}

#[test]
fn two_animations_never_mix() {
    let frames = animation(2);
    let other = {
        let mut cbor = Vec::new();
        Encoder::new(&mut cbor)
            .bytes(DESCRIPTOR.repeat(5).as_bytes())
            .unwrap();
        let encode = |kind| ::ur::Encoder::new(&cbor, 120, kind).unwrap();
        let (mut same, mut different) = (encode("crypto-account"), encode("bytes"));
        assert_eq!(same.fragment_count(), 7, "the same header, another message");
        [
            same.next_part().unwrap(),
            same.next_part().unwrap(),
            different.next_part().unwrap(),
        ]
    };
    for second in [
        &other[1],
        &other[2],
        &bytes(b"text"),
        "B$HU010061",
        "wpkh(key)",
    ] {
        let mut collector = Collector::default();
        assert_eq!(collector.push(&frames[0]), Ok(None));
        assert_eq!(collector.push(second), Err(Refusal::Mixed), "{second}");
    }
    // The same frame number again, from the other animation.
    let mut collector = Collector::default();
    assert_eq!(collector.push(&frames[0]), Ok(None));
    assert_eq!(collector.push(&other[0]), Err(Refusal::Mixed));
    let finished = format!("{}\n{}", bytes(b"one"), bytes(b"two"));
    assert_eq!(read(&finished), Err(Refusal::Mixed));
}

#[test]
fn a_broken_checksum_is_unreadable() {
    let frames = animation(1);
    let mut broken = frames[0].clone().into_bytes();
    let at = broken.len() - 20;
    let word = if &broken[at..at + 2] == b"ae" {
        b"ad"
    } else {
        b"ae"
    };
    broken[at..at + 2].copy_from_slice(word);
    let broken = String::from_utf8(broken).unwrap();
    assert_eq!(read(&broken), Err(Refusal::Unreadable));
    // The part number outside the checksum must agree with the one inside.
    let moved = frames[0].replacen("/1-", "/2-", 1);
    assert_eq!(read(&moved), Err(Refusal::Unreadable));
}

#[test]
fn sizes_are_bounded_before_decoding() {
    let mut encoder = ::ur::Encoder::bytes(&vec![b'a'; EXPORT_LIMIT * 2], 1000).unwrap();
    assert_eq!(
        Collector::default().push(&encoder.next_part().unwrap()),
        Err(Refusal::TooLarge)
    );
    let long = format!("ur:bytes/{}", "ae".repeat(EXPORT_LIMIT + 64));
    assert_eq!(read(&long), Err(Refusal::TooLarge));
    let count = animation(1)[0].replacen("/1-7/", "/1-4000000000/", 1);
    assert_eq!(read(&count), Err(Refusal::TooLarge));
    assert_eq!(
        read(&bytes(&vec![b'a'; EXPORT_LIMIT + 1])),
        Err(Refusal::TooLarge)
    );
}

/// An account key with the given script tags. `field` adds one, or changes the coin of the
/// path (field 6).
fn key(e: &mut Encoder<&mut Vec<u8>>, tags: &[u64], field: Option<(u8, u32)>) {
    for tag in tags {
        e.tag(Tag::new(*tag)).unwrap();
    }
    let mut point = vec![2];
    point.extend(bitcoin::secp256k1::constants::GENERATOR_X);
    let coin = field.filter(|(f, _)| *f == 6).map(|(_, coin)| coin);
    let added = field.filter(|(f, _)| *f != 6);
    e.map(3 + u64::from(added.is_some())).unwrap();
    e.u8(3).unwrap().bytes(&point).unwrap();
    e.u8(4).unwrap().bytes(&[7; 32]).unwrap();
    e.u8(6).unwrap().tag(Tag::new(304)).unwrap().map(2).unwrap();
    e.u8(1).unwrap().array(6).unwrap();
    for n in [84, coin.unwrap_or(1), 3] {
        e.u32(n).unwrap().bool(true).unwrap();
    }
    e.u8(2).unwrap().u32(0x0123_4567).unwrap();
    match added {
        Some((2, _)) => e.u8(2).unwrap().bool(true).unwrap(),
        Some((5, coin)) => {
            e.u8(5).unwrap().tag(Tag::new(305)).unwrap().map(1).unwrap();
            e.u8(1).unwrap().u32(coin).unwrap()
        }
        Some((field, value)) => e.u8(field).unwrap().u32(value).unwrap(),
        None => e,
    };
}

#[test]
fn a_single_account_key_takes_its_script_from_the_standard_path() {
    let code = wrapped("crypto-hdkey", |e| key(e, &[], None));
    let text = read(&code).unwrap();
    assert!(text.starts_with("wpkh([01234567/84h/1h/3h]tpub"), "{text}");
    assert!(text.ends_with("/<0;1>/*)"), "{text}");
}

#[test]
fn a_key_with_its_own_fingerprint_keeps_it_inside_an_account() {
    let code = wrapped("crypto-account", |e| {
        e.map(2).unwrap().u8(1).unwrap().u32(0x89ab_cdef).unwrap();
        e.u8(2).unwrap().array(1).unwrap();
        key(e, &[308, 404, 303], None);
    });
    let text = read(&code).unwrap();
    assert!(text.starts_with("wpkh([01234567/84h/1h/3h]tpub"), "{text}");
}

#[test]
fn private_foreign_and_partial_keys_are_named() {
    for (field, refusal) in [
        ((2, 0), Refusal::PrivateKey),
        ((5, 145), Refusal::NotAWallet),
        // Ethereum, with the coin only in the path.
        ((6, 60), Refusal::NotAWallet),
        ((3, 0), Refusal::Unreadable),
        ((11, 0), Refusal::Unreadable),
    ] {
        let code = wrapped("crypto-output", |e| key(e, &[404, 303], Some(field)));
        assert_eq!(read(&code), Err(refusal), "{field:?}");
    }
    for tags in [
        &[401, 410, 303][..],
        &[401, 303],
        &[400, 303],
        &[400, 401, 303],
    ] {
        let cosigner = wrapped("crypto-output", |e| key(e, tags, None));
        assert_eq!(read(&cosigner), Err(Refusal::Cosigner), "{tags:?}");
    }
    let other = wrapped("crypto-hdkey", |e| key(e, &[404], None));
    assert_eq!(
        read(&other),
        Err(Refusal::Unreadable),
        "a tag that is no key's"
    );
    let trailing = wrapped("crypto-output", |e| {
        key(e, &[404, 303], None);
        e.u8(0).unwrap();
    });
    assert_eq!(read(&trailing), Err(Refusal::Unreadable));
    // Nesting is fixed by the grammar, not by the input.
    let deep = wrapped("crypto-output", |e| key(e, &[400; 500], None));
    assert_eq!(read(&deep), Err(Refusal::NotAWallet));
}

#[test]
fn a_text_payload_is_text_and_never_another_frame() {
    assert_eq!(read(&bytes(DESCRIPTOR.as_bytes())), Ok(DESCRIPTOR.into()));
    assert_eq!(read(&bytes(b"psbt\xff\x01")), Err(Refusal::NotAWallet));
    let nested = bytes(bytes(b"text").as_bytes());
    assert_eq!(read(&nested), Err(Refusal::NotAWallet));
}

#[test]
fn a_file_of_bbqr_frames_reads_like_the_camera() {
    let hex: String = DESCRIPTOR.bytes().map(|b| format!("{b:02X}")).collect();
    let (a, b) = hex.split_at(100);
    let (one, two) = (format!("B$HU0200{a}"), format!("B$HU0201{b}"));
    assert_eq!(
        read(&format!("{two}\n\n{one}\n{two}")),
        Ok(DESCRIPTOR.into())
    );
    for (text, refusal) in [
        (one.clone(), Refusal::Incomplete),
        (format!("{one}\nB$HU030161"), Refusal::Mixed),
        (format!("{one}\nB$HJ0201{b}"), Refusal::Mixed),
        (
            format!("{one}\n{}", one.replace("0200", "020041")),
            Refusal::Mixed,
        ),
        (format!("{one}\n{}", bytes(b"text")), Refusal::Mixed),
        ("B$HP010061".into(), Refusal::NotAWallet),
        ("B$HU0100ZZ".into(), Refusal::Unreadable),
        ("B$HU01000".into(), Refusal::Unreadable),
        ("B$XU010061".into(), Refusal::Unreadable),
        ("B$HU0+0061".into(), Refusal::Unreadable),
    ] {
        assert_eq!(read(&text), Err(refusal), "{text}");
    }
}

#[test]
fn bbqr_reads_base32_and_deflate_up_to_the_same_limit() {
    let base32 = |bytes: &[u8]| {
        let bits: String = bytes.iter().map(|b| format!("{b:08b}")).collect();
        let five = bits.as_bytes().chunks(5);
        five.map(|c| {
            let digit = format!("{:0<5}", std::str::from_utf8(c).unwrap());
            char::from(
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"[usize::from_str_radix(&digit, 2).unwrap()],
            )
        })
        .collect::<String>()
    };
    let deflate = |text: &str| miniz_oxide::deflate::compress_to_vec(text.as_bytes(), 6);
    let plain = base32(DESCRIPTOR.as_bytes());
    assert_eq!(read(&format!("b$2b0100{plain}")), Ok(DESCRIPTOR.into()));
    let packed = base32(&deflate(DESCRIPTOR));
    let (a, b) = packed.split_at(80);
    let two = format!("B$ZJ0200{a}\nB$ZJ0201{b}");
    assert_eq!(read(&two), Ok(DESCRIPTOR.into()));
    let bomb = base32(&deflate(&"a".repeat(EXPORT_LIMIT + 1)));
    assert_eq!(read(&format!("B$ZU0100{bomb}")), Err(Refusal::TooLarge));
    // Leftover bits are padding, and padding is zero.
    assert_eq!(read("B$2U0100AB"), Err(Refusal::Unreadable));
}

#[test]
fn a_refusal_starts_over() {
    let mut collector = Collector::default();
    assert_eq!(collector.push("B$HU020061"), Ok(None));
    assert_eq!(collector.progress(), Some((1, 2)));
    assert_eq!(collector.push("B$HU030062"), Err(Refusal::Mixed));
    assert_eq!(collector.progress(), None);
    assert_eq!(collector.push("B$HU030062"), Ok(None));
    assert_eq!(collector.progress(), Some((1, 3)));
}
