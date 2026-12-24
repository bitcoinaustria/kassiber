//! Desktop exchange reads have three stages. Resolve on the foreground
//! book, fetch on a worker with no database or passphrase, then finish on
//! the original book. A worker cannot publish anything on its own.
use super::*;
use kassiber_net::Consent;
use kassiber_wallets::file_import::{
    assets::Scope,
    exchange_api::{self, desktop},
};
use std::{
    sync::Arc,
    thread::{self, JoinHandle, ThreadId},
};

type ResultRow = Result<Value, AppError>;
type Finish = Box<dyn FnOnce(&mut RealBook, ReadEnd) -> ResultRow + Send>;
type Fetch = Box<dyn FnOnce() + Send>;

pub(super) enum ReadEnd {
    Ready,
    Failed(AppError),
    /// Retiring the book must skip publication, including sync receipts.
    Retired,
}

/// At most one grant is live, also when Coinos discovery moves from
/// checking the key to reading the payments. Cancellation wins a race
/// against minting a later grant.
#[derive(Clone, Default)]
pub(super) struct Grant {
    state: Arc<Mutex<GrantState>>,
    progress: exchange_api::ExchangeProgress,
}
#[derive(Default)]
struct GrantState {
    current: Option<(Consent, kassiber_net::Cancel)>,
    closed: bool,
}
impl Grant {
    pub(super) fn mint(&self, route: &exchange_api::Route) -> Option<Consent> {
        self.mint_request(route.request(), route.cancellation(self.progress.clone()))
    }
    pub(super) fn mint_request(
        &self,
        request: &kassiber_net::Request,
        cancel: kassiber_net::Cancel,
    ) -> Option<Consent> {
        let mut state = self.state.lock().ok()?;
        if state.closed {
            return None;
        }
        let consent = Consent::explicit_trigger(request);
        if let Some((old, socket)) = state.current.replace((consent.clone(), cancel)) {
            old.revoke();
            socket.cancel();
        }
        Some(consent)
    }
    fn close(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.closed = true;
        if let Some((grant, socket)) = state.current.take() {
            grant.revoke();
            socket.cancel();
        }
    }
}

/// The writer may have waited while another process switched profiles.
/// Check the ids that passed daemon preflight against the actual target.
fn verify_target(
    expected: Option<&BookContext>,
    workspace: &str,
    profile: &str,
) -> Result<(), AppError> {
    if expected.is_some_and(|scope| scope.workspace_id != workspace || scope.profile_id != profile)
    {
        return Err(AppError::new(
            "stale_context",
            "The active book changed before connection setup",
        )
        .retryable(true)
        .with_hint("Return to the original book and restart this input step."));
    }
    Ok(())
}

pub(super) fn selected_scope(
    conn: &Connection,
    expected: Option<&BookContext>,
) -> Result<(String, String), AppError> {
    let (workspace, profile) = kassiber_setup::references::scope(conn, &dict::<&str>([]))?;
    let id = |v: &Value| {
        kassiber_envelope::py_str(kassiber_envelope::get(v, "id").unwrap_or(&Value::Null))
    };
    let (workspace, profile) = (id(&workspace), id(&profile));
    verify_target(expected, &workspace, &profile)?;
    Ok((workspace, profile))
}

pub(super) fn save_scope(
    lock: &kassiber_store::WriteLock<'_>,
    expected: Option<&BookContext>,
) -> Result<(String, String), AppError> {
    selected_scope(lock.conn(), expected)
}

/// A change to another wallet is harmless. A change to this source is not.
#[derive(Clone, Default)]
pub(super) struct Source {
    pub profile: Option<String>,
    pub backend: Option<(String, serde_json::Value)>,
    pub wallet: Option<(String, Scope)>,
}

impl Source {
    /// Tests may run before a profile exists. Bind even that empty selection
    /// so a second process cannot change books underneath a setup read.
    pub(super) fn setup(book: &RealBook, expected: Option<&BookContext>) -> Result<Self, AppError> {
        let active = book.context()?;
        verify_target(expected, &active.workspace_id, &active.profile_id)?;
        Ok(Self {
            profile: Some(active.profile_id),
            ..Self::default()
        })
    }

    pub(super) fn current(&self, book: &RealBook) -> Result<bool, AppError> {
        if let Some(profile) = &self.profile {
            let selected = if profile.is_empty() {
                book.context()?.profile_id
            } else {
                book.exchange_profile()?
            };
            if &selected != profile {
                return Ok(false);
            }
            if let Some((id, scope)) = &self.wallet {
                let target = desktop::sync_target(book.conn()?, profile, id)?;
                if target.id != *id
                    || target.backend.as_ref() != self.backend.as_ref().map(|(name, _)| name)
                    || Scope::of_wallet(book.conn()?, id)? != *scope
                {
                    return Ok(false);
                }
            }
        }
        if let Some((name, config)) = &self.backend {
            return Ok(&book.exchange_backend(name)? == config);
        }
        Ok(true)
    }
}

/// Only the fetch closure crosses the thread boundary. The completion
/// (including any setup rollback state) stays with the open book.
pub(super) enum Step {
    Ready(Value),
    Read {
        grant: Grant,
        source: Source,
        fetch: Fetch,
        finish: Finish,
    },
}

impl Step {
    pub(super) fn read<T: Send + 'static>(
        source: Source,
        grant: Grant,
        fetch: impl FnOnce(&Grant) -> Result<T, AppError> + Send + 'static,
        finish: impl FnOnce(&mut RealBook, Result<T, AppError>) -> ResultRow + Send + 'static,
    ) -> Self {
        let worker = grant.clone();
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        Self::Read {
            grant,
            source,
            fetch: Box::new(move || {
                let _ = send.send(fetch(&worker));
            }),
            finish: Box::new(move |book, end| {
                let result = match end {
                    ReadEnd::Ready => receive.try_recv().unwrap_or_else(|_| {
                        Err(AppError::new("internal_error", "The exchange read failed"))
                    }),
                    ReadEnd::Failed(error) => Err(error),
                    ReadEnd::Retired => {
                        return Err(AppError::new(
                            "cancelled",
                            "The exchange read was cancelled",
                        ));
                    }
                };
                finish(book, result)
            }),
        }
    }

    /// Keep a saved connection reachable when its first sync fails,
    /// including a failure to prepare the read or start its thread.
    pub(super) fn after_save(
        book: &mut RealBook,
        step: Result<Self, AppError>,
        done: impl FnOnce(&mut RealBook, ResultRow, bool) -> ResultRow + Send + 'static,
    ) -> Result<Self, AppError> {
        match step {
            Err(error) => done(book, Err(error), true).map(Self::Ready),
            Ok(Self::Ready(value)) => done(book, Ok(value), true).map(Self::Ready),
            Ok(Self::Read {
                grant,
                source,
                fetch,
                finish,
            }) => {
                let before = book.revision().ok().flatten();
                Ok(Self::Read {
                    grant,
                    source,
                    fetch,
                    finish: Box::new(move |book, end| {
                        // data_version alone misses edits on this connection.
                        let unchanged = matches!(end, ReadEnd::Ready)
                            && before.is_some()
                            && book.revision().ok().flatten() == before;
                        let result = finish(book, end);
                        done(book, result, unchanged)
                    }),
                })
            }
        }
    }

    /// Non-daemon services run the same stages inline.
    pub(super) fn run(self, book: &mut RealBook) -> ResultRow {
        match self {
            Self::Ready(value) => Ok(value),
            Self::Read {
                grant,
                fetch,
                finish,
                ..
            } => {
                fetch();
                let result = finish(book, ReadEnd::Ready);
                grant.close();
                result
            }
        }
    }

    pub(super) fn start(self, book: &mut RealBook) -> Result<ConnectionReply, AppError> {
        let Self::Read {
            grant,
            source,
            fetch,
            finish,
        } = self
        else {
            return self.run(book).map(ConnectionReply::Ready);
        };
        let started = book.revision().and_then(|revision| {
            // A save and the first sync are separate stages. A switch
            // between them must stop even the first network request.
            if !source.current(book)? {
                return Err(exchange_api::source_changed());
            }
            let task = thread::Builder::new()
                .name("kassiber-exchange-read".into())
                .spawn(fetch)
                .map_err(|_| {
                    AppError::new("internal_error", "Could not start the exchange read")
                })?;
            Ok((task, revision))
        });
        let (task, revision) = match started {
            Ok(active) => active,
            Err(error) => {
                grant.close();
                return finish(book, ReadEnd::Failed(error)).map(ConnectionReply::Ready);
            }
        };
        let id = task.thread().id();
        let progress = grant.progress.clone();
        book.connection_reads.insert(
            id,
            Active {
                grant: RevokeOnDrop(grant),
                source,
                revision,
                task,
                finish,
                interrupted: None,
            },
        );
        Ok(ConnectionReply::Reading(id, progress))
    }
}

/// If the book is dropped unexpectedly the worker still loses its grant.
struct RevokeOnDrop(Grant);

impl Drop for RevokeOnDrop {
    fn drop(&mut self) {
        self.0.close();
    }
}

pub(super) struct Active {
    grant: RevokeOnDrop,
    source: Source,
    revision: Option<String>,
    task: JoinHandle<()>,
    finish: Finish,
    interrupted: Option<AppError>,
}

impl Active {
    pub(super) fn interrupt(&mut self, reason: AppError) {
        self.grant.0.close();
        self.interrupted.get_or_insert(reason);
    }
}

impl RealBook {
    pub(super) fn exchange_backend(&self, name: &str) -> Result<serde_json::Value, AppError> {
        let mut backends = self.backends.clone();
        backends.merge(self.conn()?)?;
        backends.resolve_configured(self.conn()?, Some(name))
    }

    pub(super) fn reading_wallet(&self, wallet: &str) -> bool {
        self.connection_reads
            .values()
            .any(|r| r.source.wallet.as_ref().is_some_and(|(id, _)| id == wallet))
    }

    pub(super) fn end_read(&mut self, id: ThreadId, mode: FinishRead) -> Option<ResultRow> {
        if mode == FinishRead::Cancel {
            // Revoke all before joining the first, even if an HTTP response
            // already in flight still has to time out.
            for read in self.connection_reads.values() {
                read.grant.0.close();
            }
        }
        let Some(mut read) = self.connection_reads.remove(&id) else {
            return Some(Err(exchange_api::source_changed()));
        };
        if mode == FinishRead::Poll && !read.task.is_finished() {
            if read.interrupted.is_none()
                && (read.source.profile.is_some() || read.source.backend.is_some())
            {
                let current = self.revision().is_ok_and(|now| {
                    if read.revision == now {
                        return true;
                    }
                    read.revision = now;
                    read.source.current(self).unwrap_or(false)
                });
                if !current {
                    read.interrupt(exchange_api::source_changed());
                }
            }
            // Even a cancelled socket may still be unwinding. Never wait
            // on a provider in the foreground during normal polling.
            self.connection_reads.insert(id, read);
            return None;
        }
        let _ = read.task.join();
        // Even when retiring the book, after_save must return the already
        // committed wallets and any outstanding Coinos refresh targets.
        let end = match read.interrupted {
            _ if mode == FinishRead::Cancel => ReadEnd::Retired,
            Some(reason) => ReadEnd::Failed(reason),
            None if read.source.current(self).unwrap_or(false) => ReadEnd::Ready,
            None => ReadEnd::Failed(exchange_api::source_changed()),
        };
        Some((read.finish)(self, end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_rechecks_the_daemons_scope_after_acquiring_the_writer() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT);
             CREATE TABLE workspaces(id TEXT PRIMARY KEY,label TEXT);
             CREATE TABLE profiles(id TEXT PRIMARY KEY,workspace_id TEXT,label TEXT);
             INSERT INTO settings VALUES ('context_workspace','w'),('context_profile','p');
             INSERT INTO workspaces VALUES ('w','Main');
             INSERT INTO profiles VALUES ('p','w','First'),('q','w','Second');",
        )
        .unwrap();
        let expected = BookContext {
            workspace_id: "w".into(),
            profile_id: "p".into(),
            ..BookContext::default()
        };
        let (workspace, profile) = selected_scope(&conn, Some(&expected)).unwrap();
        assert_eq!((workspace.as_str(), profile.as_str()), ("w", "p"));
        // The exact interleaving between daemon preflight and the save.
        conn.execute(
            "UPDATE settings SET value='q' WHERE key='context_profile'",
            [],
        )
        .unwrap();
        let lock = kassiber_store::WriteLock::begin(&conn, "setup").unwrap();
        assert_eq!(
            save_scope(&lock, Some(&expected)).unwrap_err().code,
            "stale_context"
        );
        assert_eq!(save_scope(&lock, None).unwrap().1, "q");
    }
}
