//! `bigsound notify-faults`, which `bigsound-faults.path` starts once a
//! plugin leaves a fault file (see [`bigsound_core::faults`]): the desktop
//! notification that a module failed and the sound plays without part of
//! the processing, and the plugin marked failed in the `bigsound-devices`
//! mirror (see [`bigsound_core::faults::mark`]), so `processing.lua`
//! loads no graph holding it until the person runs `bigsound reset-faults`.
//! One notification per module that newly fails, again while its fault
//! stands only when a reset could not remove its mark, sent through `org.freedesktop.Notifications` on the
//! session bus, and skipped while the window is open, which shows the
//! failure itself: the window is a `GApplication` and owns its application
//! id on the bus while it runs. Its default action opens the window; its
//! Try again action removes every mark, as `bigsound reset-faults` does,
//! and withdraws it.
//!
//! It also takes the echo canceler's notices that PipeWire's echo-cancel
//! module hands its plugin the reference late, which only loading it again
//! realigns (see [`bigsound_core::faults::take_canceler_notices`]), and
//! writes a new [`CANCELER_RESTART`] into the mirror for `processing.lua`
//! to load it again. The path unit watches that folder too.
//!
//! The process lives while a fault of a running process stands, or its
//! notification does, since the marks it made keep the graphs out after
//! the failed instances are gone: it removes the files of processes that
//! are gone, withdraws the notification once the marks are removed
//! elsewhere, and exits soon after neither stands. The path unit starts it again
//! when the folder holds a file once more, a check systemd makes again
//! when this exits, so a fault that comes as it exits is not lost.
//!
//! The text comes from the window's catalog (`bigsound.mo`, domain
//! `bigsound`), by msgids the window already uses, so the command ships no
//! strings of its own to translate.

use anyhow::{Context, Result};
use bigsound_audio::Identity;
use bigsound_core::Error;
use bigsound_core::faults;
use bigsound_core::metadata::{CANCELER_RESTART, Entries};
use bigsound_core::redact;
use bigsound_core::sound::Sound;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, SystemTime};
use zbus::names::UniqueName;
use zbus::zvariant::Variant;

/// The window's application id: its desktop entry, its icon and the name it
/// owns on the session bus while it runs.
const APP_ID: &str = "com.bigcommunity.BigSound";
const SERVER: &str = "org.freedesktop.Notifications";
const SERVER_PATH: &str = "/org/freedesktop/Notifications";
/// The window's gettext domain, whose catalog holds the two texts below.
const TEXT_DOMAIN: &str = "bigsound";
/// The notification's summary: the window's page that shows the failure.
const SUMMARY: &str = "Listen";
/// The label of its action that removes the marks: the window's button
/// that does the same.
const TRY_AGAIN: &str = "Try again";
/// The key of that action.
const RESET_ACTION: &str = "reset-faults";
/// Its body: the window's own sentence for a failure it cannot pin on one
/// module and one device. A fault file names neither the device nor, once
/// several modules fail, one module the sentence could start with.
const BODY: &str = "An enhancement stopped working on a device: its sound plays without it.";
/// How long the bus or the notification server may take to answer: one that
/// never does must not keep the plugins failing after from being marked.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(5);
/// How long this runs on once nothing stands: a start for each of a few
/// failures in a row would reach systemd's limit, which ends the watch.
const LINGER: Duration = Duration::from_secs(3);
/// When a mark PipeWire did not take or remove, or a notification the desktop
/// did not show or close, is tried again: either may be busy or still
/// starting, and no file changes after.
const AGAIN: Duration = Duration::from_secs(5);
/// How many times in a row it is tried again: a session without BigSound's
/// configuration or a notification server takes none until something changes.
const TRIES: u32 = 12;
/// How long `systemd-run` may take to ask the user manager for the window.
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(2);

/// Read the catalog of the locale the session runs in from where the
/// window reads it ([`bigsound_core::catalog::catalog_dir`]). Only
/// messages take the locale.
///
/// # Safety
/// No other thread may run yet: `setlocale` changes the process's locale
/// without synchronization and reads the environment.
unsafe fn init_i18n() {
    // SAFETY: the caller runs this before any other thread starts.
    unsafe { gettextrs::setlocale(gettextrs::LocaleCategory::LcMessages, "") };
    let bound = gettextrs::bindtextdomain(
        TEXT_DOMAIN,
        bigsound_core::catalog::catalog_dir(TEXT_DOMAIN),
    )
    .and_then(|_| gettextrs::bind_textdomain_codeset(TEXT_DOMAIN, "UTF-8"));
    if let Err(e) = bound {
        redact::warn(&format!("notifications stay in English: {e}"));
    }
}

/// What wakes the loop of [`run`].
enum Event {
    /// A fault file or a canceler's notice came or went.
    Folder,
    /// The marks were asked to go at this time, here or elsewhere (see
    /// [`faults::reset`]).
    Reset(SystemTime),
    /// The person chose Try again on the notification on screen.
    TryAgain,
    /// The notification on screen was closed.
    Closed,
}

/// The modules told about, kept while their fault stands.
#[derive(Default)]
struct Told(Vec<String>);

impl Told {
    /// The modules of `failed` not told about yet, from now on told; a
    /// module whose fault ended is forgotten, so failing again tells again.
    fn newly(&mut self, failed: &[String]) -> Vec<String> {
        self.0.retain(|module| failed.contains(module));
        let newly: Vec<String> = failed
            .iter()
            .filter(|module| !self.0.contains(module))
            .cloned()
            .collect();
        self.0.extend(newly.iter().cloned());
        newly
    }

    /// `modules` were not told after all.
    fn forget(&mut self, modules: &[String]) {
        self.0.retain(|module| !modules.contains(module));
    }
}

/// Mark each failed plugin and tell the desktop about each module that
/// fails while a fault stands, and load the echo canceler again on each
/// notice of its plugin; return once no fault and no notification stands.
/// Its PipeWire connections are made as `identity`.
///
/// # Errors
///
/// Without `XDG_RUNTIME_DIR`, a watched folder or a session bus.
pub fn run(identity: Identity) -> Result<()> {
    let dir = faults::dir().context("no XDG_RUNTIME_DIR, so no fault files to watch")?;
    let canceler = faults::canceler_dir().context("no XDG_RUNTIME_DIR")?;
    // SAFETY: no thread is spawned before this line.
    unsafe { init_i18n() };
    let (events_to, events) = mpsc::channel();
    // Watched before the first reading, so no change goes unseen.
    watch(&[&dir, &canceler], events_to.clone())?;
    let conn = zbus::block_on(
        zbus::connection::Builder::session()
            .method_timeout(ANSWER_TIMEOUT)
            .build(),
    )
    .context("connecting to the session bus")?;
    // The id of the notification on screen, 0 for none.
    let shown = Arc::new(AtomicU32::new(0));
    {
        let conn = conn.clone();
        let shown = Arc::clone(&shown);
        std::thread::Builder::new()
            .name("bigsound-clicks".into())
            .spawn(move || {
                if let Err(e) = zbus::block_on(follow_notification(&conn, &shown, &events_to)) {
                    redact::warn(&format!("a click on a notification opens nothing: {e}"));
                }
            })
            .context("spawning the click thread")?;
    }
    let mut told = Told::default();
    // The faults standing when the marks were reset: their instances go as
    // the graphs reload, and marking them again would keep the plugins out.
    let mut reset: Vec<faults::Fault> = Vec::new();
    // Whether marks a reset should have removed may still stand, while there
    // are tries left to remove them.
    let mut marks_left = false;
    let mut tried = 0;
    loop {
        let deferred = restart_canceler(identity, &canceler);
        let standing = faults::standing(&dir);
        // A reset made elsewhere may have read the mirror before a mark made
        // here reached it, so its marks are removed here too.
        if marks_left {
            if forget_marks(identity) {
                marks_left = false;
                tried = 0;
                // What fails again is told again.
                told = Told::default();
            } else {
                marks_left = tried < TRIES;
                if !marks_left {
                    // No reset after all: what still stands is marked and
                    // told again, with tries of its own.
                    reset.clear();
                    tried = 0;
                }
            }
        }
        let labels = not_reset(&standing, &mut reset);
        let marked = mark(identity, &labels);
        let withdrawn = !labels.is_empty()
            || shown.load(Ordering::Acquire) == 0
            || withdraw_unmarked(identity, &conn, &shown);
        let failed = faults::modules(&labels);
        let newly = told.newly(&failed);
        // systemd starts this again while any file stands, a reset one too.
        // A restart waiting for its time keeps this running: its notice
        // stands, and the path unit would start this again at once.
        let idle = standing.is_empty()
            && shown.load(Ordering::Acquire) == 0
            && deferred.is_none()
            && !marks_left;
        let mut done = marked && withdrawn && !marks_left;
        if !newly.is_empty() && !tell(&conn, &shown, &newly) {
            told.forget(&newly);
            done = false;
        }
        tried = if done { 0 } else { tried + 1 };
        let wait = [
            deferred,
            idle.then_some(LINGER),
            (1..=TRIES).contains(&tried).then_some(AGAIN),
        ];
        let event = match wait.into_iter().flatten().min() {
            Some(left) => match events.recv_timeout(left) {
                Ok(event) => event,
                Err(mpsc::RecvTimeoutError::Timeout) if idle => return Ok(()),
                // The time of the restart, the mark or the notification
                // came: the loop's start sees to it.
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    anyhow::bail!("the watch on {} ended", dir.display())
                }
            },
            None => events
                .recv()
                .with_context(|| format!("the watch on {} ended", dir.display()))?,
        };
        tried = 0;
        let at = match event {
            Event::Folder | Event::Closed => None,
            Event::Reset(at) => Some(at),
            Event::TryAgain => Some(SystemTime::now()),
        };
        if let Some(at) = at {
            marks_left = true;
            // An instance that failed since wrote its file later, and counts.
            reset = faults::standing(&dir)
                .into_iter()
                .filter(|fault| fault.written.is_some_and(|written| written <= at))
                .collect();
        }
    }
}

/// The labels of the `standing` faults that are not `reset`, which keeps
/// only the reset faults still standing as they were: an instance that
/// fails again writes its file anew, and counts again.
fn not_reset(standing: &[faults::Fault], reset: &mut Vec<faults::Fault>) -> Vec<String> {
    reset.retain(|fault| standing.contains(fault));
    standing
        .iter()
        .filter(|fault| !reset.contains(fault))
        .map(|fault| fault.label.clone())
        .collect()
}

/// Close the notification on screen unless the mirror marks a plugin;
/// whether that is settled. A mirror that cannot be read leaves it for
/// another try: a mark may stand.
fn withdraw_unmarked(identity: Identity, conn: &zbus::Connection, shown: &AtomicU32) -> bool {
    match Sound::connect(identity).and_then(|mut sound| sound.device_entries()) {
        Ok(written) => faults::marked(&written) || withdraw(conn, shown),
        Err(e) => {
            redact::warn(&format!("reading the fault marks: {e}"));
            false
        }
    }
}

/// Remove every mark; whether they went. A reset that fails is told on
/// stderr.
fn forget_marks(identity: Identity) -> bool {
    let removed = Sound::connect(identity).and_then(|mut sound| faults::remove_marks(&mut sound));
    if let Err(e) = removed {
        redact::warn(&format!("removing the fault marks: {e}"));
        return false;
    }
    true
}

/// Close the notification on screen, if any; whether none is left.
fn withdraw(conn: &zbus::Connection, shown: &AtomicU32) -> bool {
    // Forgotten only once the server holds it no more: one still on screen
    // keeps its id, so its signals are still heard and the process waits for
    // it.
    let id = shown.load(Ordering::Acquire);
    if id == 0 {
        return true;
    }
    if let Err(e) = zbus::block_on(close(conn, id)) {
        redact::warn(&format!("withdrawing the failure notification: {e}"));
        if !gone(&e) {
            return false;
        }
    }
    let _ = shown.compare_exchange(id, 0, Ordering::AcqRel, Ordering::Acquire);
    true
}

/// Whether a call to the notification server that failed with `e` leaves no
/// notification behind: the server's own error for an id it does not hold, or
/// the bus's for a server gone. A call the bus refused or left unanswered may
/// leave it on screen; a server that leaves its name ends it in
/// `follow_notification`.
fn gone(e: &zbus::Error) -> bool {
    match e {
        zbus::Error::MethodError(..) => true,
        zbus::Error::FDO(e) => matches!(
            **e,
            zbus::fdo::Error::Failed(_)
                | zbus::fdo::Error::ServiceUnknown(_)
                | zbus::fdo::Error::NameHasNoOwner(_)
        ),
        _ => false,
    }
}

/// Have `processing.lua` load the echo canceler again when its plugin left
/// a notice in `dir` that PipeWire hands it the reference late: a new value
/// of [`CANCELER_RESTART`] in the mirror, this boot's id and its milliseconds, at most
/// once per [`RESTART_EVERY_MS`]. A notice that comes sooner, or whose
/// restart could not be written, stays, and the time until it is tried again
/// is returned.
fn restart_canceler(identity: Identity, dir: &Path) -> Option<Duration> {
    if !faults::canceler_notice_stands(dir) {
        return None;
    }
    let (boot, now) = match boot_now() {
        Ok(now) => now,
        Err(e) => {
            redact::warn(&format!("reading the boot clock: {e}"));
            return Some(Duration::from_millis(RETRY_MS as u64));
        }
    };
    let mut wait = None;
    let done = Sound::connect(identity).and_then(|mut sound| {
        sound.change_device_entries(|written| match restart_due(written, (&boot, now)) {
            Ok(()) => vec![(CANCELER_RESTART.to_owned(), Some(format!("{boot}:{now}")))],
            Err(left) => {
                wait = Some(left);
                Vec::new()
            }
        })
    });
    match done {
        // Without BigSound's configuration no canceler of BigSound's runs
        // to restart, now or on a retry.
        Err(e @ Error::NotLoaded) => {
            redact::warn(&format!("restarting the echo canceler failed: {e}"));
            faults::take_canceler_notices(dir);
        }
        // PipeWire may be restarting: the notice stays and is tried again.
        Err(e) => {
            redact::warn(&format!("restarting the echo canceler failed: {e}"));
            wait = Some(RETRY_MS);
        }
        Ok(_) if wait.is_none() => faults::take_canceler_notices(dir),
        Ok(_) => {}
    }
    wait.map(|left| Duration::from_millis(u64::try_from(left).unwrap_or(u64::MAX)))
}

/// This boot's id and the milliseconds since it, suspend included: a clock
/// no one sets, so a step of the wall clock neither holds nor hastens a
/// restart, and the id tells a restart of an earlier boot, which the mirror
/// keeps across it, from one of this boot.
fn boot_now() -> std::io::Result<(String, u128)> {
    let boot = big_os_kit::file_io::read_bounded(Path::new("/proc/sys/kernel/random/boot_id"), 64)
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    let boot = String::from_utf8_lossy(&boot);
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a live timespec the call writes and nothing else holds.
    if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut now) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let seconds = u128::try_from(now.tv_sec).unwrap_or(0);
    let nanos = u128::try_from(now.tv_nsec).unwrap_or(0);
    Ok((boot.trim().to_owned(), seconds * 1000 + nanos / 1_000_000))
}

/// How long a notice waits after a restart that could not reach PipeWire.
const RETRY_MS: u128 = 5000;

/// The least time between two restarts of the echo canceler: a microphone
/// played back, or a voice the far end returns, can look like a late
/// reference, and each restart drops a moment of the microphone.
const RESTART_EVERY_MS: u128 = 10 * 60 * 1000;

/// Whether the echo canceler may restart at `now`, in milliseconds, after
/// the last restart `written`, the mirror's entries, holds; else the
/// milliseconds left.
fn restart_due(written: &Entries, (boot, now): (&str, u128)) -> Result<(), u128> {
    let last = written
        .get(CANCELER_RESTART)
        .and_then(|value| value.split_once(':'))
        .filter(|(written_in, _)| *written_in == boot)
        .and_then(|(_, millis)| millis.parse::<u128>().ok());
    match last {
        Some(last) if now.saturating_sub(last) < RESTART_EVERY_MS => {
            Err(RESTART_EVERY_MS - now.saturating_sub(last))
        }
        _ => Ok(()),
    }
}

/// Mark each of `labels` the mirror does not mark: a reset made from the
/// window removes marks this process made, and a plugin failing again after
/// it is marked again. Whether every mark stands; one that fails is told on
/// stderr, for [`run`] to try again.
fn mark(identity: Identity, labels: &[String]) -> bool {
    if labels.is_empty() {
        return true;
    }
    let done = Sound::connect(identity).and_then(|mut sound| faults::mark(&mut sound, labels));
    if let Err(e) = &done {
        redact::warn(&format!("marking {} failed: {e}", labels.join(", ")));
    }
    done.is_ok()
}

/// Show the notification for `newly`, the modules that just failed, in
/// place of the one on screen, unless the window is open; whether the person
/// was told.
fn tell(conn: &zbus::Connection, shown: &AtomicU32, newly: &[String]) -> bool {
    match zbus::block_on(window_open(conn)) {
        Ok(true) => return true,
        Ok(false) => {}
        Err(e) => redact::warn(&format!("whether the window is open is unknown: {e}")),
    }
    match zbus::block_on(notify(conn, shown.load(Ordering::Acquire))) {
        Ok(id) => {
            shown.store(id, Ordering::Release);
            true
        }
        Err(e) => {
            redact::warn(&format!("notifying that {} failed: {e}", newly.join(", ")));
            // One left unanswered may still show.
            !gone(&e)
        }
    }
}

/// Send `events` an [`Event::Folder`] whenever a file in one of `dirs` comes
/// or goes, and an [`Event::Reset`] for the file of a reset. Each folder is
/// made first: a path unit reloaded in the session has not made a folder it
/// watches since. The thread that sends them runs until the process ends.
fn watch(dirs: &[&Path], events: mpsc::Sender<Event>) -> Result<()> {
    use std::io::Read;
    use std::os::fd::FromRawFd;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::DirBuilderExt;
    // SAFETY: inotify_init1 returns a new descriptor or -1; on success the
    // File owns it and closes it on drop.
    let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error()).context("inotify_init1");
    }
    // SAFETY: `fd` is a descriptor this process just opened and owns nowhere else.
    let mut inotify = unsafe { std::fs::File::from_raw_fd(fd) };
    let mask = libc::IN_CLOSE_WRITE | libc::IN_DELETE | libc::IN_MOVED_TO | libc::IN_MOVED_FROM;
    for dir in dirs {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .with_context(|| format!("making {}", dir.display()))?;
        let path = std::ffi::CString::new(dir.as_os_str().as_bytes())?;
        // SAFETY: `fd` is open and `path` a NUL-terminated string.
        if unsafe { libc::inotify_add_watch(fd, path.as_ptr(), mask) } < 0 {
            return Err(std::io::Error::last_os_error())
                .with_context(|| format!("watching {}", dir.display()));
        }
    }
    std::thread::Builder::new()
        .name("bigsound-faults".into())
        .spawn(move || {
            let mut buffer = [0_u8; 4096];
            loop {
                let read = match inotify.read(&mut buffer) {
                    Ok(read) => read,
                    Err(e) => {
                        redact::warn(&format!("reading inotify events: {e}"));
                        return;
                    }
                };
                // The latest reset holds for every file written before it; it
                // goes first, so no other change marks them again. The removal
                // of its file asks for nothing.
                let reset = names(&buffer[..read])
                    .into_iter()
                    .filter(|(mask, _)| mask & libc::IN_CLOSE_WRITE != 0)
                    .filter_map(|(_, name)| faults::reset_time(name))
                    .max();
                let event = reset.map_or(Event::Folder, Event::Reset);
                if events.send(event).is_err() {
                    return;
                }
            }
        })
        .context("spawning the watch thread")?;
    Ok(())
}

/// The mask and the file name of each of `events`, whole `struct
/// inotify_event` records as `inotify(7)` lays them out: a header of four
/// 32-bit fields, the second the mask and the last the length of the name
/// after it, which NUL bytes pad.
fn names(mut events: &[u8]) -> Vec<(u32, &str)> {
    let mut names = Vec::new();
    while let Some((header, rest)) = events.split_first_chunk::<16>() {
        let [_, _, _, _, e, f, g, h, .., a, b, c, d] = *header;
        let mask = u32::from_ne_bytes([e, f, g, h]);
        let length = u32::from_ne_bytes([a, b, c, d]) as usize;
        let Some((name, after)) = rest.split_at_checked(length) else {
            break;
        };
        names.extend(
            std::ffi::CStr::from_bytes_until_nul(name)
                .ok()
                .and_then(|name| Some((mask, name.to_str().ok()?))),
        );
        events = after;
    }
    names
}

/// Whether the window runs: it owns its application id on the bus.
async fn window_open(conn: &zbus::Connection) -> zbus::Result<bool> {
    let bus = zbus::fdo::DBusProxy::new(conn).await?;
    Ok(bus.name_has_owner(APP_ID.try_into()?).await?)
}

fn translated(msgid: &str) -> String {
    gettextrs::dgettext(TEXT_DOMAIN, msgid)
}

/// Show the notification, in place of the one `replaces` names (0 for
/// none); its id.
async fn notify(conn: &zbus::Connection, replaces: u32) -> zbus::Result<u32> {
    let summary = translated(SUMMARY);
    let try_again = translated(TRY_AGAIN);
    let hints = HashMap::from([("desktop-entry", Variant::from(APP_ID))]);
    let reply = conn
        .call_method(
            Some(SERVER),
            SERVER_PATH,
            Some(SERVER),
            "Notify",
            &(
                "BigSound",
                replaces,
                APP_ID,
                summary.as_str(),
                translated(BODY),
                vec![
                    "default",
                    summary.as_str(),
                    RESET_ACTION,
                    try_again.as_str(),
                ],
                hints,
                -1_i32,
            ),
        )
        .await?;
    reply.body().deserialize()
}

async fn close(conn: &zbus::Connection, id: u32) -> zbus::Result<()> {
    conn.call_method(
        Some(SERVER),
        SERVER_PATH,
        Some(SERVER),
        "CloseNotification",
        &id,
    )
    .await?;
    Ok(())
}

/// The longest activation token passed on; tokens are short ASCII strings.
const TOKEN_LIMIT: usize = 256;

/// The notification server's signals on `conn`.
async fn server_signals(conn: &zbus::Connection) -> zbus::Result<zbus::MessageStream> {
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(SERVER)
        .interface(SERVER)
        .path(SERVER_PATH)
        .build()?;
    zbus::MessageStream::for_match_rule(rule, conn, None).await
}

/// What a signal of the notification server says of the notification on
/// screen.
#[derive(Debug, PartialEq)]
enum Heard {
    /// The token the window takes the focus with, sent just before the
    /// click (notification spec 1.2); `None` for another notification's or
    /// one that is no token.
    Token(Option<String>),
    /// The person clicked it.
    Clicked,
    /// The person chose Try again.
    TryAgain,
    /// It was dismissed or expired.
    Closed,
}

/// What `signal` says of notification `shown` (0 for none), when `server`,
/// the unique name of the notification server, sent it; `None` for a
/// signal of another sender or notification, or one that says nothing.
fn heard(signal: &zbus::Message, server: Option<&UniqueName<'_>>, shown: u32) -> Option<Heard> {
    let header = signal.header();
    if server.is_none() || header.sender() != server {
        return None;
    }
    let body = signal.body();
    match header.member()?.as_str() {
        "ActivationToken" => {
            let (id, given) = body.deserialize::<(u32, String)>().ok()?;
            let valid =
                given.len() <= TOKEN_LIMIT && given.bytes().all(|byte| byte.is_ascii_graphic());
            Some(Heard::Token(
                (id != 0 && id == shown && valid).then_some(given),
            ))
        }
        "ActionInvoked" => {
            let (id, action) = body.deserialize::<(u32, String)>().ok()?;
            if id == 0 || id != shown {
                return None;
            }
            match action.as_str() {
                "default" => Some(Heard::Clicked),
                RESET_ACTION => Some(Heard::TryAgain),
                _ => None,
            }
        }
        "NotificationClosed" => {
            let (id, _reason) = body.deserialize::<(u32, u32)>().ok()?;
            (id != 0 && id == shown).then_some(Heard::Closed)
        }
        _ => None,
    }
}

/// Open the window when the person clicks the notification `shown` names,
/// and send `events` its Try again and its closing.
async fn follow_notification(
    conn: &zbus::Connection,
    shown: &AtomicU32,
    events: &mpsc::Sender<Event>,
) -> zbus::Result<()> {
    use futures_core::Stream;
    use std::pin::Pin;
    use std::task::Poll;
    let bus = zbus::fdo::DBusProxy::new(conn).await?;
    let mut signals = server_signals(conn).await?;
    let mut owners = bus
        .receive_name_owner_changed_with_args(&[(0, SERVER)])
        .await?;
    enum Next {
        Owner,
        Signal(zbus::Result<zbus::Message>),
    }
    let mut token: Option<String> = None;
    loop {
        let next = std::future::poll_fn(|cx| {
            if let Poll::Ready(change) = Pin::new(&mut owners).poll_next(cx) {
                return Poll::Ready(change.map(|_| Next::Owner));
            }
            Pin::new(&mut signals)
                .poll_next(cx)
                .map(|signal| signal.map(Next::Signal))
        })
        .await;
        let signal = match next {
            None => break,
            Some(Next::Signal(signal)) => signal?,
            // A server that leaves the name takes its notifications with
            // it, and sends no signal for them.
            Some(Next::Owner) => {
                if shown.swap(0, Ordering::AcqRel) != 0 {
                    let _ = events.send(Event::Closed);
                }
                continue;
            }
        };
        // A signal sent to this process alone passes the bus's match on
        // the sender: only the server that owns the name now counts.
        let server = bus.get_name_owner(SERVER.try_into()?).await.ok();
        let shown_id = shown.load(Ordering::Acquire);
        match heard(&signal, server.as_deref(), shown_id) {
            Some(Heard::Token(given)) => token = given,
            // This thread only reads clicks: the run blocks it for its
            // bounded time.
            Some(Heard::Clicked) => open_window(token.take()),
            Some(Heard::TryAgain) => {
                // It fails only once `run` returned, as the process ends.
                let _ = events.send(Event::TryAgain);
            }
            // Nothing on screen to replace or withdraw any more, unless
            // another notification took its place meanwhile.
            Some(Heard::Closed)
                if shown
                    .compare_exchange(shown_id, 0, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok() =>
            {
                let _ = events.send(Event::Closed);
            }
            Some(Heard::Closed) | None => {}
        }
    }
    Ok(())
}

/// Start the window beside this executable, through the user manager: a
/// child of this process would live in the unit's control group, which
/// goes when the faults end. The token lets the window take the focus.
fn open_window(token: Option<String>) {
    let window = match bigsound_core::tool::beside("bigsound-app") {
        Ok(window) => window,
        Err(e) => {
            redact::warn(&format!("opening the window: {e}"));
            return;
        }
    };
    let Some(window) = window.to_str() else {
        redact::warn(&format!(
            "opening the window: {} is no UTF-8 path",
            window.display()
        ));
        return;
    };
    let token = token.map(|token| format!("--setenv=XDG_ACTIVATION_TOKEN={token}"));
    let mut args = vec!["--user", "--collect", "--quiet"];
    args.extend(token.as_deref());
    args.extend(["--", window]);
    if let Err(e) = bigsound_core::tool::output("systemd-run", &args, LAUNCH_TIMEOUT) {
        redact::warn(&format!("opening the window: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boot_clock_reads() {
        let (boot, millis) = boot_now().unwrap();
        assert_eq!(boot.len(), 36, "{boot}");
        assert!(millis > 0);
    }

    /// A notice restarts the canceler, unless it restarted within ten
    /// minutes, which says how long is left; an unreadable earlier value
    /// does not hold it back.
    #[test]
    fn canceler_restarts_ten_minutes_apart() {
        let at = |value: String| Entries::from([(CANCELER_RESTART.to_owned(), value)]);
        let now = ("b0", 3_660_000_u128);
        assert_eq!(restart_due(&Entries::new(), now), Ok(()));
        assert_eq!(restart_due(&at("garbage".into()), now), Ok(()));
        assert_eq!(
            restart_due(&at(format!("b0:{}", now.1 - 60_000)), now),
            Err(RESTART_EVERY_MS - 60_000)
        );
        assert_eq!(
            restart_due(&at(format!("b0:{}", now.1 - RESTART_EVERY_MS)), now),
            Ok(())
        );
        // A restart of an earlier boot, at a nearby uptime, is no reason to wait.
        assert_eq!(
            restart_due(&at(format!("a9:{}", now.1 - 60_000)), now),
            Ok(())
        );
        // An older build's wall-clock time, without a boot, neither.
        assert_eq!(restart_due(&at("1700000000000".into()), now), Ok(()));
    }

    /// A fault Try again reset is not marked again while its file stands as
    /// it was; written anew, by an instance failing again, it is.
    #[test]
    fn reset_fault_waits_for_new_failure() {
        let fault = |name: &str, at: u64, label: &str| faults::Fault {
            file: std::path::PathBuf::from(name),
            written: Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(at)),
            label: label.to_owned(),
        };
        let mut reset = vec![fault("7-a0", 1, "big_loud")];
        let standing = [fault("7-a0", 1, "big_loud"), fault("7-b0", 2, "big_eq")];
        assert_eq!(not_reset(&standing, &mut reset), ["big_eq"]);
        let again = [fault("7-a0", 3, "big_loud")];
        assert_eq!(not_reset(&again, &mut reset), ["big_loud"]);
        assert!(reset.is_empty(), "a reset fault that changed is forgotten");
    }

    /// Guards: recovery: a reset file tells its own time, among others that
    /// come with it, and any other file is only a change of the folder.
    #[test]
    fn reset_file_tells_its_time() {
        let dir = tempfile::tempdir().unwrap();
        let (events_to, events) = mpsc::channel();
        watch(&[dir.path()], events_to).unwrap();
        let next = || events.recv_timeout(Duration::from_secs(5)).unwrap();
        std::fs::write(dir.path().join("12-ab"), b"big_loud").unwrap();
        assert!(matches!(next(), Event::Folder));
        let nanos = [1_700_000_000_123_456_789, 1_700_000_000_123_456_790];
        let files = nanos.map(|nanos| dir.path().join(format!("reset-{nanos}")));
        for (file, nanos) in files.iter().zip(nanos) {
            std::fs::write(file, b"").unwrap();
            let at = std::time::UNIX_EPOCH + Duration::from_nanos(nanos);
            assert!(matches!(next(), Event::Reset(told) if told == at));
        }
        for file in &files {
            std::fs::remove_file(file).unwrap();
            assert!(matches!(next(), Event::Folder), "one file is one reset");
        }
    }

    #[test]
    fn told_once_per_standing_fault() {
        let modules =
            |names: &[&str]| -> Vec<String> { names.iter().map(|n| n.to_string()).collect() };
        let mut told = Told::default();
        let steps: [(&[&str], &[&str]); 6] = [
            (&["bigloud"], &["bigloud"]),
            // The same fault standing, through other changes of the folder.
            (&["bigloud"], &[]),
            (&["bigeq", "bigloud"], &["bigeq"]),
            (&["bigeq"], &[]),
            // Every graph reloaded.
            (&[], &[]),
            (&["bigloud"], &["bigloud"]),
        ];
        for (failed, newly) in steps {
            assert_eq!(told.newly(&modules(failed)), modules(newly), "{failed:?}");
        }
    }

    /// A close the server answered with an error, or the bus for a server
    /// gone, leaves nothing to wait for; one the bus refused or left
    /// unanswered may.
    #[test]
    fn failed_close_forgets_only_answered() {
        let call = zbus::Message::method_call(SERVER_PATH, "CloseNotification")
            .destination(SERVER)
            .build(&1_u32)
            .unwrap();
        let reply = |name: &str| -> zbus::Error {
            zbus::Message::error(&call.header(), name)
                .build(&())
                .unwrap()
                .into()
        };
        let cases = [
            ("org.freedesktop.Notifications.Error.Unknown", true),
            ("org.freedesktop.DBus.Error.Failed", true),
            ("org.freedesktop.DBus.Error.ServiceUnknown", true),
            ("org.freedesktop.DBus.Error.NameHasNoOwner", true),
            ("org.freedesktop.DBus.Error.NoReply", false),
            ("org.freedesktop.DBus.Error.AccessDenied", false),
            ("org.freedesktop.DBus.Error.Timeout", false),
            ("org.freedesktop.DBus.Error.TimedOut", false),
        ];
        for (name, forgotten) in cases {
            assert_eq!(gone(&reply(name)), forgotten, "{name}");
        }
        let io = zbus::Error::InputOutput(std::sync::Arc::new(std::io::Error::other("reset")));
        assert!(!gone(&io));
    }

    /// The server's signal `member` from `sender` about notification `id`:
    /// `text` its action or token.
    fn signal(sender: &str, member: &str, id: u32, text: &str) -> zbus::Message {
        let builder = zbus::Message::signal(SERVER_PATH, SERVER, member).sender(sender);
        match member {
            "NotificationClosed" => builder.build(&(id, 2_u32)),
            _ => builder.build(&(id, text)),
        }
        .unwrap()
    }

    /// Guards: security refusal: only the notification server's signals
    /// about the notification on screen act, and a token passed on is short
    /// printable ASCII.
    #[test]
    fn signals_heard_only_from_the_server() {
        const SHOWN: u32 = 5;
        let server = UniqueName::try_from(":1.7").unwrap();
        let long = "t".repeat(TOKEN_LIMIT + 1);
        let token = |text: &str| Some(Heard::Token(Some(text.to_owned())));
        let cases: [(&str, &str, u32, &str, Option<Heard>); 15] = [
            (
                ":1.7",
                "ActionInvoked",
                SHOWN,
                "default",
                Some(Heard::Clicked),
            ),
            (
                ":1.7",
                "ActionInvoked",
                SHOWN,
                RESET_ACTION,
                Some(Heard::TryAgain),
            ),
            (":1.7", "ActionInvoked", SHOWN, "other", None),
            (":1.7", "ActionInvoked", 4, "default", None),
            (":1.7", "ActionInvoked", 0, "default", None),
            (":1.9", "ActionInvoked", SHOWN, "default", None),
            (
                ":1.7",
                "ActivationToken",
                SHOWN,
                "wayland-7",
                token("wayland-7"),
            ),
            (
                ":1.7",
                "ActivationToken",
                4,
                "wayland-7",
                Some(Heard::Token(None)),
            ),
            (
                ":1.7",
                "ActivationToken",
                SHOWN,
                "a token",
                Some(Heard::Token(None)),
            ),
            (
                ":1.7",
                "ActivationToken",
                SHOWN,
                &long,
                Some(Heard::Token(None)),
            ),
            (":1.9", "ActivationToken", SHOWN, "wayland-7", None),
            (":1.7", "NotificationClosed", SHOWN, "", Some(Heard::Closed)),
            (":1.7", "NotificationClosed", 4, "", None),
            (":1.9", "NotificationClosed", SHOWN, "", None),
            (":1.7", "Other", SHOWN, "default", None),
        ];
        for (sender, member, id, text, expected) in cases {
            let signal = signal(sender, member, id, text);
            assert_eq!(
                heard(&signal, Some(&server), SHOWN),
                expected,
                "{sender} {member} {id} {text}"
            );
        }
        let click = signal(":1.7", "ActionInvoked", SHOWN, "default");
        assert_eq!(heard(&click, None, SHOWN), None, "no server owns the name");
    }

    /// The texts are the window's msgids, translated in its catalog: a
    /// msgid the window renames would leave the notification in English.
    #[test]
    fn texts_in_the_catalog() {
        let catalog = include_str!("../../gtk-app/po/pt_BR.po");
        for msgid in [SUMMARY, BODY, TRY_AGAIN] {
            let entry = format!("msgid \"{msgid}\"\nmsgstr \"");
            let translated = catalog
                .split_once(&entry)
                .is_some_and(|(_, rest)| !rest.starts_with("\"\n\n"));
            assert!(translated, "{msgid:?} has no translation in pt_BR.po");
        }
    }

    /// `bigsound-faults.path` watches the folder this module reads.
    #[test]
    fn path_unit_watches_the_fault_folder() {
        let unit = include_str!("../data/bigsound-faults.path");
        let runtime = Path::new("/run/user/1000");
        let dir = runtime.join("bigsound/faults");
        let watched = unit
            .lines()
            .find_map(|line| line.strip_prefix("DirectoryNotEmpty="))
            .map(|path| path.replace("%t", "/run/user/1000"));
        assert_eq!(watched.map(std::path::PathBuf::from), Some(dir));
    }
}
