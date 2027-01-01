//! Optional detached inputs and outputs for sandboxed JavaScript.
//! The model declares the price pair and document type before either sandbox
//! starts. No guest can request tools, a save, or a destination.
use super::*;
use kassiber_envelope::analysis_chart;
use kassiber_envelope::analysis_table::Budget;

pub(super) fn describe(properties: &mut Value, extended: bool, prices: bool) {
    let label = |len: i64| dict([("type", s("string")), ("maxLength", Value::from(len))]);
    let kind = dict([
        ("type", s("string")),
        ("enum", Value::List(vec![s("line"), s("bar")])),
    ]);
    set(properties, "chart", dict([
        ("type", s("object")),
        ("additionalProperties", Value::Bool(false)),
        ("required", Value::List(vec![s("kind"), s("title"), s("unit")])),
        ("properties", dict([("kind",kind),("title",label(80)),("unit",label(16))])),
        ("description", s(concat!(
            "Draw inline. Use line for ordered trends or bar for grouped comparisons. Give one shared unit (EUR, BTC, %, count…). ",
            "Return a rectangular array, first row distinct column names (<=48 chars), then one row per x label (<=80 chars) in display order. ",
            "First column is a label, remaining 1-4 columns are series of plain decimal strings or null for gaps. ",
            "Example shape: [['Month','Income','Costs'],['Jan','48.10',null]]. Keep all requested observations within 32 KiB of tab-separated text. The display adapts to width. Never silently truncate. ",
            "No document, row_wise or signing rules. Never invent data."
        ))),
    ]));
    if !extended {
        return;
    }
    let document = dict([
        ("type", s("string")),
        ("enum", Value::List(vec![s("csv"), s("xlsx"), s("pdf")])),
        ("description", s(concat!(
            "Only for an explicitly requested custom analysis file. Return a rectangular array of arrays, ",
            "first row nonempty column labels, then data rows. Up to 32 columns (8 PDF), ",
            "simple text cells <=512 bytes, no line breaks or tabs. Use exact decimal strings. ",
            "Kassiber handles consent and links the saved file. Not for official reports."
        ))),
    ]);
    set(properties, "document", document);
    let row_wise = dict([
        ("type", s("boolean")),
        ("description", s(concat!(
            "Use true for independent row transformations from one attached sheet to a document, including price conversions. ",
            "Kassiber automatically batches rows. Each call gets the header and a subset of data rows in reads[0].rows. ",
            "Return the same output header and exactly one output row per input row, in order. With prices, return one timestamp per data row. ",
            "Omit for totals, sorting, filtering, grouping or any operation requiring the full input."
        ))),
    ]);
    set(properties, "row_wise", row_wise);
    if prices {
        let pair = dict([
            ("type", s("string")),
            ("description", s("Asset in EUR or USD, e.g. BTC-EUR")),
        ]);
        let timestamps = dict([("type", s("string")), ("maxLength", Value::from(12000))]);
        let lookup = dict([
            ("type", s("object")),
            ("additionalProperties", Value::Bool(false)),
            ("required", Value::List(vec![s("pair"), s("timestamps")])),
            ("description", s(concat!(
                "Local historical cache, including dates unrelated to the book. timestamps is a separate JS function ",
                "body using the same reads, returning ISO timestamps with explicit offsets. ",
                "Example: return reads[0].rows.slice(1).map(r=>r[0]); Main body receives quotes in that order, ",
                "each {status:'ok'|'missing'|'stale'|'precision_unavailable', rate:decimal string or null, timestamp, source, granularity}. ",
                "Keep gaps explicit, show source and quote time. No downloads. Ask about ambiguous dates or zones."
            ))),
            ("properties", dict([("pair", pair), ("timestamps", timestamps)])),
        ]);
        set(properties, "prices", lookup);
    }
}

#[derive(Default)]
pub(super) struct Options {
    chart: Option<(String, String, String)>,
    prices: Option<(String, String)>,
    document: Option<String>,
    row_wise: Option<bool>,
    prepared_chart: Option<Value>,
}

impl Options {
    pub(super) fn is_artifact(&self) -> bool {
        self.chart.is_some() || self.document.is_some()
    }

    pub(super) fn needs_syntax_check(&self) -> bool {
        self.prices.is_some() || self.document.is_some()
    }

    pub(super) fn timestamp_body(&self) -> Option<&str> {
        self.prices.as_ref().map(|(_, source)| source.as_str())
    }

    pub(super) fn count(&self) -> usize {
        usize::from(self.chart.is_some())
            + usize::from(self.prices.is_some())
            + usize::from(self.document.is_some())
            + usize::from(self.row_wise.is_some())
    }
    pub(super) fn parse(
        args: &Value,
        extended: bool,
        state: &Value,
        refused: &BTreeSet<String>,
    ) -> Result<Self, AppError> {
        let mut options = Self::default();
        if let Some(chart) = get(args, "chart") {
            if !matches!(chart, Value::Dict(p) if p.len() == 3)
                || get(args, "document").is_some()
                || get(args, "row_wise").is_some()
                || field(args, "input") == &s("wallet_signing_rules")
            {
                return Err(error());
            }
            let label = |key, len| {
                text(field(chart, key))
                    .filter(|v| analysis_chart::label(v, len))
                    .ok_or_else(error)
            };
            let kind = label("kind", 4)?;
            if !matches!(kind.as_str(), "line" | "bar") {
                return Err(error());
            }
            options.chart = Some((kind, label("title", 80)?, label("unit", 16)?));
        }
        if get(args, "prices").is_none()
            && get(args, "document").is_none()
            && get(args, "row_wise").is_none()
        {
            return Ok(options);
        }
        if !extended || field(args, "input") == &s("wallet_signing_rules") {
            return Err(error());
        }
        if let Some(value) = get(args, "document") {
            options.document = Some(
                text(value)
                    .filter(|v| matches!(v.as_str(), "csv" | "pdf" | "xlsx"))
                    .ok_or_else(error)?,
            );
        }
        if let Some(value) = get(args, "row_wise") {
            let Value::Bool(enabled) = value else {
                return Err(error());
            };
            if *enabled {
                let Value::List(items) = field(args, "reads") else {
                    return Err(error());
                };
                if options.document.is_none()
                    || field(args, "input") != &s("book_reads")
                    || items.len() != 1
                    || field(&items[0], "name") != &s("ui_chat_files_inspect")
                {
                    return Err(error());
                }
            }
            options.row_wise = Some(*enabled);
        }
        if let Some(value) = get(args, "prices") {
            let entry = local_entry("ui_rates_summary").ok_or_else(error)?;
            if !matches!(value, Value::Dict(p) if p.len()==2)
                || refused.contains(&entry.name)
                || !matches!(get(state, "advertised_tools"), Some(Value::List(_)))
                || !is_advertised(entry, state)
            {
                return Err(error());
            }
            let pair = text(field(value, "pair"))
                .filter(|v| v.len() <= 24)
                .ok_or_else(error)?;
            let timestamps = text(field(value, "timestamps"))
                .filter(|v| v.len() <= 12000)
                .ok_or_else(error)?;
            options.prices = Some((pair, timestamps));
        }
        Ok(options)
    }

    // Only charts made entirely from the provider's own values can be
    // corrected. Never feed an outcome based on local rates back to it.
    pub(super) fn prepare_chart(
        &mut self,
        body: &str,
        chat: &ActiveChat,
    ) -> Result<(), &'static str> {
        let Some((kind, title, unit)) = &self.chart else {
            return Ok(());
        };
        if self.prices.is_some() {
            return Ok(());
        }
        let job = dict([
            ("body", s(body)),
            ("mode", s("table")),
            ("reads", Value::List(vec![])),
        ]);
        let result = Pipe::new(true)
            .and_then(|pipe| pipe.exchange(job, chat))
            .map_err(|_| {
                "Check synchronous JavaScript and return a rectangular table with column headers."
            })?;
        if !text(&result).is_some_and(|table| analysis_chart::valid(kind, title, unit, &table)) {
            return Err("Return a labelled chart table with plain decimal cells, no thousands separators and null for gaps.");
        }
        self.prepared_chart = Some(result);
        Ok(())
    }

    pub(super) fn run(
        self,
        worker: &mut Worker,
        host: &mut dyn TurnHost,
        body: String,
        reads: Vec<Value>,
        version: Option<&str>,
    ) -> Result<Option<Value>, Stop> {
        let rows = if self.row_wise == Some(true) {
            self.transform(worker, host, &body, reads, version)?
        } else {
            let result = self
                .evaluate(worker, host, &body, reads, version)?
                .ok_or_else(too_large)?;
            if let Some((kind, title, unit)) = &self.chart {
                let table = text(&result).ok_or_else(error)?;
                if !analysis_chart::valid(kind, title, unit, &table) {
                    return Err(AppError::new("ai_chart", "No chart drawn. Use labelled rows with numeric values and group large series into fewer points.").into());
                }
                worker.check_version(host, version)?;
                if worker.turn.chat.is_cancelled() {
                    return Err(Stop::Cancelled);
                }
                self.record_prices(worker);
                worker.display.chart(dict([
                    ("kind", s(kind)),
                    ("title", s(title)),
                    ("unit", s(unit)),
                    ("table", s(table)),
                ]));
                return Ok(None);
            }
            let Some(format) = &self.document else {
                self.record_prices(worker);
                return Ok(Some(result));
            };
            let rows = table(&result, format).map_err(|_| output_error())?;
            let mut budget = Budget::new(format == "pdf");
            if !rows.iter().all(|row| budget.accept(row)) {
                return Err(too_large().into());
            }
            rows
        };
        self.record_prices(worker);
        worker.save_analysis(
            host,
            self.document.ok_or_else(error)?,
            &rows,
            version.ok_or_else(error)?,
        )?;
        Ok(None)
    }

    fn record_prices(&self, worker: &mut Worker) {
        if self.prices.is_some() {
            record_tool_usage(
                &mut worker.turn.state,
                &PyStr::from("ai.cached_prices"),
                &dict([("ok", Value::Bool(true))]),
            );
        }
    }

    // Only the explicit one-to-one contract permits re-running a program on
    // slices. Arbitrary JS (e.g. totals or sorting) must see the whole input.
    fn transform(
        &self,
        worker: &mut Worker,
        host: &mut dyn TurnHost,
        body: &str,
        mut reads: Vec<Value>,
        version: Option<&str>,
    ) -> Result<Vec<Vec<String>>, Stop> {
        let format = self.document.as_deref().ok_or_else(error)?;
        let mut sheet = reads.pop().ok_or_else(error)?;
        let Value::List(rows) = crate::pyval::pop(&mut sheet, "rows") else {
            return Err(error().into());
        };
        let (heading, mut remaining) = rows.split_first().ok_or_else(error)?;
        if remaining.is_empty() {
            return Err(error().into());
        }
        let mut output = Vec::new();
        let mut budget = Budget::new(format == "pdf");
        let start = std::time::Instant::now();
        let mut batch_limit = remaining.len();
        while !remaining.is_empty() {
            if worker.turn.chat.is_cancelled() {
                return Err(Stop::Cancelled);
            }
            if start.elapsed() >= Duration::from_secs(120) {
                return Err(too_large().into());
            }
            worker.check_version(host, version)?;
            // Leave room for JS, metadata and the repeated heading. Estimate
            // quote and interpreter costs separately from serialized cells.
            let mut available = 160 * 1024usize;
            let mut batch = vec![heading.clone()];
            for row in remaining.iter().take(batch_limit) {
                let bytes = encoded_size(row)? + if self.prices.is_some() { 192 } else { 96 };
                let Some(left) = available.checked_sub(bytes) else {
                    break;
                };
                available = left;
                batch.push(row.clone());
            }
            let count = batch.len() - 1;
            if count == 0 {
                return Err(too_large().into());
            }
            let mut part = sheet.clone();
            set(&mut part, "rows", Value::List(batch));
            let Some(result) = self.evaluate(worker, host, body, vec![part], version)? else {
                // Quotes or generated cells can exceed the estimate. Retry
                // the same prefix without consuming the output budget.
                if count == 1 {
                    return Err(too_large().into());
                }
                batch_limit = count / 2;
                continue;
            };
            append_batch(&mut output, table(&result, format)?, count, &mut budget)?;
            remaining = &remaining[count..];
        }
        Ok(output)
    }

    // None means a size limit on the input or output. Only transform
    // can split a batch. Program errors and validation failures stop it.
    fn evaluate(
        &self,
        worker: &mut Worker,
        host: &mut dyn TurnHost,
        body: &str,
        reads: Vec<Value>,
        version: Option<&str>,
    ) -> Result<Option<Value>, Stop> {
        if let Some(chart) = &self.prepared_chart {
            return Ok(Some(chart.clone()));
        }
        let chat = Arc::clone(&worker.turn.chat);
        let batch_size = if self.row_wise == Some(true) {
            let [sheet] = reads.as_slice() else {
                return Err(error().into());
            };
            let Value::List(rows) = field(sheet, "rows") else {
                return Err(error().into());
            };
            Some(rows.len().saturating_sub(1))
        } else {
            None
        };
        let mut job = dict([("reads", Value::List(reads))]);
        if let Some((pair, script)) = &self.prices {
            set(&mut job, "body", s(script));
            set(&mut job, "mode", s("timestamps"));
            if encoded_size(&job)? >= 256 * 1024 {
                return Ok(None);
            }
            let time_error = || {
                AppError::new("ai_calculation_dates", "The price request could not produce valid timestamps. Check dates and UTC offsets.")
            };
            let result = Pipe::new(true)?
                .exchange(job.clone(), &chat)
                .map_err(|_| time_error())?;
            let flat = text(&result)
                .filter(|v| v.len() <= 256 * 1024)
                .ok_or_else(time_error)?;
            let times: Vec<_> = flat.split('\n').map(str::to_owned).collect();
            if times
                .iter()
                .any(|v| v.is_empty() || v.len() > 64 || v.chars().any(unsafe_character))
            {
                return Err(time_error().into());
            }
            if batch_size.is_some_and(|count| times.len() != count) {
                return Err(time_error().into());
            }
            // Yield the daemon loop between lookups. A change to this book
            // or its rate cache invalidates the entire analysis.
            let mut quotes = vec![];
            let mut size = 0;
            for chunk in times.chunks(256) {
                if chat.is_cancelled() {
                    return Err(Stop::Cancelled);
                }
                worker.check_version(host, version)?;
                let values = host
                    .reads()
                    .on_request_loop(&mut |book| {
                        crate::executor::assert_scope(
                            book,
                            &worker.turn.data_root,
                            &worker.turn.state,
                        )?;
                        book.calculation_quotes(pair, chunk)
                    })
                    .map_err(|_| {
                        AppError::new(
                            "ai_prices",
                            "Check the currency pair and supply a UTC offset for each timestamp.",
                        )
                    })?;
                size += encoded_size(&values)?;
                if size > 256 * 1024 {
                    return Ok(None);
                }
                let Value::List(mut part) = values else {
                    return Err(error().into());
                };
                if part.len() != chunk.len() {
                    return Err(error().into());
                }
                quotes.append(&mut part);
            }
            worker.check_version(host, version)?;
            set(
                &mut job,
                "quotes",
                redact_ai_tool_result(&Value::List(quotes)),
            );
        }
        if chat.is_cancelled() {
            return Err(Stop::Cancelled);
        }
        set(&mut job, "body", s(body));
        set(
            &mut job,
            "mode",
            s(if self.document.is_some() || self.chart.is_some() {
                "table"
            } else {
                "answer"
            }),
        );
        if encoded_size(&job)? >= 256 * 1024 {
            return Ok(None);
        }
        let result = Pipe::new(true)?.exchange(job, &chat).map_err(|_| AppError::new("ai_calculation_stopped", "The local calculation stopped before returning a result. Try fewer rows or columns."))?;
        if result == dict([("output_too_large", Value::Bool(true))]) {
            return Ok(None);
        }
        if result == dict([("script_failed", Value::Bool(true))]) {
            return Err(AppError::new("ai_calculation_script", "The assistant's JavaScript failed while processing the inputs. Ask it to check the fields, units and missing values.").into());
        }
        if !matches!(result, Value::Str(_)) {
            return Err(output_error().into());
        }
        Ok(Some(result))
    }
}

fn too_large() -> AppError {
    AppError::new(
        "ai_calculation_limit",
        "The calculation exceeded its local resource budget. Try fewer columns or a smaller input.",
    )
}

fn encoded_size(value: &Value) -> Result<usize, AppError> {
    kassiber_pyjson::dumps(value, &Default::default())
        .map(|v| v.len())
        .map_err(|_| error())
}

fn append_batch(
    output: &mut Vec<Vec<String>>,
    rows: Vec<Vec<String>>,
    count: usize,
    budget: &mut Budget,
) -> Result<(), AppError> {
    if rows.len() != count + 1 || output.first().is_some_and(|heading| heading != &rows[0]) {
        return Err(error());
    }
    let skip = usize::from(!output.is_empty());
    for row in rows.into_iter().skip(skip) {
        if !budget.accept(&row) {
            return Err(too_large());
        }
        output.push(row);
    }
    Ok(())
}

fn table(value: &Value, format: &str) -> Result<Vec<Vec<String>>, AppError> {
    let raw = text(value)
        .filter(|v| v.len() <= 262144)
        .ok_or_else(error)?;
    let mut rows = vec![];
    let mut width = 0;
    for line in raw.split('\n') {
        let cells: Vec<_> = line.split('\t').take(33).map(str::to_owned).collect();
        if rows.is_empty() {
            width = cells.len();
            if width > 32
                || (format == "pdf" && width > 8)
                || cells.iter().any(|c| c.trim().is_empty())
            {
                return Err(error());
            }
        }
        if cells.len() != width
            || cells
                .iter()
                .any(|c| c.len() > 512 || c.chars().any(unsafe_character))
        {
            return Err(error());
        }
        rows.push(cells);
    }
    if rows.len() < 2 {
        return Err(error());
    }
    Ok(rows)
}

impl Worker {
    pub(super) fn save_analysis(
        &mut self,
        host: &mut dyn TurnHost,
        format: String,
        rows: &[Vec<String>],
        version: &str,
    ) -> Result<(), Stop> {
        let chat = Arc::clone(&self.turn.chat);
        if chat.is_cancelled() {
            return Err(Stop::Cancelled);
        }
        self.check_version(host, Some(version))?;
        let name = "ai.save_analysis";
        let id = self.local_id("save-analysis".into());
        let auto_book = self
            .turn
            .validated
            .auto_book(self.turn.provider.full_access);
        let mode = chat.consent.permission_mode();
        if mode != "full_access" && !(mode == "auto" && auto_book) {
            chat.consent.expect(&id);
            let count = rows.len() - 1;
            let summary = format!(
                "Save the assistant analysis as {} ({count} rows) in this book’s reports folder?",
                format.to_uppercase(),
            );
            let card = dict([
                ("call_id", s(&id)),
                ("name", s(name)),
                ("summary", s(summary)),
                (
                    "arguments_preview",
                    dict([("format", s(&format)), ("rows", Value::from(count))]),
                ),
                ("reversible", Value::Bool(false)),
                ("egresses", Value::Bool(false)),
                ("can_allow_session", Value::Bool(false)),
                ("requires_confirmation", Value::Bool(true)),
            ]);
            if !host.emit(success("ai.chat.tool_consent_required", card)) {
                return Err(Stop::Closed);
            }
            let decision = chat.consent.wait(
                &id,
                name,
                &chat.cancelled,
                self.turn.consent_timeout.unwrap_or(CONSENT_TIMEOUT),
                false,
                false,
            );
            if chat.is_cancelled() || decision != "allow_once" {
                let reason = match decision.as_str() {
                    _ if chat.is_cancelled() => "cancelled",
                    "cancelled" => "cancelled",
                    "consent_timeout" => "consent_timeout",
                    _ => "user_denied",
                };
                return self.analysis_failed(host, &id, reason);
            }
        } else if !host.emit(success(
            "ai.chat.tool_call",
            dict([
                ("call_id", s(&id)),
                ("name", s(name)),
                ("kind_class", s("mutating")),
                ("needs_consent", Value::Bool(false)),
                ("approval", s(&mode)),
            ]),
        )) {
            return Err(Stop::Closed);
        }
        // Scope and revision check in the same request-loop closure as
        // publication, after any wait for a decision.
        let publication = host.reads().on_request_loop(&mut |book| {
            crate::executor::assert_scope(book, &self.turn.data_root, &self.turn.state)?;
            if book.revision()? != version {
                return Err(AppError::new("stale_context", "Book inputs changed.").into());
            }
            if chat.is_cancelled() {
                return Err(AppError::new("cancelled", "Stopped before saving.").into());
            }
            book.save_calculation(version, &format, rows).map(s)
        });
        let receipt = match publication {
            Ok(filename) => filename,
            Err(ToolError::App(e)) if e.code == "stale_context" => {
                return self.analysis_failed(host, &id, "stale_context");
            }
            Err(ToolError::App(e)) if e.code == "cancelled" => {
                return self.analysis_failed(host, &id, "cancelled");
            }
            Err(_) => return self.analysis_failed(host, &id, "ai_analysis_save"),
        };
        self.display.report_link(&dict([("filename", receipt)]));
        let ok = dict([("ok", Value::Bool(true))]);
        record_tool_usage(&mut self.turn.state, &PyStr::from(name), &ok);
        if !host.emit(tool_result_record(&PyStr::from(id), &ok)) {
            return Err(Stop::Closed);
        }
        Ok(())
    }

    /// Close the same local call even if the book changed during consent or
    /// the reports folder could not be written. Never echo a local path.
    fn analysis_failed(
        &mut self,
        host: &mut dyn TurnHost,
        id: &str,
        reason: &str,
    ) -> Result<(), Stop> {
        let failure = tool_result_denied(reason, None);
        record_tool_usage(
            &mut self.turn.state,
            &PyStr::from("ai.save_analysis"),
            &failure,
        );
        if !host.emit(tool_result_record(&PyStr::from(id), &failure)) {
            return Err(Stop::Closed);
        }
        let message = match reason {
            "cancelled" => return Err(Stop::Cancelled),
            "consent_timeout" => "The save request timed out. The analysis was not saved.",
            "user_denied" => "The analysis was not saved.",
            "stale_context" => "The book changed before saving. Calculate the analysis again.",
            _ => "Could not confirm the save. Check the book and its reports folder.",
        };
        Err(AppError::new(reason, message).into())
    }
}

#[test]
fn document_limits_apply_before_consent() {
    assert!(table(&s("A\tB\n1\t2"), "csv").is_ok());
    for invalid in ["A", "A\t\n1\t2", "A\n1\t2", "A\nX\u{202e}"] {
        assert!(table(&s(invalid), "csv").is_err());
    }
    let wide = s(["a"; 9].join("\t") + "\n" + &["b"; 9].join("\t"));
    assert!(table(&wide, "pdf").is_err());
    assert!(table(&wide, "xlsx").is_ok());
    assert!(table(&s("a\n".repeat(1001) + "b"), "csv").is_ok());
}

#[test]
fn batches_require_consistent_headers_and_one_output_per_row() {
    let mut budget = Budget::new(false);
    let mut output = vec![];
    let parse = |value: &str| table(&s(value), "csv").unwrap();
    append_batch(&mut output, parse("ID\n1\n2"), 2, &mut budget).unwrap();
    assert!(append_batch(&mut output, parse("ID\n3"), 2, &mut budget).is_err());
    assert!(append_batch(&mut output, parse("Other\n3"), 1, &mut budget).is_err());
    append_batch(&mut output, parse("ID\n3"), 1, &mut budget).unwrap();
    assert_eq!(output, parse("ID\n1\n2\n3"));
}

#[test]
fn only_independent_sheet_documents_can_opt_in_to_batching() {
    let mut args = dict([
        ("input", s("book_reads")),
        ("row_wise", Value::Bool(true)),
        ("document", s("csv")),
    ]);
    let read = dict([("name", s("ui_chat_files_inspect"))]);
    let parse = |args: &Value| Options::parse(args, true, &Value::Null, &BTreeSet::new());
    assert!(parse(&args).is_err());
    set(
        &mut args,
        "reads",
        Value::List(vec![read.clone(), read.clone()]),
    );
    assert!(parse(&args).is_err());
    set(&mut args, "reads", Value::List(vec![read]));
    assert!(parse(&args).is_ok());
    assert!(Options::parse(&args, false, &Value::Null, &BTreeSet::new()).is_err());
    crate::pyval::pop(&mut args, "document");
    assert!(parse(&args).is_err());
}
