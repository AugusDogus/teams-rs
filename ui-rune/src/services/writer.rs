//! The live windows share one ordered disk writer. Keep the latest
//! transcript available to a chat reopened before its save completes.
//! The owner drains the queue before releasing the live lock.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;

use teams_model::{MessageVm, SidebarSnapshot};

use super::Cache;

#[derive(serde::Serialize)]
#[serde(untagged)]
pub(crate) enum Snapshot {
    Sidebar(SidebarSnapshot),
    Messages(Vec<MessageVm>),
    Threads(HashMap<String, Vec<MessageVm>>),
    Horizons(HashMap<String, i64>),
}

type Job = Box<dyn FnOnce() + Send>;

#[derive(Clone)]
pub(crate) struct Writer {
    queue: mpsc::SyncSender<Option<Job>>,
    pending: Arc<Mutex<HashMap<String, Arc<Snapshot>>>>,
}

impl Writer {
    pub fn start() -> std::io::Result<(Self, JoinHandle<()>)> {
        // Bound the memory held by large transcripts if the disk stalls.
        let (queue, work) = mpsc::sync_channel::<Option<Job>>(32);
        let thread = std::thread::Builder::new().name("teams-store".into()).spawn(move || {
            while let Ok(Some(write)) = work.recv() {
                write();
            }
        })?;
        Ok((Self { queue, pending: Default::default() }, thread))
    }

    pub fn finish(self, thread: JoinHandle<()>) -> Result<(), String> {
        let _ = self.queue.send(None);
        thread.join().map_err(|_| "The storage thread stopped early. Recent changes may not have been saved.".to_owned())
    }

    pub fn submit(&self, write: impl FnOnce() + Send + 'static) {
        if let Err(mpsc::SendError(Some(write))) = self.queue.send(Some(Box::new(write))) {
            log::error!("storage thread stopped, writing synchronously");
            write();
        }
    }

    pub fn pending(&self, name: &str) -> Option<Arc<Snapshot>> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).get(name).cloned()
    }

    pub fn save(&self, mut cache: Cache, name: String, value: Snapshot) {
        let pending = self.pending.clone();
        {
            let mut files = pending.lock().unwrap_or_else(|e| e.into_inner());
            if files.insert(name.clone(), Arc::new(value)).is_some() {
                // The existing job will pick up the replacement, even if
                // it is already writing the previous version.
                return;
            }
        }
        self.submit(move || loop {
            let value = pending.lock().unwrap_or_else(|e| e.into_inner())[&name].clone();
            if let Err(error) = cache.save(&name, &*value) {
                log::warn!("cache: {name} not saved: {error}");
            }
            let mut files = pending.lock().unwrap_or_else(|e| e.into_inner());
            if Arc::ptr_eq(&files[&name], &value) {
                files.remove(&name);
                break;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latest_snapshot_is_readable_during_a_write_and_drained_before_exit() -> Result<(), String> {
        let (writer, thread) = Writer::start().map_err(|e| e.to_string())?;
        let (release, wait) = mpsc::channel();
        writer.submit(move || { let _ = wait.recv(); });
        for time in [1, 2] {
            writer.save(Cache::Fixtures(Default::default()), "test".into(), Snapshot::Horizons(HashMap::from([("chat".into(), time)])));
        }
        let latest = writer.pending("test");
        assert!(matches!(latest.as_deref(), Some(Snapshot::Horizons(h)) if h["chat"] == 2));
        let sibling = writer.clone();
        release.send(()).map_err(|e| e.to_string())?;
        writer.finish(thread)?;
        assert!(sibling.pending("test").is_none());
        Ok(())
    }
}
