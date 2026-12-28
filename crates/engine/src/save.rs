//! Verified .lys persistence. A worker owns a frozen archive, never a session.
//! The UI polls for completion and the engine acknowledges only the written revision.
use crate::io::Stamp;
use crate::{EditContext, EngineError, Result, Session, archive::Archive, cmd, file_access, io, now_secs};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::time::Instant;

#[derive(Clone, Debug, Default, Deserialize)]
pub struct SaveRequest {
    pub path: Option<String>,
    #[serde(default)]
    pub overwrite: bool,
}

impl SaveRequest {
    pub fn save_as(path: String) -> Self {
        Self { path: Some(path), overwrite: false }
    }
    pub(crate) fn decode(p: &Value) -> Result<Self> {
        Self::deserialize(p).map_err(|e| cmd::bad("file.save", e.to_string()))
    }
    pub(crate) fn id(&self) -> &'static str {
        if self.path.is_some() { "file.save_as" } else { "file.save" }
    }
    pub(crate) fn schema(save_as: bool) -> Value {
        json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "path": { "type": if save_as { json!("string") } else { json!(["string", "null"]) } },
                "overwrite": { "type": "boolean", "default": false, "description": "Confirm replacing an existing destination or overwriting external changes." }
            },
            "required": if save_as { vec!["path"] } else { vec![] },
            "examples": if save_as { json!([{ "path": "deck.lys" }]) } else { json!([{}]) }
        })
    }
}

struct Plan {
    context: EditContext,
    path: String,
    target: PathBuf,
    expected: Option<Stamp>,
    scope: file_access::CapturedScope,
    archive: Archive,
}

struct Written {
    plan: Plan,
    stamp: Stamp,
    now: u64,
}

fn stamp(path: &Path) -> Result<Option<Stamp>> {
    io::destination_stamp(path).map_err(|e| {
        EngineError::Archive(crate::archive::ArchiveError::Io {
            context: format!("Cannot check {}", path.display()),
            source: e,
        })
    })
}

impl Plan {
    fn check_destination(&self) -> Result<()> {
        file_access::check_write(&self.path).map_err(EngineError::Other)?;
        if file_access::resolve(Path::new(&self.path)).map_err(EngineError::Other)? != self.target
            || stamp(&self.target)? != self.expected
        {
            return Err(EngineError::DiskConflict);
        }
        Ok(())
    }

    fn write(self) -> Result<Written> {
        self.scope.clone().run(|| self.write_in_scope(|| {}))
    }

    fn write_in_scope(mut self, before_publish: impl FnOnce()) -> Result<Written> {
        self.check_destination()?;
        let now = now_secs();
        let mut verification = None;
        let saved = self.archive.save_guarded(&self.target, now, |dest, tmp| {
            before_publish();
            let result = (|| {
                if dest != self.target {
                    return Err(EngineError::DiskConflict);
                }
                let new_stamp = stamp(tmp)?
                    .ok_or_else(|| EngineError::Other("The verified temporary file disappeared".into()))?;
                self.check_destination()?;
                Ok(new_stamp)
            })();
            let passed = result.is_ok();
            verification = Some(result);
            if passed { Ok(()) } else { Err(std::io::Error::other("destination check failed")) }
        });
        // Preserve the original structured veto. An earlier write or verification
        // failure never invokes the publication guard.
        let verified = verification.transpose()?;
        saved?;
        let stamp =
            verified.ok_or_else(|| EngineError::Internal("file.save".into(), "missing verification".into()))?;
        self.archive.mark_saved(now);
        self.archive.source = Some(PathBuf::from(&self.path));
        Ok(Written { plan: self, stamp, now })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SaveId(u64);

pub(super) struct Pending {
    id: SaveId,
    context: EditContext,
    target: PathBuf,
    started: Instant,
    receipt: mpsc::Receiver<Result<Written>>,
}

#[derive(Debug)]
pub struct SaveCompletion {
    pub id: SaveId,
    pub context: EditContext,
    pub destination: PathBuf,
    pub result: Result<Value>,
}

impl Session {
    /// A worker owns its destination until the session collects its receipt.
    pub(crate) fn write_target(&self, path: &str) -> Result<PathBuf> {
        file_access::check_write(path).map_err(EngineError::Other)?;
        let target = file_access::resolve(Path::new(path)).map_err(EngineError::Other)?;
        if self.saves.iter().any(|job| job.target == target) {
            return Err(EngineError::SaveBusy);
        }
        Ok(target)
    }

    fn prepare_save(&mut self, uid: u64, request: &SaveRequest) -> Result<Plan> {
        let d = self.document(uid).ok_or(EngineError::Stale)?;
        let path = request
            .path
            .as_ref()
            .or_else(|| d.path.as_ref().filter(|_| !d.imported))
            .ok_or_else(|| cmd::bad(request.id(), "this deck has no .lys path yet; give `path`"))?
            .clone();
        if !path.to_ascii_lowercase().ends_with(".lys") {
            return Err(cmd::bad(request.id(), "the path must end in .lys"));
        }
        let target = self.write_target(&path)?;
        if self.saving(d.uid) {
            return Err(EngineError::SaveBusy);
        }
        if self.recovery.owns_path(&target) {
            return Err(cmd::bad(request.id(), "choose a destination outside the active recovery copies"));
        }
        let expected = stamp(&target)?;
        // Compare the final destination, including an extension added by the UI.
        // A picker or JSON caller choosing a name does not authorize replacement.
        if !request.overwrite {
            let in_place = d.path.as_deref().is_some_and(|p| Path::new(&io::canonical(p)) == target);
            if in_place && d.disk_stamp.is_some() {
                if d.disk_stamp != expected {
                    return Err(EngineError::DiskConflict);
                }
            } else if expected.is_some() && !target.is_dir() {
                return Err(EngineError::DestinationExists(path));
            }
        }
        let d = self.document_mut(uid).ok_or(EngineError::Stale)?;
        d.sync_models()?;
        let mut archive = d.archive.clone();
        if d.is_dirty() {
            cmd::equation::prune_katex(d, &mut archive)?;
        }
        // A subsequent keystroke must be independently undoable, even if
        // the worker is still writing the previous equation to disk.
        d.history.equation = None;
        let context = d.context();
        if let Some(cache) = self.thumbs.get(&context.document) {
            crate::thumbs::store_in(&mut archive, cache, now_secs())?;
        }
        Ok(Plan { context, path, target, expected, scope: file_access::CapturedScope::current(), archive })
    }

    fn acknowledge(&mut self, written: Written) -> Result<Value> {
        let Written { plan, stamp, now } = written;
        let Plan { context, path, archive, target, scope, .. } = plan;
        let uid = context.document;
        let d = self.document_mut(uid).ok_or(EngineError::Stale)?;
        let result = json!({"path":path,"files":archive.len(),"bytes":archive.total_bytes()});
        d.disk_stamp = Some(stamp);
        d.path = Some(path);
        d.imported = false;
        d.saved_revision = context.revision;
        let current = d.revision == d.saved_revision;
        if current {
            d.archive = archive;
        } else {
            d.archive.source = archive.source;
        }
        let title = d.title();
        scope.run(|| self.recent.touch(&target.to_string_lossy(), &title, now));
        if current {
            self.recovery.forget(uid);
        }
        Ok(result)
    }

    pub(crate) fn save_now(&mut self, request: &SaveRequest) -> Result<Value> {
        let written = self.prepare_save(self.doc()?.uid, request)?.write()?;
        self.acknowledge(written)
    }

    pub fn saving(&self, uid: u64) -> bool {
        self.saves.iter().any(|job| job.context.document == uid)
    }

    pub fn saves_pending(&self) -> bool {
        !self.saves.is_empty()
    }

    pub fn save_elapsed(&self, uid: u64) -> Option<std::time::Duration> {
        self.saves.iter().find(|job| job.context.document == uid).map(|j| j.started.elapsed())
    }

    /// Schedule a verified write. A second write to this document or destination
    /// is refused until the first receipt has been collected.
    pub fn start_save(&mut self, request: SaveRequest) -> Result<SaveId> {
        self.start_save_for(self.doc()?.uid, request, || {})
    }

    /// Save All can snapshot a background deck without activating it.
    pub fn start_save_for(
        &mut self,
        uid: u64,
        request: SaveRequest,
        notify: impl FnOnce() + Send + 'static,
    ) -> Result<SaveId> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let plan = self.prepare_save(uid, &request)?;
        let context = plan.context;
        let target = plan.target.clone();
        let id = SaveId(NEXT.fetch_add(1, Ordering::Relaxed));
        let (send, receipt) = mpsc::channel();
        let started = Instant::now();
        std::thread::Builder::new()
            .name("lythos-save".into())
            .spawn(move || {
                // A host woken before thread exit could miss a JoinHandle's
                // is_finished transition. Publish independently of thread exit.
                if send.send(plan.write()).is_ok() {
                    notify();
                }
            })
            .map_err(|e| EngineError::Other(format!("Cannot start save: {e}")))?;
        self.saves.push(Pending { id, context, target, started, receipt });
        Ok(id)
    }

    /// Collect completed saves without waiting on a running writer. Each job is
    /// consumed once. A switch of the active tab has no effect on its receipt.
    pub fn poll_saves(&mut self) -> Vec<SaveCompletion> {
        let mut done = Vec::new();
        let mut i = 0;
        while i < self.saves.len() {
            let written = match self.saves[i].receipt.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => {
                    i += 1;
                    continue;
                }
                Err(TryRecvError::Disconnected) => Err(EngineError::Other(
                    "Save worker stopped unexpectedly. Check the destination before retrying.".into(),
                )),
            };
            let job = self.saves.swap_remove(i);
            let result = written.and_then(|w| self.acknowledge(w));
            done.push(SaveCompletion { id: job.id, context: job.context, destination: job.target, result });
        }
        done
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::{file_access::AutomationRoots, recovery};
    use std::time::Duration;

    fn edited() -> Session {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("block.text", &json!({"slide":0,"block":0,"html":"before"})).unwrap();
        s
    }

    fn collect(s: &mut Session) -> SaveCompletion {
        let start = Instant::now();
        loop {
            if let Some(done) = s.poll_saves().pop() {
                return done;
            }
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn notification_can_collect_the_receipt_before_the_writer_exits() {
        let dir = tempfile::tempdir().unwrap();
        let mut session = edited();
        let request = SaveRequest::save_as(dir.path().join("notified.lys").to_string_lossy().into_owned());
        let (notify, notified) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let timeout = Duration::from_secs(10);
        let id = session
            .start_save_for(session.doc().unwrap().uid, request, move || {
                notify.send(()).unwrap();
                let _ = wait.recv_timeout(timeout);
            })
            .unwrap();
        notified.recv_timeout(timeout).unwrap();
        let export = session.execute("export.html", &json!({"to":dir.path().join("notified.lys")}));
        assert!(matches!(export, Err(EngineError::SaveBusy)));
        let mut done = session.poll_saves();
        release.send(()).unwrap();
        assert_eq!(done.len(), 1);
        let completion = done.pop().unwrap();
        assert_eq!(completion.id, id);
        completion.result.unwrap();
        assert!(!session.doc().unwrap().is_dirty());
        assert!(session.poll_saves().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn deleting_a_saved_file_under_a_linked_folder_requires_confirmation() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("alias");
        std::os::unix::fs::symlink(dir.path(), &link).unwrap();
        let path = link.join("deck.lys");
        let mut s = edited();
        s.save_now(&SaveRequest::save_as(path.display().to_string())).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(matches!(s.save_now(&SaveRequest::default()), Err(EngineError::DiskConflict)));
        assert!(!path.exists());
    }

    #[test]
    fn a_concurrent_external_write_vetoes_the_final_rename_even_with_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("test.lys");
        for existed in [false, true] {
            if existed {
                std::fs::write(&file, b"original").unwrap();
            }
            let mut s = edited();
            let plan = s
                .prepare_save(
                    s.doc().unwrap().uid,
                    &SaveRequest { path: Some(file.to_string_lossy().into_owned()), overwrite: true },
                )
                .unwrap();
            let result = plan.write_in_scope(|| std::fs::write(&file, b"external change").unwrap());
            assert!(matches!(result, Err(EngineError::DiskConflict)));
            assert_eq!(std::fs::read(&file).unwrap(), b"external change");
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
            assert!(s.doc().unwrap().is_dirty());
            assert_eq!(s.doc().unwrap().path, None);
        }
    }

    #[test]
    fn completion_preserves_a_newer_revision_and_its_recovery_pair() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = edited();
        s.recovery.dir = Some(dir.path().join("recover"));
        let path = dir.path().join("one.lys");
        let ctx = s.doc().unwrap().context();
        let request = SaveRequest::save_as(path.to_string_lossy().into_owned());
        let id = s.start_save(request.clone()).unwrap();
        assert!(matches!(s.start_save(request.clone()), Err(EngineError::SaveBusy)));
        s.execute("block.text", &json!({"slide":0,"block":0,"html":"after"})).unwrap();
        let start = Instant::now();
        s.recovery_tick(start);
        assert_eq!(s.recovery_tick(start + recovery::QUIET), 1);
        let newest = s.doc().unwrap().context();
        s.execute("file.new", &json!({})).unwrap();
        assert!(matches!(s.save_now(&request), Err(EngineError::SaveBusy)));
        let done = collect(&mut s);
        assert_eq!(done.id, id);
        assert_eq!(done.context, ctx);
        done.result.unwrap();
        assert!(s.poll_saves().is_empty());
        assert!(s.doc().unwrap().path.is_none());
        let d = s.document(ctx.document).unwrap();
        assert_eq!(d.context(), newest);
        assert_eq!(d.saved_revision, ctx.revision);
        assert!(d.is_dirty());
        let pair = recovery::list(s.recovery.dir.as_deref().unwrap());
        assert_eq!(pair.len(), 1);
        for (file, expected) in [(&path, "before"), (&pair[0].file, "after")] {
            let mut reader = Session::new();
            reader.execute("file.open", &json!({"path":file})).unwrap();
            assert_eq!(reader.block(0, 0).unwrap().title.as_deref(), Some(expected));
        }
        s.set_active(0);
        assert_eq!(s.recovery_tick(start + recovery::QUIET + recovery::SPACING), 1);
        let updated = recovery::list(s.recovery.dir.as_deref().unwrap());
        assert_eq!(updated.len(), 1);
        assert_eq!(updated[0].original.as_deref(), path.to_str());
        assert_eq!(updated[0].stamp, s.doc().unwrap().disk_stamp);
        s.start_save(SaveRequest::default()).unwrap();
        collect(&mut s).result.unwrap();
        assert!(!s.doc().unwrap().is_dirty());
        assert!(!pair[0].file.exists());
        assert!(!updated[0].file.exists());
    }

    #[test]
    fn worker_rechecks_the_original_write_scope_after_a_link_is_redirected() {
        let inside = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let roots = AutomationRoots::new(&[], &[inside.path().to_owned()]).unwrap().unwrap();
        let mut s = edited();
        let permitted = inside.path().join("save.lys");
        let request = SaveRequest::save_as(permitted.to_string_lossy().into_owned());
        let plan = file_access::confine(Some(&roots), || s.prepare_save(s.doc().unwrap().uid, &request)).unwrap();
        let denied = outside.path().join("denied.lys");
        let scope = plan.scope.clone();
        let path = denied.clone();
        assert!(
            std::thread::spawn(move || scope.run(|| file_access::check_write_path(&path)))
                .join()
                .unwrap()
                .is_err()
        );
        #[cfg(unix)]
        {
            std::fs::write(&denied, "other").unwrap();
            std::os::unix::fs::symlink(&denied, &permitted).unwrap();
            let error = std::thread::spawn(move || plan.write()).join().unwrap().err().unwrap();
            assert!(error.to_string().contains("outside the write roots"));
            assert_eq!(std::fs::read_to_string(&denied).unwrap(), "other");
        }
        let request = SaveRequest::save_as(inside.path().join("allowed.lys").to_string_lossy().into_owned());
        file_access::confine(Some(&roots), || s.start_save(request)).unwrap();
        collect(&mut s).result.unwrap();
        assert!(inside.path().join("allowed.lys").exists());
    }
}
