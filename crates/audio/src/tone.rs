// SPDX-License-Identifier: GPL-3.0-or-later
//! A short tone on one output: on one channel, to find which speaker is
//! which, or on all of them, to hear whether the output plays at all.
//!
//! A playback stream of a single channel. For one channel its position is the
//! one under test, with `stream.dont-remix` so it is linked to that one port
//! of the output and not spread over the others. For the whole output it is
//! mono, which the server spreads over every channel, at the output's volume
//! and through what the output runs, BigSound's graph included. It plays one
//! second, or a hearing test's three pulses, and drains; the thread drops it
//! when the server says it has drained or that it could not play at all.

use pipewire as pw;
use pw::spa;

/// The node name, which the graph shows while the tone plays.
pub const TEST_TONE_NODE: &str = "bigsound.test-tone";

/// The node name of the click a volume change plays.
pub const VOLUME_CLICK_NODE: &str = "bigsound.volume-click";

const RATE: u32 = 48_000;
/// One second.
const LENGTH: u32 = RATE;
/// 20 ms ramps at both ends: a sine that starts or stops at full level clicks.
const FADE: u32 = RATE / 50;
/// A hearing tone's pulses: three of 225 ms with 25 ms raised-cosine ramps,
/// 225 ms apart, easier to tell from tinnitus than a steady tone (Burk and
/// Wiley 2004).
const PULSE: u32 = RATE * 225 / 1000;
const PULSE_FADE: u32 = RATE / 40;
const PULSES: u32 = 3;
const PULSED_LENGTH: u32 = PULSE * (2 * PULSES - 1);
/// −12 dBFS: clearly audible, and well away from clipping a filter downstream.
const AMPLITUDE: f32 = 0.25;
/// −20 dBFS for the whole output: moderate at any volume the person set,
/// which applies on top.
const DEVICE_AMPLITUDE: f32 = 0.1;
const PITCH: f32 = 440.0;
/// Inside every subwoofer's band: their crossovers sit at 80 Hz and above.
const LOW_PITCH: f32 = 60.0;

/// What a tone plays on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Reach {
    /// One channel, by `SPA_AUDIO_CHANNEL_*` position, at [`AMPLITUDE`].
    Channel(u32),
    /// Every channel of the output, at [`DEVICE_AMPLITUDE`].
    Device,
    /// A tone of the hearing test on one channel: `pitch` Hz at `level_db`
    /// dBFS, at most [`HEARING_LOUDEST_DB`].
    Hearing {
        position: u32,
        pitch: f32,
        level_db: f32,
    },
    /// The click of a volume change on every channel, [`CLICK`].
    Click,
}

/// The click a volume change plays, 45 ms: a small glass tick, struck, a
/// fundamental at A#5 with its octave at a fifth of its level and an
/// inharmonic partial at 2.76 times at 0.06, under a 1.2 ms raised-cosine
/// attack, a 10 ms exponential decay and a 5 ms fade to silence, peaking at
/// 0.135. BigDesktop's bar plays the same sound
/// (`desktop/bigshell/sounds/make-volume-change.py`, which gives each number
/// its reason), so the level of a device clicks alike in both.
static CLICK: std::sync::LazyLock<Vec<f32>> = std::sync::LazyLock::new(|| {
    const PARTIALS: [(f32, f32); 3] = [(1.0, 1.0), (2.0, 0.20), (2.76, 0.06)];
    const FUNDAMENTAL: f32 = 932.3;
    const PEAK: f32 = 0.135;
    let rate = RATE as f32;
    let (attack, decay, fade) = (0.0012, 0.010, 0.005);
    let total = CLICK_LENGTH as f32 / rate;
    let raw: Vec<f32> = (0..CLICK_LENGTH)
        .map(|frame| {
            let t = frame as f32 / rate;
            let rise = if t >= attack {
                1.0
            } else {
                0.5 - 0.5 * (std::f32::consts::PI * t / attack).cos()
            };
            let tail = ((total - t) / fade).clamp(0.0, 1.0);
            let envelope = rise * (-t / decay).exp() * tail;
            let sound: f32 = PARTIALS
                .iter()
                .map(|(multiple, level)| {
                    level * (std::f32::consts::TAU * FUNDAMENTAL * multiple * t).sin()
                })
                .sum();
            sound * envelope
        })
        .collect();
    let loudest = raw
        .iter()
        .fold(0.0_f32, |most, sample| most.max(sample.abs()));
    raw.iter().map(|sample| sample / loudest * PEAK).collect()
});
const CLICK_LENGTH: u32 = RATE * 45 / 1000;

/// The loudest tone of the hearing test, in dBFS: it looks for the quietest
/// tone the person hears, and must never be loud.
pub const HEARING_LOUDEST_DB: f32 = -20.0;

/// The quietest tone of the hearing test, in dBFS.
pub const HEARING_QUIETEST_DB: f32 = -80.0;

impl Reach {
    /// How many frames the tone plays.
    fn length(self) -> u32 {
        match self {
            Reach::Hearing { .. } => PULSED_LENGTH,
            Reach::Channel(_) | Reach::Device => LENGTH,
            Reach::Click => CLICK_LENGTH,
        }
    }

    /// The position of the tone's one channel, its pitch and its peak.
    fn sound(self) -> (u32, f32, f32) {
        match self {
            Reach::Channel(position) if position == spa::sys::SPA_AUDIO_CHANNEL_LFE => {
                (position, LOW_PITCH, AMPLITUDE)
            }
            Reach::Channel(position) => (position, PITCH, AMPLITUDE),
            Reach::Device => (spa::sys::SPA_AUDIO_CHANNEL_MONO, PITCH, DEVICE_AMPLITUDE),
            // Its samples are [`CLICK`]'s; pitch and peak go unused.
            Reach::Click => (spa::sys::SPA_AUDIO_CHANNEL_MONO, 0.0, 0.0),
            Reach::Hearing {
                position,
                pitch,
                level_db,
            } => {
                let level_db = if level_db.is_finite() {
                    level_db.clamp(HEARING_QUIETEST_DB, HEARING_LOUDEST_DB)
                } else {
                    HEARING_QUIETEST_DB
                };
                let pitch = if pitch.is_finite() {
                    pitch.clamp(20.0, 16000.0)
                } else {
                    PITCH
                };
                (position, pitch, 10.0_f32.powf(level_db / 20.0))
            }
        }
    }
}

/// What the process callback keeps between quanta.
struct Playing {
    pitch: f32,
    amplitude: f32,
    /// [`LENGTH`], or [`PULSED_LENGTH`] for pulses.
    length: u32,
    /// Plays [`CLICK`] in place of a sine.
    click: bool,
    frame: u32,
    flushed: bool,
    /// Which tone this is, so a late report of an older one is ignored.
    tone: u64,
    done: pw::channel::Sender<u64>,
}

/// One tone playing, dropped to stop it.
pub(crate) struct Tone {
    // The listener before the stream: its hook points into it.
    _listener: pw::stream::StreamListener<Playing>,
    _stream: pw::stream::StreamRc,
}

impl Tone {
    /// Start a tone on `reach` of the output whose serial is `target`.
    /// `done` receives `tone` once it is over.
    ///
    /// # Errors
    /// PipeWire's own words if the stream cannot be created or connected.
    pub(crate) fn play(
        core: &pw::core::CoreRc,
        identity: crate::Identity,
        target: &str,
        reach: Reach,
        tone: u64,
        done: pw::channel::Sender<u64>,
    ) -> Result<Self, pw::Error> {
        let click = reach == Reach::Click;
        if click {
            // Built here, never in the stream's process callback.
            std::sync::LazyLock::force(&CLICK);
        }
        let name = if click {
            VOLUME_CLICK_NODE
        } else {
            TEST_TONE_NODE
        };
        let whole = matches!(reach, Reach::Device | Reach::Click);
        let properties = tone_properties(identity, target, whole, name);
        let stream = pw::stream::StreamRc::new(core.clone(), name, properties)?;
        let (position, pitch, amplitude) = reach.sound();
        let listener = stream
            .add_local_listener_with_user_data(Playing {
                pitch,
                amplitude,
                length: reach.length(),
                click,
                frame: 0,
                flushed: false,
                tone,
                done,
            })
            .process(|stream, playing| playing.fill(stream))
            .drained(|_, playing| {
                let _ = playing.done.send(playing.tone);
            })
            .state_changed(|_, playing, _, now| {
                // WirePlumber destroys a stream whose target is gone, and a
                // stream it never linked is a tone that will never drain.
                if matches!(
                    now,
                    pw::stream::StreamState::Error(_) | pw::stream::StreamState::Unconnected
                ) {
                    let _ = playing.done.send(playing.tone);
                }
            })
            .register()?;

        let bytes = mono_format(position)?;
        let Some(pod) = spa::pod::Pod::from_bytes(&bytes) else {
            return Err(pw::Error::CreationFailed);
        };
        stream.connect(
            spa::utils::Direction::Output,
            None,
            pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
            &mut [pod],
        )?;
        Ok(Self {
            _listener: listener,
            _stream: stream,
        })
    }
}

impl Playing {
    /// One quantum, on the connection's thread: the next samples of the tone, and a
    /// flush once all of it is written.
    fn fill(&mut self, stream: &pw::stream::Stream) {
        if self.frame >= self.length {
            if !self.flushed {
                self.flushed = true;
                let _ = stream.flush(true);
            }
            return;
        }
        let Some(mut buffer) = stream.dequeue_buffer() else {
            return;
        };
        let requested = usize::try_from(buffer.requested()).unwrap_or(usize::MAX);
        let Some(data) = buffer.datas_mut().first_mut() else {
            return;
        };
        let mut written = 0_u32;
        if let Some(bytes) = data.data() {
            let room = bytes.len() / 4;
            let room = if requested > 0 {
                room.min(requested)
            } else {
                room
            };
            for sample in bytes.as_chunks_mut::<4>().0.iter_mut().take(room) {
                if self.frame >= self.length {
                    break;
                }
                let value = if self.click {
                    CLICK.get(self.frame as usize).copied().unwrap_or_default()
                } else {
                    level(self.frame, self.length, self.pitch, self.amplitude)
                };
                *sample = value.to_le_bytes();
                self.frame += 1;
                written += 1;
            }
        }
        let chunk = data.chunk_mut();
        *chunk.offset_mut() = 0;
        *chunk.stride_mut() = 4;
        *chunk.size_mut() = written * 4;
    }
}

/// What the tone's stream, node `name`, says about itself, aimed at
/// `target`; spread over every channel when `whole`.
fn tone_properties(
    identity: crate::Identity,
    target: &str,
    whole: bool,
    name: &str,
) -> pw::properties::PropertiesBox {
    let mut properties = pw::properties::properties! {
        *pw::keys::MEDIA_TYPE => "Audio",
        *pw::keys::MEDIA_CATEGORY => "Playback",
        *pw::keys::APP_ID => identity.app_id,
        *pw::keys::APP_NAME => identity.app_name,
        *pw::keys::NODE_NAME => name,
        *pw::keys::TARGET_OBJECT => target,
        // On that output or nowhere: falling back to the default would play the
        // test on a speaker the person is not testing. Reconnecting is off too,
        // or WirePlumber turns a tone aimed at the default output into one
        // following the default, which `dont-fallback` then destroys.
        "node.dont-fallback" => "true",
        "node.dont-reconnect" => "true",
        // A volume WirePlumber saved for this stream would make one test
        // quieter than the next.
        "state.restore-props" => "false",
    };
    if !whole {
        properties.insert("stream.dont-remix", "true");
    }
    properties
}

/// The tone's format: one channel of 32-bit float at [`RATE`], in `position`.
fn mono_format(position: u32) -> Result<Vec<u8>, pw::Error> {
    let mut audio = spa::param::audio::AudioInfoRaw::new();
    audio.set_format(spa::param::audio::AudioFormat::F32LE);
    audio.set_rate(RATE);
    audio.set_channels(1);
    let mut map = [0; spa::sys::SPA_AUDIO_MAX_CHANNELS as usize];
    map[0] = position;
    audio.set_position(map);
    let bytes = spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(spa::pod::Object {
            type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
            id: spa::param::ParamType::EnumFormat.as_raw(),
            properties: audio.into(),
        }),
    )
    .map_err(|_| pw::Error::CreationFailed)?
    .0
    .into_inner();
    Ok(bytes)
}

/// The tone's sample at `frame` of `length`: a sine of peak `amplitude`
/// with a raised-cosine ramp at each end, or of each pulse for
/// [`PULSED_LENGTH`].
fn level(frame: u32, length: u32, pitch: f32, amplitude: f32) -> f32 {
    let (edge, fade) = if length == PULSED_LENGTH {
        let at = frame % (2 * PULSE);
        if at >= PULSE {
            return 0.0;
        }
        (at.min(PULSE - 1 - at), PULSE_FADE)
    } else {
        (frame.min(length.saturating_sub(frame + 1)), FADE)
    };
    let ramp = if edge < fade {
        0.5 - 0.5 * (std::f32::consts::PI * edge as f32 / fade as f32).cos()
    } else {
        1.0
    };
    let phase = std::f32::consts::TAU * pitch * frame as f32 / RATE as f32;
    amplitude * ramp * phase.sin()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Silent at both ends, so neither the start nor the stop clicks, and at
    /// its level in between: −12 dBFS on one channel (the subwoofer's low),
    /// −20 dBFS over the whole output, as 20·log10 of the peak.
    #[test]
    fn tone_ramps_in_and_out() {
        let lfe = spa::sys::SPA_AUDIO_CHANNEL_LFE;
        let front = spa::sys::SPA_AUDIO_CHANNEL_FL;
        for (reach, pitch, dbfs) in [
            (Reach::Channel(front), PITCH, -12.04),
            (Reach::Channel(lfe), LOW_PITCH, -12.04),
            (Reach::Device, PITCH, -20.0),
        ] {
            let (_, played, amplitude) = reach.sound();
            assert_eq!(played, pitch, "{reach:?}");
            assert!(level(0, LENGTH, pitch, amplitude).abs() < 1e-6);
            assert!(level(LENGTH - 1, LENGTH, pitch, amplitude).abs() < 1e-6);
            let loudest = (0..LENGTH)
                .map(|frame| level(frame, LENGTH, pitch, amplitude).abs())
                .fold(0.0_f32, f32::max);
            let loudest_db = 20.0 * loudest.log10();
            assert!((loudest_db - dbfs).abs() < 0.01, "{reach:?}: {loudest_db}");
        }
        assert_eq!(Reach::Device.sound().0, spa::sys::SPA_AUDIO_CHANNEL_MONO);
    }

    /// Oracle: BigDesktop's `make-volume-change.py`, 45 ms peaking at 0.135
    /// and starting and ending under −80 dBFS, so the click itself never
    /// clicks.
    #[test]
    fn click_is_a_short_quiet_tick() {
        assert_eq!(CLICK.len(), 2160);
        let peak = CLICK
            .iter()
            .fold(0.0_f32, |most, sample| most.max(sample.abs()));
        assert!((peak - 0.135).abs() < 1e-6);
        assert!(CLICK[0].abs() < 1e-4);
        assert!(CLICK[CLICK.len() - 1].abs() < 1e-4);
    }

    /// A hearing tone is three pulses of 225 ms, silent at each pulse's
    /// edges and between them, 1125 ms in all.
    #[test]
    fn hearing_tone_pulses() {
        let reach = Reach::Hearing {
            position: spa::sys::SPA_AUDIO_CHANNEL_FL,
            pitch: 1000.0,
            level_db: -20.0,
        };
        let length = reach.length();
        assert_eq!(length, RATE * 1125 / 1000);
        let (_, pitch, amplitude) = reach.sound();
        let at = |ms: u32| level(RATE * ms / 1000, length, pitch, amplitude).abs();
        let loudest = |from: u32, to: u32| {
            (RATE * from / 1000..RATE * to / 1000)
                .map(|frame| level(frame, length, pitch, amplitude).abs())
                .fold(0.0_f32, f32::max)
        };
        for (from, to, sounding) in [
            (25, 200, true),
            (226, 449, false),
            (475, 650, true),
            (676, 899, false),
            (925, 1100, true),
        ] {
            assert_eq!(
                loudest(from, to) > amplitude * 0.99,
                sounding,
                "{from}..{to} ms"
            );
        }
        assert!(at(0) < 1e-6 && at(450) < 1e-6);
    }

    /// A hearing tone plays at the level asked for, never above −20 dBFS
    /// nor below −80, and a level that is no number plays the quietest.
    #[test]
    fn hearing_tone_stays_quiet() {
        let front = spa::sys::SPA_AUDIO_CHANNEL_FR;
        for (level_db, played) in [
            (-63.0, -63.0),
            (-20.0, -20.0),
            (0.0, -20.0),
            (-120.0, -80.0),
            (f32::NAN, -80.0),
            (f32::INFINITY, -80.0),
        ] {
            let reach = Reach::Hearing {
                position: front,
                pitch: 4000.0,
                level_db,
            };
            let (position, pitch, amplitude) = reach.sound();
            assert_eq!((position, pitch), (front, 4000.0));
            assert!(
                (20.0 * amplitude.log10() - played).abs() < 0.01,
                "{level_db}"
            );
        }
    }
}
