//! The ztorrent engine: one thread that owns the libtorrent session, the
//! library of torrents and the state file, and answers the window only through
//! the command set in `ztorrent_core::command`.
//!
//! It is the port of electron/engine.js, egress.js and part-store.js. The rules
//! those files wrote down -- fail closed, snapshot what the UI needs onto the
//! record, one helper for the effective rates -- are kept here, with the comments
//! that explain them.

mod config;
mod details;
mod disk;
mod net;
mod paths;
mod search;
mod torrent;

pub use details::share_ratio;
pub use net::{client as http_client, fetch_torrent, list_interfaces};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use torrent::{PART_SUFFIX, Torrent, plan_parts};
use ztorrent_core::command::*;
use ztorrent_core::egress::{self, EgressPolicy};
use ztorrent_core::settings::{self, Settings};
use ztorrent_core::*;
use ztorrent_lt_sys as lt;

const TICK: Duration = Duration::from_secs(1);
const RESUME_EVERY: Duration = Duration::from_secs(300);
const SNAPSHOT_EVERY: Duration = Duration::from_secs(30);
const FILES_EVERY: Duration = Duration::from_secs(10);
const RETRY_WAIT_MAX: Duration = Duration::from_secs(1800);
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

pub struct EngineOptions {
    /// Where the state file lives; resume data goes beside it.
    pub data_dir: PathBuf,
    pub version: String,
}

pub struct EngineHandle {
    pub commands: flume::Sender<Command>,
    pub events: flume::Receiver<Event>,
    pub thread: std::thread::JoinHandle<()>,
}

/// Starts the engine thread. Fails if the session cannot be created.
pub fn spawn(store: Store, options: EngineOptions) -> anyhow::Result<EngineHandle> {
    let (cmd_tx, cmd_rx) = flume::unbounded::<Command>();
    let (ev_tx, ev_rx) = flume::unbounded::<Event>();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
    let thread = std::thread::Builder::new().name("ztorrent-engine".into()).spawn(move || {
        match Engine::start(store, options, ev_tx) {
            Ok(mut engine) => {
                let _ = ready_tx.send(Ok(()));
                engine.run(cmd_rx);
            }
            Err(err) => {
                let _ = ready_tx.send(Err(format!("{err:#}")));
            }
        }
    })?;
    match ready_rx.recv() {
        Ok(Ok(())) => Ok(EngineHandle { commands: cmd_tx, events: ev_rx, thread }),
        Ok(Err(e)) => Err(anyhow::anyhow!(e)),
        Err(_) => Err(anyhow::anyhow!("the engine thread exited while starting")),
    }
}

/// Work finished on a helper thread, handed back to the engine thread.
enum Internal {
    Log(String, LogLevel),
    Fetched { bytes: Result<Vec<u8>, String>, options: AddOptions, reply: Option<Reply<Result<AddOutcome, String>>> },
    Created { options: CreateTorrentOptions, bytes: Vec<u8> },
    /// Torrents whose files were not where they should be, to be looked at again.
    Missing(Vec<String>),
    /// Where a torrent's web seed sends its readers; see [`net::web_seed_home`].
    SeedHome { handle: u64, url: String },
}

pub(crate) struct Engine {
    pub(crate) store: Store,
    pub(crate) session: lt::cxx::UniquePtr<lt::Session>,
    pub(crate) torrents: Vec<Torrent>,
    by_handle: HashMap<u64, String>,
    events: flume::Sender<Event>,
    internal_tx: flume::Sender<Internal>,
    internal_rx: flume::Receiver<Internal>,
    log: VecDeque<LogLine>,
    selected: Option<String>,
    /// Preferences as they were at start-up: the ones that need a restart are
    /// always read from here.
    pub(crate) started: Settings,
    pub(crate) policy: Option<EgressPolicy>,
    pub(crate) listen_port: u16,
    resume_dir: PathBuf,
    version: String,
    order_seq: i64,
    next_tick: Instant,
    next_resume: Instant,
    next_snapshot: Instant,
    next_interface: Instant,
    next_files: Instant,
    /// A look at the files is under way on its own thread.
    looking: bool,
    problems: Vec<Problem>,
    /// The state file could not be written, and the user has been told.
    save_failed: bool,
    /// None until the bound interface has been looked at once.
    bind_address: Option<Option<String>>,
    suspended: Vec<String>,
}

/// A port free for both TCP and uTP (which is UDP) right now. Windows sets blocks
/// of ports aside for Hyper-V, WSL and Docker, for each of the two on its own, and
/// a port free for one can be refused for the other.
fn free_port() -> Option<u16> {
    use std::net::{TcpListener, UdpSocket};
    // Refused ones are held on to, so that the system does not offer them again.
    let (mut tcp, mut udp) = (Vec::new(), Vec::new());
    for _ in 0..64 {
        let socket = UdpSocket::bind(("0.0.0.0", 0)).ok()?;
        let port = socket.local_addr().ok()?.port();
        if TcpListener::bind(("0.0.0.0", port)).is_ok() {
            return Some(port);
        }
        udp.push(socket);
        let listener = TcpListener::bind(("0.0.0.0", 0)).ok()?;
        let port = listener.local_addr().ok()?.port();
        if UdpSocket::bind(("0.0.0.0", port)).is_ok() {
            return Some(port);
        }
        tcp.push(listener);
    }
    None
}

/// Whether a disk error says more about why a torrent stopped than the one it
/// stopped with. A folder that may not be written to never gets its files, so
/// "not found" can come before or after the real reason.
fn explains_more(new: i64, shown: i64) -> bool {
    let vague = |fault| matches!(fault, lt::fault::OTHER | lt::fault::NOT_FOUND);
    vague(shown) && !vague(new)
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

impl Engine {
    fn start(store: Store, options: EngineOptions, events: flume::Sender<Event>) -> anyhow::Result<Engine> {
        let mut settings = store.settings().clone();
        // A random port is chosen here, once, instead of being left to
        // libtorrent: it opens a socket per interface, and with port 0 each one
        // gets a port of its own (on Windows the first one reported is not
        // loopback's). One port for all of them is also what peers are told.
        if settings.randomize_port {
            if let Some(port) = free_port() {
                settings.listen_port = port.into();
                settings.randomize_port = false;
            }
        }
        // Decided before the session exists: the policy decides what the session
        // is even allowed to switch on.
        let policy = EgressPolicy::from_settings(&settings);
        let config = config::session_config(&settings, &settings, policy.as_ref(), &options.version);
        let session = lt::new_session(&config).map_err(|e| anyhow::anyhow!("could not start the torrent session: {}", e.what()))?;
        let (internal_tx, internal_rx) = flume::unbounded();
        let now = Instant::now();
        let mut engine = Engine {
            store,
            session,
            torrents: Vec::new(),
            by_handle: HashMap::new(),
            events,
            internal_tx,
            internal_rx,
            log: VecDeque::new(),
            selected: None,
            started: settings,
            policy,
            listen_port: 0,
            resume_dir: options.data_dir.join("resume"),
            version: options.version,
            order_seq: 0,
            next_tick: now,
            next_resume: now + RESUME_EVERY,
            next_snapshot: now + SNAPSHOT_EVERY,
            next_interface: now,
            next_files: now + FILES_EVERY,
            looking: false,
            problems: Vec::new(),
            save_failed: false,
            bind_address: None,
            suspended: Vec::new(),
        };
        engine.log_start();
        // The bound interface is looked at before any torrent is added, so with
        // it down at launch every restored torrent starts held, not running.
        if engine.policy.as_ref().is_some_and(|p| p.bind.is_some()) {
            engine.next_interface = now + Duration::from_secs(1);
            engine.check_interface();
        }
        engine.restore_session();
        Ok(engine)
    }

    fn log_start(&mut self) {
        self.log("ztorrent started. Listening for peers.", LogLevel::Info);
        if self.started.encryption == 2 {
            self.log(
                "Requiring protocol encryption: peers that will not encrypt are refused. This shrinks the pool of usable peers.",
                LogLevel::Info,
            );
        }
        if let Some(policy) = self.policy.clone() {
            let addr = policy.bind.as_deref().and_then(net::bind_address).map(|a| a.to_string());
            self.log(
                format!("Trackers, web seeds and peer connections go out via {}.", policy.describe(addr.as_deref())),
                LogLevel::Info,
            );
            let mut off = vec!["local discovery", "uTP", "port mapping", "udp:// trackers"];
            if policy.proxy.is_some() {
                off.insert(0, "DHT");
            }
            self.log(format!("{} are off while this is on -- none of them can be routed.", off.join(", ")), LogLevel::Info);
            if policy.proxy.is_some() {
                self.log("Inbound listeners closed: with a proxy, connections are outgoing only.", LogLevel::Info);
            }
        }
    }

    // --------------------------------------------------------------- loop

    fn run(&mut self, commands: flume::Receiver<Command>) {
        loop {
            loop {
                match commands.try_recv() {
                    Ok(Command::Shutdown(reply)) => {
                        self.shutdown();
                        let _ = reply.send(());
                        return;
                    }
                    Ok(cmd) => self.handle(cmd),
                    Err(flume::TryRecvError::Empty) => break,
                    Err(flume::TryRecvError::Disconnected) => {
                        self.shutdown();
                        return;
                    }
                }
            }
            while let Ok(msg) = self.internal_rx.try_recv() {
                self.handle_internal(msg);
            }
            if self.session.pin_mut().wait_for_alert(50) {
                self.drain_alerts();
            }
            let now = Instant::now();
            if self.policy.as_ref().is_some_and(|p| p.bind.is_some()) && now >= self.next_interface {
                self.next_interface = now + Duration::from_secs(1);
                self.check_interface();
            }
            if now >= self.next_tick {
                self.next_tick = now + TICK;
                self.tick();
            }
            if now >= self.next_resume {
                self.next_resume = now + RESUME_EVERY;
                for t in &self.torrents {
                    if let (Some(h), true) = (t.handle, t.live()) {
                        self.session.save_resume_data(h);
                    }
                }
            }
            if now >= self.next_files && !self.looking {
                self.next_files = now + FILES_EVERY;
                self.look_for_files();
            }
            self.store.flush_if_due();
            self.report_save_error();
        }
    }

    /// Once when saving starts to fail and once when it works again.
    fn report_save_error(&mut self) {
        match (self.store.save_error.clone(), self.save_failed) {
            (Some(err), false) => {
                self.save_failed = true;
                self.log(format!("Could not save the torrent list: {err}. Trying again until it works."), LogLevel::Error);
            }
            (None, true) => {
                self.save_failed = false;
                self.log("The torrent list is saved again.", LogLevel::Info);
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------- trouble

    /// Records why a torrent stopped, and tells the log and the window, once.
    fn problem(&mut self, i: usize, code: i64, message: String) {
        let t = &mut self.torrents[i];
        // One full disk fails a write for every block in flight.
        let again = t.error.is_some() && code != lt::fault::OTHER && t.fault == code;
        if again || t.error.as_ref() == Some(&message) {
            return;
        }
        t.error = Some(message.clone());
        t.fault = code;
        t.rechecking = false;
        if code == lt::fault::DISK_FULL {
            t.retry_at = Some(Instant::now() + t.retry_wait);
            t.retry_wait = (t.retry_wait * 2).min(RETRY_WAIT_MAX);
        }
        let (id, name) = (t.rec.id.clone(), t.rec.name.clone());
        self.log(format!("Error on \"{name}\": {message}"), LogLevel::Error);
        self.problems.push(Problem { id, name, message });
    }

    /// Looks for the files of every running torrent, off this thread. An open file
    /// goes on being read and written after it is moved, so nothing else notices.
    fn look_for_files(&mut self) {
        let running: Vec<(String, disk::Expected)> = self
            .torrents
            .iter()
            .filter(|t| t.live() && !t.rechecking && matches!(t.state(), State::Downloading | State::Seeding))
            .map(|t| (t.rec.id.clone(), disk::expected(t)))
            .collect();
        if running.is_empty() {
            return;
        }
        self.looking = true;
        let tx = self.internal_tx.clone();
        std::thread::spawn(move || {
            let gone = running.into_iter().filter(|(_, e)| e.missing().is_some()).map(|(id, _)| id).collect();
            let _ = tx.send(Internal::Missing(gone));
        });
    }

    /// Asks a torrent's web seeds, off this thread, whether its files are kept on
    /// another server, and gives that one to the session too.
    fn find_seed_homes(&self, handle: u64) {
        let done = self.by_handle.get(&handle).and_then(|id| self.index(id)).is_none_or(|i| self.torrents[i].rec.progress >= 1.0);
        if done {
            return;
        }
        let meta = self.session.meta(handle);
        // One file has no pieces shared with another, so nothing can be missed.
        let mut files: Vec<_> = self.session.files(handle).into_iter().filter(|f| f.size > 0 && !f.pad).collect();
        files.sort_by_key(|f| f.size);
        if files.len() < 2 || meta.url_seeds.is_empty() {
            return;
        }
        let file = torrent::strip_part(&files[0].path).to_string();
        // Each on its own: a server that is gone takes its time to say nothing.
        for seed in meta.url_seeds.iter().take(4).cloned() {
            let (known, file) = (meta.url_seeds.clone(), file.clone());
            let (policy, version, tx) = (self.policy.clone(), self.version.clone(), self.internal_tx.clone());
            std::thread::spawn(move || {
                if let Some(url) = net::web_seed_home(&seed, &file, policy.as_ref(), &version)
                    && !known.contains(&url)
                {
                    let _ = tx.send(Internal::SeedHome { handle, url });
                }
            });
        }
    }

    /// Takes a torrent whose files are gone out of the session, so it neither
    /// claims to seed what is not there nor quietly downloads it all again.
    /// Returns whether it did.
    fn halt_if_missing(&mut self, i: usize) -> bool {
        let Some(message) = disk::expected(&self.torrents[i]).missing() else { return false };
        self.leave_session(i);
        self.torrents[i].want_start = false;
        self.torrents[i].rec.state = State::Error;
        self.problem(i, lt::fault::NOT_FOUND, message);
        true
    }

    /// A full disk is the one error that passes by itself: once there is room, the
    /// torrents it stopped go on.
    fn retry_full_disks(&mut self) {
        let now = Instant::now();
        for i in 0..self.torrents.len() {
            let t = &self.torrents[i];
            let Some(h) = t.handle.filter(|_| t.live()) else { continue };
            if t.fault != lt::fault::DISK_FULL || !t.want_start || t.state() != State::Error || t.retry_at.is_none_or(|at| now < at) {
                continue;
            }
            let left = (t.status.total_wanted - t.status.total_wanted_done).max(0) as u64;
            let free = lt::free_space(&t.rec.save_path);
            let t = &mut self.torrents[i];
            t.retry_at = Some(now + torrent::RETRY_WAIT);
            if free < 0 || (free as u64) < left.min(disk::ROOM_TO_RESUME) {
                continue;
            }
            t.clear_error();
            let name = t.rec.name.clone();
            self.session.recover(h);
            self.resume_or_hold(i);
            self.log(format!("There is room on the disk again; \"{name}\" goes on."), LogLevel::Info);
        }
    }

    /// Resumes a torrent, unless the bound interface is down: then it waits for
    /// that with the others, so pressing Start cannot get round the kill switch.
    fn resume_or_hold(&mut self, i: usize) {
        let Some(h) = self.torrents[i].handle else { return };
        let id = self.torrents[i].rec.id.clone();
        self.suspended.retain(|s| *s != id);
        if self.bind_address == Some(None) {
            self.suspended.push(id);
        } else {
            self.session.resume(h);
        }
        self.torrents[i].status = self.session.status(h);
    }

    fn emit(&self, event: Event) {
        let _ = self.events.send(event);
    }

    pub(crate) fn log(&mut self, message: impl Into<String>, level: LogLevel) {
        let line = LogLine { time: now_ms(), message: message.into(), level };
        self.log.push_back(line.clone());
        while self.log.len() > LOG_LIMIT {
            self.log.pop_front();
        }
        self.emit(Event::Log(line));
    }

    fn index(&self, id: &str) -> Option<usize> {
        self.torrents.iter().position(|t| t.id() == id)
    }

    fn index_of_handle(&self, handle: u64) -> Option<usize> {
        let id = self.by_handle.get(&handle)?.clone();
        self.index(&id)
    }

    fn tick(&mut self) {
        let before: Vec<State> = self.torrents.iter().map(|t| t.state()).collect();
        self.refresh_status();
        // A state the list shows differently -- checking done, a download become a
        // seed -- is written straight away rather than at the next snapshot.
        if self.torrents.iter().zip(&before).any(|(t, b)| t.state() != *b) {
            self.persist();
        }
        self.enforce_seed_goals();
        self.retry_full_disks();
        if !self.problems.is_empty() {
            let problems = std::mem::take(&mut self.problems);
            self.emit(Event::Problems(problems));
        }
        self.session.pin_mut().post_session_stats();
        if Instant::now() >= self.next_snapshot {
            self.next_snapshot = Instant::now() + SNAPSHOT_EVERY;
            for i in 0..self.torrents.len() {
                self.sync_record(i, true);
            }
            self.persist();
        }
        self.send_tick();
    }

    fn send_tick(&self) {
        let rows = self.rows();
        let globals = self.globals();
        let details = self.selected.as_deref().and_then(|id| self.details(id)).map(Box::new);
        self.emit(Event::Tick { rows, globals, details });
    }

    fn refresh_status(&mut self) {
        for t in &mut self.torrents {
            let Some(h) = t.handle else { continue };
            t.status = self.session.status(h);
            if t.status.valid {
                t.up_at_spawn.get_or_insert(t.status.all_time_upload);
                t.down_at_spawn.get_or_insert(t.status.all_time_download);
                t.active_at_spawn.get_or_insert(t.status.active_duration);
                t.finished_at_spawn.get_or_insert(t.status.finished_duration);
            }
        }
    }

    // ------------------------------------------------------------ session

    fn restore_session(&mut self) {
        let saved = std::mem::take(&mut self.store.data.torrents);
        let count = saved.len();
        for mut rec in saved {
            if rec.id.is_empty() {
                rec.id = uuid::Uuid::new_v4().to_string();
            }
            if rec.name.is_empty() {
                rec.name = "Unknown".into();
            }
            if rec.added_on == 0 {
                rec.added_on = now_ms();
            }
            let order = rec.order.unwrap_or(self.order_seq);
            rec.order = Some(order);
            self.order_seq = self.order_seq.max(order + 1);
            let mut t = Torrent::new(rec);
            t.want_start = !matches!(t.rec.state, State::Stopped | State::Paused);
            if !t.want_start && t.rec.state != State::Paused {
                t.rec.state = State::Stopped;
            }
            self.torrents.push(t);
        }
        if count > 0 {
            self.log(format!("Restored {count} torrent(s) from the previous session."), LogLevel::Info);
        }
        // Through the queue, so a restart never starts more than the limits allow.
        self.pump_queue();
        self.persist();
    }

    /// Copies what only a running torrent knows onto its record, so the tabs keep
    /// working when it stops. `heavy` also takes the piece map and file list.
    fn sync_record(&mut self, i: usize, heavy: bool) {
        let t = &self.torrents[i];
        let Some(h) = t.handle.filter(|_| t.live()) else { return };
        let (done, length, has_meta) = (t.done(), t.length(), t.status.has_metadata);
        let name = t.status.name.clone();
        let t = &mut self.torrents[i];
        t.rec.progress = done;
        t.rec.length = length;
        if has_meta && !name.is_empty() {
            t.rec.name = name;
        }
        if !heavy || !has_meta {
            return;
        }
        let map = self.session.piece_map(h);
        let meta = self.session.meta(h);
        let files = self.session.files(h);
        let t = &mut self.torrents[i];
        if !map.is_empty() {
            t.rec.piece_count = map.len() as u64;
            t.rec.bitfield = Some(details::pack_bitfield(&map));
        }
        if meta.has_metadata {
            t.rec.piece_length = meta.piece_length.max(0) as u64;
            let old = t.rec.meta.clone().unwrap_or_default();
            t.rec.meta = Some(TorrentMeta {
                comment: if old.comment.is_empty() { meta.comment.clone() } else { old.comment },
                created_by: if old.created_by.is_empty() { meta.creator.clone() } else { old.created_by },
                created_on: if old.created_on == 0 { meta.created * 1000 } else { old.created_on },
                private: meta.private_flag,
            });
            // Added to, never replaced: the session does not know the udp://
            // trackers a proxy keeps out of it, and they are wanted again after.
            add_missing(&mut t.rec.announce, &meta.trackers);
            add_missing(&mut t.rec.web_seeds, &meta.url_seeds);
        }
        if !files.is_empty() {
            t.rec.files = Some(
                files
                    .iter()
                    .map(|f| {
                        let size = f.size.max(0) as u64;
                        FileSnap {
                            name: torrent::strip_part(&f.name).to_string(),
                            path: torrent::strip_part(&f.path).to_string(),
                            length: size,
                            downloaded: f.downloaded.max(0) as u64,
                            progress: if size > 0 { f.downloaded.max(0) as f64 / size as f64 } else { 1.0 },
                        }
                    })
                    .collect(),
            );
        }
    }

    fn persist(&mut self) {
        for i in 0..self.torrents.len() {
            self.sync_record(i, false);
        }
        let rows: Vec<TorrentRecord> = self
            .torrents
            .iter()
            .map(|t| {
                let mut r = t.rec.clone();
                r.uploaded_base = t.uploaded();
                r.downloaded_base = t.downloaded();
                r.active_base = t.active_secs();
                r.finished_base = t.finished_secs();
                r.state = t.saved_state();
                r
            })
            .collect();
        self.store.data.torrents = rows;
        self.store.save();
    }

    fn resume_path(&self, t: &Torrent) -> Option<PathBuf> {
        let hash = t.rec.info_hash.as_deref()?;
        (hash.len() >= 40 && hash.chars().all(|c| c.is_ascii_hexdigit())).then(|| self.resume_dir.join(format!("{hash}.resume")))
    }

    fn write_resume(&mut self, i: usize, data: &[u8]) {
        let Some(path) = self.resume_path(&self.torrents[i]) else { return };
        // Waiting to be checked from scratch, so what this claims is not to be
        // believed -- not after a restart either, which forgets the check was due.
        if self.torrents[i].verify {
            let _ = std::fs::remove_file(path);
            return;
        }
        let tmp = path.with_extension("resume.tmp");
        let result = std::fs::create_dir_all(&self.resume_dir)
            .and_then(|_| std::fs::write(&tmp, data))
            .and_then(|_| std::fs::rename(&tmp, &path));
        if let Err(err) = result {
            let name = self.torrents[i].rec.name.clone();
            self.log(format!("Could not save the progress of \"{name}\": {err}"), LogLevel::Warn);
        }
    }

    // ------------------------------------------------------------- queue

    /// Starts as many wanting-to-run torrents as the queue settings allow.
    fn pump_queue(&mut self) {
        let s = self.store.settings().clone();
        let mut order: Vec<usize> = (0..self.torrents.len()).collect();
        order.sort_by_key(|&i| self.torrents[i].order());

        let mut active_total = 0;
        let mut active_downloads = 0;
        for &i in &order {
            let t = &self.torrents[i];
            // One that failed leaves its place to the next, except on a full disk:
            // that one goes on by itself, and the next would only meet the same.
            let failed = t.state() == State::Error && t.fault != lt::fault::DISK_FULL;
            if t.handle.is_none() || t.stopping || failed || (t.state() == State::Paused && !t.want_start) {
                continue;
            }
            active_total += 1;
            if t.done() < 1.0 {
                active_downloads += 1;
            }
        }
        for &i in &order {
            let t = &self.torrents[i];
            if t.handle.is_some() || !t.want_start {
                continue;
            }
            let will_seed = t.rec.progress >= 1.0;
            if active_total >= s.max_active_torrents || (!will_seed && active_downloads >= s.max_active_downloads) {
                self.torrents[i].rec.state = State::Queued;
                continue;
            }
            self.spawn_torrent(i);
            if self.torrents[i].handle.is_none() {
                continue;
            }
            active_total += 1;
            if !will_seed {
                active_downloads += 1;
            }
        }
    }

    fn spawn_torrent(&mut self, i: usize) {
        let settings = self.store.settings().clone();
        let t = &self.torrents[i];
        if t.handle.is_some() {
            return;
        }
        if self.halt_if_missing(i) {
            return;
        }
        let t = &self.torrents[i];
        let bytes = t.rec.torrent_file.as_deref().and_then(|b| B64.decode(b).ok());
        let magnet = t.rec.magnet_uri.clone().unwrap_or_default();
        if bytes.is_none() && magnet.is_empty() {
            let t = &mut self.torrents[i];
            t.want_start = false;
            t.rec.state = State::Error;
            return self.problem(i, lt::fault::OTHER, "There is no torrent data for this entry. Remove it and add it again.".into());
        }
        let save_path = PathBuf::from(&t.rec.save_path);
        let mut params = lt::AddParams {
            save_path: t.rec.save_path.clone(),
            sequential: t.rec.sequential,
            paused: self.bind_address == Some(None),
            disable_pex: !self.started.enable_pex,
            strip_udp_trackers: self.policy.is_some(),
            max_uploads: settings.max_upload_slots.clamp(1, i32::MAX as u64) as i32,
            trackers: t.rec.announce.clone().unwrap_or_default(),
            url_seeds: t.rec.web_seeds.clone().unwrap_or_default(),
            verify: t.verify,
            ..Default::default()
        };
        let mut plan = Vec::new();
        if let Some(meta) = bytes.as_deref().and_then(|b| lt::inspect_buffer(b).ok()) {
            // Resume data can have lost some of these to a proxy.
            params.trackers.extend(meta.trackers.iter().cloned());
            params.url_seeds.extend(meta.url_seeds.iter().cloned());
            plan = plan_parts(&save_path, &meta.files, settings.part_files);
            params.renamed = plan
                .iter()
                .filter(|p| p.part)
                .map(|p| lt::RenamedFile { index: p.index as i32, path: format!("{}{PART_SUFFIX}", p.rel) })
                .collect();
            if !t.rec.priorities.is_empty() {
                params.file_priorities = (0..meta.files.len()).map(|f| lt::lt_priority(t.priority(f))).collect();
            }
        }
        if let Some(path) = self.resume_path(t) {
            params.resume = std::fs::read(path).unwrap_or_default();
        }
        match bytes {
            Some(b) => params.torrent = b,
            None => params.magnet = magnet,
        }

        match self.session.pin_mut().add(&params) {
            Ok(h) => {
                let status = self.session.status(h);
                let id = self.torrents[i].rec.id.clone();
                self.by_handle.insert(h, id.clone());
                let t = &mut self.torrents[i];
                t.handle = Some(h);
                t.plan = plan;
                // Checking is what starting does now, so say how it went.
                t.rechecking = std::mem::take(&mut t.verify) && status.has_metadata;
                t.clear_error();
                t.stopping = false;
                t.up_at_spawn = None;
                t.down_at_spawn = None;
                t.active_at_spawn = None;
                t.finished_at_spawn = None;
                t.status = status;
                t.rec.state = State::Checking;
                if params.paused {
                    self.suspended.push(id);
                }
                self.fix_part_names(i);
                self.find_seed_homes(h);
            }
            Err(err) => {
                let t = &mut self.torrents[i];
                t.want_start = false;
                t.rec.state = State::Error;
                self.problem(i, lt::fault::OTHER, format!("Could not start: {}", err.what()));
            }
        }
    }

    /// Makes the names libtorrent is using match the part plan -- resume data
    /// can carry names from before a file completed, and a magnet gets its plan
    /// only once metadata arrives.
    fn fix_part_names(&mut self, i: usize) {
        let Some(h) = self.torrents[i].handle else { return };
        let files = self.session.files(h);
        if files.is_empty() {
            return;
        }
        if self.torrents[i].plan.is_empty() {
            let t = &self.torrents[i];
            let plan = plan_parts(Path::new(&t.rec.save_path), &files, self.store.settings().part_files);
            self.torrents[i].plan = plan;
        }
        for entry in &self.torrents[i].plan {
            let want = if entry.part { format!("{}{PART_SUFFIX}", entry.rel) } else { entry.rel.clone() };
            if files.get(entry.index).is_some_and(|f| f.path != want) {
                self.session.rename_file(h, entry.index as i32, &want);
            }
        }
    }

    /// Drop the .part suffix now that every wanted piece is present. Files set to
    /// Don't Download stay parked -- they are not complete.
    fn commit_part_files(&mut self, i: usize, first: bool) {
        let Some(h) = self.torrents[i].handle else { return self.finish_complete(i, first) };
        let pending: Vec<(usize, String)> = self.torrents[i]
            .plan
            .iter()
            .filter(|p| p.part && self.torrents[i].priority(p.index) != 0)
            .map(|p| (p.index, p.rel.clone()))
            .collect();
        let t = &mut self.torrents[i];
        t.renamed = 0;
        t.rename_error = None;
        t.pending_renames = pending.len();
        t.status.name.clear();
        if pending.is_empty() {
            return self.finish_complete(i, first);
        }
        self.torrents[i].rec.extra.insert("_notify".into(), serde_json::Value::Bool(first));
        for (index, rel) in pending {
            self.session.rename_file(h, index as i32, &rel);
        }
    }

    fn finish_complete(&mut self, i: usize, first: bool) {
        if let Some(h) = self.torrents[i].handle {
            let status = self.session.status(h);
            self.torrents[i].status = status;
        }
        self.sync_record(i, true);
        // Written now rather than in five minutes: after a crash, resume data from
        // before the rename names files that are gone, and everything is checked
        // again.
        if let Some(h) = self.torrents[i].handle {
            self.session.save_resume_data(h);
        }
        let t = &self.torrents[i];
        let name = t.rec.name.clone();
        if let Some(err) = t.rename_error.clone() {
            self.log(format!("Could not rename {PART_SUFFIX} files for \"{name}\": {err}"), LogLevel::Error);
        } else if t.renamed > 0 {
            self.log(format!("Finalised {} file(s) for \"{name}\".", t.renamed), LogLevel::Info);
        }
        if first {
            self.log(format!("\"{name}\" finished downloading."), LogLevel::Info);
            let t = &self.torrents[i];
            self.emit(Event::Complete { id: t.rec.id.clone(), name, path: t.rec.save_path.clone() });
        }
        self.persist();
        self.pump_queue();
    }

    fn enforce_seed_goals(&mut self) {
        let s = self.store.settings();
        let ratio_goal = if s.seed_ratio_limit > 0 { s.seed_ratio_limit as f64 / 100.0 } else { 0.0 };
        let time_goal = if s.seed_time_limit > 0 { s.seed_time_limit as i64 * 60_000 } else { 0 };
        if ratio_goal == 0.0 && time_goal == 0 {
            return;
        }
        let mut hits = Vec::new();
        for t in &self.torrents {
            if !t.live() || t.state() != State::Seeding {
                continue;
            }
            let ratio = share_ratio(t.downloaded(), t.uploaded(), t.length());
            let hit_ratio = ratio_goal > 0.0 && ratio >= ratio_goal;
            let hit_time = time_goal > 0 && t.rec.completed_on > 0 && now_ms() - t.rec.completed_on >= time_goal;
            if hit_ratio {
                hits.push((t.rec.id.clone(), format!("\"{}\" reached its share ratio goal ({ratio:.2}); seeding stopped.", t.rec.name)));
            } else if hit_time {
                hits.push((t.rec.id.clone(), format!("\"{}\" reached its seeding time goal; seeding stopped.", t.rec.name)));
            }
        }
        for (id, msg) in hits {
            self.log(msg, LogLevel::Info);
            self.pause(&id);
        }
    }

    /// The kill switch. The bound interface is looked at every second: when it
    /// goes away, every running torrent is held until it returns, so nothing can
    /// fall back to another route; when it comes back, possibly on a new address,
    /// the sockets are reopened on it and the held torrents resume.
    fn check_interface(&mut self) {
        let Some(name) = self.policy.as_ref().and_then(|p| p.bind.clone()) else { return };
        let addr = net::bind_address(&name).map(|a| a.to_string());
        if self.bind_address.as_ref() == Some(&addr) {
            return;
        }
        let previous = self.bind_address.replace(addr.clone());
        match addr {
            None => {
                self.log(format!("{} -- every connection is held until it returns.", net::interface_gone(&name)), LogLevel::Warn);
                for t in &self.torrents {
                    if let (Some(h), true) = (t.handle, t.live() && !t.status.paused) {
                        self.session.pause(h);
                        self.suspended.push(t.rec.id.clone());
                    }
                }
            }
            Some(a) => {
                self.session.pin_mut().reopen_network_sockets();
                if matches!(previous, Some(None)) {
                    self.log(format!("Interface {name} is back ({a}); resuming."), LogLevel::Info);
                    for id in std::mem::take(&mut self.suspended) {
                        if let Some(t) = self.index(&id).map(|i| &self.torrents[i]) {
                            if let (Some(h), true) = (t.handle, t.want_start) {
                                self.session.resume(h);
                            }
                        }
                    }
                } else if previous.is_some() {
                    self.log(format!("Interface {name} now has address {a}."), LogLevel::Info);
                }
            }
        }
    }

    fn apply_settings(&mut self) {
        let live = self.store.settings().clone();
        let config = config::session_config(&self.started, &live, self.policy.as_ref(), &self.version);
        self.session.pin_mut().apply_config(&config);
        let slots = live.max_upload_slots.clamp(1, i32::MAX as u64) as i32;
        for t in &self.torrents {
            if let Some(h) = t.handle {
                self.session.set_max_uploads(h, slots);
            }
        }
        self.pump_queue();
    }

    /// A label as the library already spells it: "Movie" is "movie" when that
    /// one exists, so case never splits a label in two.
    fn same_label(&self, label: &str) -> String {
        let lower = label.to_lowercase();
        self.store.data.labels.iter().find(|l| l.to_lowercase() == lower).cloned().unwrap_or_else(|| label.to_string())
    }

    fn remember_label(&mut self, label: &str) {
        if label.is_empty() || self.store.data.labels.iter().any(|l| l == label) {
            return;
        }
        self.store.data.labels.push(label.to_string());
        self.store.save();
        self.emit_library();
    }

    fn emit_library(&self) {
        self.emit(Event::LibraryChanged {
            labels: self.store.data.labels.clone(),
            label_styles: self.store.data.label_styles.clone(),
        });
    }

    // ---------------------------------------------------------- commands

    fn handle(&mut self, cmd: Command) {
        match cmd {
            Command::Bootstrap(reply) => {
                let _ = reply.send(Bootstrap {
                    settings: self.store.settings().clone(),
                    labels: self.store.data.labels.clone(),
                    label_styles: self.store.data.label_styles.clone(),
                    log: self.log.iter().cloned().collect(),
                    columns: self.store.data.columns.clone(),
                    window: self.store.data.window.clone(),
                    rows: self.rows(),
                    globals: self.globals(),
                });
            }
            Command::Details(id) => {
                self.selected = id;
                self.send_tick();
            }
            Command::SetSettings(patch) => self.set_settings(patch),
            Command::ToggleAltSpeed => {
                let on = !self.store.settings().alt_speed_enabled;
                self.store.patch_settings(&settings::patch("altSpeedEnabled", on));
                self.apply_settings();
                self.log(if on { "Alternate speed limits enabled." } else { "Alternate speed limits disabled." }, LogLevel::Info);
                self.emit(Event::SettingsChanged(self.store.settings().clone()));
                self.send_tick();
            }
            Command::SetLabelStyle { name, style } => {
                if name.is_empty() {
                    return;
                }
                let name = self.same_label(&name);
                match style.filter(|s| !s.symbol.is_empty() || !s.color.is_empty()) {
                    Some(s) => {
                        self.store.data.label_styles.insert(name, s);
                    }
                    // Back to the default: deleted, so the file does not collect
                    // entries for labels that were only ever looked at.
                    None => {
                        self.store.data.label_styles.shift_remove(&name);
                    }
                }
                self.store.save();
                self.emit_library();
            }
            Command::SetColumns(cols) => {
                self.store.data.columns = Some(cols);
                self.store.save();
            }
            Command::SetWindow(bounds) => {
                self.store.data.window = Some(bounds);
                self.store.save();
            }
            Command::Interfaces(reply) => {
                let _ = reply.send(net::list_interfaces());
            }
            Command::Inspect { source, reply } => self.inspect(source, reply),
            Command::Add { source, options, reply } => self.add(source, options, reply),
            Command::AddPaths(paths) => {
                let save_path = Some(self.store.settings().last_save_path.clone()).filter(|p| !p.is_empty());
                for path in paths {
                    let options = AddOptions { save_path: save_path.clone(), ..Default::default() };
                    self.add(TorrentSource::Path(path), options, None);
                }
            }
            Command::CreateTorrent { options, progress, reply } => self.create(options, progress, reply),
            Command::SaveTorrentFile { id, dest, reply } => {
                let result = match self.index(&id).and_then(|i| self.torrents[i].rec.torrent_file.clone()) {
                    None => Err("Torrent metadata is not available yet.".to_string()),
                    Some(b64) => B64
                        .decode(b64)
                        .map_err(|e| e.to_string())
                        .and_then(|bytes| std::fs::write(&dest, bytes).map_err(|e| e.to_string())),
                };
                let name = self.index(&id).map(|i| self.torrents[i].rec.name.clone()).unwrap_or_default();
                match &result {
                    Ok(()) => self.log(format!("Saved \"{name}\" as {}", dest.display()), LogLevel::Info),
                    Err(err) => self.log(format!("Could not save \"{name}\" as {}: {err}", dest.display()), LogLevel::Error),
                }
                let _ = reply.send(result);
            }
            Command::Search { query, options, reply } => {
                let (policy, version) = (self.policy.clone(), self.version.clone());
                std::thread::spawn(move || {
                    let _ = reply.send(search::search(&query, &options, policy.as_ref(), &version));
                });
            }
            Command::TestSource { source, query, reply } => {
                let (policy, version) = (self.policy.clone(), self.version.clone());
                std::thread::spawn(move || {
                    let _ = reply.send(search::test_source(&source, &query, policy.as_ref(), &version));
                });
            }
            Command::Start(ids) => ids.iter().for_each(|id| self.start_torrent(id)),
            Command::Pause(ids) => ids.iter().for_each(|id| self.pause(id)),
            Command::Stop(ids) => ids.iter().for_each(|id| self.stop(id)),
            Command::Recheck(ids) => ids.iter().for_each(|id| self.recheck(id)),
            Command::Remove { ids, delete_data } => {
                for id in &ids {
                    self.remove(id, delete_data);
                }
                self.persist();
                self.pump_queue();
                self.send_tick();
            }
            Command::SetLocation { ids, folder, reply } => {
                let mut out = Relocated::default();
                for id in &ids {
                    let Some(i) = self.index(id) else { continue };
                    let name = self.torrents[i].rec.name.clone();
                    match self.set_location(i, &folder) {
                        Ok(()) => out.done.push(name),
                        Err(why) => {
                            let message = format!("\"{name}\" was left as it is: {why}.");
                            self.log(message.clone(), LogLevel::Warn);
                            out.refused.push(message);
                        }
                    }
                }
                self.persist();
                self.pump_queue();
                self.send_tick();
                let _ = reply.send(out);
            }
            Command::MoveQueue { id, delta } => {
                let mut order: Vec<usize> = (0..self.torrents.len()).collect();
                order.sort_by_key(|&i| self.torrents[i].order());
                let Some(pos) = order.iter().position(|&i| self.torrents[i].id() == id) else { return };
                let target = pos as i64 + delta as i64;
                if target < 0 || target >= order.len() as i64 {
                    return;
                }
                let (a, b) = (order[pos], order[target as usize]);
                let (oa, ob) = (self.torrents[a].rec.order, self.torrents[b].rec.order);
                self.torrents[a].rec.order = ob;
                self.torrents[b].rec.order = oa;
                self.persist();
                self.send_tick();
            }
            Command::SetLabel { ids, label } => {
                let label = self.same_label(&label);
                let lower = label.to_lowercase();
                for id in &ids {
                    if let Some(i) = self.index(id) {
                        let rec = &mut self.torrents[i].rec;
                        let mut labels = rec.label_list();
                        if label.is_empty() {
                            labels.clear();
                        } else if !labels.iter().any(|l| l.to_lowercase() == lower) {
                            labels.push(label.clone());
                        }
                        rec.set_labels(labels);
                    }
                }
                self.remember_label(&label);
                self.persist();
                self.send_tick();
            }
            Command::UnsetLabel { ids, label } => {
                for id in &ids {
                    if let Some(i) = self.index(id) {
                        let rec = &mut self.torrents[i].rec;
                        let labels = rec.label_list().into_iter().filter(|l| *l != label).collect();
                        rec.set_labels(labels);
                    }
                }
                self.persist();
                self.send_tick();
            }
            Command::DeleteLabel { name } => {
                for t in &mut self.torrents {
                    let labels = t.rec.label_list();
                    if labels.contains(&name) {
                        t.rec.set_labels(labels.into_iter().filter(|l| *l != name).collect());
                    }
                }
                self.store.data.labels.retain(|l| *l != name);
                self.store.data.label_styles.shift_remove(&name);
                self.persist();
                self.emit_library();
                self.send_tick();
            }
            Command::SetSequential { id, on } => {
                let Some(i) = self.index(&id) else { return };
                self.torrents[i].rec.sequential = on;
                if let Some(h) = self.torrents[i].handle {
                    self.session.set_sequential(h, on);
                }
                self.persist();
                self.send_tick();
            }
            Command::SetFilePriority { id, index, priority } => {
                let Some(i) = self.index(&id) else { return };
                let priority = priority.min(2);
                let t = &mut self.torrents[i];
                t.rec.priorities.insert(index, priority);
                if let Some(count) = t.rec.files.as_ref().map(|f| f.len()) {
                    t.rec.wanted = Some((0..count).filter(|f| t.priority(*f) != 0).collect());
                }
                if let Some(h) = t.handle {
                    self.session.set_file_priority(h, index as i32, lt::lt_priority(priority));
                }
                self.persist();
                self.send_tick();
            }
            Command::AddTracker { id, url } => {
                let Some(i) = self.index(&id) else { return };
                let name = self.torrents[i].rec.name.clone();
                let url = url.trim().to_string();
                if url.is_empty() {
                    return;
                }
                if self.policy.is_some() && egress::is_udp_tracker(&url) {
                    self.log(
                        format!("Not adding {url}: udp:// trackers cannot be routed while a proxy or interface binding is on."),
                        LogLevel::Warn,
                    );
                    return;
                }
                // On the record too, so it is there when a stopped torrent starts.
                add_missing(&mut self.torrents[i].rec.announce, std::slice::from_ref(&url));
                if let Some(h) = self.torrents[i].handle {
                    self.session.add_tracker(h, &url);
                }
                self.log(format!("Added tracker {url} to \"{name}\"."), LogLevel::Info);
                self.persist();
                self.send_tick();
            }
            Command::AddPeer { id, address } => {
                let Some(h) = self.index(&id).and_then(|i| self.torrents[i].handle) else {
                    return self.log(format!("Peer {address} not added: start the torrent first."), LogLevel::Warn);
                };
                let ok = parse_peer(&address).is_some_and(|(ip, port)| self.session.connect_peer(h, &ip, port).is_ok());
                if ok {
                    self.log(format!("Added peer {address}."), LogLevel::Info);
                } else {
                    self.log(format!("Peer {address} rejected."), LogLevel::Warn);
                }
            }
            Command::Reannounce(id) => {
                let Some(i) = self.index(&id) else { return };
                if let Some(h) = self.torrents[i].handle {
                    self.session.reannounce(h);
                    let name = self.torrents[i].rec.name.clone();
                    self.log(format!("Re-announced \"{name}\" to its trackers."), LogLevel::Info);
                }
            }
            Command::ResolvePath { id, file, reply } => {
                let _ = reply.send(self.index(&id).and_then(|i| self.resolve_path(i, file)));
            }
            Command::Shutdown(reply) => {
                self.shutdown();
                let _ = reply.send(());
            }
        }
    }

    fn set_settings(&mut self, mut patch: settings::SettingsPatch) {
        settings::normalise_patch(self.store.settings(), &mut patch);
        // Read before the patch lands, so the user is told their proxy is not in
        // force yet rather than left to assume it is.
        let next_policy = EgressPolicy::from_settings(&self.store.settings().patched(&patch));
        let moved = next_policy != self.policy;
        let next = self.store.patch_settings(&patch).clone();
        if moved {
            self.log(
                if next.proxy_enabled || !next.bind_interface.is_empty() {
                    "Proxy or interface binding changed. It takes effect when ztorrent restarts -- until then traffic goes out as it did before."
                } else {
                    "Proxy and interface binding turned off. They stay in force until ztorrent restarts."
                },
                LogLevel::Info,
            );
        }
        self.apply_settings();
        self.emit(Event::SettingsChanged(next));
        self.send_tick();
    }

    fn start_torrent(&mut self, id: &str) {
        let Some(i) = self.index(id) else { return };
        let t = &mut self.torrents[i];
        // Cleared, so an error that is still there is reported again.
        t.clear_error();
        t.retry_wait = torrent::RETRY_WAIT;
        t.want_start = true;
        let name = t.rec.name.clone();
        match t.handle {
            Some(h) if !t.stopping => {
                if !self.halt_if_missing(i) {
                    self.session.recover(h);
                    self.resume_or_hold(i);
                    let t = &mut self.torrents[i];
                    t.rec.state = t.state();
                }
            }
            _ => {
                t.rec.state = State::Queued;
                self.pump_queue();
            }
        }
        if self.torrents[i].error.is_none() {
            self.log(format!("Started \"{name}\"."), LogLevel::Info);
        }
        self.persist();
        self.send_tick();
    }

    fn pause(&mut self, id: &str) {
        let Some(i) = self.index(id) else { return };
        let Some(h) = self.torrents[i].handle.filter(|_| !self.torrents[i].stopping) else { return };
        // libtorrent's pause stops the transfer outright; the WebTorrent code needed
        // to clear piece selections by hand for the same effect.
        self.session.pause(h);
        let t = &mut self.torrents[i];
        t.status = self.session.status(h);
        t.rec.state = State::Paused;
        t.want_start = false;
        let name = t.rec.name.clone();
        self.log(format!("Paused \"{name}\"."), LogLevel::Info);
        self.persist();
        // Its place in the queue goes to the next one waiting.
        self.pump_queue();
        self.send_tick();
    }

    /// Stop tears the swarm down entirely but keeps the torrent in the list.
    fn stop(&mut self, id: &str) {
        let Some(i) = self.index(id) else { return };
        self.torrents[i].want_start = false;
        self.torrents[i].clear_error();
        self.leave_session(i);
        let t = &mut self.torrents[i];
        t.rec.state = State::Stopped;
        let name = t.rec.name.clone();
        self.log(format!("Stopped \"{name}\"."), LogLevel::Info);
        self.persist();
        self.pump_queue();
        self.send_tick();
    }

    /// Takes a torrent out of the session, its progress saved and its record kept.
    fn leave_session(&mut self, i: usize) {
        if let Some(h) = self.torrents[i].handle.filter(|_| !self.torrents[i].stopping) {
            if let Some(t) = self.torrents.get_mut(i) {
                t.status = self.session.status(h);
            }
            self.sync_record(i, true);
            let t = &mut self.torrents[i];
            t.rec.uploaded_base = t.uploaded();
            t.rec.downloaded_base = t.downloaded();
            t.rec.active_base = t.active_secs();
            t.rec.finished_base = t.finished_secs();
            t.rec.progress = t.done();
            t.stopping = true;
            // Nothing more is sent or written while the resume data is on its way.
            self.session.pause(h);
            if !self.session.save_resume_data(h) {
                self.complete_stop(i);
            }
        }
    }

    fn complete_stop(&mut self, i: usize) {
        let t = &mut self.torrents[i];
        if let Some(h) = t.handle.take() {
            self.session.pin_mut().remove(h, false);
            self.by_handle.remove(&h);
        }
        let t = &mut self.torrents[i];
        t.stopping = false;
        t.rechecking = false;
        t.status = lt::Status::default();
        t.up_at_spawn = None;
        t.down_at_spawn = None;
        t.active_at_spawn = None;
        t.finished_at_spawn = None;
        self.pump_queue();
    }

    fn recheck(&mut self, id: &str) {
        let Some(i) = self.index(id) else { return };
        let name = self.torrents[i].rec.name.clone();
        let live = self.torrents[i].handle.filter(|_| !self.torrents[i].stopping);
        if live.is_some() && !self.torrents[i].status.has_metadata {
            return self.log(format!("\"{name}\" has nothing to check until its metadata arrives."), LogLevel::Info);
        }
        let t = &mut self.torrents[i];
        // What is on disk is about to be counted afresh, so nothing is expected to
        // be there: this is how files that are gone for good are fetched again.
        for f in t.rec.files.iter_mut().flatten() {
            f.downloaded = 0;
            f.progress = 0.0;
        }
        t.clear_error();
        match live {
            Some(h) => {
                t.rechecking = true;
                let down = self.bind_address == Some(None);
                let hold = down || (t.status.paused && t.status.error.is_empty());
                if down && t.want_start && !self.suspended.iter().any(|s| s == id) {
                    self.suspended.push(id.to_string());
                }
                self.session.recheck(h, hold);
                self.torrents[i].status = self.session.status(h);
                self.log(format!("Re-checking \"{name}\"..."), LogLevel::Info);
                self.send_tick();
            }
            // Out of the session there is nothing to check with, so it is started,
            // and told not to take the resume data's word for what is there.
            None => {
                t.verify = true;
                self.log(format!("Re-checking \"{name}\"..."), LogLevel::Info);
                self.start_torrent(id);
            }
        }
    }

    fn remove(&mut self, id: &str, delete_data: bool) {
        let Some(i) = self.index(id) else { return };
        let name = self.torrents[i].rec.name.clone();
        let save_path = PathBuf::from(&self.torrents[i].rec.save_path);
        // Whether libtorrent took the job. It only did if it still had the torrent.
        let released = match self.torrents[i].handle.take() {
            Some(h) => {
                self.by_handle.remove(&h);
                self.session.pin_mut().remove(h, delete_data)
            }
            None => false,
        };
        // Out of the session, only the files the torrent lists are deleted, never
        // a folder by the torrent's name: that name is the torrent author's (or a
        // magnet's dn=) and can match a folder of the user's own.
        if delete_data && !released {
            let listed: Vec<String> = self.torrents[i].rec.files.iter().flatten().map(|f| f.path.clone()).collect();
            if listed.is_empty() {
                self.log(
                    format!("Refusing to delete data for \"{name}\": its file list is not known, so nothing on disk can be matched to it."),
                    LogLevel::Error,
                );
            } else {
                let (refused, errors) = paths::delete_listed(&save_path, listed.iter().map(String::as_str), PART_SUFFIX);
                for rel in refused {
                    self.log(format!("Refusing to delete data for \"{name}\": {rel} is outside the save folder."), LogLevel::Error);
                }
                for err in errors {
                    self.log(format!("Could not delete data for \"{name}\": {err}"), LogLevel::Error);
                }
            }
        }
        if let Some(path) = self.resume_path(&self.torrents[i]) {
            let _ = std::fs::remove_file(path);
        }
        self.torrents.remove(i);
        if self.selected.as_deref() == Some(id) {
            self.selected = None;
        }
        self.log(
            if delete_data { format!("Removed \"{name}\" and deleted its data.") } else { format!("Removed \"{name}\".") },
            LogLevel::Info,
        );
    }

    /// Points a torrent at the folder its files are in now. It goes on as it was:
    /// stopped or paused stays so, and one that failed for want of them starts.
    fn set_location(&mut self, i: usize, folder: &Path) -> Result<(), String> {
        let save_path = disk::locate(&self.torrents[i], folder)?;
        let path = save_path.to_string_lossy().into_owned();
        let before = self.torrents[i].state();
        if self.torrents[i].rec.save_path == path && before != State::Error {
            return Ok(());
        }
        self.leave_session(i);
        let t = &mut self.torrents[i];
        t.clear_error();
        t.retry_wait = torrent::RETRY_WAIT;
        t.rec.save_path = path;
        // The names match; whether the contents do is for the hashes to say.
        t.verify = true;
        if let Some(resume) = self.resume_path(&self.torrents[i]) {
            let _ = std::fs::remove_file(resume);
        }
        let t = &mut self.torrents[i];
        t.want_start |= before == State::Error;
        t.rec.state = if t.want_start {
            State::Queued
        } else if before == State::Paused {
            State::Paused
        } else {
            State::Stopped
        };
        let name = t.rec.name.clone();
        self.log(format!("\"{name}\" is now in {}.", save_path.display()), LogLevel::Info);
        Ok(())
    }

    fn resolve_path(&self, i: usize, file: Option<usize>) -> Option<ResolvedPath> {
        let t = &self.torrents[i];
        let save_path = PathBuf::from(&t.rec.save_path);
        let target = match file {
            Some(index) => {
                let live = t.handle.map(|h| self.session.files(h)).and_then(|f| f.get(index).map(|f| f.path.clone()));
                let rel = live.or_else(|| t.rec.files.as_ref()?.get(index).map(|f| f.path.clone()))?;
                paths::safe_join(&save_path, &rel)?
            }
            None => {
                let top = paths::safe_top_level(&save_path, &t.rec.name)?;
                if top.exists() {
                    top
                } else {
                    PathBuf::from(format!("{}{PART_SUFFIX}", top.display()))
                }
            }
        };
        let part = PathBuf::from(format!("{}{PART_SUFFIX}", target.display()));
        let target = if !target.exists() && part.exists() { part } else { target };
        Some(ResolvedPath { exists: target.exists(), target, save_path })
    }

    // -------------------------------------------------------------- adding

    fn inspect(&mut self, source: TorrentSource, reply: Reply<Result<InspectInfo, String>>) {
        let policy = self.policy.clone();
        let version = self.version.clone();
        std::thread::spawn(move || {
            let meta = match source {
                TorrentSource::Magnet(m) => lt::inspect_magnet(&m).map_err(|e| e.what().to_string()),
                TorrentSource::Url(u) => net::fetch_torrent(&u, policy.as_ref(), &version)
                    .and_then(|b| lt::inspect_buffer(&b).map_err(|e| e.what().to_string())),
                TorrentSource::Path(p) => read_torrent_file(&p).and_then(|b| lt::inspect_buffer(&b).map_err(|e| e.what().to_string())),
                TorrentSource::Bytes(b) => lt::inspect_buffer(&b).map_err(|e| e.what().to_string()),
            };
            let _ = reply.send(meta.map(|m| InspectInfo {
                name: if m.name.is_empty() { m.info_hash.clone() } else { m.name.clone() },
                info_hash: m.info_hash.clone(),
                length: m.total_size.max(0) as u64,
                piece_length: m.piece_length.max(0) as u64,
                comment: m.comment.clone(),
                created_by: m.creator.clone(),
                created: m.created * 1000,
                private: m.private_flag,
                announce: m.trackers.clone(),
                files: m
                    .files
                    .iter()
                    .enumerate()
                    .filter(|(_, f)| !f.pad)
                    .map(|(index, f)| InspectFile { index, name: f.name.clone(), path: f.path.clone(), length: f.size.max(0) as u64 })
                    .collect(),
            }));
        });
    }

    fn add(&mut self, source: TorrentSource, options: AddOptions, reply: Option<Reply<Result<AddOutcome, String>>>) {
        match source {
            TorrentSource::Url(url) => {
                let policy = self.policy.clone();
                let version = self.version.clone();
                let tx = self.internal_tx.clone();
                std::thread::spawn(move || {
                    let bytes = net::fetch_torrent(&url, policy.as_ref(), &version);
                    let _ = tx.send(Internal::Fetched { bytes, options, reply });
                });
            }
            TorrentSource::Path(path) => match read_torrent_file(&path) {
                Ok(bytes) => self.add_parsed(Some(bytes), None, options, reply),
                Err(err) => self.add_failed(err, reply),
            },
            TorrentSource::Bytes(bytes) => self.add_parsed(Some(bytes), None, options, reply),
            TorrentSource::Magnet(m) => self.add_parsed(None, Some(m), options, reply),
        }
    }

    fn add_failed(&mut self, err: String, reply: Option<Reply<Result<AddOutcome, String>>>) {
        self.log(format!("Could not read torrent: {err}"), LogLevel::Error);
        if let Some(r) = reply {
            let _ = r.send(Err(err));
        }
    }

    fn add_parsed(&mut self, bytes: Option<Vec<u8>>, magnet: Option<String>, options: AddOptions, reply: Option<Reply<Result<AddOutcome, String>>>) {
        let parsed = match (&bytes, &magnet) {
            (Some(b), _) => lt::inspect_buffer(b).map_err(|e| e.what().to_string()),
            (None, Some(m)) => lt::inspect_magnet(m).map_err(|e| e.what().to_string()),
            _ => Err("Unrecognised torrent source".to_string()),
        };
        let meta = match parsed {
            Ok(m) => m,
            Err(err) => return self.add_failed(err, reply),
        };
        let info_hash = meta.info_hash.to_ascii_lowercase();
        if let Some(i) = self.torrents.iter().position(|t| t.rec.info_hash.as_deref() == Some(info_hash.as_str())) {
            let merged = self.merge(i, &meta, bytes);
            self.log(merged.describe(), LogLevel::Info);
            self.persist();
            self.send_tick();
            if let Some(r) = reply {
                let _ = r.send(Ok(AddOutcome::Merged(merged)));
            }
            return;
        }

        let settings = self.store.settings().clone();
        let mut options = options;
        options.label = self.same_label(options.label.trim());
        let order = self.order_seq;
        self.order_seq += 1;
        let files = (!meta.files.is_empty()).then(|| file_snaps(&meta));
        let rec = TorrentRecord {
            id: uuid::Uuid::new_v4().to_string(),
            info_hash: Some(info_hash.clone()),
            name: if meta.name.is_empty() { "Downloading metadata".into() } else { meta.name.clone() },
            magnet_uri: magnet.clone().or_else(|| Some(format!("magnet:?xt=urn:btih:{info_hash}"))),
            torrent_file: bytes.as_ref().map(|b| B64.encode(b)),
            save_path: options.save_path.clone().filter(|p| !p.is_empty()).unwrap_or(settings.download_path.clone()),
            label: options.label.clone(),
            order: Some(order),
            added_on: now_ms(),
            length: meta.total_size.max(0) as u64,
            wanted: options.wanted.clone(),
            priorities: options.priorities.clone(),
            sequential: options.sequential.unwrap_or(settings.sequential_download),
            piece_length: meta.piece_length.max(0) as u64,
            files,
            announce: (!meta.trackers.is_empty()).then(|| meta.trackers.clone()),
            web_seeds: (!meta.url_seeds.is_empty()).then(|| meta.url_seeds.clone()),
            meta: bytes.as_ref().map(|_| torrent_meta(&meta)),
            state: State::Queued,
            ..Default::default()
        };
        let id = rec.id.clone();
        let name = rec.name.clone();
        let mut t = Torrent::new(rec);
        t.want_start = !options.paused && settings.start_torrents_automatically;
        let want = t.want_start;
        self.torrents.push(t);
        self.remember_label(&options.label);
        self.log(format!("Added \"{name}\"."), LogLevel::Info);
        if want {
            self.pump_queue();
        } else if let Some(i) = self.index(&id) {
            self.torrents[i].rec.state = State::Paused;
        }
        self.persist();
        self.send_tick();
        if let Some(r) = reply {
            let _ = r.send(Ok(AddOutcome::Added(id)));
        }
    }

    /// The same torrent from somewhere else brings other ways to reach its swarm:
    /// the trackers, web seeds, peers and metadata the one in the list lacks.
    fn merge(&mut self, i: usize, meta: &lt::MetaInfo, bytes: Option<Vec<u8>>) -> Merged {
        let t = &self.torrents[i];
        let handle = t.handle.filter(|_| !t.stopping);
        let mut out = Merged { id: t.rec.id.clone(), name: t.rec.name.clone(), ..Default::default() };
        // Without metadata it is not known to be private, and a .torrent that
        // brings the metadata brings the torrent's own trackers with it.
        if t.rec.torrent_file.is_some() && (meta.private_flag || t.rec.meta.as_ref().is_some_and(|m| m.private)) {
            out.private = true;
        } else {
            let routed = self.policy.is_some();
            let urls: Vec<String> = meta.trackers.iter().filter(|u| !(routed && egress::is_udp_tracker(u))).cloned().collect();
            let trackers = add_missing(&mut self.torrents[i].rec.announce, &urls);
            let seeds = add_missing(&mut self.torrents[i].rec.web_seeds, &meta.url_seeds);
            if let Some(h) = handle {
                trackers.iter().for_each(|u| {
                    self.session.add_tracker(h, u);
                });
                seeds.iter().for_each(|u| self.session.add_url_seed(h, u));
                out.peers = meta
                    .peers
                    .iter()
                    .filter_map(|p| parse_peer(p))
                    .filter(|(ip, port)| self.session.connect_peer(h, ip, *port).is_ok())
                    .count();
            }
            (out.trackers, out.web_seeds) = (trackers.len(), seeds.len());
        }
        if let Some(bytes) = bytes.filter(|_| self.torrents[i].rec.torrent_file.is_none()) {
            out.metadata = true;
            let t = &mut self.torrents[i];
            t.rec.torrent_file = Some(B64.encode(&bytes));
            t.rec.name = meta.name.clone();
            t.rec.length = meta.total_size.max(0) as u64;
            t.rec.piece_length = meta.piece_length.max(0) as u64;
            t.rec.files = Some(file_snaps(meta));
            t.rec.meta = Some(torrent_meta(meta));
            out.name = meta.name.clone();
            if let Some(h) = handle {
                // The rest follows when the session reports the metadata.
                if let Err(err) = self.session.set_metadata(h, &bytes) {
                    self.log(format!("Could not use the metadata for \"{}\": {}", out.name, err.what()), LogLevel::Warn);
                }
            }
        }
        out
    }

    fn create(&mut self, options: CreateTorrentOptions, progress: Option<futures_channel::mpsc::UnboundedSender<f32>>, reply: Reply<Result<u64, String>>) {
        let creator = format!("ztorrent {}", self.version);
        let tx = self.internal_tx.clone();
        std::thread::spawn(move || {
            let mut trackers = Vec::new();
            let mut tiers = Vec::new();
            for (tier, group) in options.trackers.iter().enumerate() {
                for url in group.iter().map(|u| u.trim()).filter(|u| !u.is_empty()) {
                    trackers.push(url.to_string());
                    tiers.push(tier as i32);
                }
            }
            let params = lt::CreateParams {
                input: options.input_path.to_string_lossy().into_owned(),
                trackers,
                tiers,
                web_seeds: options.web_seeds.iter().map(|w| w.trim().to_string()).filter(|w| !w.is_empty()).collect(),
                comment: options.comment.clone(),
                creator,
                private_flag: options.private,
                piece_size: options.piece_length as i32,
            };
            let sink = lt::ProgressSink(Box::new(move |done, total| {
                if let Some(p) = &progress {
                    let _ = p.unbounded_send(if total > 0 { done as f32 / total as f32 } else { 0.0 });
                }
            }));
            let result = lt::create_torrent(&params, &sink)
                .map_err(|e| e.what().to_string())
                .and_then(|bytes| std::fs::write(&options.output_path, &bytes).map(|_| bytes).map_err(|e| e.to_string()));
            match result {
                Ok(bytes) => {
                    let _ = reply.send(Ok(bytes.len() as u64));
                    let _ = tx.send(Internal::Created { options, bytes });
                }
                Err(err) => {
                    let _ = tx.send(Internal::Log(format!("Could not create torrent: {err}"), LogLevel::Error));
                    let _ = reply.send(Err(err));
                }
            }
        });
    }

    fn handle_internal(&mut self, msg: Internal) {
        match msg {
            Internal::Log(message, level) => self.log(message, level),
            Internal::Fetched { bytes, options, reply } => match bytes {
                Ok(b) => self.add_parsed(Some(b), None, options, reply),
                Err(err) => self.add_failed(err, reply),
            },
            Internal::Created { options, bytes } => {
                let name = options.input_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.log(format!("Created torrent \"{name}\" -> {}", options.output_path.display()), LogLevel::Info);
                if options.start_seeding {
                    let save_path = options.input_path.parent().map(|p| p.to_string_lossy().into_owned());
                    let opts = AddOptions { save_path, paused: false, ..Default::default() };
                    self.add_parsed(Some(bytes), None, opts, None);
                }
            }
            Internal::SeedHome { handle, url } => {
                if self.by_handle.contains_key(&handle) {
                    self.session.add_url_seed(handle, &url);
                }
            }
            Internal::Missing(ids) => {
                self.looking = false;
                let mut halted = false;
                for id in ids {
                    // Things move on while the disk is looked at: it may have been
                    // stopped, or be in the middle of a check.
                    if let Some(i) = self.index(&id)
                        && self.torrents[i].live()
                        && !self.torrents[i].rechecking
                        && matches!(self.torrents[i].state(), State::Downloading | State::Seeding)
                    {
                        halted |= self.halt_if_missing(i);
                    }
                }
                if halted {
                    self.persist();
                    self.pump_queue();
                    self.send_tick();
                }
            }
        }
    }

    // --------------------------------------------------------------- alerts

    fn drain_alerts(&mut self) {
        for alert in self.session.pin_mut().pop_alerts() {
            let i = if alert.handle != 0 { self.index_of_handle(alert.handle) } else { None };
            use lt::AlertKind as K;
            match (alert.kind, i) {
                (K::MetadataReceived, Some(i)) => self.on_metadata(i),
                (K::TorrentFinished, Some(i)) => {
                    let t = &mut self.torrents[i];
                    let first = t.rec.completed_on == 0;
                    if first {
                        t.rec.completed_on = now_ms();
                    }
                    t.rec.state = State::Seeding;
                    self.commit_part_files(i, first);
                }
                // One on its way out of the session has already been dealt with.
                (K::TorrentError | K::FileError, Some(i)) if self.torrents[i].stopping => {}
                // Writes still under way when the first one failed: the reason they
                // give is often only what the first one led to.
                (K::FileError, Some(i)) if self.torrents[i].error.is_some() && !explains_more(alert.number, self.torrents[i].fault) => {}
                (K::FileError, Some(i)) => {
                    let message = disk::describe(alert.number, &alert.message, &self.torrents[i].rec.save_path);
                    self.problem(i, alert.number, message);
                }
                (K::TorrentError, Some(i)) => {
                    // A disk error was reported just before, with the file it was about.
                    if self.torrents[i].error.is_none() {
                        let message = disk::describe(alert.number, &alert.message, &self.torrents[i].rec.save_path);
                        self.problem(i, alert.number, message);
                    }
                    if let Some(h) = self.torrents[i].handle {
                        self.torrents[i].status = self.session.status(h);
                    }
                    self.pump_queue();
                }
                (K::ResumeRejected, Some(i)) => {
                    let name = self.torrents[i].rec.name.clone();
                    self.log(format!("The files of \"{name}\" are not as they were left; checking them again."), LogLevel::Warn);
                }
                (K::ResumeData, Some(i)) => {
                    self.write_resume(i, &alert.data);
                    if self.torrents[i].stopping {
                        self.complete_stop(i);
                        self.persist();
                    }
                }
                (K::ResumeDataFailed, Some(i)) => {
                    if self.torrents[i].stopping {
                        self.complete_stop(i);
                        self.persist();
                    }
                }
                (K::FileRenamed, Some(i)) => {
                    if alert.message.ends_with(PART_SUFFIX) {
                        continue;
                    }
                    let index = alert.index.max(0) as usize;
                    let t = &mut self.torrents[i];
                    if let Some(entry) = t.plan.iter_mut().find(|p| p.index == index) {
                        entry.part = false;
                    }
                    if t.pending_renames > 0 {
                        t.renamed += 1;
                        t.pending_renames -= 1;
                        if t.pending_renames == 0 {
                            let first = t.rec.extra.remove("_notify").and_then(|v| v.as_bool()).unwrap_or(false);
                            self.finish_complete(i, first);
                        }
                    }
                }
                (K::FileRenameFailed, Some(i)) => {
                    let index = alert.index.max(0) as usize;
                    let t = &mut self.torrents[i];
                    if t.pending_renames > 0 {
                        t.pending_renames -= 1;
                        // A zero-length or never-written file has nothing to move.
                        if alert.number == lt::fault::NOT_FOUND {
                            if let Some(entry) = t.plan.iter_mut().find(|p| p.index == index) {
                                entry.part = false;
                            }
                        } else {
                            t.rename_error = Some(alert.message.clone());
                        }
                        if t.pending_renames == 0 {
                            let first = t.rec.extra.remove("_notify").and_then(|v| v.as_bool()).unwrap_or(false);
                            self.finish_complete(i, first);
                        }
                    }
                }
                (K::TorrentChecked, Some(i)) => {
                    if std::mem::take(&mut self.torrents[i].rechecking) {
                        if let Some(h) = self.torrents[i].handle {
                            self.torrents[i].status = self.session.status(h);
                        }
                        let (name, done) = (self.torrents[i].rec.name.clone(), self.torrents[i].done());
                        self.log(format!("Re-check of \"{name}\" complete ({:.1}%).", done * 100.0), LogLevel::Info);
                    }
                }
                (K::ListenSucceeded, _) => {
                    if std::env::var_os("ZTORRENT_DEBUG_LISTEN").is_some() {
                        eprintln!("[listen] {}:{} socket_type={}", alert.message, alert.number, alert.index);
                    }
                    // socket_type 0 is TCP, 6 TCP over SSL: the port peers connect to.
                    // A uTP socket libtorrent keeps for outgoing use is not a listener.
                    if self.listen_port == 0 && matches!(alert.index, 0 | 6) {
                        self.listen_port = alert.number.clamp(0, 65535) as u16;
                    }
                }
                (K::ListenFailed, _) => self.log(format!("Could not open a listening socket: {}", alert.message), LogLevel::Warn),
                (K::DhtBootstrap, _) => self.log("DHT bootstrap complete.", LogLevel::Info),
                (K::TorrentDeleteFailed, _) => self.log(format!("Could not delete data: {}", alert.message), LogLevel::Error),
                _ => {}
            }
        }
    }

    fn on_metadata(&mut self, i: usize) {
        let Some(h) = self.torrents[i].handle else { return };
        let meta = self.session.meta(h);
        let bytes = self.session.torrent_bytes(h);
        let t = &mut self.torrents[i];
        if !meta.name.is_empty() {
            t.rec.name = meta.name.clone();
        }
        t.rec.length = meta.total_size.max(0) as u64;
        t.rec.piece_length = meta.piece_length.max(0) as u64;
        t.rec.piece_count = meta.num_pieces.max(0) as u64;
        // A .torrent merged in is kept as it came: more is in it than the session has.
        if !bytes.is_empty() && t.rec.torrent_file.is_none() {
            t.rec.torrent_file = Some(B64.encode(&bytes));
        }
        if t.rec.info_hash.is_none() && !meta.info_hash.is_empty() {
            t.rec.info_hash = Some(meta.info_hash.clone());
        }
        let explicit: Vec<(usize, u8)> = t.rec.priorities.iter().map(|(k, v)| (*k, *v)).collect();
        for (index, p) in &explicit {
            self.session.set_file_priority(h, *index as i32, lt::lt_priority(*p));
        }
        self.fix_part_names(i);
        self.sync_record(i, true);
        let t = &mut self.torrents[i];
        if !explicit.is_empty() {
            if let Some(count) = t.rec.files.as_ref().map(|f| f.len()) {
                t.rec.wanted = Some((0..count).filter(|f| t.priority(*f) != 0).collect());
            }
        }
        let name = t.rec.name.clone();
        self.log(format!("Received metadata for \"{name}\"."), LogLevel::Info);
        self.persist();
        self.find_seed_homes(h);
    }

    fn shutdown(&mut self) {
        self.refresh_status();
        for i in 0..self.torrents.len() {
            self.sync_record(i, true);
        }
        self.persist();
        let mut waiting: HashMap<u64, usize> = HashMap::new();
        for (i, t) in self.torrents.iter().enumerate() {
            if let (Some(h), true) = (t.handle, t.handle.is_some()) {
                if self.session.save_resume_data(h) {
                    waiting.insert(h, i);
                }
            }
        }
        let deadline = Instant::now() + SHUTDOWN_GRACE;
        while !waiting.is_empty() && Instant::now() < deadline {
            if !self.session.pin_mut().wait_for_alert(100) {
                continue;
            }
            for alert in self.session.pin_mut().pop_alerts() {
                match alert.kind {
                    lt::AlertKind::ResumeData => {
                        if let Some(i) = waiting.remove(&alert.handle) {
                            self.write_resume(i, &alert.data);
                        }
                    }
                    lt::AlertKind::ResumeDataFailed => {
                        waiting.remove(&alert.handle);
                    }
                    _ => {}
                }
            }
        }
        self.store.flush();
    }
}

/// Appends what is not in the list yet, and returns it.
fn add_missing(list: &mut Option<Vec<String>>, more: &[String]) -> Vec<String> {
    let mut added: Vec<String> = Vec::new();
    for url in more {
        if !added.contains(url) && !list.iter().flatten().any(|u| u == url) {
            added.push(url.clone());
        }
    }
    if !added.is_empty() {
        list.get_or_insert_default().extend(added.iter().cloned());
    }
    added
}

fn file_snaps(meta: &lt::MetaInfo) -> Vec<FileSnap> {
    meta.files
        .iter()
        .map(|f| FileSnap { name: f.name.clone(), path: f.path.clone(), length: f.size.max(0) as u64, downloaded: 0, progress: 0.0 })
        .collect()
}

fn torrent_meta(meta: &lt::MetaInfo) -> TorrentMeta {
    TorrentMeta {
        comment: meta.comment.clone(),
        created_by: meta.creator.clone(),
        created_on: meta.created * 1000,
        private: meta.private_flag,
    }
}

fn read_torrent_file(path: &Path) -> Result<Vec<u8>, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() > net::MAX_TORRENT_BYTES {
        return Err("the file is too large to be a torrent".into());
    }
    std::fs::read(path).map_err(|e| e.to_string())
}

/// `1.2.3.4:6881` or `[::1]:6881`.
fn parse_peer(addr: &str) -> Option<(String, u16)> {
    let addr = addr.trim();
    if let Some(rest) = addr.strip_prefix('[') {
        let (ip, port) = rest.split_once("]:")?;
        return Some((ip.to_string(), port.parse().ok()?));
    }
    let (ip, port) = addr.rsplit_once(':')?;
    Some((ip.to_string(), port.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stopped_torrent_keeps_the_reason_that_helps() {
        use lt::fault::*;
        assert!(!explains_more(NOT_FOUND, NO_PERMISSION), "what the first failure led to");
        assert!(!explains_more(NOT_FOUND, DISK_FULL) && !explains_more(OTHER, NO_PERMISSION));
        assert!(!explains_more(DISK_FULL, DISK_FULL), "said once");
        assert!(explains_more(NO_PERMISSION, NOT_FOUND), "the real reason, coming second");
    }

    #[test]
    fn a_random_port_is_free_for_tcp_and_utp() {
        // Dropped before it is used, so another program can still take one of them.
        let both = |p| std::net::TcpListener::bind(("0.0.0.0", p)).is_ok() && std::net::UdpSocket::bind(("0.0.0.0", p)).is_ok();
        assert!((0..5).any(|_| free_port().is_some_and(both)));
    }

    #[test]
    fn peer_addresses() {
        assert_eq!(parse_peer("1.2.3.4:6881"), Some(("1.2.3.4".into(), 6881)));
        assert_eq!(parse_peer("[::1]:51413"), Some(("::1".into(), 51413)));
        assert_eq!(parse_peer("nope"), None);
    }
}
