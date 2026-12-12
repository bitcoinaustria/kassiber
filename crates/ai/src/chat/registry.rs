//! `ActiveAiChats` (`kassiber/daemon.py:878`): the daemon's RAM-only
//! registry of running chats, their cancel handles and consent queues, early
//! cancels, and provider session cursors.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use kassiber_envelope::py_str;
use kassiber_pyjson::Value;

use crate::consent::{ConsentState, SessionAllows, SESSION_ALLOWS_MAX};

/// `PENDING_AI_CANCEL_TTL_SECONDS`: how long a cancel that arrived before
/// its chat is held.
pub const PENDING_CANCEL_TTL: Duration = Duration::from_secs(30);

/// `MAX_PENDING_AI_CANCELS`.
pub const MAX_PENDING_CANCELS: usize = 128;

/// Stops a turn's provider client from another thread: closes the socket
/// or ends the broker, and revokes the turn's network consent.
pub type CancelHandler = Arc<dyn Fn() + Send + Sync>;

/// `ActiveAiChat`: one running chat.
pub struct ActiveChat {
    pub cancelled: AtomicBool,
    pub consent: ConsentState,
    handler: Mutex<Option<CancelHandler>>,
}

impl ActiveChat {
    fn new(allow_session: SessionAllows) -> Self {
        ActiveChat {
            cancelled: AtomicBool::new(false),
            consent: ConsentState::new(allow_session),
            handler: Mutex::new(None),
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

#[derive(Default)]
struct State {
    chats: HashMap<String, Arc<ActiveChat>>,
    pending: HashMap<String, Instant>,
    /// `(chat session id, provider name)` → `(cursor, history fingerprint)`.
    provider_sessions: HashMap<(String, String), (String, String)>,
    /// Tools the user allowed for a whole chat session, in memory only,
    /// least recently used first.
    session_allows: Vec<(String, SessionAllows)>,
    /// History fingerprint → the note of a turn that ran out of rounds
    /// (`resume.rs`), oldest first, at most `resume::MAX_NOTES`.
    /// None marks conflicting outcomes for indistinguishable histories.
    cut_off_notes: Vec<(String, Option<String>)>,
}

/// `_session_allows_locked(session_id)`: the session's set, most recently
/// used, keeping at most `SESSION_ALLOWS_MAX` sessions.
fn session_allows(state: &mut State, session_id: &str) -> SessionAllows {
    let allowed = match state
        .session_allows
        .iter()
        .position(|(id, _)| id == session_id)
    {
        Some(at) => state.session_allows.remove(at).1,
        None => SessionAllows::default(),
    };
    state
        .session_allows
        .push((session_id.to_owned(), Arc::clone(&allowed)));
    while state.session_allows.len() > SESSION_ALLOWS_MAX {
        state.session_allows.remove(0);
    }
    allowed
}

/// The registry. One per daemon; clones share it.
#[derive(Clone, Default)]
pub struct ActiveChats {
    state: Arc<Mutex<State>>,
}

/// `_request_id_registry_key(request_id)`: `None` for a missing or null id
/// and the empty string; `str(request_id)` otherwise.
pub fn registry_key(request_id: Option<&Value>) -> Option<String> {
    match request_id {
        None | Some(Value::Null) => None,
        Some(Value::Str(text)) if text.code_points().next().is_none() => None,
        Some(value) => Some(py_str(value)),
    }
}

impl ActiveChats {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// `remember_session_allows(session_id, allowed)`: keep a finished
    /// answer's chat-wide allows for the chat's next turn.
    pub fn remember_session_allows(&self, session_id: Option<&str>, allowed: &HashSet<String>) {
        let Some(session_id) = session_id.filter(|id| !id.is_empty()) else {
            return;
        };
        if allowed.is_empty() {
            return;
        }
        let set = session_allows(&mut self.lock(), session_id);
        set.lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .extend(allowed.iter().cloned());
    }

    /// `register(request_id, session_id=...)`: a held cancel for this key
    /// starts the chat cancelled; a known chat session lends its allows.
    pub fn register(&self, key: Option<&str>, session_id: Option<&str>) -> Arc<ActiveChat> {
        let allowed = match session_id.filter(|id| !id.is_empty()) {
            Some(session_id) => session_allows(&mut self.lock(), session_id),
            None => SessionAllows::default(),
        };
        let chat = Arc::new(ActiveChat::new(allowed));
        let Some(key) = key else {
            return chat;
        };
        let now = Instant::now();
        let mut state = self.lock();
        prune(&mut state, now);
        if let Some(deadline) = state.pending.remove(key) {
            if deadline >= now {
                chat.cancelled.store(true, Ordering::SeqCst);
            }
        }
        state.chats.insert(key.to_owned(), Arc::clone(&chat));
        chat
    }

    /// `unregister(key, chat)`: only this chat, not a later one under the
    /// same key.
    pub fn unregister(&self, key: Option<&str>, chat: &Arc<ActiveChat>) {
        let Some(key) = key else {
            return;
        };
        let mut state = self.lock();
        if state
            .chats
            .get(key)
            .is_some_and(|current| Arc::ptr_eq(current, chat))
        {
            state.chats.remove(key);
        }
    }

    /// `cancel(target_request_id)`: `(cancelled, queued)`.
    pub fn cancel(&self, target: &str) -> (bool, bool) {
        let now = Instant::now();
        let mut handler = None;
        let chat = {
            let mut state = self.lock();
            prune(&mut state, now);
            match state.chats.get(target).cloned() {
                Some(chat) => {
                    chat.cancelled.store(true, Ordering::SeqCst);
                    chat.consent.notify_cancelled();
                    handler = chat
                        .handler
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .clone();
                    Some(chat)
                }
                None => {
                    state
                        .pending
                        .insert(target.to_owned(), now + PENDING_CANCEL_TTL);
                    trim(&mut state);
                    None
                }
            }
        };
        if let Some(handler) = handler {
            handler();
        }
        if chat.is_some() {
            (true, false)
        } else {
            (false, true)
        }
    }

    /// `set_cancel_handler(chat, handler)`: a chat cancelled before its
    /// client existed is stopped as soon as the handler arrives.
    pub fn set_cancel_handler(&self, chat: &ActiveChat, handler: Option<CancelHandler>) {
        let already = {
            let _state = self.lock();
            *chat.handler.lock().unwrap_or_else(|p| p.into_inner()) = handler.clone();
            chat.is_cancelled()
        };
        if already {
            if let Some(handler) = handler {
                handler();
            }
        }
    }

    /// `provider_session(...)`: the cursor recorded for this chat session
    /// and provider, only while the visible history is the one it saw. A
    /// request with no resumable branch (`None`) resumes nothing.
    pub fn provider_session(
        &self,
        chat_session_id: Option<&str>,
        provider: &str,
        fingerprint: Option<&str>,
    ) -> Option<String> {
        let chat_session_id = chat_session_id.filter(|id| !id.is_empty())?;
        let fingerprint = fingerprint?;
        let state = self.lock();
        let (cursor, recorded) = state
            .provider_sessions
            .get(&(chat_session_id.to_owned(), provider.to_owned()))?;
        (recorded.as_str() == fingerprint).then(|| cursor.clone())
    }

    /// `remember_provider_session(...)`.
    pub fn remember_provider_session(
        &self,
        chat_session_id: Option<&str>,
        provider: &str,
        cursor: Option<&str>,
        fingerprint: &str,
    ) {
        let (Some(chat_session_id), Some(cursor)) = (
            chat_session_id.filter(|id| !id.is_empty()),
            cursor.filter(|cursor| !cursor.is_empty()),
        ) else {
            return;
        };
        self.lock().provider_sessions.insert(
            (chat_session_id.to_owned(), provider.to_owned()),
            (cursor.to_owned(), fingerprint.to_owned()),
        );
    }

    /// Keeps the note of a turn that ran out of rounds for the chat's next
    /// turn, bound to the visible history it ended with.
    pub fn remember_cut_off(&self, fingerprint: &str, note: String) {
        let mut state = self.lock();
        // Two callers of one saved chat may have sent the same visible text
        // with different files. Never pick one caller's outcomes by recency.
        let mut note = Some(note);
        if let Some(i) = state
            .cut_off_notes
            .iter()
            .position(|(key, _)| key == fingerprint)
        {
            if state.cut_off_notes.remove(i).1 != note {
                note = None;
            }
        }
        state.cut_off_notes.push((fingerprint.to_owned(), note));
        let over = state
            .cut_off_notes
            .len()
            .saturating_sub(super::resume::MAX_NOTES);
        state.cut_off_notes.drain(..over);
    }

    /// The note of the cut-off turn this history continues, if one is kept.
    /// Not consumed: a retried turn over the same history reads it again.
    pub fn cut_off_note(&self, fingerprint: Option<&str>) -> Option<String> {
        let fingerprint = fingerprint?;
        self.lock()
            .cut_off_notes
            .iter()
            .find(|(known, _)| known == fingerprint)
            .and_then(|(_, note)| note.clone())
    }

    /// `record_consent(target_request_id, call_id, decision)`.
    pub fn record_consent(&self, target: &str, call_id: &str, decision: &str) -> bool {
        let chat = self.lock().chats.get(target).cloned();
        chat.is_some_and(|chat| chat.consent.record(call_id, decision))
    }

    /// `set_permission_mode(target_request_id, mode)`: the calls the new mode
    /// releases, or `None` when no such chat runs.
    pub fn set_permission_mode(&self, target: &str, mode: &str) -> Option<Vec<String>> {
        let chat = self.lock().chats.get(target).cloned()?;
        Some(chat.consent.set_permission_mode(mode))
    }

    /// Whether any chat is registered (the daemon polls its task queue
    /// while one is).
    pub fn is_empty(&self) -> bool {
        self.lock().chats.is_empty()
    }
}

fn prune(state: &mut State, now: Instant) {
    state.pending.retain(|_, deadline| *deadline > now);
}

/// `_trim_pending_locked`: drop the earliest deadlines past the cap.
fn trim(state: &mut State) {
    while state.pending.len() > MAX_PENDING_CANCELS {
        let Some(oldest) = state
            .pending
            .iter()
            .min_by_key(|(_, deadline)| **deadline)
            .map(|(key, _)| key.clone())
        else {
            break;
        };
        state.pending.remove(&oldest);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn cut_off_notes_are_bound_to_their_history_and_bounded() {
        let chats = ActiveChats::default();
        assert_eq!(chats.cut_off_note(None), None);
        chats.remember_cut_off("h1", "first".into());
        chats.remember_cut_off("h1", "first".into());
        assert_eq!(chats.cut_off_note(Some("h1")).as_deref(), Some("first"));
        chats.remember_cut_off("h1", "again".into());
        chats.remember_cut_off("h1", "again".into());
        assert_eq!(chats.cut_off_note(Some("h1")), None);
        assert_eq!(chats.cut_off_note(Some("h2")), None);
        for n in 0..super::super::resume::MAX_NOTES {
            chats.remember_cut_off(&format!("x{n}"), n.to_string());
        }
        // The oldest went first; a lookup does not consume one.
        assert_eq!(chats.cut_off_note(Some("h1")), None);
        assert_eq!(chats.cut_off_note(Some("x0")).as_deref(), Some("0"));
        assert_eq!(chats.cut_off_note(Some("x0")).as_deref(), Some("0"));
    }

    #[test]
    fn an_early_cancel_is_held_and_starts_the_chat_cancelled() {
        let chats = ActiveChats::default();
        assert_eq!(chats.cancel("chat-early"), (false, true));
        let chat = chats.register(Some("chat-early"), None);
        assert!(chat.is_cancelled());
        // Held once: a second chat under the key starts normally.
        let again = chats.register(Some("chat-early"), None);
        assert!(!again.is_cancelled());
        // A chat without a key is never registered.
        let anonymous = chats.register(None, None);
        assert!(!anonymous.is_cancelled());
        assert_eq!(chats.cancel("other"), (false, true));
    }

    #[test]
    fn held_cancels_are_capped_at_128() {
        let chats = ActiveChats::default();
        for index in 0..200 {
            chats.cancel(&format!("chat-{index}"));
        }
        assert_eq!(chats.lock().pending.len(), MAX_PENDING_CANCELS);
        // The earliest went first.
        assert!(!chats.register(Some("chat-0"), None).is_cancelled());
        assert!(chats.register(Some("chat-199"), None).is_cancelled());
    }

    #[test]
    fn cancel_runs_the_handler_and_late_handlers_run_at_once() {
        let chats = ActiveChats::default();
        let calls = Arc::new(AtomicUsize::new(0));
        let chat = chats.register(Some("chat-1"), None);
        let counter = Arc::clone(&calls);
        chats.set_cancel_handler(
            &chat,
            Some(Arc::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            })),
        );
        assert_eq!(chats.cancel("chat-1"), (true, false));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let counter = Arc::clone(&calls);
        chats.set_cancel_handler(
            &chat,
            Some(Arc::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            })),
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        chats.unregister(Some("chat-1"), &chat);
        assert!(chats.is_empty());
    }

    #[test]
    fn provider_resume_cursor_is_bound_to_the_visible_chat_branch() {
        let chats = ActiveChats::default();
        chats.remember_provider_session(Some("s1"), "codex", Some("cursor-1"), "fp-a");
        assert_eq!(
            chats
                .provider_session(Some("s1"), "codex", Some("fp-a"))
                .as_deref(),
            Some("cursor-1")
        );
        assert_eq!(
            chats.provider_session(Some("s1"), "codex", Some("fp-b")),
            None
        );
        assert_eq!(
            chats.provider_session(Some("s1"), "claude", Some("fp-a")),
            None
        );
        assert_eq!(chats.provider_session(None, "codex", Some("fp-a")), None);
        // A request of another shape resumes nothing.
        assert_eq!(chats.provider_session(Some("s1"), "codex", None), None);
        chats.remember_provider_session(None, "codex", Some("cursor-2"), "fp-a");
        chats.remember_provider_session(Some("s1"), "codex", None, "fp-c");
        assert_eq!(
            chats
                .provider_session(Some("s1"), "codex", Some("fp-a"))
                .as_deref(),
            Some("cursor-1")
        );
    }

    #[test]
    fn registry_keys_follow_python_str() {
        assert_eq!(registry_key(None), None);
        assert_eq!(registry_key(Some(&Value::Null)), None);
        assert_eq!(registry_key(Some(&crate::pyval::s(""))), None);
        assert_eq!(
            registry_key(Some(&crate::pyval::s("chat-1"))).as_deref(),
            Some("chat-1")
        );
        assert_eq!(
            registry_key(Some(&Value::Int(7.into()))).as_deref(),
            Some("7")
        );
        assert_eq!(
            registry_key(Some(&Value::Bool(true))).as_deref(),
            Some("True")
        );
    }
}
