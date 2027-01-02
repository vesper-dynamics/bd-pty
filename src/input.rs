//! Input on its way to the child, which may not be reading it yet.
//!
//! Writing never waits for the child. What the kernel does not take at once is
//! kept in order and written by a thread that exists only while input waits.
use crate::{Error, unix_pty};
use rustix::fd::OwnedFd;
use std::{
    collections::VecDeque,
    io,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::Duration,
};

/// Most input kept for a child that is not reading.
const LIMIT: usize = 16 << 20;

/// How often a stalled terminal is tried again without being told to.
const RETRY: Duration = Duration::from_millis(100);

/// Cloneable handle that sends keyboard, paste and protocol bytes to the child.
#[derive(Clone)]
pub struct PtyWriter {
    shared: Arc<Shared>,
}

struct Shared {
    master: OwnedFd,
    closed: Arc<OwnedFd>,
    queue: Mutex<Queue>,
}

#[derive(Default)]
struct Queue {
    waiting: VecDeque<u8>,
    has_thread: bool,
}

impl PtyWriter {
    pub(crate) fn new(master: OwnedFd, closed: Arc<OwnedFd>) -> Self {
        Self {
            shared: Arc::new(Shared {
                master,
                closed,
                queue: Mutex::default(),
            }),
        }
    }

    /// Send all bytes in order, without waiting for the child to read them.
    /// Concurrent writes do not interleave.
    ///
    /// A single byte that the terminal turns into a signal, such as Ctrl+C, first
    /// discards the input that is still unread. The kernel does the same once it
    /// sees the byte, but it would not see it behind input nobody reads. For a
    /// program that reads Ctrl+C as a key, it keeps its place.
    ///
    /// # Errors
    /// [`Error::InputFull`] if too much is already waiting; nothing is then sent.
    /// [`Error::Io`] once the terminal is closed.
    pub fn write(&self, bytes: &[u8]) -> Result<(), Error> {
        let mut queue = self.shared.queue();
        if let [byte] = bytes
            && let Some(discards) = unix_pty::signal_key(&self.shared.master, *byte)
            && (discards || !queue.waiting.is_empty())
        {
            queue.waiting.clear();
            // This fails only on a closed terminal, which writing reports below.
            let _ = unix_pty::discard_input(&self.shared.master);
        }
        if bytes.len() > LIMIT - queue.waiting.len() {
            return Err(Error::InputFull);
        }
        queue.waiting.extend(bytes);
        self.shared
            .advance(&mut queue)
            .map_err(Error::io("write to the terminal"))?;
        if !queue.waiting.is_empty() && !queue.has_thread {
            let shared = Arc::clone(&self.shared);
            thread::Builder::new()
                .name("bd-pty-input".into())
                .spawn(move || shared.drain())
                .map_err(Error::io("start the input thread"))?;
            queue.has_thread = true;
        }
        Ok(())
    }
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Write what the kernel takes now. A closed terminal empties the queue.
    fn advance(&self, queue: &mut Queue) -> io::Result<()> {
        while !queue.waiting.is_empty() {
            match unix_pty::write_some(&self.master, queue.waiting.as_slices().0) {
                Ok(0) => break,
                Ok(written) => drop(queue.waiting.drain(..written)),
                Err(error) => {
                    queue.waiting.clear();
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    /// Write waiting input until none is left or the session ends.
    fn drain(&self) {
        loop {
            let open = unix_pty::wait_writable(&self.master, &self.closed, RETRY);
            let mut queue = self.queue();
            if !open || self.advance(&mut queue).is_err() {
                queue.waiting.clear();
            }
            if queue.waiting.is_empty() {
                queue.has_thread = false;
                return;
            }
        }
    }
}
