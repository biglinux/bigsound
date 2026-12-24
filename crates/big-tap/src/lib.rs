//! What an output plays after BigSound's graph, for the window's equalizer.
//!
//! An output's monitor carries what reaches its converter, before the graph
//! runs (PipeWire's audioconvert copies the monitor from its input), so no
//! stream can hear the equalizer. BigLoud, the graph's last node, writes the
//! frames it plays into a ring in [`path`], a file every process of the
//! session maps, while its `tap` control holds the token the window chose;
//! the window reads the ring at its own pace. Writing costs two stores a
//! frame and no system call; with the control at 0 nothing is written.

pub mod lift;

use std::fs::{DirBuilder, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// Stereo frames the ring holds: 340 ms at 48 kHz, many times what a
/// reader takes at once.
pub const FRAMES: usize = 1 << 14;

/// The ring as the file holds it.
#[repr(C)]
struct TapRing {
    /// The token of the output writing.
    token: AtomicU32,
    /// Its sample rate.
    rate: AtomicU32,
    /// Frames written in all; frame `n` sits at `n % FRAMES`.
    written: AtomicU64,
    /// The loudest sample since the reader last took it, as `f32` bits:
    /// for floats of one sign the bits order as the values do.
    peak: AtomicU32,
    /// How far below 1 BigLoud's limiter took its gain since the reader
    /// last took it, as `f32` bits; 0 is none.
    reduction: AtomicU32,
    samples: [[AtomicU32; 2]; FRAMES],
}

/// Where the ring lives: `$XDG_RUNTIME_DIR/bigsound/tap`; `None` without a
/// runtime directory.
pub fn path() -> Option<PathBuf> {
    runtime_file("tap")
}

fn runtime_file(name: &str) -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(|dir| PathBuf::from(dir).join("bigsound").join(name))
}

/// What a file of the session may be mapped as.
///
/// # Safety
///
/// Every byte pattern is a valid value, aligned to at most a page, and the
/// type is written through atomics alone: other processes write it too.
unsafe trait Shared {}

// SAFETY: nothing but atomics, `repr(C)`.
unsafe impl Shared for TapRing {}

/// A file holding a `T`, mapped read and write and shared.
#[derive(Debug)]
struct Mapping<T: Shared>(NonNull<T>);

// SAFETY: the mapping belongs to the process, not to a thread, and a
// `Shared` type is read and written through atomics alone.
unsafe impl<T: Shared> Send for Mapping<T> {}

impl<T: Shared> Mapping<T> {
    /// Map the file at `path`, made for the owner alone, with its pages
    /// reserved.
    fn open(path: &Path) -> io::Result<Self> {
        if let Some(dir) = path.parent() {
            DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path)?;
        let len = size_of::<T>();
        // Pages reserved here fail now, in the open: a write through the
        // mapping into a hole a full runtime directory cannot fill is a
        // SIGBUS in the audio thread.
        let reserved = libc::off_t::try_from(len).map_err(io::Error::other)?;
        // SAFETY: a plain call on the descriptor `file` owns, open for writing.
        let error = unsafe { libc::posix_fallocate(file.as_raw_fd(), 0, reserved) };
        if error != 0 {
            return Err(io::Error::from_raw_os_error(error));
        }
        // SAFETY: a new shared mapping of `len` bytes of a file at least that
        // long, at an address the kernel chooses; `Drop` unmaps exactly it.
        // `Shared` has every byte pattern be a valid `T`.
        let start = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED | libc::MAP_POPULATE,
                file.as_raw_fd(),
                0,
            )
        };
        if start == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        NonNull::new(start.cast::<T>())
            .map(Self)
            .ok_or_else(|| io::Error::other("the mapping came back at address 0"))
    }

    fn get(&self) -> &T {
        // SAFETY: the mapping holds a whole page-aligned `T` until `Drop`;
        // every access goes through its atomics.
        unsafe { self.0.as_ref() }
    }
}

impl<T: Shared> Drop for Mapping<T> {
    fn drop(&mut self) {
        // SAFETY: the mapping `open` made, unmapped once.
        unsafe { libc::munmap(self.0.as_ptr().cast(), size_of::<T>()) };
    }
}

/// BigLoud's end of the ring.
pub struct TapWriter {
    mapping: Option<Mapping<TapRing>>,
    /// Where the next frame goes, while a run writes.
    next: u64,
    peak: f32,
}

impl TapWriter {
    /// The ring at [`path`]; a writer without one writes nothing. Maps a
    /// file, so it is called where the plugin is made, never while audio
    /// runs.
    pub fn open() -> Self {
        Self::at(path().as_deref())
    }

    fn at(path: Option<&Path>) -> Self {
        Self {
            mapping: path.and_then(|path| Mapping::open(path).ok()),
            next: 0,
            peak: 0.0,
        }
    }

    /// Start a run's frames.
    #[inline]
    pub fn begin(&mut self) {
        if let Some(mapping) = &self.mapping {
            self.next = mapping.get().written.load(Ordering::Relaxed);
            self.peak = 0.0;
        }
    }

    /// One frame as it is played.
    #[inline]
    pub fn push(&mut self, frame: [f32; 2]) {
        let Some(mapping) = &self.mapping else {
            return;
        };
        let slot = &mapping.get().samples[self.next as usize % FRAMES];
        slot[0].store(frame[0].to_bits(), Ordering::Relaxed);
        slot[1].store(frame[1].to_bits(), Ordering::Relaxed);
        self.next += 1;
        self.peak = self.peak.max(frame[0].abs()).max(frame[1].abs());
    }

    /// Publish the frames pushed since [`Self::begin`], written for `token`
    /// at `rate` Hz, while the limiter's gain went down to `gain`.
    #[inline]
    pub fn commit(&mut self, token: u32, rate: u32, gain: f32) {
        let Some(mapping) = &self.mapping else {
            return;
        };
        let ring = mapping.get();
        ring.token.store(token, Ordering::Relaxed);
        ring.rate.store(rate, Ordering::Relaxed);
        ring.peak.fetch_max(self.peak.to_bits(), Ordering::Relaxed);
        let reduction = 1.0 - gain.clamp(0.0, 1.0);
        ring.reduction
            .fetch_max(reduction.to_bits(), Ordering::Relaxed);
        ring.written.store(self.next, Ordering::Release);
    }
}

/// What a read found besides the frames.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TapReading {
    pub rate: u32,
    /// The loudest sample since the last read, linear.
    pub peak: f32,
    /// The lowest gain the limiter played since the last read, linear; 1
    /// is none.
    pub gain: f32,
    /// Frames arrived since the last read: the output plays.
    pub playing: bool,
}

/// The window's end of the ring.
pub struct TapReader {
    mapping: Mapping<TapRing>,
    token: u32,
    read: u64,
    /// The frame count when this reader first found its token: what came
    /// before is another output's, or one this token wrote before.
    since: Option<u64>,
}

impl TapReader {
    /// The ring at [`path`], read for the output that writes `token`.
    ///
    /// # Errors
    ///
    /// Without a runtime directory, or when the file cannot be made or
    /// mapped.
    pub fn open(token: u32) -> io::Result<Self> {
        let path = path().ok_or_else(|| io::Error::other("no XDG_RUNTIME_DIR"))?;
        Self::at(&path, token)
    }

    fn at(path: &Path, token: u32) -> io::Result<Self> {
        let mapping: Mapping<TapRing> = Mapping::open(path)?;
        let read = mapping.get().written.load(Ordering::Acquire);
        Ok(Self {
            mapping,
            token,
            read,
            since: None,
        })
    }

    /// The last `mono.len()` frames, mixed to one channel, oldest first, and
    /// what came with them; `None` while no output writes for this
    /// reader's token. Frames from before the first read that found the
    /// token read as silence, and that read reports no peak or limiting.
    pub fn read(&mut self, mono: &mut [f32]) -> Option<TapReading> {
        let ring = self.mapping.get();
        if ring.token.load(Ordering::Relaxed) != self.token {
            return None;
        }
        let written = ring.written.load(Ordering::Acquire);
        if self.since.is_none() {
            self.since = Some(written);
            ring.peak.store(0, Ordering::Relaxed);
            ring.reduction.store(0, Ordering::Relaxed);
        }
        let since = self.since.unwrap_or(written);
        let wanted = mono.len().min(FRAMES);
        for (offset, sample) in mono[..wanted].iter_mut().enumerate() {
            let at = (written + offset as u64).checked_sub(wanted as u64);
            *sample = match at {
                Some(at) if at >= since => {
                    let slot = &ring.samples[at as usize % FRAMES];
                    let [l, r] =
                        [0, 1].map(|channel| f32::from_bits(slot[channel].load(Ordering::Relaxed)));
                    0.5 * (l + r)
                }
                _ => 0.0,
            };
        }
        let playing = written != self.read;
        self.read = written;
        Some(TapReading {
            rate: ring.rate.load(Ordering::Relaxed),
            peak: f32::from_bits(ring.peak.swap(0, Ordering::Relaxed)),
            gain: 1.0 - f32::from_bits(ring.reduction.swap(0, Ordering::Relaxed)),
            playing,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames a writer plays reach a reader of its token, mixed and in
    /// order, with the loudest sample and the lowest gain since the last
    /// read; a reader of another token reads nothing.
    #[test]
    fn written_frames_reach_reader() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bigsound/tap");
        let mut writer = TapWriter::at(Some(&path));
        let mut reader = TapReader::at(&path, 7).unwrap();
        let mut other = TapReader::at(&path, 8).unwrap();
        let mut mono = [0.0; 4];
        assert_eq!(reader.read(&mut mono), None);
        writer.begin();
        writer.push([9.0, 9.0]);
        writer.commit(7, 48000, 0.1);
        reader.read(&mut mono).unwrap();
        // Past the ring's end, so the newest frames wrap around it.
        for run in 0..3 {
            writer.begin();
            for n in 0..FRAMES / 2 {
                let x = (run * FRAMES / 2 + n) as f32;
                writer.push([x, -x + 1.0]);
            }
            writer.commit(7, 48000, 0.5 + 0.1 * run as f32);
        }
        let reading = reader.read(&mut mono).unwrap();
        assert_eq!(mono, [0.5; 4]);
        assert_eq!(reading.rate, 48000);
        assert_eq!(reading.peak, (3 * FRAMES / 2 - 1) as f32);
        assert_eq!(reading.gain, 0.5);
        assert!(reading.playing);
        let again = reader.read(&mut mono).unwrap();
        assert_eq!((again.peak, again.gain, again.playing), (0.0, 1.0, false));
        assert_eq!(other.read(&mut mono), None);
    }

    /// A reader for an output that just started, under a token another
    /// output wrote, hears none of that output's frames, peak or limiting.
    #[test]
    fn earlier_writes_read_as_silence() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bigsound/tap");
        let mut writer = TapWriter::at(Some(&path));
        writer.begin();
        for _ in 0..8 {
            writer.push([0.9, 0.9]);
        }
        writer.commit(7, 48000, 0.1);
        let mut reader = TapReader::at(&path, 7).unwrap();
        let mut mono = [1.0; 4];
        let first = reader.read(&mut mono).unwrap();
        assert_eq!(mono, [0.0; 4]);
        assert_eq!((first.peak, first.gain), (0.0, 1.0));
        writer.begin();
        writer.push([0.5, 0.5]);
        writer.push([0.25, 0.25]);
        writer.commit(7, 48000, 1.0);
        let next = reader.read(&mut mono).unwrap();
        assert_eq!(mono, [0.0, 0.0, 0.5, 0.25]);
        assert_eq!((next.peak, next.gain, next.playing), (0.5, 1.0, true));
    }

    /// Without a ring the writer plays on and writes nothing.
    #[test]
    fn writer_without_ring_writes_nothing() {
        let mut writer = TapWriter::at(None);
        writer.begin();
        writer.push([1.0, 1.0]);
        writer.commit(1, 48000, 1.0);
    }
}
