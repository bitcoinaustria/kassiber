//! Content-addressed device copies. Only the authenticated transport sees
//! block IDs. The random key for the encrypted scratch store never leaves RAM.
use super::*;
use kassiber_store::{
    encryption,
    replica::Layout,
    rusqlite::{
        params, params_from_iter,
        types::{Value as Cell, ValueRef},
    },
};
use std::{
    io::{self, Cursor},
    sync::{Arc, Mutex},
};

const BLOCK: usize = 256 * 1024;
const MAX_BLOCKS: usize = 65536;
const MAX_SIZE: u64 = 8 << 30;
const MAX_CELL: usize = 128 << 20;
const HEADER: usize = 4 + 1 + 32 + 4 + 32;
const LOCAL: &[&str] = &[
    "backends",
    "ai_provider_checks",
    "ai_provider_secret_refs",
    "ai_providers",
    "ai_chat_messages",
    "ai_chat_sessions",
];
const LOCAL_SETTINGS: &str =
    "('default_backend','bootstrap_default_backend','default_ai_provider')";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options(pub u8);
impl Options {
    pub const FILES: u8 = 1;
    pub const RATES: u8 = 2;
    pub const GRAPH: u8 = 4;
    pub const SCANS: u8 = 8;
    pub const ALL: Self = Self(15);
    pub fn includes(self, bit: u8) -> bool {
        self.0 & bit != 0
    }
    fn table(self, name: &str) -> bool {
        if LOCAL.contains(&name) {
            return false;
        }
        if matches!(name, "rates_cache" | "rates_checked_minutes") {
            return self.includes(Self::RATES);
        }
        if name == "transaction_graph_cache"
            || (name.starts_with("chain_index_") && name != "chain_index_clock")
        {
            return self.includes(Self::GRAPH);
        }
        if name.starts_with("chain_observer_") {
            return self.includes(Self::SCANS);
        }
        true
    }
}
fn invalid<T>(_: T) -> AppError {
    invalid_backup()
}
fn large() -> AppError {
    AppError::new("exchange_too_large", "Device copy exceeds transfer limits")
}
fn identity(c: &Connection) -> Result<String> {
    let id: String = c
        .query_row(
            "SELECT value FROM main.settings WHERE key='database_instance_id'",
            [],
            |r| r.get(0),
        )
        .map_err(invalid)?;
    if !kassiber_store::valid_hex(&id, 32) {
        return Err(invalid_backup());
    }
    Ok(id)
}

#[derive(Clone, Copy)]
struct Block {
    hash: [u8; 32],
    len: u32,
}
struct Spool {
    conn: Connection,
    _dir: tempfile::TempDir,
    header: Vec<u8>,
    blocks: Vec<Block>,
    total: u64,
    reused: u64,
    transferred: u64,
    // Per-attempt counters reset after a new manifest handshake. Previously
    // verified remote blocks still count towards resuming another interruption.
    received_any: bool,
    local_id: Option<String>,
    // Only the first plan may use an arbitrary sender manifest. Retries
    // must continue the same snapshot so scratch usage stays bounded.
    incoming: Option<[u8; 32]>,
    available: std::collections::HashSet<([u8; 32], u32)>,
}
impl Spool {
    fn new() -> Result<Self> {
        let dir = tempfile::tempdir().map_err(io_error)?;
        let db = dir.path().join("chunks");
        let key = setup_key()?;
        encryption::create_empty_database(&db, &key).map_err(invalid)?;
        let conn = encryption::open_backup_container(&db, &key).map_err(invalid)?;
        conn.execute_batch("PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF; PRAGMA temp_store=MEMORY; CREATE TABLE blocks(hash BLOB PRIMARY KEY, payload BLOB NOT NULL)").map_err(sql_error)?;
        Ok(Self {
            conn,
            _dir: dir,
            header: vec![],
            blocks: vec![],
            total: 0,
            reused: 0,
            transferred: 0,
            received_any: false,
            local_id: None,
            incoming: None,
            available: Default::default(),
        })
    }
    fn store(&mut self, hash: &[u8; 32], data: &[u8]) -> Result<()> {
        if self.available.contains(&(*hash, data.len() as u32)) {
            return Ok(());
        }
        self.conn
            .execute("INSERT INTO blocks VALUES(?,?)", params![hash, data])
            .map_err(sql_error)?;
        self.available.insert((*hash, data.len() as u32));
        Ok(())
    }
    fn read_block(&self, index: usize) -> Result<Vec<u8>> {
        let b = self.blocks.get(index).ok_or_else(invalid_backup)?;
        let bytes: Vec<u8> = self
            .conn
            .query_row("SELECT payload FROM blocks WHERE hash=?", [b.hash], |r| {
                r.get(0)
            })
            .map_err(invalid)?;
        if bytes.len() != b.len as usize || Sha256::digest(&bytes)[..] != b.hash {
            return Err(invalid_backup());
        }
        Ok(bytes)
    }
    fn append(&mut self, data: &[u8]) -> io::Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        if self.blocks.len() >= MAX_BLOCKS || self.total + data.len() as u64 > MAX_SIZE {
            return Err(io::Error::from(io::ErrorKind::FileTooLarge));
        }
        let hash = Sha256::digest(data).into();
        self.store(&hash, data)
            .map_err(|_| io::ErrorKind::WriteZero)?;
        self.blocks.push(Block {
            hash,
            len: data.len() as u32,
        });
        self.total += data.len() as u64;
        Ok(())
    }
}

struct Writer<'a> {
    spool: &'a mut Spool,
    buf: Vec<u8>,
}
impl Write for Writer<'_> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let n = b.len().min(BLOCK - self.buf.len());
        self.buf.extend_from_slice(&b[..n]);
        if self.buf.len() == BLOCK {
            self.flush()?;
        }
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.spool.append(&self.buf)?;
        self.buf.clear();
        Ok(())
    }
}
struct Reader<'a> {
    spool: &'a Spool,
    next: usize,
    buf: Cursor<Vec<u8>>,
}
impl Read for Reader<'_> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        if self.buf.position() == self.buf.get_ref().len() as u64
            && self.next < self.spool.blocks.len()
        {
            self.buf = Cursor::new(
                self.spool
                    .read_block(self.next)
                    .map_err(|_| io::ErrorKind::InvalidData)?,
            );
            self.next += 1;
        }
        self.buf.read(b)
    }
}
fn number<const N: usize>(r: &mut impl Read) -> Result<[u8; N]> {
    let mut b = [0; N];
    r.read_exact(&mut b).map_err(invalid)?;
    Ok(b)
}
fn variable(r: &mut impl Read, limit: usize) -> Result<Vec<u8>> {
    let n = u32::from_be_bytes(number(r)?) as usize;
    if n > limit {
        return Err(invalid_backup());
    }
    let mut b = vec![0; n];
    r.read_exact(&mut b).map_err(invalid)?;
    Ok(b)
}
fn put(w: &mut impl Write, b: &[u8]) -> Result<()> {
    w.write_all(b).map_err(|e| {
        if e.kind() == io::ErrorKind::FileTooLarge {
            large()
        } else {
            io_error(e)
        }
    })
}
fn string(w: &mut impl Write, b: &[u8]) -> Result<()> {
    if b.len() > MAX_CELL {
        return Err(large());
    }
    put(w, &(b.len() as u32).to_be_bytes())?;
    put(w, b)
}
fn write_cell(w: &mut impl Write, v: ValueRef<'_>) -> Result<()> {
    match v {
        ValueRef::Null => put(w, &[0]),
        ValueRef::Integer(n) => {
            put(w, &[1])?;
            put(w, &n.to_be_bytes())
        }
        ValueRef::Real(n) => {
            put(w, &[2])?;
            put(w, &n.to_be_bytes())
        }
        ValueRef::Text(b) => {
            put(w, &[3])?;
            string(w, b)
        }
        ValueRef::Blob(b) => {
            put(w, &[4])?;
            string(w, b)
        }
    }
}
fn read_cell(r: &mut impl Read) -> Result<Cell> {
    Ok(match number::<1>(r)?[0] {
        0 => Cell::Null,
        1 => Cell::Integer(i64::from_be_bytes(number(r)?)),
        2 => {
            let v = f64::from_be_bytes(number(r)?);
            if !v.is_finite() {
                return Err(invalid_backup());
            }
            Cell::Real(v)
        }
        3 => Cell::Text(String::from_utf8(variable(r, MAX_CELL)?).map_err(invalid)?),
        4 => Cell::Blob(variable(r, MAX_CELL)?),
        _ => return Err(invalid_backup()),
    })
}

// Use the current local manifest's columns even on an older ALTER layout.
// Retired columns and SQL text are never sent. Preserve SQLite row ordering.
fn fields(c: &Connection, table: &str) -> Result<Vec<String>> {
    let mut columns = Vec::new();
    if table != "chain_analysis_dataset_claims" {
        columns.push("rowid".into());
    }
    columns.extend(
        c.prepare(&format!("SELECT * FROM main.\"{table}\" LIMIT 0"))
            .map_err(sql_error)?
            .column_names()
            .iter()
            .map(|name| format!("\"{name}\"")),
    );
    Ok(columns)
}
fn write_tables(
    c: &Connection,
    layout: &Layout,
    options: Options,
    w: &mut Writer<'_>,
) -> Result<()> {
    let template = Connection::open_in_memory().map_err(sql_error)?;
    layout.create_tables(&template).map_err(invalid)?;
    for table in layout.tables().filter(|n| options.table(n)) {
        let mut cols = fields(&template, table)?;
        let filter = if table == "settings" {
            format!("WHERE key NOT IN {LOCAL_SETTINGS}")
        } else {
            String::new()
        };
        if table == "chain_analysis_acquisition_grants" {
            for field in &mut cols {
                match field.as_str() {
                    "\"status\"" => *field = "'revoked'".into(),
                    "\"lease_token\"" | "\"lease_until\"" => *field = "NULL".into(),
                    _ => {}
                }
            }
        }
        let order = if table == "chain_analysis_dataset_claims" {
            "1,2"
        } else {
            "1"
        };
        let mut stmt = c
            .prepare(&format!(
                "SELECT {} FROM main.\"{table}\" {filter} ORDER BY {order}",
                cols.join(",")
            ))
            .map_err(sql_error)?;
        let mut rows = stmt.query([]).map_err(sql_error)?;
        while let Some(row) = rows.next().map_err(sql_error)? {
            // Realign large tables after edits that change a row's encoded length.
            if table != "chain_analysis_dataset_claims"
                && row.get::<_, i64>(0).map_err(sql_error)?.rem_euclid(512) == 0
            {
                w.flush().map_err(io_error)?;
            }
            put(w, &[1])?;
            for i in 0..cols.len() {
                write_cell(w, row.get_ref(i).map_err(sql_error)?)?;
            }
        }
        put(w, &[0])?;
        w.flush().map_err(io_error)?;
    }
    Ok(())
}

fn read_tables(
    c: &Connection,
    layout: &Layout,
    options: Options,
    r: &mut Reader<'_>,
) -> Result<()> {
    for table in layout.tables().filter(|n| options.table(n)) {
        let cols = fields(c, table)?;
        let args = vec!["?"; cols.len()].join(",");
        let mut stmt = c
            .prepare(&format!(
                "INSERT INTO \"{table}\" ({}) VALUES({args})",
                cols.join(",")
            ))
            .map_err(sql_error)?;
        loop {
            match number::<1>(r)?[0] {
                0 => break,
                1 => {}
                _ => return Err(invalid_backup()),
            }
            let mut cells = Vec::with_capacity(cols.len());
            let start = r.next.saturating_sub(1);
            for _ in &cols {
                cells.push(read_cell(r)?);
                if r.next.saturating_sub(start) > MAX_CELL / BLOCK + 2 {
                    return Err(invalid_backup());
                }
            }
            stmt.execute(params_from_iter(cells)).map_err(invalid)?;
        }
    }
    let bad:bool=c.query_row(&format!("SELECT EXISTS(SELECT 1 FROM settings WHERE key IN {LOCAL_SETTINGS}) OR EXISTS(SELECT 1 FROM chain_analysis_acquisition_grants WHERE status!='revoked' OR lease_token IS NOT NULL OR lease_until IS NOT NULL)"),[],|r|r.get(0)).map_err(invalid)?;
    if bad {
        return Err(invalid_backup());
    }
    Ok(())
}

fn write_files(root: &Path, w: &mut Writer<'_>) -> Result<()> {
    if root.is_symlink() {
        return Err(invalid_backup());
    }
    if root.exists() {
        for file in descendants(root)? {
            if file.is_symlink() {
                return Err(invalid_backup());
            }
            if file.is_dir() {
                continue;
            }
            let name = file
                .strip_prefix(root)
                .map_err(invalid)?
                .to_str()
                .ok_or_else(invalid_backup)?
                .replace(std::path::MAIN_SEPARATOR, "/");
            safe_name(&name)?;
            let mut input = kassiber_paths::open_regular_nofollow(&file).map_err(io_error)?;
            let size = input.metadata().map_err(io_error)?.len();
            string(w, name.as_bytes())?;
            put(w, &size.to_be_bytes())?;
            if io::copy(&mut input, w).map_err(io_error)? != size {
                return Err(stale());
            }
            w.flush().map_err(io_error)?;
        }
    }
    string(w, &[])
}
fn safe_name(s: &str) -> Result<()> {
    if s.len() > 4096
        || s.contains(['\\', ':', '\0'])
        || s.split('/').count() > 128
        || s.split('/')
            .any(|part| part.is_empty() || part.ends_with(['.', ' ']))
    {
        return Err(invalid_backup());
    }
    Ok(())
}
fn read_files(root: &Path, r: &mut Reader<'_>) -> Result<usize> {
    for count in 0..=100_000 {
        let name = String::from_utf8(variable(r, 4096)?).map_err(invalid)?;
        if name.is_empty() {
            return Ok(count);
        }
        safe_name(&name)?;
        let path = root.join(name);
        let len = u64::from_be_bytes(number(r)?);
        if len > MAX_SIZE {
            return Err(large());
        }
        fs::create_dir_all(path.parent().ok_or_else(invalid_backup)?).map_err(io_error)?;
        let mut f = File::create_new(path).map_err(io_error)?;
        if io::copy(&mut r.take(len), &mut f).map_err(io_error)? != len {
            return Err(invalid_backup());
        }
    }
    Err(large())
}

#[derive(Clone)]
pub struct Blocks(Arc<Mutex<Spool>>);
impl Blocks {
    pub fn empty() -> Result<Self> {
        Ok(Self(Arc::new(Mutex::new(Spool::new()?))))
    }
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Spool>> {
        self.0.lock().map_err(invalid)
    }

    /// The caller holds a read snapshot for the whole traversal.
    pub fn snapshot(
        c: &Connection,
        workspace: &str,
        root: &Path,
        options: Options,
    ) -> Result<Self> {
        single_set(c, workspace)?;
        if options.0 > 15 {
            return Err(invalid_backup());
        }
        let layout = Layout::from_connection(c).map_err(invalid)?;
        let mut spool = Spool::new()?;
        let id = identity(c)?;
        spool.header.extend_from_slice(b"KBS2");
        spool.header.push(options.0);
        spool.header.extend_from_slice(id.as_bytes());
        spool.header.extend_from_slice(&layout.mask.to_be_bytes());
        spool.header.extend_from_slice(&layout.digest);
        spool.local_id = Some(id);
        let mut w = Writer {
            spool: &mut spool,
            buf: Vec::with_capacity(BLOCK),
        };
        write_tables(c, &layout, options, &mut w)?;
        if options.includes(Options::FILES) {
            write_files(root, &mut w)?;
        }
        w.flush().map_err(io_error)?;
        Ok(Self(Arc::new(Mutex::new(spool))))
    }
    pub fn options(&self) -> Result<u8> {
        self.lock()?
            .header
            .get(4)
            .copied()
            .ok_or_else(invalid_backup)
    }
    pub fn progress(&self) -> Result<(u64, u64, u64)> {
        let s = self.lock()?;
        Ok((s.total, s.reused, s.transferred))
    }
    pub fn can_resume(&self) -> Result<bool> {
        Ok(self.lock()?.received_any)
    }
    pub fn manifest(&self) -> Result<Vec<u8>> {
        let s = self.lock()?;
        let mut bytes = s.header.clone();
        for b in &s.blocks {
            bytes.extend_from_slice(&b.len.to_be_bytes());
            bytes.extend_from_slice(&b.hash);
        }
        Ok(bytes)
    }
    pub fn block(&self, index: usize) -> Result<Vec<u8>> {
        self.lock()?.read_block(index)
    }
    pub fn plan(&self, manifest: &[u8]) -> Result<Vec<u8>> {
        let (header, list) = manifest
            .split_at_checked(HEADER)
            .ok_or_else(invalid_backup)?;
        if &header[..4] != b"KBS2"
            || header[4] > 15
            || list.is_empty()
            || list.len() % 36 != 0
            || list.len() / 36 > MAX_BLOCKS
        {
            return Err(invalid_backup());
        }
        let id = std::str::from_utf8(&header[5..37]).map_err(invalid)?;
        let mut s = self.lock()?;
        let incoming = Sha256::digest(manifest).into();
        if s.incoming.is_some_and(|prior| prior != incoming)
            || !kassiber_store::valid_hex(id, 32)
            || s.local_id.as_deref().is_some_and(|local| local != id)
        {
            return Err(invalid_backup());
        }
        let layout = Layout::new(u32::from_be_bytes(
            header[37..41].try_into().map_err(invalid)?,
        ))
        .map_err(invalid)?;
        if header[41..] != layout.digest {
            return Err(invalid_backup());
        }
        let mut total = 0;
        let mut reused = 0;
        let mut want = Vec::new();
        let mut blocks = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for entry in list.as_chunks::<36>().0 {
            let len = u32::from_be_bytes(entry[..4].try_into().map_err(invalid)?);
            let hash: [u8; 32] = entry[4..].try_into().map_err(invalid)?;
            total += u64::from(len);
            if len == 0 || len as usize > BLOCK || total > MAX_SIZE {
                return Err(large());
            }
            let found = !seen.insert((hash, len)) || s.available.contains(&(hash, len));
            if found {
                reused += u64::from(len);
            }
            want.push(u8::from(!found));
            blocks.push(Block { hash, len });
        }
        s.incoming = Some(incoming);
        s.header = header.to_vec();
        s.local_id = Some(id.to_owned());
        s.blocks = blocks;
        s.total = total;
        s.reused = reused;
        s.transferred = 0;
        Ok(want)
    }
    pub fn accept(&self, index: usize, bytes: &[u8]) -> Result<()> {
        let mut s = self.lock()?;
        let b = *s.blocks.get(index).ok_or_else(invalid_backup)?;
        if s.available.contains(&(b.hash, b.len))
            || b.len as usize != bytes.len()
            || Sha256::digest(bytes)[..] != b.hash
        {
            return Err(invalid_backup());
        }
        s.store(&b.hash, bytes)?;
        s.transferred += bytes.len() as u64;
        s.received_any = true;
        Ok(())
    }
    pub fn preview(&self) -> Result<(SetupCopy, Options)> {
        let s = self.lock()?;
        let mut r = Reader {
            spool: &s,
            next: 0,
            buf: Cursor::new(Vec::new()),
        };
        let key = setup_key()?;
        let (imported, options) = rebuild(&mut r, &key, None)?;
        Ok((SetupCopy::validated(imported, key)?, options))
    }
    pub fn update(&self, c: &Connection, root: &Path, pass: &str) -> Result<(Import, Options)> {
        let s = self.lock()?;
        if Some(identity(c)?) != s.local_id {
            return Err(invalid_backup());
        }
        let mut r = Reader {
            spool: &s,
            next: 0,
            buf: Cursor::new(Vec::new()),
        };
        rebuild(&mut r, pass, Some((c, root)))
    }
}

fn preserve_local(c: &Connection, local: &Connection) -> Result<()> {
    for name in LOCAL.iter().copied().chain(["settings"]) {
        let cols = fields(c, name)?[1..].join(",");
        let filter = if name == "settings" {
            format!("WHERE key IN {LOCAL_SETTINGS}")
        } else {
            String::new()
        };
        let mut query = local
            .prepare(&format!("SELECT {cols} FROM main.\"{name}\" {filter}"))
            .map_err(sql_error)?;
        let n = query.column_count();
        let mut insert = c
            .prepare(&format!(
                "INSERT INTO \"{name}\" ({cols}) VALUES({})",
                vec!["?"; n].join(",")
            ))
            .map_err(sql_error)?;
        let mut rows = query.query([]).map_err(sql_error)?;
        while let Some(row) = rows.next().map_err(sql_error)? {
            let cells = (0..n)
                .map(|i| row.get::<_, Cell>(i))
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(sql_error)?;
            insert.execute(params_from_iter(cells)).map_err(sql_error)?;
        }
    }
    Ok(())
}
fn keep_file(from: &Path, to: &Path) -> Result<()> {
    let mut source = kassiber_paths::open_regular_nofollow(from).map_err(io_error)?;
    fs::create_dir_all(to.parent().ok_or_else(invalid_backup)?).map_err(io_error)?;
    let mut output = File::create_new(to).map_err(io_error)?;
    io::copy(&mut source, &mut output).map_err(io_error)?;
    Ok(())
}
fn rebuild(
    r: &mut Reader<'_>,
    key: &str,
    local: Option<(&Connection, &Path)>,
) -> Result<(Import, Options)> {
    let header = &r.spool.header;
    if header.len() != HEADER {
        return Err(invalid_backup());
    }
    let options = Options(header[4]);
    let layout = Layout::new(u32::from_be_bytes(
        header[37..41].try_into().map_err(invalid)?,
    ))
    .map_err(invalid)?;
    let workspace = tempfile::tempdir().map_err(io_error)?;
    let stage = workspace.path().join("stage");
    fs::create_dir(&stage).map_err(io_error)?;
    let db = stage.join(DATABASE);
    encryption::create_empty_database(&db, key).map_err(invalid)?;
    let c = encryption::open_backup_container(&db, key).map_err(invalid)?;
    c.execute_batch("PRAGMA foreign_keys=OFF; PRAGMA temp_store=MEMORY;")
        .map_err(sql_error)?;
    let tx = kassiber_store::write_transaction(&c).map_err(sql_error)?;
    layout.create_tables(&tx).map_err(invalid)?;
    read_tables(&tx, &layout, options, r)?;
    if identity(&tx)?.as_bytes() != &header[5..37] {
        return Err(invalid_backup());
    }
    let id: String = tx
        .query_row("SELECT id FROM workspaces LIMIT 1", [], |row| row.get(0))
        .map_err(invalid)?;
    if single_set(&tx, &id)?.1 == 0 {
        return Err(invalid_backup());
    }
    let root = stage.join("attachments");
    let mut count = if options.includes(Options::FILES) {
        read_files(&root, r)?
    } else {
        0
    };
    if r.read(&mut [0]).map_err(invalid)? != 0 {
        return Err(invalid_backup());
    }
    if let Some((source, data)) = local {
        single_set(source, &id)?;
        preserve_local(&tx, source)?;
        let targets = kassiber_store::restore::targets(data).map_err(invalid)?;
        for (name, path) in &targets[5..7] {
            if path.exists() {
                keep_file(path, &stage.join(name))?;
            }
        }
        let files = &targets[4].1;
        if !options.includes(Options::FILES) && files.exists() {
            if files.is_symlink() {
                return Err(invalid_backup());
            }
            for p in descendants(files)? {
                if p.is_symlink() {
                    return Err(invalid_backup());
                }
                if p.is_file() {
                    keep_file(&p, &root.join(p.strip_prefix(files).map_err(invalid)?))?;
                    count += 1;
                }
            }
        }
    }
    layout.finish(&tx).map_err(invalid)?;
    tx.commit().map_err(sql_error)?;
    // The setup and update previews verify the entire history before approval.
    c.close().map_err(|(_, e)| sql_error(e))?;
    encryption::verify_encrypted(&db, key).map_err(invalid)?;
    let manifest = dict([("entries", dict([("attachments_files", Value::from(count))]))]);
    Ok((
        Import {
            workspace,
            manifest,
            unavailable: vec![],
        },
        options,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn seed(root: &Path) -> kassiber_store::Book {
        let book = kassiber_store::Book::create(root, None).unwrap();
        book.connection().execute_batch("INSERT INTO workspaces VALUES('w','Workspace','2026');
            INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p','w','Book','2026');
            INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('a','w','p','A','watch','2026');
            INSERT INTO backends(name,kind,url,token,created_at,updated_at) VALUES('remote','electrum','ssl://example.org','private','2026','2026');
            INSERT INTO rates_cache(pair,timestamp,rate,source,fetched_at) VALUES('BTC/EUR','2026',100.1,'fixture','2026');
            INSERT INTO transaction_graph_cache VALUES(1,'bitcoin','main','tx','{}','2026','2026');
            INSERT INTO chain_observer_instances VALUES('observer','w','p','a','a','fixture','electrum','bitcoin','main',1,0,'{}','2026','2026');
            INSERT INTO chain_observer_values VALUES('observer',1,x'1234',x'ffeeddcc','2026');
            INSERT INTO settings VALUES('default_backend','remote');").unwrap();
        book
    }
    fn deliver(source: &Blocks, target: &Blocks) {
        let flags = target.plan(&source.manifest().unwrap()).unwrap();
        for (i, b) in flags.into_iter().enumerate() {
            if b != 0 {
                target.accept(i, &source.block(i).unwrap()).unwrap()
            }
        }
    }
    #[test]
    fn optional_content_is_independent_and_inconsistent_manifests_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let book = seed(&dir.path().join("source"));
        let c = book.connection();
        let files = dir.path().join("files");
        fs::create_dir(&files).unwrap();
        fs::write(files.join("test"), b"fixture").unwrap();
        for mask in [0, 5, 10, 15] {
            let source = Blocks::snapshot(c, "w", &files, Options(mask)).unwrap();
            let target = Blocks::empty().unwrap();
            let mut manifest = source.manifest().unwrap();
            assert!(target.plan(&manifest[..HEADER]).is_err());
            manifest[42] ^= 1;
            assert!(target.plan(&manifest).is_err());
            deliver(&source, &target);
            let (copy, opts) = target.preview().unwrap();
            assert_eq!(opts.0, mask);
            let stage = copy.imported.staging();
            assert_eq!(stage.join("attachments/test").is_file(), mask & 1 != 0);
            let conn = encryption::open_backup_container(&stage.join(DATABASE), &copy.key).unwrap();
            for (table, bit) in [
                ("rates_cache", 2),
                ("transaction_graph_cache", 4),
                ("chain_observer_values", 8),
                ("backends", 0),
            ] {
                let found: bool = conn
                    .query_row(&format!("SELECT EXISTS(SELECT 1 FROM {table})"), [], |r| {
                        r.get(0)
                    })
                    .unwrap();
                assert_eq!(found, bit & mask != 0, "{table}");
            }
            assert_eq!(
                conn.query_row("SELECT COUNT(*) FROM wallets", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                1
            );
            assert_eq!(
                conn.query_row(
                    "SELECT COUNT(*) FROM settings WHERE key='default_backend'",
                    [],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
                0
            );
        }
        let other = seed(&dir.path().join("other"));
        let foreign = Blocks::snapshot(other.connection(), "w", &files, Options(0)).unwrap();
        let local = Blocks::snapshot(c, "w", &files, Options(0)).unwrap();
        assert!(local.plan(&foreign.manifest().unwrap()).is_err());
        for path in [
            "../secret",
            "/tmp/test",
            "one/../two",
            "C:\\test",
            "a//b",
            "a/./b",
        ] {
            assert!(safe_name(path).is_err());
        }
    }
    #[test]
    fn resume_over_64_mib_reuses_verified_blocks_and_rejects_tampering() {
        let dir = tempfile::tempdir().unwrap();
        let book = seed(&dir.path().join("source"));
        let files = dir.path().join("files");
        fs::create_dir(&files).unwrap();
        let mut f = File::create(files.join("long")).unwrap();
        let mut bytes = vec![0; BLOCK];
        for i in 0u32..260 {
            bytes[..4].copy_from_slice(&i.to_be_bytes());
            f.write_all(&bytes).unwrap();
        }
        drop(f);
        let source = Blocks::snapshot(book.connection(), "w", &files, Options::ALL).unwrap();
        let target = Blocks::empty().unwrap();
        let manifest = source.manifest().unwrap();
        let want = target.plan(&manifest).unwrap();
        assert!(!target.can_resume().unwrap());
        for (i, _) in want
            .iter()
            .enumerate()
            .filter(|(_, flag)| **flag == 1)
            .take(150)
        {
            let mut b = source.block(i).unwrap();
            b[0] ^= 1;
            assert!(target.accept(i, &b).is_err());
            b[0] ^= 1;
            target.accept(i, &b).unwrap();
        }
        assert!(target.preview().is_err());
        target.plan(&manifest).unwrap();
        assert_eq!(target.progress().unwrap().2, 0);
        assert!(target.can_resume().unwrap());
        let mut changed = manifest.clone();
        changed[4] ^= 1;
        assert!(target.plan(&changed).is_err());
        deliver(&source, &target);
        let (total, reused, received) = target.progress().unwrap();
        assert!(total > 64 << 20 && reused > 0 && received > 0);
        assert_eq!(total, received + reused);
        let copy = target.preview().unwrap().0;
        assert_eq!(
            digest_tree(&files).unwrap(),
            digest_tree(&copy.imported.staging().join("attachments")).unwrap()
        );
        assert!(target.plan(&manifest).unwrap().iter().all(|v| *v == 0));
    }
}
