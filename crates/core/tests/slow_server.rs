//! BigSound's core against a PipeWire that answers late or not at all: the
//! private one `scripts/audio-session.sh` starts, never the machine's,
//! stopped for a while by one test at a time.
//!
//! ```text
//! scripts/audio-session.sh cargo test -p bigsound-core --test slow_server -- --ignored --test-threads=1
//! ```

use bigsound_audio::Identity;
use bigsound_core::faults;
use bigsound_core::sound::Sound;
use std::time::Duration;

const TESTED: Identity = Identity {
    app_id: "org.example.SlowServer",
    app_name: "SlowServer",
    meter_name: "slow-server.meter",
};

/// How long the server stays stopped: past the 2 s a busy machine was
/// seen to need more than, within the time a command waits.
const STOPPED: Duration = Duration::from_secs(3);

/// Send `signal` to the session's PipeWire.
fn signal_server(signal: libc::c_int) {
    let pid: libc::pid_t = std::env::var("AUDIO_SESSION_PIPEWIRE_PID")
        .expect("not inside scripts/audio-session.sh")
        .parse()
        .expect("a process id");
    // SAFETY: kill(2) with integer arguments reads no memory.
    assert_eq!(unsafe { libc::kill(pid, signal) }, 0);
}

#[test]
#[ignore = "needs scripts/audio-session.sh"]
fn late_server_still_connects() {
    signal_server(libc::SIGSTOP);
    let resume = std::thread::spawn(|| {
        std::thread::sleep(STOPPED);
        signal_server(libc::SIGCONT);
    });
    let connected = Sound::connect(TESTED);
    resume.join().expect("the resuming thread");
    assert!(connected.is_ok(), "{:?}", connected.err());
}

/// Guards: recovery: a notifier told of a reset withdraws the failure's
/// notification and marks the standing faults no more, so one that fails is
/// not told. The file that tells it comes and goes at once, which only the
/// folder's time of change keeps.
#[test]
#[ignore = "needs scripts/audio-session.sh"]
fn failed_reset_stays_untold() {
    let folder = faults::dir().expect("a runtime directory");
    std::fs::create_dir_all(&folder).unwrap();
    let changed = || std::fs::metadata(&folder).unwrap().modified().unwrap();
    let mut sound = Sound::connect_within(TESTED, Duration::from_secs(1)).expect("PipeWire");
    let before = changed();
    signal_server(libc::SIGSTOP);
    let failed = faults::reset(&mut sound);
    let after = changed();
    signal_server(libc::SIGCONT);
    assert!(failed.is_err(), "{failed:?}");
    assert_eq!(after, before, "a reset that failed was told");
    faults::reset(&mut sound).expect("the server answers again");
    assert_ne!(changed(), before, "a reset that was made went untold");
}
