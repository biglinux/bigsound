//! The level daemon's systemd unit. The microphones' filters, the echo
//! canceler and the Voice filter are BigSound's WirePlumber script's, from the
//! entries the microphone app publishes (`pipeline::capture`): no unit here
//! runs them, and setting changes restart nothing.

use std::io;

use big_os_kit::subprocess::{BigSubprocessOutputMode, BigSubprocessSpec};

use log::debug;

/// The level daemon's unit. It runs all session and sleeps while no program
/// records from a microphone it levels.
pub const AGC_UNIT: &str = "biglinux-microphone-agc.service";

/// Start the level daemon, unless it runs already.
///
/// # Errors
///
/// When systemd's user manager does not start it.
pub fn start_level_daemon() -> io::Result<()> {
    let _ = run_systemctl(["--user", "reset-failed", AGC_UNIT]);
    run_systemctl(["--user", "start", AGC_UNIT])?;
    debug!("pipewire: {AGC_UNIT} started");
    Ok(())
}

fn run_systemctl<const N: usize>(args: [&str; N]) -> io::Result<()> {
    let output = BigSubprocessSpec::builder()
        .program("/usr/bin/systemctl")
        .args(args)
        .stdout(BigSubprocessOutputMode::Null)
        .allow_list(["/usr/bin/systemctl"])
        .unix_process_group(true)
        .build()
        .run()
        .map_err(io::Error::other)?;
    if output.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "systemctl {} {}",
            args.join(" "),
            super::ended(output.status)
        )))
    }
}
