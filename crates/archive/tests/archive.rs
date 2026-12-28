#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use lythos_archive::{Archive, ArchiveError, Origin, SkipReason, convert};
use std::path::Path;

fn fixture() -> Vec<u8> {
    std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/free-decompression-v3.lys"))
        .expect("fixture")
}

/// Build a tar by hand: (name bytes, typeflag, data, mtime).
fn raw_tar(members: &[(&[u8], u8, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, flag, data) in members {
        out.extend_from_slice(&raw_header(name, *flag, data.len() as u64));
        out.extend_from_slice(data);
        out.resize(out.len().div_ceil(512) * 512, 0);
    }
    out.extend_from_slice(&[0u8; 1024]);
    out
}

fn raw_header(name: &[u8], flag: u8, size: u64) -> [u8; 512] {
    let mut h = [0u8; 512];
    h[..name.len().min(100)].copy_from_slice(&name[..name.len().min(100)]);
    h[100..107].copy_from_slice(b"0000644");
    h[108..115].copy_from_slice(b"0000000");
    h[116..123].copy_from_slice(b"0000000");
    h[124..135].copy_from_slice(format!("{size:011o}").as_bytes());
    h[136..147].copy_from_slice(b"00000000000");
    h[156] = flag;
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    h[148..156].fill(b' ');
    let sum: u32 = h.iter().map(|&b| u32::from(b)).sum();
    h[148..154].copy_from_slice(format!("{sum:06o}").as_bytes());
    h[154] = 0;
    h
}

fn open(bytes: &[u8]) -> Result<(Archive, lythos_archive::OpenReport), ArchiveError> {
    Archive::from_bytes(bytes)
}

#[test]
fn fixture_members_survive_read_then_write() {
    let (a, report) = open(&fixture()).unwrap();
    assert_eq!(a.len(), 12);
    assert!(report.skipped.is_empty() && report.duplicates.is_empty());
    let out = a.to_bytes(0);
    let (b, _) = open(&out).unwrap();
    assert_eq!(a.len(), b.len());
    for (path, e) in a.iter() {
        assert_eq!(e.bytes, b.get(path).unwrap().bytes, "{path}");
        assert_eq!(e.mtime, b.get(path).unwrap().mtime, "{path} mtime");
    }
    let names: Vec<_> = b.iter().map(|(k, _)| k.to_owned()).collect();
    assert_eq!(&names[..2], ["index.html", "text.json"]);
}

#[test]
fn fixture_is_byte_identical_after_read_then_write() {
    // The fixture is stored in canonical form (see examples/canonicalise.rs).
    let input = fixture();
    let (a, _) = open(&input).unwrap();
    assert_eq!(a.to_bytes(0), input, "an untouched deck must reproduce its input exactly");
}

#[test]
fn rewriting_is_stable() {
    let (a, _) = open(&fixture()).unwrap();
    let once = a.to_bytes(7);
    let (b, _) = open(&once).unwrap();
    assert_eq!(b.to_bytes(7), once);
}

#[test]
fn modified_and_added_members_take_save_time_and_sort() {
    let (mut a, _) = open(&fixture()).unwrap();
    a.set("text.json", b"{}".to_vec(), 1).unwrap();
    a.set("media/zeta.png", b"z".to_vec(), 1).unwrap();
    a.set("media/alpha.png", b"a".to_vec(), 1).unwrap();
    a.set("stage.json", b"{}".to_vec(), 1).unwrap();
    assert_eq!(a.get("text.json").unwrap().origin, Origin::Modified);
    assert_eq!(a.get("media/alpha.png").unwrap().origin, Origin::Added);
    let (b, _) = open(&a.to_bytes(4242)).unwrap();
    let names: Vec<_> = b.iter().map(|(k, _)| k.to_owned()).collect();
    assert_eq!(&names[..3], ["index.html", "text.json", "stage.json"]);
    assert_eq!(&names[names.len() - 2..], ["media/alpha.png", "media/zeta.png"]);
    assert_eq!(b.get("text.json").unwrap().mtime, 4242);
    assert_ne!(b.get("index.html").unwrap().mtime, 4242);
}

#[test]
fn write_header_fields() {
    let (a, _) = open(&fixture()).unwrap();
    let out = a.to_bytes(0);
    let h = &out[..512];
    assert_eq!(&h[100..107], b"0000644");
    assert_eq!(&h[108..115], b"0000000");
    assert_eq!(&h[116..123], b"0000000");
    assert!(h[265..297].iter().all(|&b| b == 0), "uname empty");
    assert!(h[297..329].iter().all(|&b| b == 0), "gname empty");
    assert_eq!(&h[257..262], b"ustar");
    assert!(out[out.len() - 1024..].iter().all(|&b| b == 0), "two zero blocks at the end");
}

#[test]
fn long_paths_use_pax_and_round_trip() {
    let mut a = Archive::new();
    let long = format!("{}/{}", "d".repeat(150), "f".repeat(150));
    a.set("index.html", b"x".to_vec(), 0).unwrap();
    a.set(&long, b"hello".to_vec(), 0).unwrap();
    let out = a.to_bytes(0);
    assert!(out.windows(10).any(|w| w == b"PaxHeader/"));
    let (b, _) = open(&out).unwrap();
    assert_eq!(&b.get(&long).unwrap().bytes[..], b"hello");
}

#[test]
fn medium_paths_use_prefix_not_pax() {
    let mut a = Archive::new();
    let p = format!("{}/{}", "d".repeat(90), "f".repeat(60));
    a.set(&p, b"1".to_vec(), 0).unwrap();
    let out = a.to_bytes(0);
    assert!(!out.windows(10).any(|w| w == b"PaxHeader/"));
    assert_eq!(&open(&out).unwrap().0.get(&p).unwrap().bytes[..], b"1");
}

#[test]
fn gnu_long_names_are_read() {
    let long = format!("{}/index.html", "g".repeat(130));
    let mut data = long.as_bytes().to_vec();
    data.push(0);
    let t = raw_tar(&[(b"././@LongLink", b'L', &data), (b"truncated", b'0', b"hi")]);
    let t2 = raw_tar(&[(b"././@LongLink", b'L', &data), (b"truncated", b'0', b"hi"), (b"other/x", b'0', b"o")]);
    let (a, _) = open(&t2).unwrap();
    assert!(a.contains(&long), "{:?}", a.iter().map(|(k, _)| k).collect::<Vec<_>>());
    assert!(open(&t).unwrap().0.contains("index.html"));
}

#[test]
fn directories_are_ignored_and_unsafe_types_skipped_with_warning() {
    let t = raw_tar(&[
        (b"dir/", b'5', b""),
        (b"index.html", b'0', b"<html>"),
        (b"link", b'2', b""),
        (b"hard", b'1', b""),
        (b"dev", b'3', b""),
        (b"fifo", b'6', b""),
    ]);
    let (a, r) = open(&t).unwrap();
    assert_eq!(a.len(), 1);
    assert_eq!(r.skipped.len(), 4);
    assert!(r.skipped.iter().all(|s| matches!(s.reason, SkipReason::UnsafeType(_))));
}

#[test]
fn each_bad_path_is_rejected_and_named() {
    for (bad, why) in
        [(&b"/abs.txt"[..], "absolute"), (b"./dot.txt", "./"), (b"a/../b.txt", ".."), (b"a\\b.txt", "backslash")]
    {
        let t = raw_tar(&[(bad, b'0', b"x"), (b"index.html", b'0', b"y")]);
        let (a, r) = open(&t).unwrap();
        assert_eq!(a.len(), 1, "{why}: only the good member loads");
        assert_eq!(r.skipped.len(), 1, "{why}: reported");
        assert!(matches!(r.skipped[0].reason, SkipReason::BadPath(_)), "{why}");
    }
}

#[test]
fn nul_in_a_pax_path_is_rejected() {
    let rec = b"16 path=a\0b.txt\n";
    assert_eq!(rec.len(), 16);
    let t = raw_tar(&[(b"PaxHeader/x", b'x', rec), (b"short", b'0', b"x"), (b"index.html", b'0', b"y")]);
    let (a, r) = open(&t).unwrap();
    assert_eq!(a.len(), 1);
    assert!(matches!(r.skipped[0].reason, SkipReason::BadPath(_)));
}

#[test]
fn nul_in_path_is_cut_by_tar_so_check_validate_directly() {
    assert!(lythos_archive::validate_path("a\0b").is_err());
    for alias in [".", "a/./b", "C:/a.txt"] {
        assert!(lythos_archive::validate_path(alias).is_err());
    }
    assert!(lythos_archive::validate_path("ok/a.txt").is_ok());
}

#[test]
fn non_utf8_path_is_skipped() {
    let t = raw_tar(&[(b"bad\xff\xfe.txt", b'0', b"x"), (b"index.html", b'0', b"y")]);
    let (a, r) = open(&t).unwrap();
    assert_eq!(a.len(), 1);
    assert_eq!(r.skipped[0].reason, SkipReason::NotUtf8);
}

#[test]
fn duplicate_member_last_wins() {
    let t = raw_tar(&[(b"index.html", b'0', b"first"), (b"other", b'0', b"o"), (b"index.html", b'0', b"second")]);
    let (a, r) = open(&t).unwrap();
    assert_eq!(&a.get("index.html").unwrap().bytes[..], b"second");
    assert_eq!(r.duplicates, ["index.html"]);
}

#[test]
fn gzip_gets_the_specific_message() {
    let mut g = vec![0x1f, 0x8b, 8, 0];
    g.resize(2048, 0);
    let e = open(&g).unwrap_err();
    assert!(matches!(e, ArchiveError::Gzip));
    assert_eq!(e.to_string(), "This file is gzip-compressed. A .lys file is a plain tar. Run gunzip on it first.");
}

#[test]
fn bad_checksum_names_the_member() {
    let mut t = raw_tar(&[(b"index.html", b'0', b"a"), (b"second.txt", b'0', b"b")]);
    t[1024 + 10] ^= 0x55; // corrupt the second header's name
    match open(&t).unwrap_err() {
        ArchiveError::BadChecksum { offset, .. } => assert_eq!(offset, 1024),
        e => panic!("{e}"),
    }
}

#[test]
fn first_header_garbage_is_not_a_tar() {
    assert!(matches!(open(&[7u8; 4096]).unwrap_err(), ArchiveError::NotTar(_)));
    assert!(matches!(open(b"short").unwrap_err(), ArchiveError::NotTar(_)));
}

#[test]
fn truncated_member_is_reported() {
    let mut t = raw_tar(&[(b"index.html", b'0', &vec![1u8; 4000])]);
    t.truncate(512 + 1000);
    assert!(matches!(open(&t).unwrap_err(), ArchiveError::Truncated { .. }));
}

#[test]
fn member_over_512_mib_is_refused_before_allocation() {
    let mut t = Vec::new();
    t.extend_from_slice(&raw_header(b"big.bin", b'0', 512 * 1024 * 1024 + 1));
    t.resize(2048, 0);
    assert!(matches!(open(&t).unwrap_err(), ArchiveError::MemberTooLarge { .. }));
}

#[test]
fn more_than_10000_members_is_refused() {
    let names: Vec<String> = (0..10_001).map(|i| format!("f{i}")).collect();
    let members: Vec<(&[u8], u8, &[u8])> = names.iter().map(|n| (n.as_bytes(), b'0', &b""[..])).collect();
    assert!(matches!(open(&raw_tar(&members)).unwrap_err(), ArchiveError::TooManyMembers { .. }));
    assert_eq!(open(&raw_tar(&members[..10_000])).unwrap().0.len(), 10_000);
}

#[test]
#[ignore = "allocates 2 GiB"]
fn archive_over_2_gib_is_refused_before_parsing() {
    let big = vec![0u8; 2 * 1024 * 1024 * 1024 + 1];
    assert!(matches!(open(&big).unwrap_err(), ArchiveError::ArchiveTooLarge { .. }));
}

#[test]
fn set_rejects_bad_paths() {
    let mut a = Archive::new();
    for bad in ["", "/x", "./x", "a/../x", "a\\x", "a\0x", "dir/", "a//b"] {
        assert!(matches!(a.set(bad, b"x".to_vec(), 0), Err(ArchiveError::BadPath { .. })), "{bad:?}");
    }
}

#[test]
fn detection_needs_ustar_and_index_html() {
    assert!(lythos_archive::looks_like_deck(&fixture()));
    assert!(!lythos_archive::looks_like_deck(&raw_tar(&[(b"readme.md", b'0', b"x")])));
    assert!(!lythos_archive::looks_like_deck(b"not a tar at all"));
}

#[test]
fn wrapper_folder_is_stripped() {
    let t = raw_tar(&[(b"talk/index.html", b'0', b"h"), (b"talk/src/main.js", b'0', b"j")]);
    let (a, r) = open(&t).unwrap();
    assert_eq!(r.stripped_wrapper.as_deref(), Some("talk"));
    assert!(a.contains("index.html") && a.contains("src/main.js"));
}

#[test]
fn wrapper_not_stripped_when_index_is_not_inside_or_roots_differ() {
    let t = raw_tar(&[(b"talk/readme", b'0', b"h"), (b"talk/a", b'0', b"j")]);
    assert!(open(&t).unwrap().1.stripped_wrapper.is_none());
    let t = raw_tar(&[(b"a/index.html", b'0', b"h"), (b"b/x", b'0', b"j")]);
    assert!(open(&t).unwrap().1.stripped_wrapper.is_none());
}

fn deck_dir() -> tempfile::TempDir {
    let (a, _) = open(&fixture()).unwrap();
    let d = tempfile::tempdir().unwrap();
    convert::export_folder(&a, d.path(), false).unwrap();
    d
}

#[test]
fn folder_round_trip_byte_equal_and_ignores_junk() {
    let (orig, _) = open(&fixture()).unwrap();
    let d = deck_dir();
    for junk in ["node_modules/x/y.js", ".git/HEAD", "__MACOSX/._a", ".DS_Store", "src/Thumbs.db"] {
        let p = d.path().join(junk);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"junk").unwrap();
    }
    let (a, r) = convert::import_folder(d.path()).unwrap();
    assert!(a.source.is_none());
    assert_eq!(a.len(), orig.len());
    for (p, e) in orig.iter() {
        assert_eq!(e.bytes, a.get(p).unwrap().bytes, "{p}");
    }
    assert!(r.skipped.is_empty());
}

#[cfg(unix)]
#[test]
fn folder_import_never_aliases_distinct_names() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    std::fs::create_dir(dir.join("nested")).unwrap();
    std::fs::write(dir.join("index.html"), "").unwrap();
    std::fs::write(dir.join("nested/scene.js"), "nested").unwrap();
    std::fs::write(dir.join(r"nested\scene.js"), "literal").unwrap();
    let (archive, report) = convert::import_folder(dir).unwrap();
    assert_eq!(&archive.get("nested/scene.js").unwrap().bytes[..], b"nested");
    assert_eq!(report.skipped.len(), 1);
    assert!(matches!(report.skipped[0].reason, SkipReason::BadPath(_)));
}

#[cfg(target_os = "linux")]
#[test]
fn folder_import_skips_non_utf8_names_without_lossy_conversion() {
    use std::os::unix::ffi::OsStrExt;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    std::fs::write(dir.join("index.html"), "").unwrap();
    std::fs::write(dir.join("a�"), "valid").unwrap();
    std::fs::write(dir.join(std::ffi::OsStr::from_bytes(b"a\xff")), "invalid").unwrap();
    let (archive, report) = convert::import_folder(dir).unwrap();
    assert_eq!(&archive.get("a�").unwrap().bytes[..], b"valid");
    assert_eq!(report.skipped.len(), 1);
    assert_eq!(report.skipped[0].reason, SkipReason::NotUtf8);
}

#[test]
fn folder_wrapper_is_stripped() {
    let outer = tempfile::tempdir().unwrap();
    let inner = outer.path().join("talk");
    let (a, _) = open(&fixture()).unwrap();
    convert::export_folder(&a, &inner, false).unwrap();
    let (b, r) = convert::import_folder(outer.path()).unwrap();
    assert_eq!(r.stripped_wrapper.as_deref(), Some("talk"));
    assert!(b.contains("index.html"));
}

#[test]
fn folder_export_preserves_distinct_names_or_rejects_aliases_before_publication() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("probe"), b"").unwrap();
    let insensitive = root.join("PROBE").exists();
    let mut archive = Archive::default();
    for (name, data) in [("index.html", "new"), ("Logo.svg", "first"), ("logo.svg", "second")] {
        archive.set(name, data.as_bytes().to_vec(), 1).unwrap();
    }
    std::fs::write(root.join("index.html"), b"old").unwrap();
    let result = convert::export_folder(&archive, root, true);
    if insensitive {
        assert!(result.unwrap_err().to_string().contains("logo.svg"));
        assert_eq!(std::fs::read(root.join("index.html")).unwrap(), b"old");
        assert_eq!(std::fs::read_dir(root).unwrap().count(), 2);
    } else {
        result.unwrap();
        assert_eq!(std::fs::read(root.join("Logo.svg")).unwrap(), b"first");
        assert_eq!(std::fs::read(root.join("logo.svg")).unwrap(), b"second");
    }
}

#[test]
fn conflicting_file_and_directory_do_not_partially_export() {
    let mut archive = Archive::default();
    for path in ["index.html", "assets", "assets/image.png"] {
        archive.set(path, vec![1], 1).unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    assert!(convert::export_folder(&archive, dir.path(), false).is_err());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn an_existing_file_in_place_of_a_directory_stops_the_whole_export() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("index.html"), b"original").unwrap();
    std::fs::write(root.join("assets"), b"existing file").unwrap();
    let mut archive = Archive::default();
    archive.set("index.html", b"replacement".to_vec(), 1).unwrap();
    archive.set("assets/image.png", vec![1], 1).unwrap();
    assert!(convert::export_folder(&archive, root, true).is_err());
    assert_eq!(std::fs::read(root.join("index.html")).unwrap(), b"original");
    assert_eq!(std::fs::read(root.join("assets")).unwrap(), b"existing file");
}

#[test]
fn export_folder_refuses_non_empty_unless_confirmed() {
    let (a, _) = open(&fixture()).unwrap();
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("keep.txt"), b"k").unwrap();
    assert!(convert::export_folder(&a, d.path(), false).is_err());
    convert::export_folder(&a, d.path(), true).unwrap();
    assert!(d.path().join("index.html").exists());
}

#[test]
fn zip_round_trip_with_wrapper_folder() {
    let (a, _) = open(&fixture()).unwrap();
    let z = convert::export_zip(&a, "talk").unwrap();
    let (b, r) = convert::import_zip(&z).unwrap();
    assert_eq!(r.stripped_wrapper.as_deref(), Some("talk"));
    assert_eq!(b.len(), a.len());
    for (p, e) in a.iter() {
        assert_eq!(e.bytes, b.get(p).unwrap().bytes, "{p}");
    }
}

#[test]
fn garbage_zip_is_an_error() {
    assert!(matches!(convert::import_zip(b"nope"), Err(ArchiveError::Zip(_))));
}

#[test]
fn save_is_atomic_and_leaves_no_temp_file() {
    let d = tempfile::tempdir().unwrap();
    let target = d.path().join("talk.lys");
    let (a, _) = open(&fixture()).unwrap();
    a.save(&target, 0).unwrap();
    let names: Vec<_> = std::fs::read_dir(d.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names.len(), 1);
    assert_eq!(std::fs::read(&target).unwrap(), a.to_bytes(0));
    let (re, _) = Archive::open(&target).unwrap();
    assert_eq!(re.source.as_deref(), Some(target.as_path()));
}

#[test]
fn failed_save_keeps_the_original_and_removes_the_temp() {
    let d = tempfile::tempdir().unwrap();
    let target = d.path().join("talk.lys");
    std::fs::write(&target, b"original").unwrap();
    std::fs::remove_file(&target).unwrap();
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("inside"), b"x").unwrap();
    let (a, _) = open(&fixture()).unwrap();
    assert!(a.save(&target, 0).is_err());
    let left: Vec<_> = std::fs::read_dir(d.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, ["talk.lys"], "temp file removed");
    assert!(Path::new(&target).join("inside").exists());
}

#[test]
fn saving_an_untouched_deck_reproduces_the_file_byte_for_byte_and_twice_gives_the_same_bytes() {
    let d = tempfile::tempdir().unwrap();
    let (a, _) = open(&fixture()).unwrap();
    let one = d.path().join("one.lys");
    let two = d.path().join("two.lys");
    a.save(&one, 111).unwrap();
    a.save(&two, 222).unwrap();
    assert_eq!(
        std::fs::read(&one).unwrap(),
        std::fs::read(&two).unwrap(),
        "the save time does not leak into untouched members"
    );
    let (back, _) = Archive::open(&one).unwrap();
    for (path, e) in a.iter() {
        assert_eq!(back.get(path).unwrap().bytes, e.bytes, "{path}");
    }
    assert_eq!(back.len(), a.len());
}

#[test]
fn an_edit_survives_a_save_and_a_reopen_and_untouched_members_keep_their_bytes() {
    let d = tempfile::tempdir().unwrap();
    let target = d.path().join("talk.lys");
    let (mut a, _) = open(&fixture()).unwrap();
    let before: Vec<(String, bytes::Bytes)> = a.iter().map(|(p, e)| (p.to_owned(), e.bytes.clone())).collect();
    a.set("text.json", b"{\"slides\": []}".to_vec(), 5).unwrap();
    a.set("notes/new.txt", b"hello".to_vec(), 5).unwrap();
    a.save(&target, 9).unwrap();
    let (back, _) = Archive::open(&target).unwrap();
    assert_eq!(&back.get("text.json").unwrap().bytes[..], b"{\"slides\": []}");
    assert_eq!(&back.get("notes/new.txt").unwrap().bytes[..], b"hello");
    for (p, bytes) in before.iter().filter(|(p, _)| p != "text.json") {
        assert_eq!(&back.get(p).unwrap().bytes, bytes, "{p} is untouched");
    }
}

#[cfg(unix)]
#[test]
fn saving_through_a_symlink_keeps_the_link_and_updates_the_file_it_points_at() {
    let d = tempfile::tempdir().unwrap();
    let real = d.path().join("real.lys");
    let link = d.path().join("link.lys");
    std::fs::write(&real, b"old").unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let (a, _) = open(&fixture()).unwrap();
    a.save(&link, 0).unwrap();
    assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink(), "still a link");
    assert_eq!(std::fs::read(&real).unwrap(), a.to_bytes(0));
}

#[cfg(unix)]
#[test]
fn a_save_keeps_the_permissions_of_the_file_it_replaces() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let target = d.path().join("talk.lys");
    std::fs::write(&target, b"old").unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o640)).unwrap();
    let (a, _) = open(&fixture()).unwrap();
    a.save(&target, 0).unwrap();
    assert_eq!(std::fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o640);
}

#[cfg(unix)]
#[test]
fn a_save_into_a_folder_that_cannot_be_written_fails_cleanly_and_keeps_the_original() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let sub = d.path().join("ro");
    std::fs::create_dir(&sub).unwrap();
    let target = sub.join("talk.lys");
    std::fs::write(&target, b"original").unwrap();
    std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o555)).unwrap();
    let (a, _) = open(&fixture()).unwrap();
    let r = a.save(&target, 0);
    std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o755)).unwrap();
    // (A superuser can write anywhere; the test only asserts what an ordinary user sees.)
    if r.is_err() {
        assert_eq!(std::fs::read(&target).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(&sub).unwrap().count(), 1, "no temp file left");
    }
}

#[cfg(unix)]
#[test]
fn export_folder_does_not_write_through_links_in_the_folder() {
    use std::os::unix::fs::symlink;
    let src_dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(src_dir.path().join("media")).unwrap();
    std::fs::write(src_dir.path().join("index.html"), "new").unwrap();
    std::fs::write(src_dir.path().join("media/a.txt"), "new").unwrap();
    let a = convert::import_folder(src_dir.path()).unwrap().0;
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("a.txt"), "keep").unwrap();
    for (name, to) in [("media", outside.path().to_path_buf()), ("index.html", outside.path().join("a.txt"))] {
        let dest = tempfile::tempdir().unwrap();
        symlink(&to, dest.path().join(name)).unwrap();
        assert!(convert::export_folder(&a, dest.path(), true).is_err(), "{name}");
        assert_eq!(std::fs::read_to_string(outside.path().join("a.txt")).unwrap(), "keep");
    }
    let dest = tempfile::tempdir().unwrap();
    std::fs::hard_link(outside.path().join("a.txt"), dest.path().join("index.html")).unwrap();
    convert::export_folder(&a, dest.path(), true).unwrap();
    assert_eq!(std::fs::read_to_string(dest.path().join("index.html")).unwrap(), "new");
    assert_eq!(std::fs::read_to_string(outside.path().join("a.txt")).unwrap(), "keep");
}

#[test]
fn encoded_size_budget_includes_headers_padding_and_replacements() {
    use bytes::Bytes;
    use lythos_archive::MAX_ARCHIVE_BYTES;
    // Sharing a physical buffer exercises the real limit without allocating 2 GiB.
    let bytes = Bytes::from(vec![1; 1024 * 1024 - 512]);
    let mut deck = Archive::new();
    for i in 0..2047 {
        deck.set(&i.to_string(), bytes.clone(), 0).unwrap();
    }
    let last = bytes.slice(..bytes.len() - 1024);
    deck.set("last", last.clone(), 0).unwrap();
    assert!(matches!(deck.set("last", bytes.clone(), 0),
        Err(ArchiveError::ArchiveTooLarge { size, .. }) if size == MAX_ARCHIVE_BYTES + 1024));
    assert_eq!(deck.get("last").unwrap().bytes, last);
    assert!(deck.set("empty", Vec::new(), 0).is_err());
    deck.remove("last");
    assert!(deck.set(&"x".repeat(101), last.clone(), 0).is_err(), "pax header also needs space");
    deck.set("last", last, 0).unwrap();
}
