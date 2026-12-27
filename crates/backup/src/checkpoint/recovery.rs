//! Public recovery inventory remains readable with a damaged live DB. It is
//! advisory. Restore verifies the archive, its inner copy of the metadata,
//! the object index and the content of each restored attachment.
use super::*;
use kassiber_envelope::set;

fn version(raw: &str) -> Option<Value> {
    let (release, pre) = raw.split_once('-').unwrap_or((raw, ""));
    let number = |part: &str| {
        !part.is_empty() && part.len() <= 5 && part.bytes().all(|c| c.is_ascii_digit())
    };
    if raw.ends_with('-')
        || release.split('.').count() != 3
        || !release.split('.').all(number)
        || (!pre.is_empty()
            && !["alpha.", "beta.", "rc."]
                .iter()
                .any(|prefix| pre.strip_prefix(prefix).is_some_and(number)))
    {
        return None;
    }
    Some(s(raw))
}

pub(super) fn describe(
    conn: &Connection,
    id: &str,
    count: usize,
    backends: bool,
    settings: bool,
) -> Result<Value> {
    // app_version records initialization. It cannot prove which binary
    // last touched a legacy book. The fingerprint identifies its layout.
    let recorded = conn
        .query_row(
            "SELECT value FROM settings WHERE key='app_version'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|v| version(&v))
        .unwrap_or(Value::Null);
    Ok(dict([
        ("schema_version", Value::from(1)),
        ("point", s(id)),
        (
            "created_ms",
            Value::from(id[..13].parse::<i64>().map_err(io_error)?),
        ),
        (
            "reason",
            s(if id.ends_with(UPGRADE) {
                "database_migration"
            } else {
                "ai_write"
            }),
        ),
        ("encrypted", Value::Bool(!plain(id))),
        ("recorded_version", recorded),
        ("capturing_version", s(kassiber_store::version::current())),
        (
            "source_schema_sha256",
            s(kassiber_store::schema_fingerprint(conn).map_err(service::restore_error)?),
        ),
        ("scope", s("all_books")),
        ("attachments", Value::from(count)),
        ("backends_env", Value::Bool(backends)),
        ("settings_json", Value::Bool(settings)),
        ("archive_schema", Value::from(2)),
    ]))
}

pub(super) fn publish(dir: &Path, output: &Path, pending: &Path, mut info: Value) -> Result<()> {
    set(&mut info, "archive_sha256", s(objects::checksum(pending)?));
    objects::save(
        &dir.join(objects::INFO),
        dumps(&info, &Options::default())
            .map_err(io_error)?
            .as_bytes(),
    )?;
    sync_parent_directory(&dir.join(objects::INFO))?;
    fs::rename(dir, output.with_extension("files")).map_err(io_error)?;
    sync_parent_directory(output)
}
fn read(dir: &Path) -> Result<Value> {
    use std::io::Read;
    if dir.is_symlink() || !dir.is_dir() {
        return Err(invalid());
    }
    let mut json = String::new();
    objects::regular(&dir.join(objects::INFO), 4096)?
        .take(4097)
        .read_to_string(&mut json)
        .map_err(io_error)?;
    kassiber_pytext::loads(&json).map_err(|_| invalid())
}

pub(crate) fn restore(
    source: &Path,
    extracted_tar: &Path,
    stage: &Path,
    manifest: &Value,
    pass: Option<&str>,
) -> Result<()> {
    let id = source
        .file_stem()
        .and_then(|x| x.to_str())
        .filter(|x| valid(x))
        .ok_or_else(invalid)?;
    let dir = source.with_extension("files");
    let mut expected = get(manifest, "recovery").ok_or_else(invalid)?.clone();
    if get(&expected, "point") != Some(&s(id))
        || plain(id) != pass.is_none()
        || get(&expected, "encrypted") != Some(&Value::Bool(pass.is_some()))
        || kassiber_paths::looks_like_plaintext(&stage.join(DATABASE))
            .map_err(service::restore_error)?
            != plain(id)
    {
        return Err(invalid());
    }
    set(
        &mut expected,
        "archive_sha256",
        s(objects::checksum(if plain(id) {
            extracted_tar
        } else {
            source
        })?),
    );
    if read(&dir)? != expected {
        return Err(invalid());
    }
    if let Some(hash) = get(manifest, "objects_sha256") {
        objects::restore(&dir, stage, hash, pass)?;
    } else if archive::regular_count(&stage.join("attachments"))? != 0 {
        return Err(invalid());
    }
    Ok(())
}

/// Never forward sidecar strings, paths, identifiers, hashes or secret
/// references. Use the same restricted view for chat and external agents.
pub fn agent_summary(data: &Path) -> Option<Value> {
    let root = folder(data, true).ok()?;
    let rows = entries(data, true).ok()?;
    if rows.is_empty() {
        return None;
    }
    let mut out = vec![];
    for (id, _) in rows.into_iter().take(KEEP_UPGRADES + 1) {
        let info = read(&root.join(format!("{id}.files"))).ok();
        let info = info.as_ref().filter(|v| {
            get(v, "point") == Some(&s(id.as_str()))
                && get(v, "schema_version") == Some(&Value::from(1))
        });
        let field = |key| info.and_then(|v| get(v, key));
        let release = |key| {
            field(key)
                .filter(|v| matches!(v, Value::Str(_)))
                .and_then(|v| version(&py_str(v)))
                .unwrap_or(Value::Null)
        };
        let flag = |key| {
            field(key)
                .filter(|v| matches!(v, Value::Bool(_)))
                .cloned()
                .unwrap_or(Value::Null)
        };
        out.push(dict([
            ("created_ms", Value::from(id[..13].parse::<i64>().ok()?)),
            ("encrypted", Value::Bool(!plain(&id))),
            (
                "reason",
                if info.is_some() {
                    s("database_migration")
                } else {
                    s("upgrade")
                },
            ),
            ("recorded_version", release("recorded_version")),
            ("capturing_version", release("capturing_version")),
            ("scope", s("all_books")),
            (
                "has_attachments",
                field("attachments")
                    .filter(|n| matches!(n, Value::Int(_)))
                    .map_or(Value::Null, |n| Value::Bool(truthy(n))),
            ),
            ("backends_env", flag("backends_env")),
            ("settings_json", flag("settings_json")),
            ("requires_preview", Value::Bool(true)),
        ]));
    }
    Some(Value::List(out))
}
