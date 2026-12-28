use std::time::{Duration, Instant};

use lythos_engine::{Session, recovery};
use serde_json::json;

fn opened(dir: &std::path::Path) -> Session {
    let mut s = super::opened();
    s.recovery.dir = Some(dir.to_path_buf());
    s
}

fn files(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir)
        .map(|r| r.filter_map(Result::ok).filter(|e| e.path().extension().is_some_and(|x| x == "lys")).count())
        .unwrap_or(0)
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
    assert_eq!(s.recovery_tick(t0 + Duration::from_secs(200)), 0);
}

#[test]
fn continuous_editing_still_writes_a_recovery_copy_within_the_maximum_interval() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = opened(dir.path());
    let t0 = Instant::now();
    let mut writes = 0usize;
    let mut last_write_step = None;
    // Edit every 5 seconds for three minutes: never reaches the 10-second quiet window.
    for step in 0..=36 {
        let now = t0 + Duration::from_secs(step * 5);
        edit(&mut s, &format!("c{step}"));
        let n = s.recovery_tick(now);
        if n > 0 {
            writes += n;
            last_write_step = Some(step);
        }
    }
    assert!(writes >= 2, "expected periodic recovery writes during continuous editing, got {writes}");
    assert!(
        last_write_step.is_some_and(|step| step >= 24),
        "expected a second write after the first interval: {last_write_step:?}"
    );
    let latest = recovery::list(dir.path()).remove(0);
    let recovered = recover(dir.path(), &latest);
    let expected = format!("notes/c{}.txt", last_write_step.unwrap());
    assert!(
        recovered.doc().unwrap().archive().contains(&expected),
        "latest recovery copy should contain {expected}"
    );
    assert!(!recovered.doc().unwrap().archive().contains("notes/c36.txt") || last_write_step == Some(36));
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
    assert!(next.doc().unwrap().archive().contains("notes/a.txt"), "the edit survived");
    s.execute("file.save_as", &json!({ "path": save_to.path().join("x.lys") })).unwrap();
    assert_eq!(files(dir.path()), 0);
    assert!(recovery::list(dir.path()).is_empty());
    s.execute("archive.add", &json!({ "member": "notes/c.txt", "base64": "aGk=" })).unwrap();
    let t1 = Instant::now() + Duration::from_secs(300);
    s.recovery_tick(t1);
    s.recovery_tick(t1 + Duration::from_secs(12));
    assert_eq!(files(dir.path()), 1);
    let context = s.doc().unwrap().context();
    assert!(s.execute("file.close", &json!({})).is_err());
    assert!(s.execute("file.close", &json!({"discard":"false"})).is_err());
    assert!(s.execute_at(context, "file.close", &json!({})).is_err());
    assert_eq!(files(dir.path()), 1);
    assert_eq!(s.doc().unwrap().context(), context);
    s.execute("file.close", &json!({"discard":true})).unwrap();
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
        super::fixture_with(s, |d| d.uid = 1);
        edit(s, name);
        copy_of(s, 0);
    }
    assert_eq!(files(dir.path()), 2, "neither copy overwrote the other");
    second.execute("file.close", &json!({"discard":true})).unwrap();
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
        let report =
            next.execute("file.recover", &json!({ "file": entry.file, "original": entry.original })).unwrap();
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

fn recover(dir: &std::path::Path, entry: &recovery::Entry) -> Session {
    let mut s = Session::new();
    s.recovery.dir = Some(dir.to_owned());
    s.execute("file.recover", &json!({"file":entry.file, "original":entry.original})).unwrap();
    s
}

#[test]
fn divergent_recovery() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut first = opened(dir);
    edit(&mut first, "seed");
    let seed = copy_of(&mut first, 0);
    drop(first);

    // Both sessions recover the seed before either writes its own edits.
    let mut a = recover(dir, &seed);
    let mut b = recover(dir, &seed);
    edit(&mut a, "only-a");
    let branch_a = copy_of(&mut a, 0);
    drop(a);
    edit(&mut b, "only-b");
    copy_of(&mut b, 0);
    edit(&mut b, "only-b2");
    copy_of(&mut b, 100);
    drop(b);

    let offers = recovery::list(dir);
    assert!(offers.contains(&branch_a), "both branches should be offered at startup");
    let branch_b = offers.iter().find(|e| e.file != branch_a.file).unwrap();
    let mut next = recover(dir, branch_b);
    assert!(next.doc().unwrap().archive().contains("notes/only-b2.txt"));
    assert!(!next.doc().unwrap().archive().contains("notes/only-a.txt"));
    next.execute("file.save_as", &json!({"path":dir.join("saved.lys")})).unwrap();
    assert_eq!(recovery::list(dir), vec![branch_a.clone()]);
    assert!(recover(dir, &branch_a).doc().unwrap().archive().contains("notes/only-a.txt"));
}

#[test]
fn overlapping_recovery() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut s = opened(dir);
    edit(&mut s, "seed");
    let old = copy_of(&mut s, 0);
    let deck = std::fs::read(&old.file).unwrap();
    let note = std::fs::read(old.file.with_extension("json")).unwrap();
    edit(&mut s, "new");
    let latest = copy_of(&mut s, 100);
    drop(s);

    // Recreate a crash after publishing the replacement but before removing the old pair.
    std::fs::write(&old.file, deck).unwrap();
    std::fs::write(old.file.with_extension("json"), note).unwrap();
    assert_eq!(recovery::list(dir), vec![latest.clone()]);
    let mut next = recover(dir, &latest);
    assert!(next.doc().unwrap().archive().contains("notes/new.txt"));
    next.execute("file.save_as", &json!({"path":dir.join("saved.lys")})).unwrap();
    assert!(recovery::list(dir).is_empty(), "old recovery resurfaced after save");
}

#[test]
fn recovery_survives_a_second_crash_before_the_next_tick() {
    let dir = tempfile::tempdir().unwrap();
    let mut first = opened(dir.path());
    edit(&mut first, "twice");
    let entry = copy_of(&mut first, 0);
    drop(first);
    drop(recover(dir.path(), &entry));

    let pending = recovery::list(dir.path());
    assert_eq!(pending.len(), 1);
    let mut third = recover(dir.path(), &pending[0]);
    assert!(third.doc().unwrap().archive().contains("notes/twice.txt"));
    assert!(third.doc().unwrap().is_dirty());
    let save = dir.path().join("saved.lys");
    third.execute("file.save_as", &json!({"path":save})).unwrap();
    assert!(recovery::list(dir.path()).is_empty());
    let mut reopened = Session::new();
    reopened.execute("file.open", &json!({"path":save})).unwrap();
    assert!(reopened.doc().unwrap().archive().contains("notes/twice.txt"));
}

#[test]
fn failed_save_and_backup_preserve_the_adopted_copy_and_retry_is_delayed() {
    let dir = tempfile::tempdir().unwrap();
    let mut first = opened(dir.path());
    edit(&mut first, "a");
    let entry = copy_of(&mut first, 0);
    drop(first);
    let mut s = recover(dir.path(), &entry);
    assert!(s.execute("file.save_as", &json!({"path":entry.file})).is_err());
    assert_eq!(recovery::list(dir.path()), vec![entry.clone()]);
    let blocked = dir.path().join("folder.lys");
    std::fs::create_dir(&blocked).unwrap();
    assert!(s.execute("file.save_as", &json!({"path":blocked})).is_err());
    assert!(s.doc().unwrap().is_dirty());
    edit(&mut s, "b");
    let uid = s.doc().unwrap().uid;
    let t = Instant::now();
    s.recovery.dir = Some(entry.file.clone());
    s.recovery_tick(t);
    assert_eq!(s.recovery_tick(t + Duration::from_secs(11)), 0);
    assert!(s.recovery.status(uid).unwrap().error.is_some());
    assert_eq!(s.recovery.status(uid).unwrap().last_success, Some(entry.written));
    assert_eq!(recovery::list(dir.path()), vec![entry.clone()]);
    s.recovery.dir = Some(dir.path().to_owned());
    assert_eq!(s.recovery_tick(t + Duration::from_secs(12)), 0);
    assert_eq!(s.recovery_tick(t + Duration::from_secs(27)), 1);
    assert!(s.recovery.status(uid).unwrap().error.is_none());
    assert!(!entry.file.exists());
    let latest = recovery::list(dir.path()).remove(0);
    assert!(recover(dir.path(), &latest).doc().unwrap().archive().contains("notes/b.txt"));
    s.discard_recovery();
    assert!(recovery::list(dir.path()).is_empty());
}
