//! Shared with the desktop picker. A cloud tag can narrow local trust
//! even when the OpenAI-compatible listing only supplies an ID.

/// Ollama accepts both a cloud tag and a size tag ending in "-cloud".
/// An unmarked name says nothing about whether a proxy forwards requests.
pub fn cloud_tagged(id: &str) -> bool {
    let id = id.trim().to_ascii_lowercase();
    let id = id.strip_suffix(":latest").unwrap_or(&id);
    id.ends_with(":cloud") || id.ends_with("-cloud")
}
