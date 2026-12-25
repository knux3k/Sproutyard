use engine_platform::*;
#[cfg(unix)]
use std::time::{Duration, Instant};

const DEFS: &str = r#"{ "format": "marionette.achievements", "version": 1,
  "achievements": [
    { "id": "FIRST_BUILD", "name": "First build" },
    { "id": "BUILD_10", "name": "Builder", "stat": "built", "at": 10 } ],
  "stats": [ { "id": "built", "kind": "int", "max": 1000 }, { "id": "distance", "kind": "float" } ] }"#;

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-platform-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

#[test]
fn definitions_are_checked() {
    assert!(parse_definitions(DEFS).is_ok());
    let dup = DEFS.replace("BUILD_10", "FIRST_BUILD");
    assert_eq!(parse_definitions(&dup).unwrap_err().code, codes::DEFINITIONS);
    let bad_stat = DEFS.replace("\"stat\": \"built\"", "\"stat\": \"nope\"");
    assert!(
        parse_definitions(&bad_stat)
            .unwrap_err()
            .message
            .contains("undefined stat")
    );
    let bad_id = DEFS.replace("FIRST_BUILD", "first build");
    assert!(parse_definitions(&bad_id).is_err());
}

#[test]
fn tracker_unlocks_from_stats_and_persists() {
    let dir = tmp("tracker");
    let defs = parse_definitions(DEFS).unwrap();
    let mut t = Tracker::new(defs, OfflinePlatform::open(&dir).unwrap());
    assert!(t.unlock("FIRST_BUILD").unwrap());
    assert!(!t.unlock("FIRST_BUILD").unwrap(), "once");
    assert_eq!(t.unlock("NOPE").unwrap_err().code, codes::UNKNOWN);
    assert_eq!(t.add_stat("built", 4).unwrap(), Vec::<String>::new());
    assert_eq!(t.add_stat("built", 6).unwrap(), vec!["BUILD_10".to_string()]);
    assert_eq!(t.add_stat("built", 5000).unwrap(), Vec::<String>::new());
    assert_eq!(
        t.backend.stat("built").unwrap(),
        Some(StatValue::Int(1000)),
        "clamped"
    );
    assert_eq!(
        t.set_stat("distance", StatValue::Int(3)).unwrap_err().code,
        codes::KIND
    );
    t.store().unwrap();
    t.backend.flush().unwrap();
    let again = OfflinePlatform::open(&dir).unwrap();
    assert!(again.is_unlocked("BUILD_10").unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn save_folder_sync_two_machines() {
    let root = tmp("sync");
    let cloud_dir = root.join("platform");
    let pc = root.join("pc");
    let deck = root.join("deck");
    std::fs::create_dir_all(&pc).unwrap();
    std::fs::create_dir_all(&deck).unwrap();
    let mut cloud = OfflinePlatform::open(&cloud_dir).unwrap();
    std::fs::write(pc.join("slot1.save"), b"pc v1").unwrap();
    std::fs::write(pc.join("notes.txt"), b"not synced").unwrap();
    let r = sync_dir(&pc, &[".save"], &mut cloud).unwrap();
    assert_eq!(r.uploaded, vec!["slot1.save"]);
    // Second machine gets it.
    let r = sync_dir(&deck, &[".save"], &mut cloud).unwrap();
    assert_eq!(r.downloaded, vec!["slot1.save"]);
    assert_eq!(std::fs::read(deck.join("slot1.save")).unwrap(), b"pc v1");
    // Deck plays on; PC picks it up.
    std::fs::write(deck.join("slot1.save"), b"deck v2").unwrap();
    assert_eq!(
        sync_dir(&deck, &[".save"], &mut cloud).unwrap().uploaded,
        vec!["slot1.save"]
    );
    assert_eq!(
        sync_dir(&pc, &[".save"], &mut cloud).unwrap().downloaded,
        vec!["slot1.save"]
    );
    assert_eq!(std::fs::read(pc.join("slot1.save")).unwrap(), b"deck v2");
    // Nothing changed: nothing moves.
    assert_eq!(
        sync_dir(&pc, &[".save"], &mut cloud).unwrap(),
        SyncReport::default()
    );
    // Both change offline: conflict, nothing lost.
    std::fs::write(pc.join("slot1.save"), b"pc v3").unwrap();
    std::fs::write(deck.join("slot1.save"), b"deck v3").unwrap();
    sync_dir(&deck, &[".save"], &mut cloud).unwrap();
    let r = sync_dir(&pc, &[".save"], &mut cloud).unwrap();
    assert_eq!(r.conflicts, vec!["slot1.save"]);
    assert_eq!(std::fs::read(pc.join("slot1.save")).unwrap(), b"pc v3");
    assert_eq!(
        std::fs::read(pc.join("slot1.save.cloud-conflict")).unwrap(),
        b"deck v3"
    );
    // Deleting a save deletes it everywhere.
    std::fs::remove_file(deck.join("slot1.save")).unwrap();
    std::fs::write(deck.join("slot2.save"), b"x").unwrap();
    let r = sync_dir(&deck, &[".save"], &mut cloud).unwrap();
    assert_eq!(r.deleted_cloud, vec!["slot1.save"]);
    // A cloud copy says when it was written; a missing one says nothing.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let at = cloud.modified("slot2.save").unwrap().unwrap();
    assert!(at + 60 >= now && at <= now + 60);
    assert_eq!(cloud.modified("slot1.save").unwrap(), None);
    // Cloud off: sync does nothing.
    cloud.set_cloud_enabled(false);
    assert_eq!(
        sync_dir(&pc, &[".save"], &mut cloud).unwrap(),
        SyncReport::default()
    );
    assert_eq!(cloud.write("x.save", b"").unwrap_err().code, codes::UNAVAILABLE);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn bad_cloud_names() {
    for n in ["", "a/b", "..", "c:\\x"] {
        assert_eq!(check_name(n).unwrap_err().code, codes::NAME);
    }
}

#[test]
fn offline_leaderboards_keep_best_and_answer_every_request() {
    use engine_platform::{
        BoardEvent, Leaderboards, MAX_BOARD_NAME, Presence, RowRange, ScoreDisplay, SortOrder,
    };
    let root = tmp("boards");
    let mut p = OfflinePlatform::open(&root).unwrap();
    p.set_player(42, "Sam");
    // Missing without create; made with it.
    let a = p.find("week_1_time", None);
    let b = p.find(
        "week_1_time",
        Some((SortOrder::Ascending, ScoreDisplay::TimeMilliseconds)),
    );
    let long = "x".repeat(MAX_BOARD_NAME);
    let c = p.find(&long, Some((SortOrder::Descending, ScoreDisplay::Numeric)));
    let ev = p.poll();
    assert_eq!(
        ev,
        vec![
            BoardEvent::Found {
                request: a,
                board: "week_1_time".into(),
                found: false
            },
            BoardEvent::Found {
                request: b,
                board: "week_1_time".into(),
                found: true
            },
            BoardEvent::Found {
                request: c,
                board: long.clone(),
                found: false
            },
        ]
    );
    // Ascending (times): lower is better; keep-best ignores a slower run.
    p.upload("week_1_time", 9000, true, &[1, 2]);
    p.upload("week_1_time", 9500, true, &[3]);
    p.upload("week_1_time", 8000, true, &(0..100).collect::<Vec<_>>());
    let ups: Vec<(bool, bool, i32)> = p
        .poll()
        .into_iter()
        .filter_map(|e| match e {
            BoardEvent::Uploaded {
                ok, changed, rank, ..
            } => Some((ok, changed, rank)),
            _ => None,
        })
        .collect();
    assert_eq!(ups, vec![(true, true, 1), (true, false, 1), (true, true, 1)]);
    p.download("week_1_time", RowRange::Friends);
    match &p.poll()[..] {
        [BoardEvent::Rows { rows, .. }] => {
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].score, 8000);
            assert_eq!(rows[0].name, "Sam");
            assert_eq!(rows[0].details.len(), 64, "details capped");
        }
        other => panic!("{other:?}"),
    }
    // Uploading to a board never found fails cleanly.
    p.upload("nope", 1, true, &[]);
    assert!(matches!(&p.poll()[..], [BoardEvent::Uploaded { ok: false, .. }]));
    // Kept on disk.
    p.flush().unwrap();
    let mut again = OfflinePlatform::open(&root).unwrap();
    again.find("week_1_time", None);
    assert!(matches!(
        &again.poll()[..],
        [BoardEvent::Found { found: true, .. }]
    ));
    // Presence.
    p.set_presence("status", "Building").unwrap();
    assert_eq!(p.presence().get("status").map(String::as_str), Some("Building"));
    assert!(p.set_presence("", "x").is_err());
    p.clear_presence();
    assert!(p.presence().is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

/// The saves in `dir`, without the copies a sync puts aside.
fn saves(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".save"))
        .collect();
    names.sort();
    names
}

#[test]
fn a_cloud_that_knows_nothing_never_costs_a_local_save() {
    let root = tmp("sync-unknown");
    let pc = root.join("pc");
    std::fs::create_dir_all(&pc).unwrap();
    std::fs::write(pc.join("a.save"), b"a1").unwrap();
    std::fs::write(pc.join("b.save"), b"b1").unwrap();
    let mut first = OfflinePlatform::open(root.join("first")).unwrap();
    sync_dir(&pc, &[".save"], &mut first).unwrap();
    // The manifest is damaged: made again from the cloud's files, nothing moves.
    first.write("cloud-sync.json", b"{ cut off").unwrap();
    assert_eq!(
        sync_dir(&pc, &[".save"], &mut first).unwrap(),
        SyncReport::default()
    );
    // An empty cloud (cleared, or a new account) gets the saves.
    let mut empty = OfflinePlatform::open(root.join("empty")).unwrap();
    let r = sync_dir(&pc, &[".save"], &mut empty).unwrap();
    assert_eq!(r.uploaded, ["a.save", "b.save"]);
    // Another player's cloud holds an `a.save` of its own and no `b.save`.
    let other = root.join("other-pc");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("a.save"), b"theirs").unwrap();
    let mut second = OfflinePlatform::open(root.join("second")).unwrap();
    sync_dir(&other, &[".save"], &mut second).unwrap();
    let r = sync_dir(&pc, &[".save"], &mut second).unwrap();
    assert_eq!(
        (r.conflicts, r.uploaded),
        (vec!["a.save".into()], vec!["b.save".into()])
    );
    assert_eq!(saves(&pc), ["a.save", "b.save"]);
    assert_eq!(std::fs::read(pc.join("a.save")).unwrap(), b"a1");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_older_manifest_uploads_and_a_real_deletion_keeps_a_copy() {
    let root = tmp("sync-deleted");
    let (pc, deck) = (root.join("pc"), root.join("deck"));
    std::fs::create_dir_all(&pc).unwrap();
    std::fs::create_dir_all(&deck).unwrap();
    let mut cloud = OfflinePlatform::open(root.join("platform")).unwrap();
    std::fs::write(pc.join("a.save"), b"a1").unwrap();
    sync_dir(&pc, &[".save"], &mut cloud).unwrap();
    let old = cloud.read("cloud-sync.json").unwrap().unwrap();
    std::fs::write(pc.join("b.save"), b"b1").unwrap();
    sync_dir(&pc, &[".save"], &mut cloud).unwrap();
    // The manifest from before `b.save` comes back.
    cloud.write("cloud-sync.json", &old).unwrap();
    let r = sync_dir(&pc, &[".save"], &mut cloud).unwrap();
    assert_eq!((r.uploaded, r.deleted_local.len()), (vec!["b.save".into()], 0));
    // Deleted on the other machine: gone here too, with a copy kept.
    sync_dir(&deck, &[".save"], &mut cloud).unwrap();
    std::fs::remove_file(deck.join("a.save")).unwrap();
    sync_dir(&deck, &[".save"], &mut cloud).unwrap();
    let r = sync_dir(&pc, &[".save"], &mut cloud).unwrap();
    assert_eq!(r.deleted_local, ["a.save"]);
    assert_eq!(saves(&pc), ["b.save"]);
    assert_eq!(std::fs::read(pc.join("a.save.cloud-deleted")).unwrap(), b"a1");
    // Saved again under that name: an ordinary upload, and the other machine gets it.
    std::fs::write(pc.join("a.save"), b"a2").unwrap();
    assert_eq!(
        sync_dir(&pc, &[".save"], &mut cloud).unwrap().uploaded,
        ["a.save"]
    );
    assert_eq!(
        sync_dir(&deck, &[".save"], &mut cloud).unwrap().downloaded,
        ["a.save"]
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_conflict_ends_with_the_players_choice() {
    let root = tmp("sync-choice");
    let (pc, deck) = (root.join("pc"), root.join("deck"));
    std::fs::create_dir_all(&pc).unwrap();
    std::fs::create_dir_all(&deck).unwrap();
    let mut cloud = OfflinePlatform::open(root.join("platform")).unwrap();
    std::fs::write(pc.join("a.save"), b"1").unwrap();
    sync_dir(&pc, &[".save"], &mut cloud).unwrap();
    sync_dir(&deck, &[".save"], &mut cloud).unwrap();
    std::fs::write(deck.join("a.save"), b"deck").unwrap();
    sync_dir(&deck, &[".save"], &mut cloud).unwrap();
    std::fs::write(pc.join("a.save"), b"pc").unwrap();
    for _ in 0..2 {
        let r = sync_dir(&pc, &[".save"], &mut cloud).unwrap();
        assert_eq!(r.conflicts, ["a.save"], "stays until the player chooses");
    }
    // Mine: the put-aside copy goes, and the local one is uploaded.
    let aside = pc.join("a.save.cloud-conflict");
    std::fs::remove_file(&aside).unwrap();
    let r = sync_dir(&pc, &[".save"], &mut cloud).unwrap();
    assert_eq!((r.uploaded, r.conflicts.len()), (vec!["a.save".into()], 0));
    assert_eq!(cloud.read("a.save").unwrap().unwrap(), b"pc");
    // Deleted there while played on here: the play is kept and uploaded.
    sync_dir(&deck, &[".save"], &mut cloud).unwrap();
    std::fs::remove_file(deck.join("a.save")).unwrap();
    sync_dir(&deck, &[".save"], &mut cloud).unwrap();
    std::fs::write(pc.join("a.save"), b"pc 2").unwrap();
    let r = sync_dir(&pc, &[".save"], &mut cloud).unwrap();
    assert_eq!((r.uploaded, r.conflicts.len()), (vec!["a.save".into()], 0));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_unfinished_save_and_a_damaged_base_delete_nothing() {
    let root = tmp("sync-unfinished");
    let pc = root.join("pc");
    std::fs::create_dir_all(&pc).unwrap();
    let mut cloud = OfflinePlatform::open(root.join("platform")).unwrap();
    std::fs::write(pc.join("a.msave"), b"1").unwrap();
    sync_dir(&pc, &[".msave"], &mut cloud).unwrap();
    // The save writer stopped between its two renames: only the backup is there.
    std::fs::rename(pc.join("a.msave"), pc.join("a.msave.bak")).unwrap();
    let r = sync_dir(&pc, &[".msave"], &mut cloud).unwrap();
    assert_eq!((r.downloaded, r.deleted_cloud.len()), (vec!["a.msave".into()], 0));
    // A base cut off by a power loss: compared as if never synced.
    std::fs::write(pc.join(".cloud-sync.json"), b"{").unwrap();
    assert_eq!(
        sync_dir(&pc, &[".msave"], &mut cloud).unwrap(),
        SyncReport::default()
    );
    // A save in parts is reported, not half uploaded.
    std::fs::write(pc.join("b.msave"), b"list of parts").unwrap();
    std::fs::create_dir_all(pc.join("b.parts")).unwrap();
    let r = sync_dir(&pc, &[".msave"], &mut cloud).unwrap();
    assert_eq!((r.in_parts, r.uploaded.len()), (vec!["b.msave".into()], 0));
    let _ = std::fs::remove_dir_all(&root);
}

/// A pipe where the writer puts its temporary file stands in for a disk that answers after
/// `held`: opening it waits for a reader, and flushing it fails.
#[cfg(unix)]
fn stalled_disk(tmp_file: &std::path::Path, held: Duration) -> std::thread::JoinHandle<Vec<u8>> {
    std::fs::create_dir_all(tmp_file.parent().unwrap()).unwrap();
    let made = std::process::Command::new("mkfifo")
        .arg(tmp_file)
        .status()
        .unwrap();
    assert!(made.success());
    let tmp_file = tmp_file.to_path_buf();
    std::thread::spawn(move || {
        std::thread::sleep(held);
        std::fs::read(&tmp_file).unwrap()
    })
}

#[cfg(unix)]
#[test]
fn the_game_goes_on_while_the_disk_stands_still() {
    let root = tmp("stall");
    let cloud = root.join("cloud");
    let held = Duration::from_millis(1500);
    let disk = stalled_disk(&cloud.join("a.tmp-write"), held);
    let mut p = OfflinePlatform::open(&root).unwrap();
    p.set_player(7, "Sam");
    let start = Instant::now();
    p.write("a.save", b"one").unwrap();
    for i in 0..100 {
        p.write("b.save", format!("two {i}").as_bytes()).unwrap();
        p.write("c.save", b"three").unwrap();
        p.unlock(&format!("A{i}")).unwrap();
        p.store().unwrap();
        p.find("times", Some((SortOrder::Ascending, ScoreDisplay::Numeric)));
        p.upload("times", i, false, &[]);
    }
    p.delete("c.save").unwrap();
    // Everything reads as if it were on disk.
    assert_eq!(p.read("a.save").unwrap().as_deref(), Some(&b"one"[..]));
    assert_eq!(p.read("b.save").unwrap().as_deref(), Some(&b"two 99"[..]));
    assert_eq!(p.read("c.save").unwrap(), None);
    assert!(p.modified("b.save").unwrap().is_some());
    assert_eq!(p.modified("c.save").unwrap(), None);
    assert_eq!(
        p.list().unwrap(),
        [("a.save".to_string(), 3), ("b.save".to_string(), 6)]
    );
    assert!(start.elapsed() < held / 2, "{:?}", start.elapsed());
    assert!(!cloud.join("b.save").exists(), "the disk still stands still");
    // The write that failed is told once; the ones behind it are done.
    assert_eq!(p.flush().unwrap_err().code, codes::IO);
    p.flush().unwrap();
    assert_eq!(disk.join().unwrap(), b"one");
    assert_eq!(std::fs::read(cloud.join("b.save")).unwrap(), b"two 99");
    assert!(!cloud.join("c.save").exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn dropping_the_platform_finishes_its_writes() {
    let root = tmp("drop");
    let mut p = OfflinePlatform::open(&root).unwrap();
    for i in 0..20 {
        p.write(&format!("s{i}.save"), &[i; 1000]).unwrap();
    }
    p.unlock("LAST").unwrap();
    p.store().unwrap();
    drop(p);
    let again = OfflinePlatform::open(&root).unwrap();
    assert!(again.is_unlocked("LAST").unwrap());
    assert_eq!(again.list().unwrap().len(), 20);
    assert_eq!(again.read("s19.save").unwrap(), Some(vec![19; 1000]));
    let _ = std::fs::remove_dir_all(&root);
}

/// A cloud that notes whether the sync's base was there when it was flushed.
struct Watched {
    cloud: OfflinePlatform,
    base: std::path::PathBuf,
    base_at_flush: Vec<bool>,
}

impl CloudFiles for Watched {
    fn enabled(&self) -> bool {
        self.cloud.enabled()
    }
    fn write(&mut self, name: &str, data: &[u8]) -> Result<()> {
        self.cloud.write(name, data)
    }
    fn read(&self, name: &str) -> Result<Option<Vec<u8>>> {
        self.cloud.read(name)
    }
    fn delete(&mut self, name: &str) -> Result<()> {
        self.cloud.delete(name)
    }
    fn list(&self) -> Result<Vec<(String, u64)>> {
        self.cloud.list()
    }
    fn flush(&mut self) -> Result<()> {
        self.base_at_flush.push(self.base.exists());
        self.cloud.flush()
    }
}

#[test]
fn a_sync_writes_its_base_after_the_cloud() {
    let root = tmp("order");
    let saves = root.join("saves");
    std::fs::create_dir_all(&saves).unwrap();
    std::fs::write(saves.join("a.save"), b"one").unwrap();
    let base = saves.join(".cloud-sync.json");
    let mut cloud = Watched {
        cloud: OfflinePlatform::open(root.join("platform")).unwrap(),
        base: base.clone(),
        base_at_flush: Vec::new(),
    };
    sync_dir(&saves, &[".save"], &mut cloud).unwrap();
    assert_eq!(cloud.base_at_flush, [false]);
    assert!(base.exists());
    let _ = std::fs::remove_dir_all(&root);
}

/// A damaged `achievements.json` (cut off by a power cut, edited by hand) is set aside as
/// `achievements.json.damaged` and the platform opens empty, instead of failing at every
/// start; a stat that is not a finite number is refused, as JSON would write it as `null`.
#[test]
fn a_damaged_platform_file_is_set_aside_and_bad_stats_are_refused() {
    let dir = engine_host::temp_dir("platform-damaged").unwrap();
    let file = dir.path().join("achievements.json");
    std::fs::write(&file, b"{\"unlocked\": [\"FIRST").unwrap();
    let p = OfflinePlatform::open(dir.path()).unwrap();
    assert!(!p.is_unlocked("FIRST_BUILD").unwrap());
    assert_eq!(
        std::fs::read(dir.path().join("achievements.json.damaged")).unwrap(),
        b"{\"unlocked\": [\"FIRST"
    );
    let defs = parse_definitions(DEFS).unwrap();
    let mut t = Tracker::new(defs, p);
    for v in [f32::NAN, f32::INFINITY] {
        assert_eq!(
            t.set_stat("distance", StatValue::Float(v)).unwrap_err().code,
            codes::KIND
        );
    }
    t.set_stat("distance", StatValue::Float(2.5)).unwrap();
    t.store().unwrap();
    t.backend.flush().unwrap();
    assert!(OfflinePlatform::open(dir.path()).is_ok());
}
