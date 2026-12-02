// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

pub use funrounds_core::player_preferences::Knock;
use funrounds_core::player_preferences::{RELATIVE_PATH, SavedPreferences as Saved};
use rand::TryRng;
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError};
use std::thread::{self, JoinHandle};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreferenceFeedback {
    pub value: Knock,
    pub persistence: PreferencePersistence,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreferencePersistence {
    SessionOnly,
    Unchanged,
    Queued,
    Failed(String),
}

pub fn authenticated_id(slot: i32) -> Option<u64> {
    use crate::s2sdk;
    if slot < 0 || slot >= s2sdk::GetMaxClients() || !s2sdk::IsClientInGame(slot) || s2sdk::IsFakeClient(slot) || !s2sdk::IsClientAuthorized(slot) {
        return None;
    }
    let id = s2sdk::GetClientSteamID64(slot);
    (id != 0).then_some(id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Change {
    value: Knock,
    revision: u64,
}

struct Session {
    id: Option<u64>,
    value: Knock,
    source: ChoiceSource,
    cycle_reply: Option<CycleReply>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChoiceSource {
    Snapshot,
    Connection,
    Account,
}

enum CycleReply {
    Waiting,
    Ready(Result<PreferenceFeedback, String>),
}

pub enum WorkerFeedback {
    Cycle {
        slot: i32,
        id: u64,
        result: Result<PreferenceFeedback, String>,
    },
    Failure {
        id: Option<u64>,
        error: String,
    },
}

enum Request {
    Save(BTreeMap<u64, Change>),
    Drain(BTreeMap<u64, Change>, SyncSender<Result<(), String>>),
    #[cfg(test)]
    Fence(SyncSender<()>),
}

struct BatchResult {
    snapshot: Option<Saved>,
    changes: Vec<(u64, Change, Result<(), String>)>,
}

enum WorkerEvent {
    Loaded(Result<Saved, String>),
    Batch(BatchResult),
}

struct Worker {
    requests: Sender<Request>,
    results: Receiver<WorkerEvent>,
    join: Option<JoinHandle<()>>,
}

impl Worker {
    fn start(path: PathBuf) -> Result<Self, String> {
        let (requests, request_rx) = mpsc::channel();
        let (event_tx, results) = mpsc::channel();
        let join = thread::Builder::new()
            .name("funrounds-player-preferences".into())
            .spawn(move || run_worker(path, request_rx, event_tx))
            .map_err(|_| "failed to start preferences worker".to_owned())?;
        Ok(Self {
            requests,
            results,
            join: Some(join),
        })
    }

    fn save(&self, changes: BTreeMap<u64, Change>) -> Result<(), String> {
        self.requests
            .send(Request::Save(changes))
            .map_err(|_| "preferences worker unavailable".into())
    }

    fn finish(mut self, changes: BTreeMap<u64, Change>) -> (Result<(), String>, Vec<WorkerEvent>) {
        let (done_tx, done_rx) = mpsc::sync_channel(1);
        let sent = self.requests.send(Request::Drain(changes, done_tx)).is_ok();
        let mut result = if sent {
            done_rx.recv().unwrap_or_else(|_| Err("preferences worker exited unexpectedly".into()))
        } else {
            Err("preferences worker unavailable".into())
        };
        if self.join.take().is_some_and(|join| join.join().is_err()) {
            result = Err("preferences worker exited unexpectedly".into());
        }
        let results = self.results.try_iter().collect();
        (result, results)
    }

    #[cfg(test)]
    fn fence(&self) {
        let (done_tx, done_rx) = mpsc::sync_channel(1);
        self.requests.send(Request::Fence(done_tx)).unwrap();
        done_rx.recv().unwrap();
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if let Some(join) = self.join.take() {
            let (done_tx, _done_rx) = mpsc::sync_channel(1);
            let _ = self.requests.send(Request::Drain(BTreeMap::new(), done_tx));
            let _ = join.join();
        }
    }
}

pub struct Preferences {
    path: Option<PathBuf>,
    saved: Result<Saved, String>,
    loaded: bool,
    load_error_reported: bool,
    worker: Option<Worker>,
    sessions: HashMap<i32, Session>,
    deferred_cycles: BTreeMap<u64, u8>,
    pending: BTreeMap<u64, Change>,
    failures: HashMap<u64, (u64, String)>,
    reported_failures: HashMap<u64, u64>,
    revision: u64,
}

impl Preferences {
    #[cfg(test)]
    pub(crate) fn test_empty() -> Self {
        Self::at(None)
    }

    pub fn new() -> Self {
        let directory = plugify::get_configs_dir().to_string();
        Self::at((!directory.is_empty()).then(|| Path::new(&directory).join(RELATIVE_PATH)))
    }

    fn at(path: Option<PathBuf>) -> Self {
        let (worker, saved, loaded) = match path.as_ref() {
            Some(path) => match Worker::start(path.clone()) {
                Ok(worker) => (Some(worker), Ok(Saved::default()), false),
                Err(error) => (None, Err(error), true),
            },
            None => (None, Err("plugin config directory unavailable".into()), true),
        };
        Self {
            path,
            saved,
            loaded,
            load_error_reported: false,
            worker,
            sessions: HashMap::new(),
            deferred_cycles: BTreeMap::new(),
            pending: BTreeMap::new(),
            failures: HashMap::new(),
            reported_failures: HashMap::new(),
            revision: 0,
        }
    }

    fn value_from_saved(&self, id: u64) -> Option<Knock> {
        self.pending.get(&id).map(|change| change.value).or_else(|| {
            if self.loaded {
                self.saved
                    .as_ref()
                    .ok()
                    .map(|saved| saved.knock.get(&id.to_string()).copied().unwrap_or_default())
            } else {
                None
            }
        })
    }

    fn apply_snapshot(&mut self, saved: Saved) {
        for session in self.sessions.values_mut() {
            if let Some(id) = session.id
                && session.source == ChoiceSource::Snapshot
                && !self.pending.contains_key(&id)
            {
                session.value = saved.knock.get(&id.to_string()).copied().unwrap_or_default();
            }
        }
        self.saved = Ok(saved);
        self.loaded = true;
    }

    fn apply_result(&mut self, result: BatchResult) {
        if let Some(saved) = result.snapshot {
            self.apply_snapshot(saved);
        }
        for (id, change, status) in result.changes {
            if self.pending.get(&id) != Some(&change) {
                continue;
            }
            match status {
                Ok(()) => {
                    self.pending.remove(&id);
                    self.failures.remove(&id);
                    self.reported_failures.remove(&id);
                }
                Err(error) => {
                    self.failures.insert(id, (change.revision, error.clone()));
                }
            }
        }
    }

    fn apply_event(&mut self, event: WorkerEvent) {
        match event {
            WorkerEvent::Loaded(result) => {
                match result {
                    Ok(saved) => self.apply_snapshot(saved),
                    Err(error) => {
                        self.saved = Err(error);
                        self.loaded = true;
                    }
                }
                self.resolve_cycles();
            }
            WorkerEvent::Batch(result) => self.apply_result(result),
        }
    }

    fn resolve_cycles(&mut self) {
        for (id, steps) in std::mem::take(&mut self.deferred_cycles) {
            let result = if let Some(current) = self.value_from_saved(id) {
                let value = (0..steps).fold(current, |value, _| value.next());
                Ok(self.set_authenticated(id, current, value))
            } else {
                Err(self.saved.as_ref().err().expect("load failed without a pending value").clone())
            };
            for session in self.sessions.values_mut().filter(|session| session.id == Some(id)) {
                if matches!(session.cycle_reply, Some(CycleReply::Waiting)) {
                    session.cycle_reply = Some(CycleReply::Ready(result.clone()));
                }
            }
        }
    }

    fn poll(&mut self) {
        while let Some(event) = self.worker.as_ref().and_then(|worker| worker.results.try_recv().ok()) {
            self.apply_event(event);
        }
    }

    pub fn check_worker(&mut self) -> Vec<WorkerFeedback> {
        self.poll();
        let mut feedback = Vec::new();
        for (&slot, session) in &mut self.sessions {
            if let Some(id) = session.id
                && let Some(CycleReply::Ready(result)) = session.cycle_reply.take_if(|reply| matches!(reply, CycleReply::Ready(_)))
            {
                feedback.push(WorkerFeedback::Cycle { slot, id, result });
            }
        }
        if self.loaded && !self.load_error_reported {
            if let Err(error) = &self.saved {
                feedback.push(WorkerFeedback::Failure {
                    id: None,
                    error: error.clone(),
                });
            }
            self.load_error_reported = true;
        }
        let account_failures: Vec<_> = self
            .failures
            .iter()
            .filter(|(id, (revision, _))| self.reported_failures.get(id) != Some(revision))
            .map(|(id, (revision, error))| (*id, *revision, error.clone()))
            .collect();
        for (id, revision, _) in &account_failures {
            self.reported_failures.insert(*id, *revision);
        }
        feedback.extend(
            account_failures
                .into_iter()
                .map(|(id, _, error)| WorkerFeedback::Failure { id: Some(id), error }),
        );
        feedback
    }

    fn ensure_worker(&mut self) -> Result<(), String> {
        if self.worker.is_some() {
            return Ok(());
        }
        let path = self.path.as_ref().ok_or_else(|| "plugin config directory unavailable".to_owned())?;
        let worker = Worker::start(path.clone())?;
        self.saved = Ok(Saved::default());
        self.loaded = false;
        self.load_error_reported = false;
        self.worker = Some(worker);
        Ok(())
    }

    fn queue_pending(&mut self) -> Result<(), String> {
        if self.pending.is_empty() {
            return Ok(());
        }
        self.ensure_worker()?;
        self.worker.as_ref().expect("worker started").save(self.pending.clone())
    }

    pub fn value(&mut self, slot: i32, id: Option<u64>) -> Knock {
        self.poll();
        let id = id.filter(|id| *id != 0);
        let saved = id.and_then(|id| self.value_from_saved(id)).unwrap_or_default();
        let session = self.sessions.entry(slot).or_insert(Session {
            id,
            value: saved,
            source: ChoiceSource::Snapshot,
            cycle_reply: None,
        });
        if session.id != id {
            // Authentication may finish after connect; a session-only choice stays in this connection.
            if session.id.is_some() || session.source == ChoiceSource::Snapshot {
                session.value = saved;
                session.source = ChoiceSource::Snapshot;
            }
            session.id = id;
            session.cycle_reply = None;
        }
        session.value
    }

    /// None means a relative change is waiting for the initial snapshot.
    pub fn set(&mut self, slot: i32, id: Option<u64>, requested: Option<Knock>) -> Option<Result<PreferenceFeedback, String>> {
        let current = self.value(slot, id);
        let id = id.filter(|id| *id != 0);
        let Some(id) = id else {
            let session = self.sessions.get_mut(&slot).expect("session initialized");
            let value = requested.unwrap_or_else(|| current.next());
            session.value = value;
            session.source = ChoiceSource::Connection;
            return Some(Ok(PreferenceFeedback {
                value,
                persistence: PreferencePersistence::SessionOnly,
            }));
        };
        let session = self.sessions.get_mut(&slot).expect("session initialized");
        if requested.is_none() && session.source == ChoiceSource::Snapshot && !self.pending.contains_key(&id) {
            if !self.loaded {
                let steps = self.deferred_cycles.entry(id).or_default();
                *steps = (*steps + 1) % 3;
                session.cycle_reply = Some(CycleReply::Waiting);
                return None;
            }
            if let Err(error) = &self.saved {
                return Some(Err(error.clone()));
            }
        }

        if session.source == ChoiceSource::Connection {
            session.source = ChoiceSource::Account;
        }
        // An absolute choice supersedes earlier relative requests for the account.
        self.deferred_cycles.remove(&id);
        for session in self.sessions.values_mut().filter(|session| session.id == Some(id)) {
            session.cycle_reply = None;
        }
        let value = requested.unwrap_or_else(|| current.next());
        Some(Ok(self.set_authenticated(id, current, value)))
    }

    fn set_authenticated(&mut self, id: u64, current: Knock, value: Knock) -> PreferenceFeedback {
        let changed = value != current;
        if changed {
            for session in self
                .sessions
                .values_mut()
                .filter(|session| session.id == Some(id) && session.source != ChoiceSource::Connection)
            {
                session.value = value;
                session.source = ChoiceSource::Account;
            }
        }

        let already_pending = self.pending.get(&id).is_some_and(|change| change.value == value);
        let needs_save = self.value_from_saved(id).is_none_or(|saved| saved != value);
        if !changed && !needs_save && !already_pending {
            return PreferenceFeedback {
                value,
                persistence: PreferencePersistence::Unchanged,
            };
        }
        let failed_pending = self
            .pending
            .get(&id)
            .is_some_and(|change| self.failures.get(&id).is_some_and(|(revision, _)| *revision == change.revision));
        if !already_pending || failed_pending {
            self.revision = self.revision.wrapping_add(1);
            self.pending.insert(
                id,
                Change {
                    value,
                    revision: self.revision,
                },
            );
            self.failures.remove(&id);
            self.reported_failures.remove(&id);
            if let Err(error) = self.queue_pending() {
                self.failures.insert(id, (self.revision, error.clone()));
                self.reported_failures.insert(id, self.revision);
            }
        }
        if let Some((revision, error)) = self.failures.get(&id)
            && self.pending.get(&id).is_some_and(|change| change.revision == *revision)
        {
            self.reported_failures.insert(id, *revision);
            return PreferenceFeedback {
                value,
                persistence: PreferencePersistence::Failed(error.clone()),
            };
        }
        PreferenceFeedback {
            value,
            persistence: PreferencePersistence::Queued,
        }
    }

    pub fn forget(&mut self, slot: i32) {
        self.sessions.remove(&slot);
    }

    pub fn clear_sessions(&mut self) {
        self.sessions.clear();
    }

    pub fn shutdown(&mut self) -> Result<(), String> {
        self.poll();
        if self.worker.is_none() && self.pending.is_empty() && self.deferred_cycles.is_empty() {
            return Ok(());
        }
        if self.worker.is_none() {
            self.ensure_worker()?;
        }
        // Shutdown already waits for the worker; resolve accepted cycles before its final drain.
        if !self.deferred_cycles.is_empty()
            && let Ok(event) = self.worker.as_ref().expect("worker available").results.recv()
        {
            self.apply_event(event);
        }
        let worker = self.worker.take().expect("worker available");
        let (result, results) = worker.finish(self.pending.clone());
        for event in results {
            self.apply_event(event);
        }
        result?;
        if self.pending.is_empty() {
            Ok(())
        } else {
            Err("unsaved player preferences remain queued for retry".into())
        }
    }

    #[cfg(test)]
    fn fence(&mut self) {
        self.worker.as_ref().unwrap().fence();
        self.poll();
    }

    #[cfg(test)]
    fn set_applied(&mut self, slot: i32, id: Option<u64>, requested: Option<Knock>) -> PreferenceFeedback {
        self.set(slot, id, requested).expect("immediate choice").expect("choice applied")
    }
}

fn read(path: &Path) -> Result<Saved, String> {
    let source = match fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Saved::default()),
        Err(_) => return Err("failed to read preferences file".into()),
    };
    // Parser diagnostics can contain account keys; never send them to chat or server logs.
    let saved: Saved = funrounds_core::decode_jsonc(&source).map_err(|_| "preferences file is corrupt; administrator repair required")?;
    saved.validate_accounts()?;
    Ok(saved)
}

fn write(path: &Path, saved: &Saved) -> Result<(), String> {
    #[cfg(test)]
    pause_test_io(path, IoPoint::Write);
    let source = serde_json::to_string_pretty(saved).map_err(|_| "failed to encode preferences file")?;
    let parent = path.parent().ok_or("preferences directory unavailable")?;
    fs::create_dir_all(parent).map_err(|_| "failed to create preferences directory")?;
    let nonce = rand::rngs::SysRng
        .try_next_u64()
        .map_err(|_| "failed to choose a temporary preferences filename")?;
    let temporary = path.with_extension(format!("jsonc.{nonce:016x}.tmp"));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&temporary).map_err(|_| "failed to create temporary preferences file")?;
    let result = file.write_all(source.as_bytes()).and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| fs::rename(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
        return Err("failed to write preferences file".into());
    }
    Ok(())
}

fn merge(changes: &mut BTreeMap<u64, Change>, updates: BTreeMap<u64, Change>) {
    changes.extend(updates);
}

fn persist(path: &Path, changes: &BTreeMap<u64, Change>) -> BatchResult {
    let current = match read(path) {
        Ok(saved) => saved,
        Err(error) => {
            return BatchResult {
                snapshot: None,
                changes: changes.iter().map(|(id, change)| (*id, *change, Err(error.clone()))).collect(),
            };
        }
    };
    let mut merged = current.clone();
    for (id, change) in changes {
        if current.knock.get(&id.to_string()).copied().unwrap_or_default() != change.value {
            merged.knock.insert(id.to_string(), change.value);
        }
    }
    let outcome = if merged.knock == current.knock { Ok(()) } else { write(path, &merged) };
    let snapshot = if outcome.is_ok() { merged } else { current };
    BatchResult {
        snapshot: Some(snapshot),
        changes: changes.iter().map(|(id, change)| (*id, *change, outcome.clone())).collect(),
    }
}

fn run_worker(path: PathBuf, requests: Receiver<Request>, events: Sender<WorkerEvent>) {
    #[cfg(test)]
    pause_test_io(&path, IoPoint::InitialRead);
    let initial = read(&path);
    let _ = events.send(WorkerEvent::Loaded(initial));
    let mut pending = BTreeMap::new();
    let mut deferred = None;
    loop {
        let request = match deferred.take() {
            Some(request) => request,
            None => match requests.recv() {
                Ok(request) => request,
                Err(_) => break,
            },
        };
        match request {
            Request::Save(updates) => {
                merge(&mut pending, updates);
                loop {
                    match requests.try_recv() {
                        Ok(Request::Save(updates)) => merge(&mut pending, updates),
                        Ok(request) => {
                            deferred = Some(request);
                            break;
                        }
                        Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
                    }
                }
                if !pending.is_empty() {
                    let result = persist(&path, &pending);
                    if result.changes.iter().all(|(_, _, result)| result.is_ok()) {
                        pending.clear();
                    }
                    let _ = events.send(WorkerEvent::Batch(result));
                }
            }
            Request::Drain(updates, done) => {
                merge(&mut pending, updates);
                let mut result = Ok(());
                if !pending.is_empty() {
                    let batch = persist(&path, &pending);
                    let failed = batch.changes.iter().find_map(|(_, _, result)| result.as_ref().err().cloned());
                    if let Some(error) = failed {
                        result = Err(error);
                    } else {
                        pending.clear();
                    }
                    let _ = events.send(WorkerEvent::Batch(batch));
                }
                if !pending.is_empty() && result.is_ok() {
                    result = Err("unsaved player preferences remain queued for retry".into());
                }
                let _ = done.send(result);
                break;
            }
            #[cfg(test)]
            Request::Fence(done) => {
                let _ = done.send(());
            }
        }
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum IoPoint {
    InitialRead,
    Write,
}

#[cfg(test)]
struct IoPause {
    entered: SyncSender<()>,
    released: Receiver<()>,
}

#[cfg(test)]
type IoPauseQueue = std::collections::VecDeque<IoPause>;

#[cfg(test)]
type IoPauses = HashMap<(PathBuf, IoPoint), IoPauseQueue>;

#[cfg(test)]
static IO_PAUSES: std::sync::OnceLock<std::sync::Mutex<IoPauses>> = std::sync::OnceLock::new();

#[cfg(test)]
fn pause_test_io(path: &Path, point: IoPoint) {
    let key = (path.to_path_buf(), point);
    let pause = {
        let mut pauses = IO_PAUSES
            .get_or_init(|| std::sync::Mutex::new(HashMap::new()))
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(queue) = pauses.get_mut(&key) else { return };
        let pause = queue.pop_front();
        if queue.is_empty() {
            pauses.remove(&key);
        }
        pause
    };
    if let Some(pause) = pause {
        let _ = pause.entered.send(());
        let _ = pause.released.recv();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    struct IoPauseHandle {
        entered: Receiver<()>,
        release: SyncSender<()>,
    }

    impl IoPauseHandle {
        fn wait_until_entered(&self) {
            self.entered
                .recv_timeout(Duration::from_secs(30))
                .expect("worker did not reach the paused I/O seam");
        }

        fn release(self) {
            self.release.send(()).expect("worker left the paused I/O seam");
        }
    }

    fn pause_io(path: &Path, point: IoPoint) -> IoPauseHandle {
        let (entered, entered_rx) = mpsc::sync_channel(1);
        let (release, released_rx) = mpsc::sync_channel(1);
        let pause = IoPause {
            entered,
            released: released_rx,
        };
        IO_PAUSES
            .get_or_init(|| std::sync::Mutex::new(HashMap::new()))
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry((path.to_path_buf(), point))
            .or_default()
            .push_back(pause);
        IoPauseHandle {
            entered: entered_rx,
            release,
        }
    }

    fn paused_initial_read(path: &Path) -> (Preferences, IoPauseHandle) {
        let (prefs, pause) = {
            let pause = pause_io(path, IoPoint::InitialRead);
            (Preferences::at(Some(path.to_owned())), pause)
        };
        pause.wait_until_entered();
        (prefs, pause)
    }

    struct TestFolder(PathBuf);

    impl std::ops::Deref for TestFolder {
        type Target = Path;

        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl AsRef<Path> for TestFolder {
        fn as_ref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestFolder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn folder() -> TestFolder {
        let nonce = rand::rngs::SysRng.try_next_u64().unwrap();
        let root = std::env::temp_dir().join(format!("funrounds-preference-tests-{}-{nonce:016x}", std::process::id()));
        fs::create_dir(&root).unwrap();
        TestFolder(root)
    }

    fn finish(prefs: &mut Preferences) {
        prefs.shutdown().unwrap();
    }

    #[test]
    fn three_states_cycle_and_ground_gate() {
        let mut state = Knock::Off;
        for next in [Knock::Airborne, Knock::Always, Knock::Off] {
            state = state.next();
            assert_eq!(state, next);
        }
        assert_eq!(Knock::default(), Knock::Airborne);
        assert!(!Knock::Off.permits(false));
        assert!(!Knock::Airborne.permits(true));
        assert!(Knock::Airborne.permits(false));
        assert!(Knock::Always.permits(true));
        assert_eq!(Knock::Off.key(), "knock.off");
        assert_eq!(Knock::Airborne.key(), "knock.airborne");
        assert_eq!(Knock::Always.key(), "knock.always");
    }

    #[test]
    fn same_effective_value_does_not_create_a_file_or_save_batch() {
        let root = folder();
        let path = root.join("players.jsonc");
        let mut prefs = Preferences::at(Some(path.clone()));
        prefs.fence();
        assert_eq!(
            prefs.set_applied(1, Some(42), Some(Knock::Airborne)).persistence,
            PreferencePersistence::Unchanged
        );
        assert!(prefs.pending.is_empty());
        finish(&mut prefs);
        assert!(!path.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn choice_during_async_load_does_not_persist_an_effective_default() {
        let root = folder();
        let path = root.join("players.jsonc");
        let mut prefs = Preferences::at(Some(path.clone()));
        prefs.set_applied(1, Some(42), Some(Knock::Airborne));
        prefs.fence();
        assert!(prefs.pending.is_empty());
        finish(&mut prefs);
        assert!(!path.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn choices_made_during_initial_load_survive_the_loaded_snapshot_and_save() {
        let root = folder();
        let path = root.join("players.jsonc");
        fs::write(&path, r#"{"knock":{"42":"off","99":"off"}}"#).unwrap();
        let load_pause = pause_io(&path, IoPoint::InitialRead);
        let write_pause = pause_io(&path, IoPoint::Write);
        let mut prefs = Preferences::at(Some(path.clone()));
        load_pause.wait_until_entered();

        fs::write(&path, r#"{"knock":{"42":"off","99":"always"}}"#).unwrap();
        prefs.set_applied(1, Some(42), Some(Knock::Off));
        let first = prefs.pending[&42];
        prefs.set_applied(1, Some(42), Some(Knock::Always));
        let latest = prefs.pending[&42];
        assert!(latest.revision > first.revision);
        assert_eq!(prefs.value(1, Some(42)), Knock::Always);
        assert_eq!(prefs.pending.get(&42), Some(&latest));

        load_pause.release();
        write_pause.wait_until_entered();
        prefs.poll();
        assert_eq!(prefs.saved.as_ref().unwrap().knock.get("99"), Some(&Knock::Always));
        assert_eq!(prefs.value(1, Some(42)), Knock::Always);
        assert_eq!(prefs.pending.get(&42), Some(&latest));

        write_pause.release();
        prefs.fence();
        assert_eq!(prefs.value(1, Some(42)), Knock::Always);
        assert!(!prefs.pending.contains_key(&42));
        let saved = read(&path).unwrap();
        assert_eq!(saved.knock.get("42"), Some(&Knock::Always));
        assert_eq!(saved.knock.get("99"), Some(&Knock::Always));
        finish(&mut prefs);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn stale_in_flight_save_receipt_cannot_replace_the_newer_choice() {
        let root = folder();
        let path = root.join("players.jsonc");
        fs::write(&path, r#"{"knock":{"42":"off"}}"#).unwrap();
        let mut prefs = Preferences::at(Some(path.clone()));
        prefs.fence();

        let first_write = pause_io(&path, IoPoint::Write);
        prefs.set_applied(1, Some(42), Some(Knock::Always));
        let first = prefs.pending[&42];
        first_write.wait_until_entered();

        let second_write = pause_io(&path, IoPoint::Write);
        prefs.set_applied(1, Some(42), Some(Knock::Off));
        let latest = prefs.pending[&42];
        assert!(latest.revision > first.revision);
        assert_eq!(prefs.value(1, Some(42)), Knock::Off);
        assert_eq!(prefs.pending.get(&42), Some(&latest));

        first_write.release();
        second_write.wait_until_entered();
        prefs.poll();
        assert_eq!(prefs.saved.as_ref().unwrap().knock.get("42"), Some(&Knock::Always));
        assert_eq!(prefs.value(1, Some(42)), Knock::Off);
        assert_eq!(prefs.pending.get(&42), Some(&latest));
        assert_eq!(prefs.pending.len(), 1);

        second_write.release();
        prefs.fence();
        assert_eq!(prefs.value(1, Some(42)), Knock::Off);
        assert!(!prefs.pending.contains_key(&42));
        assert_eq!(read(&path).unwrap().knock.get("42"), Some(&Knock::Off));
        finish(&mut prefs);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn choices_survive_reconnect_and_restart_without_following_reused_slots() {
        let root = folder();
        let path = root.join("players.jsonc");
        let mut prefs = Preferences::at(Some(path.clone()));
        prefs.fence();
        assert!(matches!(
            prefs.set_applied(1, Some(42), None).persistence,
            PreferencePersistence::Queued | PreferencePersistence::Failed(_)
        ));
        prefs.fence();
        prefs.forget(1);
        assert_eq!(prefs.value(1, Some(43)), Knock::Airborne);
        assert_eq!(prefs.value(2, Some(42)), Knock::Always);
        let mut restarted = Preferences::at(Some(path.clone()));
        restarted.fence();
        assert_eq!(restarted.value(5, Some(42)), Knock::Always);
        assert_eq!(
            restarted.set_applied(3, None, Some(Knock::Off)).persistence,
            PreferencePersistence::SessionOnly
        );
        assert_eq!(
            restarted.set_applied(4, Some(0), Some(Knock::Off)).persistence,
            PreferencePersistence::SessionOnly
        );
        restarted.forget(3);
        assert_eq!(restarted.value(3, None), Knock::Airborne);
        restarted.value(6, None);
        assert_eq!(restarted.value(6, Some(42)), Knock::Always);
        assert!(matches!(
            restarted.set_applied(6, Some(42), None).persistence,
            PreferencePersistence::Queued | PreferencePersistence::Failed(_)
        ));
        finish(&mut prefs);
        finish(&mut restarted);
        let mut loaded = Preferences::at(Some(path));
        loaded.fence();
        assert_eq!(loaded.value(7, Some(42)), Knock::Off);
        finish(&mut loaded);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn choosing_the_default_before_auth_survives_auth_and_load_but_not_reconnect() {
        for auth_before_load in [false, true] {
            let root = folder();
            let path = root.join("players.jsonc");
            let original = r#"{"knock":{"42":"off"}}"#;
            fs::write(&path, original).unwrap();
            let (mut prefs, load_pause) = paused_initial_read(&path);
            assert_eq!(
                prefs.set_applied(1, None, Some(Knock::Airborne)).persistence,
                PreferencePersistence::SessionOnly
            );
            if auth_before_load {
                assert_eq!(prefs.value(1, Some(42)), Knock::Airborne);
            }
            load_pause.release();
            prefs.fence();
            assert_eq!(prefs.value(1, Some(42)), Knock::Airborne);
            assert_eq!(prefs.value(2, Some(42)), Knock::Off);
            prefs.forget(1);
            assert_eq!(prefs.value(1, Some(42)), Knock::Off);
            finish(&mut prefs);
            assert_eq!(fs::read_to_string(&path).unwrap(), original);
        }
    }

    #[test]
    fn cycle_before_or_after_initial_load_uses_the_same_saved_value() {
        for cycle_before_load in [false, true] {
            let root = folder();
            let path = root.join("players.jsonc");
            fs::write(&path, r#"{"knock":{"42":"off"}}"#).unwrap();
            let (mut prefs, load_pause) = paused_initial_read(&path);
            if cycle_before_load {
                assert_eq!(prefs.set(1, Some(42), None), None);
                assert!(prefs.check_worker().is_empty());
                assert_eq!(read(&path).unwrap().knock["42"], Knock::Off);
            }
            load_pause.release();
            prefs.fence();
            let applied = if cycle_before_load {
                let feedback = prefs.check_worker();
                let [WorkerFeedback::Cycle { slot: 1, id: 42, result }] = feedback.as_slice() else {
                    panic!("expected the delayed reply for the original connection")
                };
                result.as_ref().unwrap().clone()
            } else {
                prefs.set_applied(1, Some(42), None)
            };
            assert_eq!(applied.value, Knock::Airborne);
            assert!(prefs.check_worker().is_empty());
            assert_eq!(prefs.value(1, Some(42)), Knock::Airborne);
            finish(&mut prefs);
            assert_eq!(read(&path).unwrap().knock["42"], Knock::Airborne);
        }
    }

    #[test]
    fn explicit_choice_supersedes_queued_cycles_and_is_the_base_for_the_next_cycle() {
        let root = folder();
        let path = root.join("players.jsonc");
        fs::write(&path, r#"{"knock":{"42":"off"}}"#).unwrap();
        let (mut prefs, load_pause) = paused_initial_read(&path);
        assert_eq!(prefs.set(1, Some(42), None), None);
        assert_eq!(prefs.set(1, Some(42), None), None);
        assert_eq!(prefs.set_applied(1, Some(42), Some(Knock::Airborne)).value, Knock::Airborne);
        assert_eq!(prefs.value(1, Some(42)), Knock::Airborne);
        assert_eq!(prefs.set_applied(1, Some(42), None).value, Knock::Always);
        assert_eq!(prefs.value(1, Some(42)), Knock::Always);

        load_pause.release();
        prefs.fence();
        assert!(prefs.check_worker().is_empty());
        assert_eq!(prefs.value(1, Some(42)), Knock::Always);
        finish(&mut prefs);
        assert_eq!(read(&path).unwrap().knock["42"], Knock::Always);
    }

    #[test]
    fn queued_cycles_survive_disconnect_without_replying_to_the_reused_slot() {
        let root = folder();
        let path = root.join("players.jsonc");
        fs::write(&path, r#"{"knock":{"42":"off"}}"#).unwrap();
        let (mut prefs, load_pause) = paused_initial_read(&path);
        assert_eq!(prefs.set(1, Some(42), None), None);
        assert_eq!(prefs.set(1, Some(42), None), None);
        prefs.forget(1);
        assert_eq!(prefs.value(1, Some(43)), Knock::Airborne);
        // Even the same account in a new connection does not receive the old reply.
        prefs.forget(1);
        prefs.set_applied(1, None, Some(Knock::Airborne));
        assert_eq!(prefs.value(1, Some(42)), Knock::Airborne);
        load_pause.release();
        prefs.fence();
        assert!(prefs.check_worker().is_empty());
        assert_eq!(prefs.value(1, Some(42)), Knock::Airborne);
        prefs.forget(1);
        assert_eq!(prefs.value(1, Some(42)), Knock::Always);
        finish(&mut prefs);
        assert_eq!(read(&path).unwrap().knock["42"], Knock::Always);
    }

    #[test]
    fn shutdown_drains_a_cycle_accepted_before_initial_load() {
        let root = folder();
        let path = root.join("players.jsonc");
        fs::write(&path, r#"{"knock":{"42":"off"}}"#).unwrap();
        let (mut prefs, load_pause) = paused_initial_read(&path);
        assert_eq!(prefs.set(1, Some(42), None), None);
        load_pause.release();
        finish(&mut prefs);
        assert_eq!(read(&path).unwrap().knock["42"], Knock::Airborne);
    }

    #[test]
    fn each_batch_preserves_external_edits_and_latest_same_account_choice() {
        let root = folder();
        let path = root.join("players.jsonc");
        fs::write(&path, r#"{"knock":{"42":"off","99":"off"}}"#).unwrap();
        let mut prefs = Preferences::at(Some(path.clone()));
        let orphan = path.with_extension("jsonc.0000000000000001.tmp");
        fs::write(&orphan, "interrupted save").unwrap();
        fs::write(
            &path,
            r#"// edited while the worker was running
        {"knock":{"42":"off","99":"always",},}"#,
        )
        .unwrap();
        assert!(matches!(
            prefs.set_applied(1, Some(42), Some(Knock::Always)).persistence,
            PreferencePersistence::Queued | PreferencePersistence::Failed(_)
        ));
        prefs.set_applied(1, Some(42), Some(Knock::Airborne));
        prefs.fence();
        assert_eq!(prefs.value(1, Some(42)), Knock::Airborne);
        let saved = read(&path).unwrap();
        assert_eq!(saved.knock.get("42"), Some(&Knock::Airborne));
        assert_eq!(saved.knock.get("99"), Some(&Knock::Always));
        assert!(serde_json::from_slice::<Saved>(&fs::read(&path).unwrap()).is_ok());
        assert_eq!(fs::read_to_string(orphan).unwrap(), "interrupted save");
        finish(&mut prefs);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn stale_save_receipt_cannot_replace_a_newer_choice() {
        let root = folder();
        let path = root.join("players.jsonc");
        fs::write(&path, r#"{"knock":{"42":"off"}}"#).unwrap();
        let mut prefs = Preferences::at(Some(path.clone()));
        prefs.set_applied(1, Some(42), Some(Knock::Always));
        let old = prefs.pending[&42];
        prefs.set_applied(1, Some(42), Some(Knock::Off));
        let latest = prefs.pending[&42];
        let mut stale = Saved::default();
        stale.knock.insert("42".into(), old.value);
        prefs.apply_result(BatchResult {
            snapshot: Some(stale),
            changes: vec![(42, old, Ok(()))],
        });
        assert_eq!(prefs.sessions[&1].value, Knock::Off);
        assert_eq!(prefs.pending[&42], latest);
        prefs.shutdown().unwrap();
        assert_eq!(read(&path).unwrap().knock.get("42"), Some(&Knock::Off));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_batch_keeps_old_file_and_choice_for_later_retry_without_key_diagnostics() {
        let root = folder();
        let parent = root.join("funrounds");
        let moved = root.join("saved");
        let path = parent.join("players.jsonc");
        let mut prefs = Preferences::at(Some(path.clone()));
        assert!(matches!(
            prefs.set_applied(1, Some(42), Some(Knock::Off)).persistence,
            PreferencePersistence::Queued | PreferencePersistence::Failed(_)
        ));
        prefs.fence();
        let previous = fs::read(&path).unwrap();
        let write_pause = pause_io(&path, IoPoint::Write);
        let reply = prefs.set_applied(1, Some(42), Some(Knock::Always));
        write_pause.wait_until_entered();
        fs::rename(&parent, &moved).unwrap();
        fs::write(&parent, "parent path occupied").unwrap();
        write_pause.release();
        prefs.fence();
        assert!(matches!(
            reply.persistence,
            PreferencePersistence::Queued | PreferencePersistence::Failed(_)
        ));
        assert_eq!(fs::read(moved.join("players.jsonc")).unwrap(), previous);
        assert_eq!(prefs.value(1, Some(42)), Knock::Always);
        let failed_revision = prefs.pending[&42].revision;
        assert_eq!(prefs.failures[&42].0, failed_revision);
        fs::remove_file(&parent).unwrap();
        fs::rename(&moved, &parent).unwrap();
        assert!(matches!(
            prefs.set_applied(1, Some(42), Some(Knock::Always)).persistence,
            PreferencePersistence::Queued
        ));
        assert_ne!(prefs.pending[&42].revision, failed_revision);
        prefs.fence();
        assert_eq!(read(&path).unwrap().knock.get("42"), Some(&Knock::Always));
        assert!(prefs.pending.is_empty());
        assert!(prefs.failures.is_empty());
        finish(&mut prefs);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn jsonc_rejects_duplicate_properties_and_invalid_accounts_without_rewriting() {
        let root = folder();
        let path = root.join("players.jsonc");
        let change = Change {
            value: Knock::Always,
            revision: 1,
        };
        for bad in [
            r#"{"knock":{"42":"off","\u00342":"always"}}"#,
            r#"{"knock":{},"knock":{}}"#,
            r#"{"knock":{"042":"off"}}"#,
            r#"{"knock":{"0":"off"}}"#,
            r#"{"knock":{"18446744073709551616":"off"}}"#,
            r#"{"knock":{"42":"invalid"}}"#,
            r#"{"knock":{},"extra":{}}"#,
        ] {
            fs::write(&path, bad).unwrap();
            let result = persist(&path, &BTreeMap::from([(42, change)]));
            assert!(result.snapshot.is_none());
            let error = result.changes[0].2.as_ref().unwrap_err();
            assert!(error.contains("administrator repair required"));
            assert!(!error.contains("42"));
            assert_eq!(fs::read_to_string(&path).unwrap(), bad);
        }
    }

    #[test]
    fn corrupt_file_errors_and_final_drain_retains_pending_choice_for_retry() {
        let root = folder();
        let path = root.join("players.jsonc");
        fs::write(&path, r#"{"knock":{"private-account-key":invalid}}"#).unwrap();
        let corrupt = fs::read(&path).unwrap();
        let (mut prefs, load_pause) = paused_initial_read(&path);
        assert_eq!(prefs.set(1, Some(42), None), None);
        load_pause.release();
        prefs.fence();
        assert!(prefs.saved.is_err());
        if let Err(error) = &prefs.saved {
            assert!(!error.contains("private-account-key"));
        } else {
            panic!("corrupt preferences unexpectedly loaded");
        }
        let diagnostics = prefs.check_worker();
        assert!(matches!(
            diagnostics.as_slice(),
            [
                WorkerFeedback::Cycle { slot: 1, id: 42, result: Err(cycle_error) },
                WorkerFeedback::Failure { id: None, error }
            ] if cycle_error == error && !error.contains("private-account-key")
        ));
        assert!(matches!(prefs.set(1, Some(42), None), Some(Err(_))));
        assert_eq!(prefs.value(1, Some(42)), Knock::Airborne);
        assert_eq!(fs::read(&path).unwrap(), corrupt);
        assert!(prefs.check_worker().is_empty());
        let reply = prefs.set_applied(1, Some(42), Some(Knock::Off));
        assert!(matches!(
            reply.persistence,
            PreferencePersistence::Queued | PreferencePersistence::Failed(_)
        ));
        assert!(prefs.shutdown().is_err());
        assert_eq!(fs::read(&path).unwrap(), corrupt);
        assert_eq!(prefs.value(1, Some(42)), Knock::Off);
        assert!(matches!(
            prefs.set_applied(1, Some(42), Some(Knock::Always)).persistence,
            PreferencePersistence::Queued | PreferencePersistence::Failed(_)
        ));
        assert!(prefs.shutdown().is_err());
        fs::write(&path, r#"{"knock":{"99":"off"}}"#).unwrap();
        prefs.shutdown().unwrap();
        let saved = read(&path).unwrap();
        assert_eq!(saved.knock.get("42"), Some(&Knock::Always));
        assert_eq!(saved.knock.get("99"), Some(&Knock::Off));
        fs::remove_dir_all(root).unwrap();
    }
}
