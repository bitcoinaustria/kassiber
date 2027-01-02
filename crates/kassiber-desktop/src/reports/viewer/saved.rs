//! A saved export is a snapshot, independent of the current report form.
//! The isolated PDF reader returns one raster at a time. Tables are read
//! locally from bounded snapshots on the same background queue.
use super::{Layout, Sheet, Viewer, Zoom, table};
#[cfg(any(unix, windows))]
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

const EDGE: u32 = 2400;
const TIMEOUT: Duration = Duration::from_secs(15);
type Bytes = Arc<Vec<u8>>;

struct Page {
    bytes: Bytes,
    number: u64,
    pages: u64,
    width: f32,
    png: Vec<u8>,
}

#[cfg(any(unix, windows))]
fn snapshot(path: PathBuf) -> Option<Bytes> {
    const LIMIT: u64 = 32 * 1024 * 1024;
    // Pin the entire directory chain. A replaced parent or a symlink must
    // not redirect the read after the managed export check on click.
    #[cfg(unix)]
    use kassiber_paths::unix_import::ImportEntry;
    #[cfg(windows)]
    use kassiber_paths::windows::ImportEntry;
    let entry = ImportEntry::inspect(&path).ok()?;
    let before = entry.metadata().ok()?;
    let kind = path.extension()?.to_str()?.to_ascii_lowercase();
    let limit = if kind == "json" { 512 * 1024 } else { LIMIT };
    if before.len() > limit {
        return None;
    }
    let mut bytes = Vec::new();
    entry
        .reader()
        .ok()?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    #[cfg(unix)]
    entry.verify().ok()?;
    #[cfg(windows)]
    entry.reader().ok()?;
    let after = entry.metadata().ok()?;
    ((matches!(kind.as_str(), "xlsx" | "csv" | "zip" | "json") || bytes.starts_with(b"%PDF-"))
        && bytes.len() as u64 == before.len()
        && before.len() == after.len()
        && before.modified().ok()? == after.modified().ok()?)
    .then(|| Arc::new(bytes))
}

#[cfg(not(any(unix, windows)))]
fn snapshot(_: PathBuf) -> Option<Bytes> {
    // No confined document reader on this platform.
    None
}

fn render(
    bytes: Bytes,
    number: u64,
    deadline: Instant,
    cancelled: &dyn Fn() -> bool,
) -> Option<Page> {
    use kassiber_paths::document::run_reader;
    let n = number.to_string();
    let info = run_reader(
        "pdfinfo",
        &["-f", &n, "-l", &n, "-"],
        &bytes,
        128 * 1024,
        deadline,
        cancelled,
    )?;
    let info = String::from_utf8_lossy(&info);
    let mut counts = info.lines().filter_map(|s| s.strip_prefix("Pages:"));
    let pages = counts.next()?.trim().parse::<u64>().ok()?;
    if counts.next().is_some() || !(1..=pages).contains(&number) {
        return None;
    }
    let width = info
        .lines()
        .find_map(|s| {
            let mut words = s.split_ascii_whitespace();
            (words.next()? == "Page" && words.next()? == n && words.next()? == "size:")
                .then(|| words.next()?.parse::<f32>().ok())
                .flatten()
        })
        .filter(|w| (1.0..=4096.0).contains(w))?;
    let png = run_reader(
        "pdftoppm",
        &[
            "-png",
            "-singlefile",
            "-scale-to",
            &EDGE.to_string(),
            "-f",
            &n,
            "-l",
            &n,
            "-",
        ],
        &bytes,
        16 * 1024 * 1024,
        deadline,
        cancelled,
    )?;
    Some(Page {
        bytes,
        number,
        pages,
        width,
        png,
    })
}

impl Page {
    fn viewer(&self, zoom: Zoom) -> Option<Viewer> {
        if !self.png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") {
            return None;
        }
        let w = u32::from_be_bytes(self.png.get(16..20)?.try_into().ok()?);
        let h = u32::from_be_bytes(self.png.get(20..24)?.try_into().ok()?);
        if w.max(h) > EDGE || w.min(h) < 1 {
            return None;
        }
        let aspect = w as f32 / h as f32;
        let natural_width = self.width * 96. / 72.;
        let cache = rune::ImageCache::new(Arc::new(|| {}));
        let image = cache.load_scaled(Arc::<[u8]>::from(self.png.as_slice()), EDGE as f32, 1.);
        Some(Viewer {
            page: self.number,
            ticket: None,
            collateral: None,
            sheets: vec![Sheet {
                drawing: None,
                image,
                number: self.number,
                aspect,
                natural_width,
            }],
            detail: None,
            layout: Some(Layout {
                aspect,
                natural_width,
                pages: self.pages,
                ..Default::default()
            }),
            status_pending: false,
            top: (self.number - 1) as f32,
            jump: super::next_jump(),
            ahead: 1,
            fetching: None,
            unavailable: Default::default(),
            shapes: [(self.number, aspect)].into(),
            awaiting_redraw: true,
            zoom,
            displayed_pct: std::cell::Cell::new(100),
        })
    }
}

enum Loaded {
    Pdf(Page),
    Grid(Option<Bytes>, table::Table),
}
struct Pending {
    rx: mpsc::Receiver<Loaded>,
    _alive: Arc<()>,
    deadline: Instant,
    number: u64,
}

#[derive(Default)]
pub(crate) struct Saved {
    bytes: Option<Bytes>,
    pending: Option<Pending>,
    pub viewer: Option<Viewer>,
    pub grid: Option<table::Table>,
}

impl Saved {
    #[cfg(test)]
    pub(crate) fn fixture(bytes: &[u8]) -> Self {
        let page = Page {
            bytes: Arc::new(bytes.to_vec()),
            number: 1,
            pages: 1,
            width: 612.,
            png: include_bytes!("../../../packaging/icons/32x32.png").to_vec(),
        };
        let viewer = page.viewer(Zoom::Auto).unwrap();
        viewer.sheets[0].image.wait().unwrap();
        Self {
            bytes: Some(page.bytes),
            viewer: Some(viewer),
            grid: None,
            pending: None,
        }
    }

    // Live report forms only receive an in-memory workbook or CSV bundle.
    // Ask may stage only this snapshot, never a path.
    pub(crate) fn preview(hex: String, csv: bool) -> Self {
        use bitcoin::hex::FromHex;
        let mut doc = Self::default();
        doc.load(1, move |_, cancelled| {
            let bytes = Vec::<u8>::from_hex(&hex).ok()?;
            if cancelled() {
                return None;
            }
            let grid = if csv {
                table::zip_bundle(&bytes)?
            } else {
                table::read(&bytes, false)?
            };
            Some(Loaded::Grid((!csv).then(|| Arc::new(bytes)), grid))
        });
        doc
    }

    pub(crate) fn attached(bytes: Bytes, name: &str) -> Self {
        let pdf = name.to_ascii_lowercase().ends_with(".pdf");
        let csv = name.to_ascii_lowercase().ends_with(".csv");
        let mut doc = Self::default();
        doc.load(1, move |deadline, cancelled| {
            if pdf {
                return Some(Loaded::Pdf(render(bytes, 1, deadline, cancelled)?));
            }
            if cancelled() {
                return None;
            }
            let grid = table::read(&bytes, csv)?;
            Some(Loaded::Grid(Some(bytes), grid))
        });
        doc
    }

    pub fn open(path: PathBuf) -> Option<Self> {
        // std::fs::canonicalize returns a verbatim drive path on Windows.
        // Match ImportEntry's DOS spelling without resolving any links here.
        #[cfg(windows)]
        let path = match path.components().next() {
            Some(std::path::Component::Prefix(p))
                if matches!(p.kind(), std::path::Prefix::VerbatimDisk(_)) =>
            {
                kassiber_paths::windows::python_resolved_path(&path)
            }
            _ => path,
        };
        if !kassiber_paths::core_storage::local_path(&path) {
            return None;
        }
        let mut doc = Self::default();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        doc.load(1, move |deadline, cancelled| {
            if ext.is_empty()
                && path
                    .file_name()?
                    .to_str()?
                    .starts_with("kassiber-austrian-e1kv-")
            {
                let manifest = snapshot(path.join("manifest.json"))?;
                let grid = table::bundle(&manifest, |name| {
                    if cancelled() || Instant::now() >= deadline {
                        return None;
                    }
                    snapshot(path.join(name))
                })?;
                return Some(Loaded::Grid(None, grid));
            }
            let bytes = snapshot(path)?;
            if cancelled() {
                return None;
            }
            match ext.as_str() {
                "csv" | "xlsx" => {
                    let grid = table::read(&bytes, ext == "csv")?;
                    Some(Loaded::Grid(Some(bytes), grid))
                }
                "zip" => Some(Loaded::Grid(None, table::zip_bundle(&bytes)?)),
                "pdf" => Some(Loaded::Pdf(render(bytes, 1, deadline, cancelled)?)),
                _ => None,
            }
        });
        Some(doc)
    }

    /// Only offer a snapshot that the viewer successfully displayed.
    pub fn attachment(&self) -> Option<&Bytes> {
        if self.grid.is_none() {
            self.viewer.as_ref().filter(|v| v.ready())?;
        }
        self.bytes.as_ref().or_else(|| {
            let g = self.grid.as_ref()?;
            g.sheets[g.selected].source.as_ref()
        })
    }

    pub fn member_name(&self) -> Option<&str> {
        let g = self.grid.as_ref()?;
        let sheet = &g.sheets[g.selected];
        sheet.source.as_ref().map(|_| sheet.name.as_str())
    }

    pub fn request(&mut self, number: u64) {
        if let Some(v) = &mut self.viewer {
            v.select(number, true);
            self.fill();
        }
    }

    fn fill(&mut self) {
        if self.pending.is_none()
            && let Some(number) = self.viewer.as_ref().and_then(Viewer::needed)
            && let Some(bytes) = self.bytes.clone()
        {
            self.load(number, move |deadline, cancelled| {
                Some(Loaded::Pdf(render(bytes, number, deadline, cancelled)?))
            });
        }
    }

    fn load(
        &mut self,
        number: u64,
        read: impl FnOnce(Instant, &dyn Fn() -> bool) -> Option<Loaded> + Send + 'static,
    ) {
        // A stalled filesystem must not leave an unbounded number of
        // readers behind if the user repeatedly closes and reopens tabs.
        use std::sync::atomic::{AtomicUsize, Ordering};
        static READERS: AtomicUsize = AtomicUsize::new(0);
        struct Slot;
        impl Drop for Slot {
            fn drop(&mut self) {
                READERS.fetch_sub(1, Ordering::Relaxed);
            }
        }
        if READERS
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                (n < 6).then_some(n + 1)
            })
            .is_err()
        {
            return;
        }
        let slot = Slot;
        let (tx, rx) = mpsc::channel();
        let alive = Arc::new(());
        let weak = Arc::downgrade(&alive);
        let deadline = Instant::now() + TIMEOUT;
        self.pending = Some(Pending {
            rx,
            _alive: alive,
            deadline,
            number,
        });
        let _ = std::thread::Builder::new().spawn(move || {
            let _slot = slot;
            let loaded = read(deadline, &|| weak.strong_count() == 0)?;
            tx.send(loaded).ok()
        });
    }

    pub fn loading(&self) -> bool {
        self.pending.is_some()
    }

    pub fn poll(&mut self, tx: &mut rune::Tx) -> bool {
        let mut changed = false;
        if let Some(p) = &self.pending {
            let page = match p.rx.try_recv() {
                Ok(page) => Some(page),
                Err(mpsc::TryRecvError::Empty) if Instant::now() < p.deadline => {
                    tx.wake_after(Duration::from_millis(32));
                    return self.viewer.as_mut().is_some_and(|v| v.poll(tx));
                }
                _ => None,
            };
            let number = p.number;
            self.pending = None;
            if let Some(Loaded::Grid(bytes, grid)) = page {
                self.bytes = bytes;
                self.grid = Some(grid);
            } else if let Some(Loaded::Pdf(page)) = page
                && let Some(mut loaded) = page.viewer(Zoom::Auto)
            {
                if let Some(v) = &mut self.viewer {
                    v.insert(loaded.sheets.remove(0));
                } else {
                    self.viewer = Some(loaded);
                    self.bytes = Some(page.bytes);
                }
            } else if let Some(v) = &mut self.viewer {
                v.unavailable.insert(number);
            }
            changed = true;
        }
        self.fill();
        if self.loading() {
            tx.wake_after(Duration::from_millis(32));
        }
        changed | self.viewer.as_mut().is_some_and(|v| v.poll(tx))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn snapshot_rejects_replaced_parent_and_non_pdf() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let path = root.join("reports");
        std::fs::create_dir(&path).unwrap();
        let file = path.join("kassiber-test.pdf");
        std::fs::write(&file, b"plain").unwrap();
        assert!(snapshot(file.clone()).is_none());
        std::fs::write(&file, b"%PDF-1.7").unwrap();
        assert!(snapshot(file.clone()).is_some());
        std::fs::rename(&path, root.join("moved")).unwrap();
        std::os::unix::fs::symlink(root.join("moved"), path).unwrap();
        assert!(snapshot(file).is_none());
    }

    #[test]
    #[ignore = "requires host Poppler and the platform document sandbox"]
    fn saved_pdf_pages_keep_the_clicked_bytes_and_zoom() {
        fn wait(doc: &mut Saved) -> &mut Viewer {
            let start = Instant::now();
            let mut tx = rune::Tx::default();
            while doc.loading()
                || doc
                    .viewer
                    .as_ref()
                    .is_some_and(|v| v.decoding() || v.needed().is_some())
            {
                assert!(start.elapsed() < TIMEOUT);
                std::thread::sleep(Duration::from_millis(15));
                doc.poll(&mut tx);
            }
            doc.viewer
                .as_mut()
                .filter(|v| v.ready())
                .expect("sandboxed document")
        }
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().canonicalize().unwrap().join("kassiber-test.pdf");
        std::fs::write(
            &path,
            include_bytes!("../../../../kassiber/tests/data/statement-10-pages.pdf"),
        )
        .unwrap();
        let mut doc = Saved::open(path.clone()).unwrap();
        let v = wait(&mut doc);
        assert_eq!(v.pages(), Some(10));
        assert_eq!(v.page(), 1);
        assert!(v.sheets.iter().any(|s| s.number == 2));
        v.select(2, false);
        let v = wait(&mut doc);
        assert!(v.sheets.iter().any(|s| s.number == 3));
        assert_eq!(v.step(true), 125);
        v.set_zoom(Zoom::Percent(200));
        std::fs::write(&path, b"replaced").unwrap();
        doc.request(10);
        let v = wait(&mut doc);
        assert_eq!(v.page(), 10);
        assert_eq!(v.sheets.len(), 2);
        assert!(v.sheets.iter().all(|s| s.number >= 9));
        assert!(v.zoom == Zoom::Percent(200));
        assert_eq!(
            doc.attachment().unwrap().as_slice(),
            include_bytes!("../../../../kassiber/tests/data/statement-10-pages.pdf")
        );
        doc.request(11);
        assert!(!doc.loading());
    }
}

#[cfg(all(test, windows))]
#[test]
fn saved_documents_reject_network_and_device_paths_before_loading() {
    for path in [
        r"\\server\share\report.csv",
        r"\\?\UNC\server\share\report.csv",
        r"\\.\C:\report.csv",
        r"\\?\C:\folder\..\report.csv",
    ] {
        assert!(Saved::open(path.into()).is_none());
    }
}
