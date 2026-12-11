//! The reviewed Rust constants against the Python registries recorded in
//! `src/data/catalog.json` (`scripts/gen_catalog.py`), and the embedded
//! catalog itself.

use kassiber_ai::catalog::catalog_document;
use kassiber_ai::skills::{read_skill_reference, SKILL_REFERENCE_NAMES};
use kassiber_ai::{get_tool, tools, KindClass};
use kassiber_envelope::get;
use kassiber_pyjson::{PyStr, Value};

fn constant(name: &str) -> Value {
    get(&catalog_document(), "constants")
        .and_then(|constants| get(constants, name))
        .cloned()
        .unwrap_or_else(|| panic!("missing constant {name}"))
}

#[test]
fn embedded_catalog_has_every_definition() {
    // Python's 176, ui.journals.verify, the three bank-line tools, the two
    // source coverage tools, ui.reports.wealth_preview, the three balance
    // checkpoint tools, ui.diagnostics.recent_failures,
    // ui.journals.quarantine_explain, ui.wallets.balance_trace,
    // ui.sources.groups, ui.reports.key_exposure, ui.backends.query,
    // ui.wallets.checkpoints.check and ui.wallets.spend_cost.
    assert_eq!(tools().len(), 194);
    let reads = tools()
        .iter()
        .filter(|tool| tool.kind_class == KindClass::ReadOnly)
        .count();
    // Python's 110, ui.journals.verify, the bank-line suggestions,
    // ui.sources.coverage, ui.reports.wealth_preview,
    // ui.wallets.checkpoints.list, ui.diagnostics.recent_failures,
    // ui.journals.quarantine_explain, ui.wallets.balance_trace,
    // ui.sources.groups, ui.reports.key_exposure, ui.backends.query and
    // ui.wallets.spend_cost.
    assert_eq!(reads, 122);
    let egressing: Vec<&str> = tools()
        .iter()
        .filter(|tool| tool.egresses)
        .map(|tool| tool.name.as_str())
        .collect();
    assert_eq!(
        egressing,
        [
            "ui.reports.lightning_profitability",
            "ui.connections.node.snapshot",
            "ui.rates.rebuild",
            "ui.wallets.sync",
            "ui.maintenance.run",
            "ui.wallets.read_document",
            "ui.rates.latest",
            "ui.chain_analysis.acquire.apply",
            "ui.chain_analysis.sources.run",
            "ui.backends.query",
            "ui.wallets.checkpoints.check",
        ]
    );
    // `REVERSIBLE_TOOLS` is the one place reversibility is assigned.
    let Value::Dict(reversible) = constant("reversible_tools") else {
        panic!("reversible_tools")
    };
    let mut marked: Vec<&str> = tools()
        .iter()
        .filter(|tool| tool.reversible)
        .map(|tool| tool.name.as_str())
        .collect();
    marked.sort();
    let listed: Vec<String> = reversible
        .iter()
        .map(|(key, _)| match key {
            kassiber_pyjson::Key::Str(key) => key.as_str().unwrap().to_owned(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(marked, listed);
    assert_eq!(marked.len(), 19);
    for tool in tools().iter().filter(|tool| tool.reversible) {
        assert_eq!(tool.kind_class, KindClass::Mutating, "{}", tool.name);
    }
    // `load_tools` resolves by name but is never part of a pack.
    let load_tools = kassiber_ai::catalog::load_tools_entry();
    assert!(std::ptr::eq(get_tool("load_tools").unwrap(), load_tools));
    assert!(tools().iter().all(|tool| tool.name != "load_tools"));
    assert_eq!(load_tools.kind_class, KindClass::ReadOnly);
    for tool in tools() {
        assert!(
            std::ptr::eq(get_tool(&tool.name).unwrap(), tool),
            "{}",
            tool.name
        );
        assert!(
            std::ptr::eq(get_tool(tool.provider_name()).unwrap(), tool),
            "{}",
            tool.name
        );
        assert!(
            tool.requires_consent() == (tool.kind_class == KindClass::Mutating || tool.egresses)
        );
        let definition = tool.to_responses_tool();
        assert_eq!(get(&definition, "strict"), Some(&Value::Bool(false)));
    }
    assert_eq!(
        get_tool("ui_reports_report_blockers").unwrap().name,
        "ui.report.blockers"
    );
    assert!(get_tool("ui.reports.report_blockers").is_none());
    // Schemas keep their literal key order.
    let Some(Value::Dict(keys)) = Some(&get_tool("read_skill_reference").unwrap().parameters)
    else {
        unreachable!()
    };
    let order: Vec<&str> = keys
        .iter()
        .map(|(key, _)| match key {
            kassiber_pyjson::Key::Str(key) => key.as_str().unwrap(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        order,
        ["type", "additionalProperties", "required", "properties"]
    );
}

#[test]
fn skill_references_come_only_from_the_allowlist() {
    for name in SKILL_REFERENCE_NAMES {
        let reference = read_skill_reference(&PyStr::from(name)).unwrap();
        assert_eq!(get(&reference, "name"), Some(&kassiber_envelope::s(name)));
        assert!(
            matches!(get(&reference, "content"), Some(Value::Str(text)) if !text.as_str().unwrap().is_empty())
        );
    }
    let index = read_skill_reference(&PyStr::from("index")).unwrap();
    let Some(Value::Str(content)) = get(&index, "content") else {
        unreachable!()
    };
    assert!(content
        .as_str()
        .unwrap()
        .contains("Kassiber In-App Skill Index"));
    for name in [
        "../AGENTS",
        "AGENTS",
        "index.md",
        "swap-matching.md",
        "",
        "/etc/passwd",
        "Index",
    ] {
        let error = read_skill_reference(&PyStr::from(name)).unwrap_err();
        assert_eq!(error.code, "tool_not_allowed", "{name}");
    }
}
