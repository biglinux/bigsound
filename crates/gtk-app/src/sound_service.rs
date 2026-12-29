//! Restarting the person's sound service through their systemd user manager.

use crate::client::{Failure, off_main_loop};
use crate::tr;
use bigsound_core::faults;
use gtk::glib;
use std::future::poll_fn;
use std::time::Duration;
use zbus::export::futures_core::Stream;

const WIREPLUMBER: &str = "wireplumber.service";

/// The units "Restart the sound service" restarts, in the order
/// `systemctl --user restart` takes them.
const SOUND_SERVICE: [&str; 3] = ["pipewire.service", "pipewire-pulse.service", WIREPLUMBER];

/// How long systemd may take to restart the units before the restart is
/// said to have failed.
const RESTART_PATIENCE: Duration = Duration::from_secs(30);

const SYSTEMD: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const SYSTEMD_MANAGER: &str = "org.freedesktop.systemd1.Manager";

/// Restart PipeWire, pipewire-pulse and WirePlumber.
pub async fn restart() -> Result<(), Failure> {
    restart_units(&SOUND_SERVICE).await
}

/// Restart WirePlumber alone, which loads BigSound's configuration and rules.
pub async fn restart_wireplumber() -> Result<(), Failure> {
    restart_units(&[WIREPLUMBER]).await
}

/// Restart `units` and wait for systemd to finish; a unit that did not
/// start again is the failure, with systemd's word for it.
async fn restart_units(units: &[&str]) -> Result<(), Failure> {
    if let Err(error) = off_main_loop(faults::forget_unclean_starts).await {
        eprintln!("bigsound-app: {error}");
    }
    match glib::future_with_timeout(RESTART_PATIENCE, systemd_restart(units)).await {
        Err(_) => Err(Failure::Restart(
            tr("systemd did not finish within {seconds} seconds")
                .replace("{seconds}", &RESTART_PATIENCE.as_secs().to_string()),
        )),
        Ok(Err(error)) => Err(Failure::Bus(error)),
        Ok(Ok(failed)) if failed.is_empty() => Ok(()),
        Ok(Ok(failed)) => Err(Failure::Restart(failed.join(", "))),
    }
}

/// Restart the person's `units` in order through their systemd user manager,
/// as `systemctl --user restart` does; the units whose job did not end
/// "done", each with systemd's result.
async fn systemd_restart(units: &[&str]) -> zbus::Result<Vec<String>> {
    let connection = zbus::Connection::session().await?;
    let ended = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(SYSTEMD)
        .interface(SYSTEMD_MANAGER)
        .member("JobRemoved")
        .build()?;
    let mut ended = zbus::MessageStream::for_match_rule(ended, &connection, None).await?;
    // systemd sends job signals only once a client subscribed.
    connection
        .call_method(
            Some(SYSTEMD),
            SYSTEMD_PATH,
            Some(SYSTEMD_MANAGER),
            "Subscribe",
            &(),
        )
        .await?;
    let mut jobs = Vec::new();
    for unit in units {
        let reply = connection
            .call_method(
                Some(SYSTEMD),
                SYSTEMD_PATH,
                Some(SYSTEMD_MANAGER),
                "RestartUnit",
                &(*unit, "replace"),
            )
            .await?;
        jobs.push(reply.body().deserialize::<zbus::OwnedObjectPath>()?);
    }
    let mut failed = Vec::new();
    while !jobs.is_empty() {
        let message = poll_fn(|cx| std::pin::Pin::new(&mut ended).poll_next(cx))
            .await
            .ok_or_else(|| zbus::Error::Failure("the session bus closed".into()))??;
        let (_, job, unit, result) = message
            .body()
            .deserialize::<(u32, zbus::OwnedObjectPath, String, String)>()?;
        if let Some(at) = jobs.iter().position(|each| *each == job) {
            jobs.swap_remove(at);
            if result != "done" {
                failed.push(format!("{unit}: {result}"));
            }
        }
    }
    Ok(failed)
}
