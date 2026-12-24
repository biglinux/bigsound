//! What Even out adds to each microphone, for the automatic volume and for
//! the microphone's next recording, which starts from it.
//!
//! A voice Even out brought to its loudness no longer tells how loud it
//! was picked up, so BigLoud says in [`path`] how far it moved the voice's
//! average, while its `even_tap` control holds the microphone's [`token`].

use super::{Mapping, runtime_file};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Microphones told of at once; two whose tokens share a place take turns.
const PLACES: usize = 64;

/// Beside a token: the recording waits for its first voice, and the lift is
/// what the last one ended with.
const WAITING: u32 = 1 << 31;

/// The file's content: for each place a token, with [`WAITING`] or not, over
/// the lift in dB as `f32` bits.
#[derive(Debug)]
#[repr(C)]
struct Lifts([AtomicU64; PLACES]);

// SAFETY: nothing but atomics, `repr(C)`: any bytes are valid.
unsafe impl super::Shared for Lifts {}

/// Where the lifts live: `$XDG_RUNTIME_DIR/bigsound/even-out`.
pub fn path() -> Option<PathBuf> {
    runtime_file("even-out")
}

/// The token of the microphone named `node_name`, 1 to 2^24 - 1, exact in
/// `f32`: its FNV-1a hash, as `processing.lua` computes it.
#[must_use]
pub fn token(node_name: &str) -> u32 {
    let hash = node_name.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    hash % 0x00ff_ffff + 1
}

fn place(lifts: &Lifts, token: u32) -> &AtomicU64 {
    &lifts.0[token as usize % PLACES]
}

fn say(lifts: &Lifts, token: u32, mark: u32, lift_db: f32) {
    let said = u64::from(token | mark) << 32 | u64::from(lift_db.to_bits());
    place(lifts, token).store(said, Ordering::Relaxed);
}

/// The lift in dB said last of the microphone of `token`, and whether it is
/// [`WAITING`]; `None` while none was said.
fn said(lifts: &Lifts, token: u32) -> Option<(f32, bool)> {
    let said = place(lifts, token).load(Ordering::Relaxed);
    let (of, lift_db) = ((said >> 32) as u32, f32::from_bits(said as u32));
    (of & !WAITING == token && lift_db.is_finite()).then_some((lift_db, of & WAITING != 0))
}

/// BigLoud's end.
pub struct LiftWriter(Option<Mapping<Lifts>>);

impl LiftWriter {
    /// The file at [`path`]; a writer without one writes nothing. Maps a
    /// file, so it is called where the plugin is made, never while audio
    /// runs.
    pub fn open() -> Self {
        Self(path().and_then(|path| Mapping::open(&path).ok()))
    }

    /// Say that the microphone of `token` is moved by `lift_db`.
    #[inline]
    pub fn write(&self, token: u32, lift_db: f32) {
        if let Some(mapping) = &self.0 {
            say(mapping.get(), token, 0, lift_db);
        }
    }

    /// Start a recording of the microphone of `token`: the lift in dB said
    /// last, by this plugin or the one before it, which [`LiftReader`] reads
    /// as 0 until [`Self::write`] says that one plays.
    #[must_use]
    pub fn begin(&self, token: u32) -> Option<f32> {
        let lifts = self.0.as_ref()?.get();
        let (lift_db, _) = said(lifts, token)?;
        say(lifts, token, WAITING, lift_db);
        Some(lift_db)
    }
}

/// The automatic volume's end.
#[derive(Debug)]
pub struct LiftReader {
    mapping: Mapping<Lifts>,
    token: u32,
}

impl LiftReader {
    /// The lift of the microphone named `node_name`.
    ///
    /// # Errors
    ///
    /// Without a runtime directory, or when the file cannot be made or
    /// mapped.
    pub fn open(node_name: &str) -> io::Result<Self> {
        let path = path().ok_or_else(|| io::Error::other("no XDG_RUNTIME_DIR"))?;
        Self::at(&path, node_name)
    }

    fn at(path: &Path, node_name: &str) -> io::Result<Self> {
        Ok(Self {
            mapping: Mapping::open(path)?,
            token: token(node_name),
        })
    }

    /// The lift in dB that plays; `None` while none was said of this
    /// microphone.
    #[must_use]
    pub fn read(&self) -> Option<f32> {
        said(self.mapping.get(), self.token)
            .map(|(lift_db, waiting)| if waiting { 0.0 } else { lift_db })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lift_reaches_its_microphone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bigsound/even-out");
        let writer = LiftWriter(Some(Mapping::open(&path).unwrap()));
        let reader = LiftReader::at(&path, "alsa_input.one").unwrap();
        let other = LiftReader::at(&path, "alsa_input.two").unwrap();
        assert_eq!(reader.read(), None);
        writer.write(token("alsa_input.one"), -3.5);
        assert_eq!((reader.read(), other.read()), (Some(-3.5), None));
        for _ in 0..2 {
            assert_eq!(writer.begin(token("alsa_input.one")), Some(-3.5));
            assert_eq!(reader.read(), Some(0.0), "no voice yet");
        }
        assert_eq!(writer.begin(token("alsa_input.two")), None);
        writer.write(token("alsa_input.one"), -2.0);
        assert_eq!(reader.read(), Some(-2.0));
    }

    /// FNV-1a's published values for "" and "foobar".
    #[test]
    fn token_is_fnv1a() {
        assert_eq!(token(""), 0x811c_9dc5 % 0x00ff_ffff + 1);
        assert_eq!(token("foobar"), 0xbf9c_f968 % 0x00ff_ffff + 1);
    }
}
