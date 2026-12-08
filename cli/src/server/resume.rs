//! Keeps the windows that dropped while live, so that one reconnecting to the same serve resumes
//! its session instead of joining again.

/// The frames that answered a window's latest change, kept to send again when the socket
/// dropped before they arrived.
use crate::server::client::Client;
use std::collections::HashMap;

#[derive(Clone)]
pub struct Answered {
    pub seq: u64,
    pub frames: Vec<Vec<u8>>,
}

/// The windows that dropped while live, which a window reconnecting to this serve can resume
/// instead of joining again. A session names this serve as well as the window, so a window that
/// reconnects to a restarted serve joins from the start.
pub struct Resumable {
    serving: String,
    dropped: HashMap<String, Dropped>,
}

pub struct Dropped {
    pub number: u32,
    pub answered: Option<Answered>,
}

impl Resumable {
    /// Starts a store whose sessions name this serve by its process and the time it started.
    pub fn new() -> Resumable {
        let started = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        Resumable {
            serving: format!("{:x}-{started:x}", std::process::id()),
            dropped: HashMap::new(),
        }
    }

    /// The session a window's welcome names, by its number.
    pub fn session(&self, number: u32) -> String {
        format!("{}.{number}", self.serving)
    }

    /// Keeps a window whose socket closed, when it had joined, so that it may resume.
    pub fn keep(&mut self, client: Client) {
        if let Some(dropped) = client.dropped() {
            self.dropped.insert(self.session(dropped.number), dropped);
        }
    }

    /// Takes a dropped window's session out of the store, for a window that resumes it.
    pub fn take(&mut self, session: &str) -> Option<Dropped> {
        self.dropped.remove(session)
    }
}
