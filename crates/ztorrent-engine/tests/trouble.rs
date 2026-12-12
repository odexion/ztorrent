//! What goes wrong between a torrent and its disk, and adding one twice: each
//! test makes the failure happen against a real session on loopback.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use ztorrent_core::command::*;
use ztorrent_core::*;
use ztorrent_engine::{EngineHandle, EngineOptions, spawn};

const SIZE: usize = 3_000_000;

struct Rig {
    h: EngineHandle,
    log: Vec<String>,
    problems: Vec<Problem>,
    rows: Vec<Row>,
    details: Option<Box<Details>>,
}

impl Rig {
    fn start(dir: &Path) -> Rig {
        let mut store = Store::open(dir, None);
        let s = &mut store.data.settings;
        (s.enable_dht, s.enable_lsd, s.enable_upnp, s.enable_utp) = (false, false, false, false);
        s.randomize_port = true;
        s.download_path = dir.join("downloads").to_string_lossy().into_owned();
        let h = spawn(store, EngineOptions { data_dir: dir.to_path_buf(), version: "0.5.0".into() }).expect("engine starts");
        Rig { h, log: vec![], problems: vec![], rows: vec![], details: None }
    }

    fn send(&self, c: Command) {
        self.h.commands.send(c).unwrap();
    }

    fn ask<T>(&self, make: impl FnOnce(Reply<T>) -> Command) -> T {
        let (tx, mut rx) = futures_channel::oneshot::channel();
        self.send(make(tx));
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            match rx.try_recv() {
                Ok(Some(v)) => return v,
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                _ => panic!("no reply"),
            }
        }
    }

    fn until(&mut self, what: &str, secs: u64, mut f: impl FnMut(&Rig) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < deadline {
            match self.h.events.recv_timeout(Duration::from_millis(200)) {
                Ok(Event::Tick { rows, details, .. }) => {
                    (self.rows, self.details) = (rows, details);
                    // A tick from before the torrent was added has no rows.
                    if !self.rows.is_empty() && f(self) {
                        return;
                    }
                }
                Ok(Event::Log(l)) => self.log.push(l.message),
                Ok(Event::Problems(p)) => self.problems.extend(p),
                _ => {}
            }
        }
        panic!("timed out waiting for: {what}\nrows: {:#?}\nlog: {:#?}", self.rows, self.log);
    }

    fn until_state(&mut self, state: State, secs: u64) {
        self.until(&format!("{state:?}"), secs, |r| r.rows.first().is_some_and(|row| row.state == state));
    }

    fn add(&self, source: TorrentSource, paused: bool) -> AddOutcome {
        self.ask(|r| Command::Add { source, options: AddOptions { paused, ..Default::default() }, reply: Some(r) }).expect("added")
    }

    fn logged(&self, needle: &str) -> bool {
        self.log.iter().any(|l| l.contains(needle))
    }

    fn stop(self) {
        self.ask(Command::Shutdown);
        let _ = self.h.thread.join();
    }
}

/// An engine with a port peers can reach. The random port it picks can be refused,
/// with several engines starting at once: then another one is started.
fn listening(dir: &Path) -> (Rig, u16) {
    let mut why = Vec::new();
    for _ in 0..5 {
        let rig = Rig::start(dir);
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let port = rig.ask(Command::Bootstrap).globals.listen_port;
            if port > 0 {
                return (rig, port);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        why.extend(rig.ask(Command::Bootstrap).log.into_iter().map(|l| l.message));
        eprintln!("no port, starting another engine: {why:#?}");
        rig.stop();
    }
    panic!("no engine got a port: {why:#?}");
}

/// An engine seeding `share/data.bin`, its port, and the .torrent it made.
fn seeder(dir: &Path) -> (Rig, u16, PathBuf) {
    let share = dir.join("share");
    std::fs::create_dir_all(&share).unwrap();
    std::fs::write(share.join("data.bin"), (0..SIZE).map(|i| (i % 251) as u8).collect::<Vec<_>>()).unwrap();
    let (mut rig, port) = listening(dir);
    let torrent = dir.join("share.torrent");
    rig.ask(|r| Command::CreateTorrent {
        options: CreateTorrentOptions {
            input_path: share,
            output_path: torrent.clone(),
            trackers: vec![vec!["http://127.0.0.1:1/own".into()]],
            piece_length: 65536,
            start_seeding: true,
            ..Default::default()
        },
        progress: None,
        reply: r,
    })
    .unwrap();
    rig.until_state(State::Seeding, 20);
    (rig, port, torrent)
}

/// Moves a folder, waiting for Windows to see that its files were closed.
fn move_dir(from: &Path, to: &Path) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while let Err(err) = std::fs::rename(from, to) {
        assert!(Instant::now() < deadline, "{} could not be moved: {err}", from.display());
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn id(outcome: AddOutcome) -> String {
    match outcome {
        AddOutcome::Added(id) => id,
        other => panic!("expected a new torrent: {other:?}"),
    }
}

/// Downloads to the end, offering the seeder every two seconds.
fn finish(rig: &mut Rig, id: &str, port: u16, secs: u64) {
    let mut asked: Option<Instant> = None;
    rig.until("the download to finish", secs, |r| {
        if asked.is_none_or(|a| a.elapsed() > Duration::from_secs(2)) {
            r.send(Command::AddPeer { id: id.to_string(), address: format!("127.0.0.1:{port}") });
            asked = Some(Instant::now());
        }
        r.rows[0].state == State::Seeding && r.rows[0].done >= 1.0
    });
}

/// The reported bug. libtorrent answers a failed write by never downloading
/// again, saves that with the resume data, and reports the state as downloading.
/// A folder that refuses writes goes down the same path as a full disk.
#[cfg(unix)]
#[test]
fn a_failed_write_is_an_error_and_start_or_a_restart_recovers_from_it() {
    use std::os::unix::fs::PermissionsExt;
    let (seed_dir, leech_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (seed, port, torrent) = seeder(seed_dir.path());
    let downloads = leech_dir.path().join("downloads");
    let allow = |on: bool| {
        std::fs::set_permissions(&downloads, std::fs::Permissions::from_mode(if on { 0o755 } else { 0o555 })).unwrap();
    };
    std::fs::create_dir_all(&downloads).unwrap();
    allow(false);

    let mut rig = Rig::start(leech_dir.path());
    let t = id(rig.add(TorrentSource::Path(torrent), false));
    let mut asked: Option<Instant> = None;
    rig.until("the failed write to show as an error", 30, |r| {
        if asked.is_none_or(|a| a.elapsed() > Duration::from_secs(2)) {
            r.send(Command::AddPeer { id: t.clone(), address: format!("127.0.0.1:{port}") });
            asked = Some(Instant::now());
        }
        r.rows[0].state == State::Error && !r.problems.is_empty()
    });
    assert!(rig.rows[0].error.as_ref().unwrap().starts_with("Not allowed to use "), "{:?}", rig.rows[0].error);
    assert_eq!(rig.problems.len(), 1, "said once: {:?}", rig.problems);
    rig.stop();

    // The folder is fixed while the app is closed: the next launch just works.
    allow(true);
    let mut rig = Rig::start(leech_dir.path());
    finish(&mut rig, &t, port, 40);
    rig.stop();

    // And without a restart, Start is enough.
    std::fs::remove_dir_all(&downloads).unwrap();
    std::fs::create_dir_all(&downloads).unwrap();
    allow(false);
    let mut rig = Rig::start(leech_dir.path());
    rig.until_state(State::Error, 10);
    rig.send(Command::Recheck(vec![t.clone()]));
    let mut asked: Option<Instant> = None;
    rig.until("the write to fail again", 30, |r| {
        if asked.is_none_or(|a| a.elapsed() > Duration::from_secs(2)) {
            r.send(Command::AddPeer { id: t.clone(), address: format!("127.0.0.1:{port}") });
            asked = Some(Instant::now());
        }
        r.rows[0].state == State::Error && r.rows[0].error.as_ref().is_some_and(|e| e.starts_with("Not allowed"))
    });
    allow(true);
    rig.send(Command::Start(vec![t.clone()]));
    finish(&mut rig, &t, port, 40);
    rig.stop();
    seed.stop();
}

#[test]
fn files_moved_away_are_reported_and_found_again_when_put_back() {
    let dir = tempfile::tempdir().unwrap();
    let (mut rig, _, _) = seeder(dir.path());
    let t = rig.rows[0].id.clone();
    let (here, away) = (dir.path().join("share"), dir.path().join("elsewhere"));
    // A stop records what is on disk; the running check needs that snapshot.
    rig.send(Command::Stop(vec![t.clone()]));
    rig.until_state(State::Stopped, 10);
    rig.send(Command::Start(vec![t.clone()]));
    rig.until_state(State::Seeding, 10);

    // While it runs, where the system lets a folder in use be moved.
    if cfg!(windows) {
        rig.send(Command::Stop(vec![t.clone()]));
        rig.until_state(State::Stopped, 10);
        move_dir(&here, &away);
        rig.send(Command::Start(vec![t.clone()]));
    } else {
        move_dir(&here, &away);
    }
    rig.until_state(State::Error, 30);
    assert!(rig.rows[0].error.as_ref().unwrap().starts_with("Files not found in "), "{:?}", rig.rows[0].error);
    assert_eq!(rig.rows[0].done, 1.0, "what it had is remembered");
    rig.until("the window told", 5, |r| r.problems.len() == 1);

    // Start while they are still gone says so again rather than pretending.
    rig.send(Command::Start(vec![t.clone()]));
    rig.until("told again", 5, |r| r.problems.len() == 2 && r.rows[0].state == State::Error);
    assert!(!here.exists(), "nothing was created in their place");

    // Put back: Start seeds, without a check of everything.
    move_dir(&away, &here);
    rig.send(Command::Start(vec![t.clone()]));
    rig.until_state(State::Seeding, 10);
    rig.stop();

    // Moved while the app was closed.
    move_dir(&here, &away);
    let mut rig = Rig::start(dir.path());
    rig.until_state(State::Error, 10);
    assert!(!here.exists());

    // Gone for good: a forced check accepts that and downloads again.
    rig.send(Command::Recheck(vec![t.clone()]));
    rig.until("downloading from nothing", 20, |r| r.rows[0].state == State::Downloading && r.rows[0].done == 0.0);
    rig.stop();
}

#[test]
fn set_location_follows_files_that_moved() {
    let dir = tempfile::tempdir().unwrap();
    let (mut rig, _, _) = seeder(dir.path());
    let t = rig.rows[0].id.clone();
    let set = |rig: &Rig, folder: &Path| rig.ask(|reply| Command::SetLocation { ids: vec![t.clone()], folder: folder.into(), reply });
    rig.send(Command::Stop(vec![t.clone()]));
    rig.until_state(State::Stopped, 10);
    let (one, two, wrong) = (dir.path().join("one"), dir.path().join("two"), dir.path().join("wrong"));
    for d in [&one, &two, &wrong] {
        std::fs::create_dir_all(d).unwrap();
    }
    move_dir(&dir.path().join("share"), &one.join("share"));
    rig.send(Command::Start(vec![t.clone()]));
    rig.until_state(State::Error, 10);

    // A folder without them changes nothing, and says why.
    let r = set(&rig, &wrong);
    assert!(r.done.is_empty() && r.refused[0].contains("is not in"), "{r:?}");
    rig.until_state(State::Error, 5);
    assert_eq!(rig.rows[0].save_path, dir.path().to_string_lossy());

    // The right one starts it, and the contents are checked rather than believed.
    rig.log.clear();
    assert_eq!(set(&rig, &one).done, ["share"]);
    rig.until("seeding from there, checked", 20, |r| r.rows[0].state == State::Seeding && r.logged("Re-check of \"share\" complete (100.0%)"));
    assert_eq!(rig.rows[0].save_path, one.to_string_lossy());

    // The torrent's own folder does as well as the one it is in. Paused stays paused.
    rig.send(Command::Pause(vec![t.clone()]));
    rig.until_state(State::Paused, 5);
    move_dir(&one.join("share"), &two.join("share"));
    assert_eq!(set(&rig, &two.join("share")).done, ["share"]);
    rig.until("the new folder", 5, |r| r.rows[0].save_path == two.to_string_lossy() && r.rows[0].state == State::Paused);
    rig.stop();

    // Remembered across a restart, and the check still owed is still done.
    let file = two.join("share/data.bin");
    let mut bytes = std::fs::read(&file).unwrap();
    bytes[..65536].fill(0);
    std::fs::write(&file, bytes).unwrap();
    let mut rig = Rig::start(dir.path());
    rig.until_state(State::Paused, 5);
    rig.send(Command::Start(vec![t.clone()]));
    rig.until("the damaged piece found", 20, |r| r.rows[0].state == State::Downloading && r.rows[0].done > 0.9);
    rig.stop();
}

#[test]
fn a_recheck_works_on_a_paused_and_on_a_stopped_torrent() {
    let dir = tempfile::tempdir().unwrap();
    let (mut rig, _, _) = seeder(dir.path());
    let t = rig.rows[0].id.clone();
    rig.send(Command::Pause(vec![t.clone()]));
    rig.until_state(State::Paused, 5);
    rig.send(Command::Recheck(vec![t.clone()]));
    rig.until("checked, and paused still", 20, |r| r.logged("Re-check of \"share\" complete (100.0%)") && r.rows[0].state == State::Paused);

    // Damage of the same size: the resume data cannot tell, only hashing can.
    rig.send(Command::Stop(vec![t.clone()]));
    rig.until_state(State::Stopped, 10);
    let file = dir.path().join("share/data.bin");
    let mut bytes = std::fs::read(&file).unwrap();
    bytes[..65536].fill(0);
    std::fs::write(&file, bytes).unwrap();
    rig.log.clear();
    rig.send(Command::Recheck(vec![t]));
    rig.until("the damage found", 20, |r| r.logged("Re-check of \"share\" complete (97.8%)"));
    rig.stop();
}

#[test]
fn adding_a_torrent_again_merges_what_it_brings() {
    let dir = tempfile::tempdir().unwrap();
    let (seed, port, torrent) = seeder(dir.path());
    let leech_dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::start(leech_dir.path());
    let hash = seed.rows[0].info_hash.clone();

    // A bare magnet with nobody to ask, then one that names a tracker and a peer:
    // that peer is all it takes to finish.
    let t = id(rig.add(TorrentSource::parse(&hash), false));
    rig.send(Command::Details(Some(t.clone())));
    let more = format!("magnet:?xt=urn:btih:{hash}&tr=http://127.0.0.1:2/a&tr=http://127.0.0.1:3/b&x.pe=127.0.0.1:{port}");
    let AddOutcome::Merged(m) = rig.add(TorrentSource::parse(&more), false) else { panic!("merged") };
    assert_eq!((m.id.as_str(), m.trackers, m.peers), (t.as_str(), 2, 1));
    rig.until("the merged peer to finish it", 40, |r| r.rows[0].done >= 1.0 && r.rows[0].state == State::Seeding);
    assert_eq!(rig.rows.len(), 1);
    let has = |r: &Rig, url: &str| r.details.as_ref().is_some_and(|d| d.trackers.iter().any(|t| t.url == url));
    rig.until("both trackers", 5, |r| has(r, "http://127.0.0.1:2/a") && has(r, "http://127.0.0.1:3/b"));

    let AddOutcome::Merged(m) = rig.add(TorrentSource::parse(&more.replace("&x.pe", "&x")), false) else { panic!() };
    assert!(!m.gained(), "a third time brings nothing: {m:?}");

    // Into a stopped torrent, from a .torrent and by hand; kept across a restart.
    rig.send(Command::Stop(vec![t.clone()]));
    rig.until_state(State::Stopped, 10);
    let AddOutcome::Merged(m) = rig.add(TorrentSource::Path(torrent), false) else { panic!() };
    assert_eq!((m.trackers, m.metadata), (1, false));
    rig.send(Command::AddTracker { id: t.clone(), url: "http://127.0.0.1:4/hand".into() });
    rig.until("shown while stopped", 5, |r| has(r, "http://127.0.0.1:4/hand"));
    rig.stop();
    let mut rig = Rig::start(leech_dir.path());
    rig.send(Command::Details(Some(t.clone())));
    rig.send(Command::Start(vec![t]));
    rig.until("all of them in the session", 10, |r| {
        r.rows[0].state == State::Seeding
            && ["2/a", "3/b", "1/own", "4/hand"].iter().all(|u| has(r, &format!("http://127.0.0.1:{u}")))
    });
    rig.stop();
    seed.stop();
}

#[test]
fn a_torrent_file_gives_a_waiting_magnet_its_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let (seed, port, torrent) = seeder(dir.path());
    let hash = seed.rows[0].info_hash.clone();
    for stopped in [false, true] {
        let leech_dir = tempfile::tempdir().unwrap();
        let mut rig = Rig::start(leech_dir.path());
        let t = id(rig.add(TorrentSource::parse(&hash), false));
        rig.until_state(State::Metadata, 10);
        if stopped {
            rig.send(Command::Stop(vec![t.clone()]));
            rig.until_state(State::Stopped, 10);
        }
        let AddOutcome::Merged(m) = rig.add(TorrentSource::Path(torrent.clone()), false) else { panic!() };
        assert!(m.metadata && m.name == "share", "{m:?}");
        if stopped {
            rig.send(Command::Start(vec![t.clone()]));
        }
        rig.until_state(State::Downloading, 10);
        finish(&mut rig, &t, port, 40);
        // The state turns before the file is given its final name.
        let file = leech_dir.path().join("downloads/share/data.bin");
        rig.until("the .part dropped", 10, |_| file.exists());
        assert_eq!(std::fs::metadata(&file).unwrap().len(), SIZE as u64);
        rig.stop();
    }
    seed.stop();
}

/// A torrent that failed used to keep its place in the queue, and pausing one did
/// not hand its place on.
#[test]
fn a_failed_or_paused_torrent_gives_up_its_place_in_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    let state = serde_json::json!({
        "settings": { "enableDHT": false, "enableUPnP": false, "maxActiveDownloads": 1 },
        "torrents": [
            { "id": "bad", "name": "Bad", "savePath": dir.path(), "state": "downloading", "order": 0 },
            { "id": "a", "name": "A", "magnetURI": format!("magnet:?xt=urn:btih:{}", "a".repeat(40)), "infoHash": "a".repeat(40), "savePath": dir.path(), "state": "downloading", "order": 1 },
            { "id": "b", "name": "B", "magnetURI": format!("magnet:?xt=urn:btih:{}", "b".repeat(40)), "infoHash": "b".repeat(40), "savePath": dir.path(), "state": "queued", "order": 2 }
        ]
    });
    std::fs::write(dir.path().join("ztorrent-state.json"), state.to_string()).unwrap();
    let mut rig = Rig::start(dir.path());
    let states = |r: &Rig| r.rows.iter().map(|r| r.state).collect::<Vec<_>>();
    rig.until("the next one running", 10, |r| states(r) == [State::Error, State::Metadata, State::Queued]);
    rig.send(Command::Pause(vec!["a".into()]));
    rig.until("the one after that", 10, |r| states(r) == [State::Error, State::Paused, State::Metadata]);
    rig.stop();
}

/// Held by the kill switch is not paused by the user.
#[test]
fn a_torrent_held_for_its_interface_is_not_saved_as_paused() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), None);
    store.data.settings.bind_interface = "utun-not-here".into();
    store.flush();
    let mut rig = Rig::start(dir.path());
    let t = id(rig.add(TorrentSource::parse(&"c".repeat(40)), false));
    rig.until_state(State::Paused, 10);
    rig.send(Command::Start(vec![t]));
    rig.until("a few ticks", 10, |r| r.logged("Started"));
    assert_eq!(rig.rows[0].state, State::Paused, "Start does not get round it");
    rig.stop();
    let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.path().join("ztorrent-state.json")).unwrap()).unwrap();
    assert_eq!(saved["torrents"][0]["state"], "queued");
}

/// The real thing, on a disk that really fills up. Needs a small volume with
/// nothing else on it: ZTORRENT_SMALL_DISK=/Volumes/Small, a few MB in size.
#[test]
#[ignore = "needs a small volume to fill"]
fn a_full_disk_goes_on_by_itself_once_there_is_room() {
    let small = PathBuf::from(std::env::var("ZTORRENT_SMALL_DISK").expect("ZTORRENT_SMALL_DISK"));
    let filler = small.join("filler");
    let _ = std::fs::remove_file(&filler);
    let _ = std::fs::remove_dir_all(small.join("share"));
    // Fill it to the last byte, then give a little back.
    let mut f = std::fs::File::create(&filler).unwrap();
    let mut written = 0u64;
    while std::io::Write::write_all(&mut f, &[7u8; 4096]).is_ok() {
        written += 4096;
    }
    f.set_len(written.saturating_sub(1_000_000)).unwrap();
    drop(f);

    let (seed_dir, leech_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (seed, port, torrent) = seeder(seed_dir.path());
    let mut rig = Rig::start(leech_dir.path());
    let options = AddOptions { save_path: Some(small.to_string_lossy().into_owned()), ..Default::default() };
    let t = id(rig.ask(|r| Command::Add { source: TorrentSource::Path(torrent), options, reply: Some(r) }).unwrap());
    let mut asked: Option<Instant> = None;
    rig.until("disk full", 60, |r| {
        if asked.is_none_or(|a| a.elapsed() > Duration::from_secs(2)) {
            r.send(Command::AddPeer { id: t.clone(), address: format!("127.0.0.1:{port}") });
            asked = Some(Instant::now());
        }
        r.rows[0].state == State::Error && r.rows[0].error.as_ref().is_some_and(|e| e.starts_with("Disk full."))
    });
    std::fs::remove_file(&filler).unwrap();
    finish(&mut rig, &t, port, 90);
    assert!(rig.logged("There is room on the disk again"));
    let got = std::fs::read(small.join("share/data.bin")).unwrap();
    assert!(got.iter().enumerate().all(|(i, b)| *b == (i % 251) as u8) && got.len() == SIZE);
    rig.stop();
    seed.stop();
}
