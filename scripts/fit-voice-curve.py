#!/usr/bin/env python3
"""Fit the automatic voice equalizer's model to many readers' voices.

    fit-voice-curve.py LIBRISPEECH MODEL.rs

LIBRISPEECH holds `<set>/<reader>/<chapter>/*.flac`, as OpenSLR 12 unpacks.
Each reader's voice is measured as the level daemon does, in the bands of its
meter. The model is their mean and the matrix that estimates, from how far one
voice is from it, the part its microphone and room added: the deviations
readers share a covariance for are left alone.
"""

import sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

import numpy as np
import soundfile
from scipy.signal import resample_poly

RATE = 48000
WINDOW = 2048
HOP = 2400
# The meter's bands (audio_monitor's AnalyzerConfig) from 126 Hz to 7.96 kHz.
EDGES = 20 * 1000 ** (np.arange(31) / 30)
BANDS = range(8, 26)
CENTERS = np.sqrt(
    EDGES[BANDS.start : BANDS.stop] * EDGES[BANDS.start + 1 : BANDS.stop + 1]
)
# The bands a frame's level and a voice's mean are taken over.
MIDDLE = (CENTERS > 250) & (CENTERS < 4000)
# The voice equalizer's points the model sets.
POINTS = np.array([125, 250, 500, 1000, 2000, 3000, 4000, 6000, 8000])
# What microphones and rooms add: this many dB, smooth over so many octaves.
COLOR_DB = 4.0
COLOR_OCTAVES = 0.7
SECONDS = 50
SPEECH_RANGE_DB = 20


def bands_db(samples):
    """The peak bin of each band and the peak of each analyzed frame, in dB."""
    frames = np.lib.stride_tricks.sliding_window_view(samples, WINDOW)[::HOP]
    window = np.hanning(WINDOW)
    bins = np.abs(np.fft.rfft(frames * window)) * 2 / window.sum()
    first = np.ceil(EDGES * WINDOW / RATE).astype(int)
    bands = np.stack([bins[:, first[i] : first[i + 1]].max(1) for i in BANDS], 1)
    peaks = np.abs(frames).max(1)
    return 20 * np.log10(np.maximum(bands, 1e-6)), 20 * np.log10(peaks + 1e-6)


def voice(reader):
    """One reader's voice: each band's mean power against its frame's level."""
    files = sorted(reader.glob("*/*.flac"))[:8]
    samples = np.concatenate([soundfile.read(file)[0] for file in files])
    samples = resample_poly(samples[: 16000 * SECONDS], RATE // 16000, 1)
    bands, peaks = bands_db(samples)
    bands = bands[peaks > np.percentile(peaks, 95) - SPEECH_RANGE_DB]
    relative = bands - bands[:, MIDDLE].max(1, keepdims=True)
    curve = 10 * np.log10((10 ** (relative / 10)).mean(0))
    return curve - curve[MIDDLE].mean()


def color(one, other):
    """The covariance of what microphones add at two sets of frequencies."""
    octaves = np.log2(one)[:, None] - np.log2(other)[None]
    return COLOR_DB**2 * np.exp(-0.5 * (octaves / COLOR_OCTAVES) ** 2)


def fit(voices):
    """The mean voice, and the gains of the points per dB of deviation."""
    natural = np.cov(voices.T)
    center = np.eye(len(CENTERS)) - np.outer(
        np.ones(len(CENTERS)), MIDDLE / MIDDLE.sum()
    )
    heard = center @ color(CENTERS, CENTERS) @ center.T
    level = (MIDDLE / MIDDLE.sum()) @ color(CENTERS, CENTERS)
    at_points = (color(POINTS, CENTERS) - level[None]) @ center.T
    ridge = 0.05 * np.eye(len(CENTERS))
    return voices.mean(0), -at_points @ np.linalg.inv(heard + natural + ridge)


def rust(mean, gains):
    row = lambda values: "[" + ", ".join(f"{value:.3f}" for value in values) + "]"
    rows = "\n".join(f"    {row(values)}," for values in gains)
    return f"""//! Written by `scripts/fit-voice-curve.py`; not edited by hand.
//!
//! Measured on LibriSpeech (Vassil Panayotov, Guoguo Chen, Daniel Povey and
//! Sanjeev Khudanpur, <https://www.openslr.org/12>), CC BY 4.0. It holds the
//! readers' averages and no recording.

use super::{{BANDS, POINTS}};

/// The mean voice, in dB against its middle.
pub(super) const MEAN_DB: [f64; BANDS] = {row(mean)};

/// Each point's gain per dB a voice's bands are over the mean's.
pub(super) const GAINS: [[f64; BANDS]; POINTS] = [
{rows}
];
"""


def main():
    corpus, model = map(Path, sys.argv[1:])
    readers = sorted(path for path in corpus.glob("*/*") if path.is_dir())
    with ProcessPoolExecutor(8) as pool:
        voices = np.array(list(pool.map(voice, readers, chunksize=4)))
    model.write_text(rust(*fit(voices)), encoding="utf-8")
    print(f"{len(voices)} readers")


if __name__ == "__main__":
    main()
