use kassiber_extension_sdk::*;

extension!("../extension.json", handle);

pub fn handle(request: Request) -> Reply {
    if request.action == "convert" {
        return convert(request.input);
    }
    if request.action != "count" {
        return Err(Failure::Unsupported);
    }
    let bytes = request.input.bytes()?;
    Ok(Response {
        tables: vec![Table {
            title: "Input size".into(),
            columns: vec!["Bytes".into()],
            rows: vec![vec![bytes.len().to_string()]],
        }],
        ..Response::default()
    })
}

#[test]
fn counts_bytes() {
    let output = handle(Request {
        api: API,
        action: "count".into(),
        input: Input::file(b"hello"),
    })
    .unwrap();
    assert_eq!(output.tables[0].rows[0][0], "5");
}

fn convert(input: Input) -> Reply {
    use ui::Answer::{Text, Toggle};
    let form = input.form()?;
    let (Some(Text(label)), Some(Text(amount)), Some(Text(unit)), Some(Toggle(out))) = (
        form.get("label"),
        form.get("amount"),
        form.get("unit"),
        form.get("out"),
    ) else {
        return Err(Failure::InvalidInput);
    };
    let scale = match unit.as_str() {
        "BTC" => 11,
        "sat" => 3,
        _ => return Err(Failure::InvalidInput),
    };
    let mut msat = units(amount, scale)?;
    if msat.starts_with('-') || msat == "0" {
        return Err(Failure::InvalidInput);
    }
    if *out {
        msat.insert(0, '-');
    }
    Ok(Response {
        tables: vec![Table {
            title: "Bitcoin units".into(),
            columns: vec!["Reference".into(), "msat".into()],
            rows: vec![vec![label.clone(), msat]],
        }],
        ..Response::default()
    })
}

#[test]
fn converts_exact_msat() {
    let output = handle(Request {
        api: API,
        action: "convert".into(),
        input: Input::file(br#"{"label":"Demo","amount":"0.001","unit":"sat","out":true}"#),
    })
    .unwrap();
    assert_eq!(output.tables[0].rows[0][1], "-1");
}
