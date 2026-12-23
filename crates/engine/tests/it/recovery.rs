//! AutoRecover: copies are written on the spec's schedule, listed after a crash, and removed by a
//! clean save.

use std::time::{Duration, Instant};

use lythos_engine::{Session, recovery};
use serde_json::json;

fn opened(dir: &std::path::Path) -> Session {
    let mut s = super::opened();
    s.recovery.dir = Some(dir.to_path_buf());
    s
}

fn files(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir).map(|r| r.filter_map(Result::ok).filter(|e| e.path().extension().is_some_and(|x| x == "lys")).count()).unwrap_or(0)
}

#[test]
fn a_copy_is_written_ten_seconds_after_the_last_edit_and_at_most_every_sixty() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = opened(dir.path());
    let t0 = Instant::now();
    assert_eq!(s.recovery_tick(t0), 0, "an unedited deck needs none");
    s.execute("archive.add", &json!({ "member": "notes/a.txt", "base64": "aGk=" })).unwrap();
    assert_eq!(s.recovery_tick(t0), 0, "the edit was just made");
    assert_eq!(s.recovery_tick(t0 + Duration::from_secs(5)), 0, "still within ten seconds");
    assert_eq!(s.recovery_tick(t0 + Duration::from_secs(11)), 1);
    assert_eq!(files(dir.path()), 1);
    // Edited again: quiet for ten seconds, but the last copy is under a minute old.
    s.execute("archive.add", &json!({ "member": "notes/b.txt", "base64": "aGk=" })).unwrap();
    assert_eq!(s.recovery_tick(t0 + Duration::from_secs(12)), 0);
    assert_eq!(s.recovery_tick(t0 + Duration::from_secs(30)), 0, "spacing keeps it to once a minute");
    assert_eq!(s.recovery_tick(t0 + Duration::from_secs(75)), 1);
    // Nothing changed since: nothing to write.
    assert_eq!(s.recovery_tick(t0 + Duration::from_secs(200)), 0);
}

#[test]
fn a_killed_session_leaves_a_copy_that_opens_with_the_edit_and_a_clean_save_leaves_none() {
    let dir = tempfile::tempdir().unwrap();
    let save_to = tempfile::tempdir().unwrap();
    let mut s = opened(dir.path());
    s.execute("archive.add", &json!({ "member": "notes/a.txt", "base64": "aGk=" })).unwrap();
    let t0 = Instant::now();
    s.recovery_tick(t0);
    s.recovery_tick(t0 + Duration::from_secs(11));
    let found = recovery::list(dir.path());
    assert_eq!(found.len(), 1);
    let mut next = Session::new();
    next.execute("file.open", &json!({ "path": found[0].file })).unwrap();
    assert!(next.doc().unwrap().archive.contains("notes/a.txt"), "the edit survived");
    // A clean save removes the copy.
    s.execute("file.save_as", &json!({ "path": save_to.path().join("x.lys") })).unwrap();
    assert_eq!(files(dir.path()), 0);
    assert!(recovery::list(dir.path()).is_empty());
    // Closing without saving removes it too.
    s.execute("archive.add", &json!({ "member": "notes/c.txt", "base64": "aGk=" })).unwrap();
    let t1 = Instant::now() + Duration::from_secs(300);
    s.recovery_tick(t1);
    s.recovery_tick(t1 + Duration::from_secs(12));
    assert_eq!(files(dir.path()), 1);
    s.execute("file.close", &json!({})).unwrap();
    assert_eq!(files(dir.path()), 0);
}

fn copy_of(s: &mut Session, later: u64) -> recovery::Entry {
    let t = Instant::now() + Duration::from_secs(later);
    s.recovery_tick(t);
    s.recovery_tick(t + Duration::from_secs(11));
    recovery::list(s.recovery.dir.as_deref().unwrap()).remove(0)
}

fn edit(s: &mut Session, name: &str) {
    s.execute("archive.add", &json!({ "member": format!("notes/{name}.txt"), "base64": "aGk=" })).unwrap();
}

#[test]
fn closing_a_deck_leaves_the_copies_of_another_run_with_the_same_document_number() {
    let dir = tempfile::tempdir().unwrap();
    let (mut first, mut second) = (opened(dir.path()), opened(dir.path()));
    for (s, name) in [(&mut first, "a"), (&mut second, "b")] {
        // Document numbers start again at 1 in each process.
        s.documents_mut()[0].uid = 1;
        edit(s, name);
        copy_of(s, 0);
    }
    assert_eq!(files(dir.path()), 2, "neither copy overwrote the other");
    second.execute("file.close", &json!({})).unwrap();
    assert_eq!(files(dir.path()), 1);
}

#[test]
fn a_recovered_deck_saves_over_its_original_unless_that_has_changed_since() {
    for changed in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let original = home.path().join("talk.lys");
        let mut s = opened(dir.path());
        s.execute("file.save_as", &json!({ "path": original })).unwrap();
        edit(&mut s, "a");
        let entry = copy_of(&mut s, 0);
        if changed {
            let mut other = std::fs::read(&original).unwrap();
            other.extend([0; 512]);
            std::fs::write(&original, other).unwrap();
        }
        let mut next = Session::new();
        next.recovery.dir = Some(dir.path().to_path_buf());
        let report = next.execute("file.recover", &json!({ "file": entry.file, "original": entry.original })).unwrap();
        assert_eq!(next.doc().unwrap().title(), "talk");
        assert_eq!(report["title"], "talk");
        assert!(next.recent.items.iter().all(|item| std::path::Path::new(&item.path) != entry.file));
        assert_eq!(next.execute("file.save", &json!({})).is_err(), changed, "changed: {changed}");
    }
}

#[test]
fn recovering_needs_the_authority_to_delete_and_takes_only_recovery_copies() {
    use lythos_engine::file_access::{AutomationRoots, confine};
    let dir = tempfile::tempdir().unwrap();
    let mut s = opened(dir.path());
    edit(&mut s, "a");
    let entry = copy_of(&mut s, 0);
    let read_only = AutomationRoots::new(&[dir.path().to_path_buf()], &[]).unwrap().unwrap();
    let mut next = Session::new();
    let refused = confine(Some(&read_only), || next.execute("file.recover", &json!({ "file": entry.file })));
    assert!(refused.unwrap_err().to_string().contains("write authority is absent"));
    assert!(entry.file.exists() && entry.file.with_extension("json").exists());

    let plain = dir.path().join("plain.lys");
    std::fs::copy(&entry.file, &plain).unwrap();
    assert!(next.execute("file.recover", &json!({ "file": plain })).is_err(), "no note");
    std::fs::copy(entry.file.with_extension("json"), plain.with_extension("json")).unwrap();
    assert!(next.execute("file.recover", &json!({ "file": plain })).is_err(), "another copy's note");
    assert_eq!(recovery::list(dir.path()), vec![entry], "ignore a note for another file");
    assert!(plain.exists() && plain.with_extension("json").exists());
}
