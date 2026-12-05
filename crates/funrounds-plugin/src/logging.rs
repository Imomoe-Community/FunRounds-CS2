// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use chrono::{DateTime, Days, Local, NaiveDate, SecondsFormat};
use funrounds_core::{LogLevel, LoggingConfig, PlayerIdentity};
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
#[cfg(not(test))]
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

const MAX_PENDING: usize = 2048;
const RETRY_EVERY: Duration = Duration::from_secs(1);

#[cfg(not(test))]
static LOGGER: Mutex<Logger> = Mutex::new(Logger::new());
#[cfg(not(test))]
static MIN_LEVEL: AtomicU8 = AtomicU8::new(LogLevel::Info as u8);

#[cfg(test)]
thread_local! {
    // Ordinary Runtime and SDK tests configure their own instance without
    // sharing log writers or levels with parallel test cases.
    static TEST_LOGGER: std::cell::RefCell<Logger> = const { std::cell::RefCell::new(Logger::new()) };
}

struct Logger {
    config: Option<LoggingConfig>,
    round: Option<u64>,
    worker: Option<Worker>,
    console: ConsoleQueue,
    warnings: Option<WarningCounts>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Subject {
    Other(i64),
    Player { slot: i32, connection: u64 },
}

impl From<PlayerIdentity> for Subject {
    fn from(player: PlayerIdentity) -> Self {
        Self::Player {
            slot: player.slot,
            connection: player.connection_generation(),
        }
    }
}

type WarningCounts = HashMap<(&'static str, Option<Subject>), HashMap<String, u64>>;

struct ConsoleQueue {
    waiting: VecDeque<(LogLevel, String)>,
    dropped: usize,
}

impl ConsoleQueue {
    fn push(&mut self, priority: LogLevel, body: String) {
        if self.waiting.len() == MAX_PENDING {
            self.dropped += 1;
            if priority == LogLevel::Debug {
                return;
            }
            let Some((index, _)) = self
                .waiting
                .iter()
                .enumerate()
                .rev()
                .min_by_key(|(_, (existing, _))| *existing)
                .filter(|(_, (existing, _))| *existing < priority)
            else {
                return;
            };
            self.waiting.remove(index);
        }
        self.waiting.push_back((priority, body));
    }

    fn take(&mut self, round: Option<u64>) -> Vec<String> {
        let mut output: Vec<_> = self.waiting.drain(..).map(|(_, body)| body).collect();
        let dropped = std::mem::take(&mut self.dropped);
        if dropped != 0 {
            output.push(line(
                LogLevel::Error,
                "logging",
                round,
                &format!("event=console_queue_gap dropped={dropped} The console queue was full"),
            ));
        }
        output
    }
}

#[derive(Clone, Copy)]
enum Route {
    Normal,
    Audit,
    RoundStart,
}

impl Route {
    fn destinations(self, level: LogLevel, config: LoggingConfig) -> (bool, bool) {
        (
            level >= config.file_level || matches!(self, Self::Audit),
            level >= config.console_level || matches!(self, Self::RoundStart),
        )
    }
}

fn with_logger<R>(f: impl FnOnce(&mut Logger) -> R) -> R {
    #[cfg(not(test))]
    return f(&mut LOGGER.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
    #[cfg(test)]
    return TEST_LOGGER.with(|logger| f(&mut logger.borrow_mut()));
}

pub(crate) fn start(directory: PathBuf, config: LoggingConfig) {
    with_logger(|logger| {
        logger.set_config(Some(config));
        if logger.worker.is_none() {
            match Worker::start(directory, config.retention_days) {
                Ok(worker) => logger.worker = Some(worker),
                Err(error) => logger.console.push(
                    LogLevel::Error,
                    line(
                        LogLevel::Error,
                        "logging",
                        None,
                        &format!("event=file_worker_unavailable File logs and audit are unavailable: {}", io_reason(&error)),
                    ),
                ),
            }
        }
    });
}

pub(crate) fn configure(config: LoggingConfig) {
    with_logger(|logger| logger.set_config(Some(config)));
}

pub(crate) fn settings() -> LoggingConfig {
    with_logger(|logger| logger.config.unwrap_or_default())
}

pub(crate) fn debug_enabled() -> bool {
    event_enabled(LogLevel::Debug)
}

pub(crate) fn event_enabled(level: LogLevel) -> bool {
    #[cfg(not(test))]
    return level as u8 >= MIN_LEVEL.load(Ordering::Relaxed);
    #[cfg(test)]
    {
        let config = settings();
        level >= config.console_level.min(config.file_level)
    }
}

macro_rules! emit {
    (Warn, $category:expr, $($arg:tt)+) => {
        if $crate::logging::event_enabled(::funrounds_core::LogLevel::Warn) {
            let message = format!($($arg)+);
            $crate::logging::repeatable_warning($category, &message, &message);
        }
    };
    ($level:ident, $category:expr, $($arg:tt)+) => {
        if $crate::logging::event_enabled(::funrounds_core::LogLevel::$level) {
            $crate::logging::event(::funrounds_core::LogLevel::$level, $category, &format!($($arg)+));
        }
    };
}
pub(crate) use emit;

pub(crate) fn event(level: LogLevel, category: &'static str, message: &str) {
    with_logger(|logger| logger.emit(Route::Normal, level, category, message));
}

pub(crate) fn audit(message: &str) {
    with_logger(|logger| logger.emit(Route::Audit, LogLevel::Info, "audit", message));
}

pub(crate) fn round_start(message: &str) {
    with_logger(|logger| logger.emit(Route::RoundStart, LogLevel::Info, "round", message));
}

pub(crate) fn warning(category: &'static str, subject: i64, reason: &str, message: &str) {
    record_warning(category, Some(Subject::Other(subject)), reason, message);
}

pub(crate) fn player_warning(category: &'static str, player: PlayerIdentity, reason: &str, message: &str) {
    record_warning(category, Some(player.into()), reason, message);
}

pub(crate) fn repeatable_warning(category: &'static str, reason: &str, message: &str) {
    record_warning(category, None, reason, message);
}

fn record_warning(category: &'static str, subject: Option<Subject>, reason: &str, message: &str) {
    with_logger(|logger| logger.warn(category, subject, reason, message));
}

pub(crate) fn set_round(round: Option<u64>) {
    with_logger(|logger| {
        if logger.round != round {
            logger.finish_warnings();
            logger.round = round;
        }
    });
}

pub(crate) fn summarize_warnings() {
    with_logger(Logger::finish_warnings);
}

impl Logger {
    const fn new() -> Self {
        Self {
            config: None,
            round: None,
            worker: None,
            console: ConsoleQueue {
                waiting: VecDeque::new(),
                dropped: 0,
            },
            warnings: None,
        }
    }

    fn set_config(&mut self, config: Option<LoggingConfig>) {
        self.config = config;
        let effective = config.unwrap_or_default();
        if let Some(worker) = &self.worker {
            worker.set_retention(effective.retention_days);
        }
        #[cfg(not(test))]
        MIN_LEVEL.store(effective.file_level.min(effective.console_level) as u8, Ordering::Relaxed);
    }

    fn warn(&mut self, category: &'static str, subject: Option<Subject>, reason: &str, message: &str) {
        let (file, console) = Route::Normal.destinations(LogLevel::Warn, self.config.unwrap_or_default());
        if !console && (!file || self.worker.is_none()) {
            return;
        }
        if self.round.is_some() && self.config.is_some() {
            let reasons = self.warnings.get_or_insert_with(HashMap::new).entry((category, subject)).or_default();
            if let Some(repeats) = reasons.get_mut(reason) {
                *repeats += 1;
                return;
            }
            reasons.insert(reason.to_owned(), 0);
        }
        self.emit(Route::Normal, LogLevel::Warn, category, message);
    }

    fn emit(&mut self, route: Route, level: LogLevel, category: &'static str, message: &str) {
        let (file, console) = route.destinations(level, self.config.unwrap_or_default());
        let worker = self.worker.as_ref().filter(|_| file);
        if !console && worker.is_none() {
            return;
        }
        let body = line(level, category, self.round, message);
        let display = if let Some(worker) = worker {
            let display = console.then(|| body.clone());
            worker.enqueue(Entry {
                at: SystemTime::now(),
                audit: matches!(route, Route::Audit),
                body,
            });
            display
        } else {
            Some(body)
        };
        if let Some(display) = display {
            let priority = if matches!(route, Route::RoundStart) { LogLevel::Error } else { level };
            self.console.push(priority, display);
        }
    }

    fn finish_warnings(&mut self) {
        for ((category, subject), reasons) in self.warnings.take().into_iter().flatten() {
            for (reason, repeats) in reasons {
                if repeats == 0 {
                    continue;
                }
                let subject = match subject {
                    Some(Subject::Other(value)) => format!(" subject={value}"),
                    Some(Subject::Player { slot, connection }) => format!(" slot={slot} connection={connection}"),
                    None => String::new(),
                };
                self.emit(
                    Route::Normal,
                    LogLevel::Warn,
                    category,
                    &format!("event=repeated_warning{subject} total={} reason={reason:?}", repeats + 1),
                );
            }
        }
    }
}

fn line(level: LogLevel, category: &'static str, round: Option<u64>, message: &str) -> String {
    let mut text = format!("[{level}] [{category}] ");
    if let Some(round) = round {
        use std::fmt::Write as _;
        let _ = write!(text, "round={round} ");
    }
    for c in message.chars() {
        // Protect the single-line format and do not forward terminal control sequences.
        if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
            text.extend(c.escape_default());
        } else {
            text.push(c);
        }
    }
    text
}

fn print_console(body: &str) {
    // Some loader/SDK and test paths have no console import yet (or have already detached it).
    if let Some(print) = unsafe { crate::s2sdk::__s2sdk_PrintToServer } {
        let mut text = String::from("[FunRounds] ");
        text.push_str(body);
        unsafe { print(&plugify::Str::from_str(&text)) };
    }
}

pub(crate) fn poll() {
    // Source captures ConMsg not only in our own commands, but during any
    // engine command that synchronously invokes a game event callback.
    let pending = with_logger(|logger| {
        let mut pending = logger.console.take(logger.round);
        if let Some(worker) = &logger.worker {
            pending.extend(worker.notices.try_iter());
        }
        pending
    });
    for body in pending {
        print_console(&body);
    }
}

pub(crate) fn shutdown() {
    set_round(None);
    poll();
    let worker = with_logger(|logger| {
        let worker = logger.worker.take();
        logger.set_config(None);
        worker
    });
    if let Some(worker) = worker {
        for body in worker.stop() {
            print_console(&body);
        }
    }
}

struct Entry {
    at: SystemTime,
    audit: bool,
    body: String,
}

struct Gap {
    first: SystemTime,
    last: SystemTime,
    audit: u64,
    ordinary: u64,
    queued: u64,
}

impl Gap {
    fn entry(entry: &Entry, queued: bool) -> Self {
        Self {
            first: entry.at,
            last: entry.at,
            audit: u64::from(entry.audit),
            ordinary: u64::from(!entry.audit),
            queued: u64::from(queued),
        }
    }

    fn merge(into: &mut Option<Self>, lost: Self) {
        if let Some(gap) = into {
            gap.first = gap.first.min(lost.first);
            gap.last = gap.last.max(lost.last);
            gap.audit += lost.audit;
            gap.ordinary += lost.ordinary;
            gap.queued += lost.queued;
        } else {
            *into = Some(lost);
        }
    }

    fn detail(&self) -> String {
        format!(
            "from={} through={} dropped={} audit_dropped={} ordinary_dropped={} queue_dropped={}",
            timestamp(self.first.into()),
            timestamp(self.last.into()),
            self.audit + self.ordinary,
            self.audit,
            self.ordinary,
            self.queued,
        )
    }
}

struct Queue {
    entries: VecDeque<Entry>,
    overflow: Option<Gap>,
    retention: u32,
    closed: bool,
}

impl Queue {
    fn enqueue(&mut self, entry: Entry) {
        if self.entries.len() < MAX_PENDING {
            self.entries.push_back(entry);
            return;
        }
        // Keep surviving records in arrival order. Audits displace the newest
        // ordinary record rather than being crowded out by debug traffic.
        let lost = if entry.audit
            && let Some(index) = self.entries.iter().rposition(|queued| !queued.audit)
        {
            let displaced = self.entries.remove(index).expect("index from this queue");
            self.entries.push_back(entry);
            displaced
        } else {
            entry
        };
        Gap::merge(&mut self.overflow, Gap::entry(&lost, true));
    }
}

struct Mailbox {
    queue: Mutex<Queue>,
    ready: Condvar,
}

struct Worker {
    mailbox: Arc<Mailbox>,
    notices: mpsc::Receiver<String>,
    join: JoinHandle<()>,
}

type NoticeSender = mpsc::Sender<String>;

impl Worker {
    fn start(directory: PathBuf, retention: u32) -> io::Result<Self> {
        let mailbox = Arc::new(Mailbox {
            queue: Mutex::new(Queue {
                entries: VecDeque::new(),
                overflow: None,
                retention,
                closed: false,
            }),
            ready: Condvar::new(),
        });
        let (reply, notices) = mpsc::channel();
        let reader = Arc::clone(&mailbox);
        let join = thread::Builder::new()
            .name("funrounds-log".into())
            .spawn(move || Self::run(directory, &reader, &reply))?;
        Ok(Self { mailbox, notices, join })
    }

    fn set_retention(&self, days: u32) {
        self.mailbox.queue.lock().unwrap_or_else(|p| p.into_inner()).retention = days;
        self.mailbox.ready.notify_one();
    }

    fn enqueue(&self, entry: Entry) {
        self.mailbox.queue.lock().unwrap_or_else(|p| p.into_inner()).enqueue(entry);
        self.mailbox.ready.notify_one();
    }

    fn run(directory: PathBuf, mailbox: &Mailbox, notices: &NoticeSender) {
        let mut local = VecDeque::new();
        let mut writer = DailyFiles {
            directory,
            file: None,
            pruned: None,
            outage: None,
            retry: Instant::now(),
        };
        let mut retention = 0;
        let mut overflowing = false;
        loop {
            let (overflow, closed) = {
                let queue = mailbox.queue.lock().unwrap_or_else(|p| p.into_inner());
                let (mut queue, _) = mailbox
                    .ready
                    .wait_timeout_while(queue, RETRY_EVERY, |queue| {
                        queue.entries.is_empty() && queue.retention == retention && !queue.closed
                    })
                    .unwrap_or_else(|p| p.into_inner());
                retention = queue.retention;
                std::mem::swap(&mut local, &mut queue.entries);
                (queue.overflow.take(), queue.closed)
            };

            while let Some(entry) = local.pop_front() {
                writer.write(entry, notices);
            }
            let now = Local::now();
            if let Some(gap) = overflow {
                if !overflowing {
                    notice(
                        notices,
                        LogLevel::Error,
                        &format!("event=file_queue_full {} File logging fell behind", gap.detail()),
                    );
                    overflowing = true;
                }
                writer.write_queue_gap(now, gap, notices);
            } else {
                overflowing = false;
            }
            writer.resume(now);
            writer.maintain(now.date_naive(), retention, notices);
            if closed {
                break;
            }
        }
    }

    fn stop(self) -> Vec<String> {
        self.mailbox.queue.lock().unwrap_or_else(|p| p.into_inner()).closed = true;
        self.mailbox.ready.notify_one();
        let clean = self.join.join().is_ok();
        let mut pending: Vec<_> = self.notices.try_iter().collect();
        if !clean {
            pending.push(line(
                LogLevel::Error,
                "logging",
                None,
                "event=file_worker_failed Log writer exited unexpectedly",
            ));
        }
        pending
    }
}

struct DailyFiles {
    directory: PathBuf,
    file: Option<(NaiveDate, File)>,
    pruned: Option<(NaiveDate, u32)>,
    outage: Option<Gap>,
    retry: Instant,
}

impl DailyFiles {
    fn write(&mut self, entry: Entry, notices: &NoticeSender) {
        self.write_or_record_loss(entry.at.into(), &entry.body, Gap::entry(&entry, false), notices);
    }

    fn write_queue_gap(&mut self, at: DateTime<Local>, lost: Gap, notices: &NoticeSender) {
        let body = line(
            LogLevel::Error,
            "logging",
            None,
            &format!("event=file_queue_gap {} The file queue was full", lost.detail()),
        );
        self.write_or_record_loss(at, &body, lost, notices);
    }

    fn write_or_record_loss(&mut self, at: DateTime<Local>, body: &str, lost: Gap, notices: &NoticeSender) {
        if self.outage.is_some() {
            self.resume(at);
            if self.outage.is_some() {
                Gap::merge(&mut self.outage, lost);
                return;
            }
        }
        if let Err(error) = self.append(at, body) {
            self.file = None;
            Gap::merge(&mut self.outage, lost);
            self.retry = Instant::now() + RETRY_EVERY;
            notice(
                notices,
                LogLevel::Error,
                &format!("event=file_write_failed File logs and audit may have gaps: {}", io_reason(&error)),
            );
        }
    }

    fn resume(&mut self, at: DateTime<Local>) {
        let Some(gap) = &self.outage else { return };
        if Instant::now() < self.retry {
            return;
        }
        let body = line(
            LogLevel::Warn,
            "logging",
            None,
            &format!("event=file_write_recovered {} File logging resumed after a write failure", gap.detail()),
        );
        if self.append(at, &body).is_ok() {
            self.outage = None;
        } else {
            self.file = None;
            self.retry = Instant::now() + RETRY_EVERY;
        }
    }

    fn append(&mut self, at: DateTime<Local>, body: &str) -> io::Result<()> {
        let day = at.date_naive();
        if self.file.as_ref().is_none_or(|(open, _)| *open != day) {
            fs::create_dir_all(&self.directory)?;
            let path = self.directory.join(format!("funrounds-{day}.log"));
            let mut file = open_daily(&path)?;
            // Recover the line boundary if a previous writer ran out of space mid-record.
            use std::io::{Read, Seek, SeekFrom};
            if file.metadata()?.len() != 0 {
                file.seek(SeekFrom::End(-1))?;
                let mut last = [0];
                file.read_exact(&mut last)?;
                if last[0] != b'\n' {
                    file.write_all(b"\n")?;
                }
            }
            self.file = Some((day, file));
        }
        let file = &mut self.file.as_mut().expect("daily file was opened").1;
        file.write_all(format!("{} {body}\n", timestamp(at)).as_bytes())
    }

    fn maintain(&mut self, day: NaiveDate, days: u32, notices: &NoticeSender) {
        if self.pruned == Some((day, days)) {
            return;
        }
        self.pruned = Some((day, days));
        if self.file.as_ref().is_some_and(|(open, _)| *open < day) {
            self.file = None;
        }
        if let Err(error) = prune(&self.directory, day, days) {
            notice(
                notices,
                LogLevel::Warn,
                &format!("event=retention_failed Could not expire old log files: {}", io_reason(&error)),
            );
        }
    }
}

fn timestamp(at: DateTime<Local>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, false)
}

fn notice(notices: &NoticeSender, level: LogLevel, message: &str) {
    let _ = notices.send(line(level, "logging", None, message));
}

fn io_reason(error: &io::Error) -> String {
    let mut reason = format!("kind={:?}", error.kind());
    if let Some(code) = error.raw_os_error() {
        use std::fmt::Write as _;
        let _ = write!(reason, " os_error={code}");
    }
    reason
}

fn open_daily(path: &Path) -> io::Result<File> {
    match fs::symlink_metadata(path) {
        Ok(existing) if !existing.is_file() => {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "the daily log path is not a regular file"));
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    OpenOptions::new().create(true).read(true).append(true).open(path)
}

fn prune(directory: &Path, today: NaiveDate, days: u32) -> io::Result<()> {
    let Some(oldest) = today.checked_sub_days(Days::new(u64::from(days - 1))) else {
        return Ok(());
    };
    let entries = match fs::read_dir(directory) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    let mut failure = None;
    for entry in entries {
        let result = (|| -> io::Result<()> {
            let entry = entry?;
            let name = entry.file_name();
            let day = name.to_str().and_then(|name| name.strip_prefix("funrounds-")?.strip_suffix(".log"));
            if let Some(day) = day
                && day.len() == 10
                && let Ok(date) = day.parse::<NaiveDate>()
                && date < oldest
                && date.to_string() == day
                && entry.file_type()?.is_file()
            {
                fs::remove_file(entry.path())?;
            }
            Ok(())
        })();
        if let Err(error) = result {
            failure.get_or_insert(error);
        }
    }
    failure.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use rand::TryRng;

    thread_local! {
        static CONSOLE: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    unsafe extern "C" fn capture_console(line: &plugify::Str) {
        CONSOLE.with(|capture| capture.borrow_mut().push(line.to_string()));
    }

    struct TempLogs(PathBuf);

    impl TempLogs {
        fn new() -> Self {
            let nonce = rand::rngs::SysRng.try_next_u64().unwrap();
            let directory = std::env::temp_dir().join(format!("funrounds-logging-{}-{nonce:016x}", std::process::id()));
            fs::create_dir(&directory).unwrap();
            Self(directory)
        }

        fn at(&self, day: NaiveDate) -> PathBuf {
            self.0.join(format!("funrounds-{day}.log"))
        }

        fn output(&self) -> String {
            let mut entries: Vec<_> = fs::read_dir(&self.0).unwrap().map(|entry| entry.unwrap().path()).collect();
            entries.sort();
            entries.iter().filter_map(|path| fs::read_to_string(path).ok()).collect()
        }
    }

    impl Drop for TempLogs {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn filters_are_independent_and_audits_and_mode_display_keep_their_routes() {
        let dir = TempLogs::new();
        let old = dir.at(Local::now().date_naive().checked_sub_days(Days::new(8)).unwrap());
        fs::write(&old, b"log outside the reconfigured retention window\n").unwrap();
        let mut logger = Logger::new();
        logger.set_config(Some(LoggingConfig {
            file_level: LogLevel::Debug,
            console_level: LogLevel::Error,
            retention_days: 30,
        }));
        logger.round = Some(37);
        logger.worker = Some(Worker::start(dir.0.clone(), 30).unwrap());
        logger.emit(Route::Normal, LogLevel::Debug, "round", "candidate evaluated");
        logger.emit(Route::RoundStart, LogLevel::Info, "round", "mode_id=baseline mode_name=基线");
        assert_eq!(
            logger.console.take(logger.round),
            ["[INFO] [round] round=37 mode_id=baseline mode_name=基线"]
        );

        logger.set_config(Some(LoggingConfig {
            file_level: LogLevel::Critical,
            console_level: LogLevel::Warn,
            retention_days: 7,
        }));
        logger.emit(Route::Normal, LogLevel::Info, "round", "discarded");
        for _ in 0..2 {
            logger.emit(Route::Audit, LogLevel::Info, "audit", "actor=server_console command=fr_status");
        }
        logger.emit(Route::Normal, LogLevel::Warn, "equipment", "reason=unavailable");
        assert_eq!(logger.console.take(logger.round), ["[WARN] [equipment] round=37 reason=unavailable"]);
        assert!(logger.worker.take().unwrap().stop().is_empty());
        assert!(!old.exists());

        let output = dir.output();
        assert_eq!(output.matches("command=fr_status").count(), 2);
        assert!(output.contains("[DEBUG] [round] round=37 candidate evaluated"));
        assert_eq!(output.matches("mode_id=baseline").count(), 1);
        assert!(!output.contains("discarded"));
        assert!(!output.contains("reason=unavailable"));
    }

    #[test]
    fn repeated_diagnostics_count_per_subject_and_reason_and_reset_at_round_end() {
        use funrounds_core::PlayerTracker;

        let dir = TempLogs::new();
        let mut logger = Logger::new();
        logger.set_config(Some(LoggingConfig::default()));
        logger.round = Some(37);
        logger.worker = Some(Worker::start(dir.0.clone(), 30).unwrap());

        let mut players = PlayerTracker::default();
        assert!(players.connect(4));
        let original = players.spawn(4, 1, 41).unwrap();
        assert!(players.disconnect(4));
        assert!(players.connect(4));
        let reconnected = players.spawn(4, 2, 42).unwrap();
        let warnings = [
            (original, "failed to give equipment", "slot=4 reason=give_failed attempt=1", true),
            (original, "failed to give equipment", "slot=4 reason=give_failed attempt=2", false),
            (reconnected, "failed to give equipment", "slot=4 reason=give_failed attempt=3", true),
            (reconnected, "failed to equip", "slot=4 reason=equip_failed", true),
        ];
        for (player, reason, message, first) in warnings {
            logger.warn("equipment", Some(player.into()), reason, message);
            assert_eq!(logger.console.take(logger.round).len(), usize::from(first));
        }
        logger.finish_warnings();
        assert_eq!(
            logger.console.take(logger.round),
            ["[WARN] [equipment] round=37 event=repeated_warning slot=4 connection=1 total=2 reason=\"failed to give equipment\""]
        );
        logger.round = Some(38);
        logger.warn(
            "equipment",
            Some(reconnected.into()),
            "failed to give equipment",
            "slot=4 reason=give_failed",
        );
        assert_eq!(
            logger.console.take(logger.round),
            ["[WARN] [equipment] round=38 slot=4 reason=give_failed"]
        );
        logger.finish_warnings();
        assert!(logger.console.take(logger.round).is_empty());
        assert!(logger.worker.take().unwrap().stop().is_empty());

        let output = dir.output();
        assert!(output.contains("round=37 event=repeated_warning slot=4 connection=1 total=2"));
        assert!(output.contains("round=38 slot=4 reason=give_failed"));
        assert!(!output.contains("attempt=2"));
    }

    #[test]
    fn engine_command_callbacks_only_queue_console_while_file_records_arrive_before_poll() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        struct Restore(Option<crate::s2sdk::_PrintToServer>);
        impl Drop for Restore {
            fn drop(&mut self) {
                unsafe { crate::s2sdk::__s2sdk_PrintToServer = self.0 };
            }
        }
        let _restore = unsafe {
            let restore = Restore(crate::s2sdk::__s2sdk_PrintToServer);
            crate::s2sdk::__s2sdk_PrintToServer = Some(capture_console);
            restore
        };
        let dir = TempLogs::new();
        start(
            dir.0.clone(),
            LoggingConfig {
                file_level: LogLevel::Info,
                console_level: LogLevel::Info,
                retention_days: 30,
            },
        );
        set_round(Some(4));
        // An engine-issued command may synchronously fire the ordinary round
        // callback; there is no special wrapper around this logger entry.
        round_start("mode_id=baseline");
        warning("equipment", 8, "unavailable", "equipment failed");
        event(LogLevel::Error, "configuration", "reload failed");
        audit("actor=server_console command=fr_status");
        let deadline = Instant::now() + Duration::from_secs(4);
        while !dir.output().contains("command=fr_status\n") {
            assert!(Instant::now() < deadline, "file records must not wait for a game frame");
            thread::sleep(Duration::from_millis(20));
        }
        assert!(CONSOLE.with(|capture| capture.borrow().is_empty()));
        poll();
        CONSOLE.with(|capture| {
            let lines = capture.borrow();
            assert_eq!(lines.len(), 4);
            assert!(lines[0].contains("[round] round=4"));
            assert!(lines[1].contains("[equipment] round=4"));
            assert!(lines[2].contains("[configuration] round=4"));
            assert!(lines[3].contains("[audit] round=4"));
        });
        audit("actor=server_console command=fr_list");
        shutdown();
        assert!(CONSOLE.with(|capture| capture.borrow().last().unwrap().contains("command=fr_list")));
        let output = dir.output();
        for content in [
            "command=fr_status",
            "equipment failed",
            "reload failed",
            "mode_id=baseline",
            "command=fr_list",
        ] {
            assert_eq!(output.matches(content).count(), 1, "{content}");
        }
    }

    #[test]
    fn mode_and_error_console_records_survive_a_saturated_debug_backlog() {
        let mut logger = Logger::new();
        logger.set_config(Some(LoggingConfig {
            file_level: LogLevel::Info,
            console_level: LogLevel::Debug,
            retention_days: 30,
        }));
        for index in 0..MAX_PENDING - 1 {
            logger.emit(Route::Normal, LogLevel::Debug, "events", &format!("sample={index}"));
        }
        logger.emit(Route::Normal, LogLevel::Warn, "equipment", "player operation failed");
        logger.emit(Route::RoundStart, LogLevel::Info, "round", "mode_id=classic");
        logger.emit(Route::Normal, LogLevel::Error, "capability", "registration failed");
        logger.emit(Route::Normal, LogLevel::Debug, "events", "extra debug");
        let output = logger.console.take(logger.round);
        assert_eq!(output.len(), MAX_PENDING + 1);
        assert!(output[MAX_PENDING - 4].ends_with(&format!("sample={}", MAX_PENDING - 4)));
        assert_eq!(output[MAX_PENDING - 3], "[WARN] [equipment] player operation failed");
        assert_eq!(output[MAX_PENDING - 2], "[INFO] [round] mode_id=classic");
        assert_eq!(output[MAX_PENDING - 1], "[ERROR] [capability] registration failed");
        assert!(output[MAX_PENDING].contains("event=console_queue_gap dropped=3"));
        assert!(logger.console.take(logger.round).is_empty());
    }

    #[test]
    fn file_queue_preserves_audit_priority_and_survivor_order_through_unload() {
        let dir = TempLogs::new();
        let worker = Worker::start(dir.0.clone(), 30).unwrap();
        let start = SystemTime::now() - Duration::from_secs(10);
        {
            // Keep the writer off the queue until this one burst is submitted.
            let mut queue = worker.mailbox.queue.lock().unwrap();
            for index in 0..MAX_PENDING {
                queue.enqueue(Entry {
                    at: start + Duration::from_millis(index as u64),
                    audit: false,
                    body: format!("debug sample={index:04}"),
                });
            }
            queue.enqueue(Entry {
                at: start + Duration::from_secs(3),
                audit: false,
                body: "overflow debug".into(),
            });
            queue.enqueue(Entry {
                at: start + Duration::from_secs(4),
                audit: true,
                body: "audit first".into(),
            });
            queue.enqueue(Entry {
                at: start + Duration::from_secs(5),
                audit: true,
                body: "audit second".into(),
            });
        }
        worker.mailbox.ready.notify_one();
        let alert = worker.notices.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(alert.contains("event=file_queue_full"));
        assert!(alert.contains("dropped=3 audit_dropped=0 ordinary_dropped=3 queue_dropped=3"));
        worker.enqueue(Entry {
            at: SystemTime::now(),
            audit: true,
            body: "audit after the overload".into(),
        });
        assert!(worker.stop().is_empty());
        let output = dir.output();
        let records: Vec<_> = output.lines().collect();
        for (index, row) in records.iter().take(MAX_PENDING - 2).enumerate() {
            assert!(row.ends_with(&format!("debug sample={index:04}")), "{row}");
        }
        assert_eq!(output.matches("debug sample=").count(), MAX_PENDING - 2);
        assert!(records[MAX_PENDING - 2].ends_with("audit first"));
        assert!(records[MAX_PENDING - 1].ends_with("audit second"));
        assert_eq!(output.matches("event=file_queue_gap").count(), 1);
        let first = timestamp((start + Duration::from_millis((MAX_PENDING - 2) as u64)).into());
        let last = timestamp((start + Duration::from_secs(3)).into());
        assert!(records[MAX_PENDING].contains(&format!(
            "event=file_queue_gap from={first} through={last} dropped=3 audit_dropped=0 ordinary_dropped=3 queue_dropped=3"
        )));
        assert!(output.ends_with("audit after the overload\n"));
    }

    #[test]
    fn rotates_across_local_midnight_appends_and_only_expires_owned_daily_files() {
        let dir = TempLogs::new();
        let midnight = Local.with_ymd_and_hms(2026, 10, 25, 0, 0, 0).single().unwrap();
        let previous = midnight - chrono::Duration::milliseconds(1);
        let previous_path = dir.at(previous.date_naive());
        let current_path = dir.at(midnight.date_naive());
        let old = dir.at(midnight.date_naive().checked_sub_days(Days::new(2)).unwrap());
        let other = dir.0.join("someone-2026-10-23.log");
        let near_match = dir.0.join("funrounds-2026-10-23.log.backup");
        let invalid_date = dir.0.join("funrounds-2026-02-30.log");
        let similar_directory = dir.0.join("funrounds-2026-08-21.log");
        fs::create_dir(&similar_directory).unwrap();
        for path in [&old, &other, &near_match, &invalid_date] {
            fs::write(path, b"prior data\n").unwrap();
        }
        // Same-day restart after a partial write must not concatenate the two lines.
        fs::write(&current_path, b"prior log data without a trailing newline").unwrap();
        let (notices, read_notices) = mpsc::channel();
        let mut writer = DailyFiles {
            directory: dir.0.clone(),
            file: None,
            pruned: None,
            outage: None,
            retry: Instant::now(),
        };
        for (time, message) in [(previous, "before midnight"), (midnight, "mode_name=中文\r\n\x1B[0m\u{2028}")] {
            writer.write(
                Entry {
                    at: time.into(),
                    audit: false,
                    body: line(LogLevel::Info, "round", None, message),
                },
                &notices,
            );
        }
        writer.maintain(midnight.date_naive(), 2, &notices);
        assert!(!old.exists());
        assert!(other.exists() && near_match.exists() && invalid_date.exists() && similar_directory.is_dir());
        let before = fs::read_to_string(previous_path).unwrap();
        let current = fs::read_to_string(current_path).unwrap();
        assert!(before.ends_with("[INFO] [round] before midnight\n"));
        assert_eq!(current.lines().count(), 2);
        assert!(current.starts_with("prior log data without a trailing newline\n2026-10-25T00:00:00.000"));
        assert!(current.ends_with("[INFO] [round] mode_name=中文\\r\\n\\u{1b}[0m\\u{2028}\n"));
        let row = current.lines().nth(1).unwrap();
        let stamp = DateTime::parse_from_rfc3339(row.split_once(' ').unwrap().0).unwrap();
        assert_eq!(stamp.offset(), midnight.fixed_offset().offset());
        assert!(read_notices.try_recv().is_err());
    }

    #[test]
    fn recovers_from_io_and_queue_failure_with_actual_loss_counts_without_an_extra_event() {
        let dir = TempLogs::new();
        let start = SystemTime::now();
        let target = dir.at(DateTime::<Local>::from(start).date_naive());
        fs::create_dir(&target).unwrap();
        let worker = Worker::start(dir.0.clone(), 30).unwrap();
        {
            let mut queue = worker.mailbox.queue.lock().unwrap();
            for index in 0..MAX_PENDING {
                queue.enqueue(Entry {
                    at: start,
                    audit: true,
                    body: format!("audit record {index}"),
                });
            }
            for (index, audit) in [false, true, false].into_iter().enumerate() {
                queue.enqueue(Entry {
                    at: start + Duration::from_millis(index as u64 + 1),
                    audit,
                    body: "not queued".into(),
                });
            }
        }
        worker.mailbox.ready.notify_one();
        let alert = worker.notices.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(alert.contains("[ERROR] [logging] event=file_write_failed"));
        let overflow = worker.notices.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(overflow.contains("event=file_queue_full"));
        assert!(overflow.contains("dropped=3 audit_dropped=1 ordinary_dropped=2 queue_dropped=3"));

        fs::remove_dir(&target).unwrap();
        let deadline = Instant::now() + RETRY_EVERY * 4;
        let recovered = loop {
            let text = dir.output();
            if text.contains("event=file_write_recovered") {
                break text;
            }
            assert!(Instant::now() < deadline, "the writer did not recover");
            thread::sleep(Duration::from_millis(20));
        };
        let first = timestamp(start.into());
        let last = timestamp((start + Duration::from_millis(3)).into());
        assert!(recovered.contains(&format!(
            "event=file_write_recovered from={first} through={last} dropped={} audit_dropped={} ordinary_dropped=2 queue_dropped=3",
            MAX_PENDING + 3,
            MAX_PENDING + 1,
        )));
        assert!(
            !recovered.contains("event=file_queue_gap"),
            "the failed gap report was folded into the outage"
        );
        assert!(!recovered.contains("audit record"));
        worker.enqueue(Entry {
            at: SystemTime::now(),
            audit: true,
            body: "[INFO] [audit] actor=server_console command=fr_list".into(),
        });
        assert!(worker.stop().is_empty(), "repeated write errors must not spam the console");
        let output = dir.output();
        assert!(output.contains("[INFO] [audit] actor=server_console command=fr_list"));
    }
}
