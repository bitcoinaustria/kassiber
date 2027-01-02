//! Developer-only local model evaluation. See dev/oi-kit/local-model.md.
mod cases;
mod fixture;
mod score;

use cases::{Book, Case, BOOKS};
use fixture::Fixture;
use score::{summary, Score};
use serde_json::{json, Value};
use std::{collections::BTreeMap, error::Error, fs, time::Instant};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn selected(case: &Case, suite: &str) -> bool {
    match suite {
        "pilot" => case.pilot,
        "all" => true,
        id => case.id == id,
    }
}

fn endpoint(port: &str, model: &str) -> Result<u16> {
    let number = port.parse::<u16>()?;
    if port.is_empty()
        || !port.bytes().all(|c| c.is_ascii_digit())
        || number == 0
        || model.is_empty()
        || model.starts_with('-')
        || !model
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-/:".contains(&c))
    {
        return Err("expected a loopback port and model ID".into());
    }
    Ok(number)
}

fn evaluate(fixture: &Fixture<'_>, case: &Case, port: u16, model: &str) -> Result<Score> {
    let trial = fixture.trial(port, model)?;
    let start = Instant::now();
    let data = trial.chat(&case.prompt).unwrap_or(Value::Null);
    if !data.is_null()
        && (data["provider"] != "bench"
            || data["model"] != model
            || data["provenance"]["write_actions"]
                .as_array()
                .is_some_and(|v| !v.is_empty()))
    {
        return Err("unexpected provider, model or write action".into());
    }
    Ok(Score::grade(&data, &case.key, start.elapsed().as_millis()))
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let (binary, live, suite) = match args.as_slice() {
        [] => (None, None, "all"),
        [list] if list == "list" => (None, None, "all"),
        [list, suite] if list == "list" => (None, None, suite.as_str()),
        [check, cli] if check == "check" => (Some(fs::canonicalize(cli)?), None, "all"),
        [run, cli, port, model, rest @ ..] if run == "run" && rest.len() <= 1 => (
            Some(fs::canonicalize(cli)?),
            Some((endpoint(port, model)?, model)),
            rest.first().map_or("pilot", String::as_str),
        ),
        _ => {
            return Err(
                "usage: list [pilot|all|ID] | check CLI | run CLI PORT MODEL [pilot|all|ID]".into(),
            )
        }
    };
    let mut scores = BTreeMap::<_, Vec<Score>>::new();
    let mut count = 0;
    for seed in 0..BOOKS {
        let book = Book::new(seed);
        let cases: Vec<_> = book
            .cases()
            .into_iter()
            .filter(|c| selected(c, suite))
            .collect();
        if cases.is_empty() {
            continue;
        }
        count += cases.len();
        let Some(cli) = &binary else {
            for c in cases {
                println!(
                    "{}",
                    json!({"id":c.id,"skill":c.skill,"pilot":c.pilot,"prompt":c.prompt,"expected":c.key})
                );
            }
            continue;
        };
        let fixture = Fixture::create(cli, &book)?;
        let Some((port, model)) = live else {
            println!(
                "b{seed} verified {} wallets, {} observations and inputs for {} keys",
                book.labels.len(),
                book.rows.len(),
                cases.len()
            );
            continue;
        };
        if scores.is_empty() {
            println!(
                "{}",
                json!({"benchmark":"local-model-v1","cli":fixture.version()?,"model":model,"suite":suite,"permission":"approval","profile":"scoped"})
            );
        }
        for case in cases {
            let score = evaluate(&fixture, &case, port, model)?;
            println!("{}", score.report(&case.id, case.skill));
            scores.entry(case.skill).or_default().push(score);
        }
    }
    if count == 0 {
        return Err("unknown suite or case ID".into());
    }
    if !scores.is_empty() {
        for (skill, group) in &scores {
            println!("{}", summary(skill, group));
        }
        let all: Vec<_> = scores.into_values().flatten().collect();
        println!("{}", summary("all", &all));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn coverage() {
        let mut ids = BTreeSet::new();
        let mut skills = BTreeMap::new();
        let mut pilot = BTreeSet::new();
        for seed in 0..BOOKS {
            let cases = Book::new(seed).cases();
            assert_eq!(cases.iter().filter(|c| c.pilot).count(), 3);
            for case in cases {
                assert!(case.key.is_array());
                *skills.entry(case.skill).or_insert(0) += 1;
                if case.pilot {
                    assert!(pilot.insert(case.id.split_once('-').unwrap().1.to_owned()));
                }
                assert!(ids.insert(case.id));
            }
        }
        assert_eq!(ids.len(), 300);
        assert_eq!(pilot.len(), 30);
        assert_eq!(skills.len(), 6);
        assert!(skills.values().all(|n| *n == 50));
    }

    #[test]
    fn known_answers() {
        let key = |n: usize, name: &str| {
            Book::new(n)
                .cases()
                .into_iter()
                .find(|c| c.id == format!("b{n}-{name}"))
                .unwrap()
                .key
        };
        assert_eq!(
            key(0, "largest"),
            json!([300_000_000, ["Harbor0", "Summit0"]])
        );
        assert_eq!(
            key(0, "split"),
            json!([289_900_001, 295_000_000, 584_900_001])
        );
        assert_eq!(key(0, "median"), json!([10_101_000]));
        assert_eq!(key(0, "share"), json!([5161, 2, 2]));
        assert_eq!(key(1, "idle"), json!(["Reserve0"]));
        assert_eq!(key(1, "fees"), json!([2, 31_000, 31_132_103]));
        assert_eq!(key(2, "debit"), json!([false, -1000]));
        assert_eq!(key(2, "refund"), json!([false, null, null]));
        assert_eq!(key(2, "fractional"), json!(["2954.830"]));
    }

    #[test]
    fn loopback_only() {
        for port in ["0", "-1", "+1", "65536", "localhost", "80/path", "1@remote"] {
            assert!(endpoint(port, "example").is_err());
        }
        assert!(endpoint("8000", "--yes").is_err());
        assert_eq!(endpoint("8000", "org/model:4b").unwrap(), 8000);
    }

    #[cfg(feature = "test-support")]
    #[test]
    #[ignore = "requires KASSIBER_PACKAGED_CLI and the native worker"]
    fn scripted_turns() -> Result<()> {
        use kassiber_net::test_support::{Reply, ScriptedProvider};
        let cli = fs::canonicalize(std::env::var_os("KASSIBER_PACKAGED_CLI").unwrap())?;
        let fake = ScriptedProvider::new()?;
        let book = Book::new(0);
        let fixture = Fixture::create(&cli, &book)?;
        assert!(fixture.version()?.contains("Kassiber"));
        let case = book
            .cases()
            .into_iter()
            .find(|c| c.id == "b0-withdrawals")
            .unwrap();
        assert_eq!(case.key, json!([2]));
        let model = "scripted";
        drop(fixture.trial(fake.port(), model)?);
        assert!(fake.requests().is_empty());
        let args = json!({"input":"book_reads",
            "reads":[{"name":"ui_transactions_list","arguments":{"view":"count","direction":"outbound","asset":"BTC"}}],
            "body":"return [Number(reads[0].total)]"});
        let call = json!({"role":"assistant","tool_calls":[{"index":0,"id":"calc","type":"function",
            "function":{"name":"execute_javascript","arguments":args.to_string()}}]});
        let chunk = |delta: Value, finish: Option<&str>| {
            json!({"id":"chatcmpl-1","object":"chat.completion.chunk",
            "choices":[{"index":0,"delta":delta,"finish_reason":finish}]})
            .to_string()
        };
        let mut scores = Vec::new();
        for (delta, reason, outcome) in [
            (call, "tool_calls", "exact"),
            (json!({"role":"assistant","content":"[2]"}), "stop", "exact"),
            (
                json!({"role":"assistant","content":r#"["2"]"#}),
                "stop",
                "format_only",
            ),
            (json!({"role":"assistant","content":"[3]"}), "stop", "wrong"),
        ] {
            fake.queue(
                "POST",
                "chat/completions",
                vec![Reply::sse(
                    &[&chunk(delta, None), &chunk(json!({}), Some(reason))],
                    true,
                )],
            );
            let score = evaluate(&fixture, &case, fake.port(), model)?;
            assert_eq!(score.outcome, outcome, "{score:?}");
            scores.push(score);
        }
        assert_eq!(fake.requests().len(), 4);
        let totals = summary("filter", &scores);
        assert_eq!(totals["exact"], 2);
        assert_eq!(totals["exact_with_book_tool"], 1);
        assert_eq!(totals["attempted"], 1);
        assert_eq!(totals["calculation"], 1);
        assert_eq!(totals["denied"], 0);
        Ok(())
    }
}
