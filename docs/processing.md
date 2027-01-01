# Processing

What each module of the chain does to the sound, in the order the sound
passes through them. The code header of each module explains the algorithm;
this document says what you hear and which numbers matter when you tune it.

| Module | What it does | Algorithm |
|---|---|---|
| BigBass | Synthetic bass: 2nd, 3rd and 4th harmonics that follow the level of the bass band, for speakers that cannot play the fundamental | [big-bass](../crates/big-bass/src/lib.rs) |
| BigClarity | Treble enhancement through the 2nd harmonic, with the band limited so it creates no aliasing | [big-clarity](../crates/big-clarity/src/lib.rs) |
| BigSpace | Mid/Side stereo width above a cutoff frequency, with the bass in the center | [big-space](../crates/big-space/src/lib.rs) |
| BigCross | First-order crossfeed for headphones, with a flat mono sum | [big-cross](../crates/big-cross/src/lib.rs) |
| HRTF | Two speakers in front, heard through headphones, with the SADIE II responses (KU100 or KEMAR) or those of a SOFA file, mixed with the direct sound | PipeWire's convolver, delay and mixer, [VALIDATION.md](VALIDATION.md#hrtf-impulse-responses) |
| BigEq | Twelve-point parametric equalizer: each point's frequency, width and gain, ±20 dB, the curve passing through the points | [big-eq](../crates/big-eq/src/lib.rs) |
| BigLoud | Stereo compressor, Even out for a voice and true-peak limiter | [big-loud](../crates/big-loud/src/lib.rs) |

Compare effects at a moderate volume and at the same loudness: a louder
sound seems better even when it is not.

## Limits

The six modules take rates from 8 to 768 kHz and are tested up to 384 kHz; at
another rate the plugin does not load. A sample that is infinite or not a
number becomes silence, and one beyond ±16 is held there, before any filter
keeps it. A control outside its range stops at the end of the range, and one
that is infinite or not a number takes its default.

## Changes without clicks

The controls of the six modules change in 20 ms ramps, without clicks. The
limiter's release changes only how fast the gain comes back, starting from
the current gain, so the gain never jumps.

PipeWire's built-in mixer, which sets the HRTF amount, changes its gains at
once. So the WirePlumber script changes the amount in one step for each
1/16 of gain it moves: dragging the amount changes the gains gradually,
and a jump from 0 to 1 takes 16 steps. The graph holds the four impulse
responses of the voicing playing, with the eight of the sides and rears on
a headphone, and none with the HRTF off, so the convolvers compute only what
is heard. Changing the depth, the angle or
the height of the speakers loads the graph again, with other files, and
the sound pauses for a moment.

## Bass and treble

BigBass and BigClarity create the harmonics with Chebyshev polynomials on
the band normalized by its peak. The result is clean harmonics, without the
intermodulation of a saturator. BigClarity limits the band to a quarter of
the sample rate, so the 2nd harmonic does not alias.

## Width and crossfeed

The bundled profiles use a width of up to 1.5. Above 1, a sound panned all
the way to one side comes out with inverted phase on the other channel.
Compare such material before you raise the width.

The crossfeed delay (0 to 300 µs) adds to the delay of the head-shadow
filter itself. The window has no control for the crossfeed: it plays
where a profile or `bigsound set` turns it on, and every depth button
turns it off. Crossfeed is neither surround decoding nor head tracking.

## Spatialization (HRTF)

Spatialization simulates two speakers in front with the responses measured
on an artificial head from the SADIE II database: the Neumann KU100 or the
KEMAR (University of York, Apache-2.0; see
[data/hrir/NOTICE](../data/hrir/NOTICE)).

The mode (`bighrtf:mode`) picks the voice of the speakers. The window
names each by its depth button:

- **intense** (mode 2, the Intense button) equalizes the center (L=R) and
  the side (L−R) to the reference timbre for headphones: mono, full bass,
  mids pulled back at 700 Hz to 1 kHz, presence and brilliance lifted.
- **separated** (mode 3, the Natural button, and mode 1, the Soft button)
  gives the center the timbre
  of intense with one equalizer on all four paths, so the side keeps the
  crosstalk of the measured head. Intense brings the side down by 20 to
  50 dB below 250 Hz and turns its phase around between 300 and 800 Hz:
  with only the HRTF, a sound panned left reaches the right ear 6.5 dB
  louder at 400 Hz. Separated keeps that sound on its side at every
  frequency, as two real speakers would. At 47° and half HRTF, a sound
  panned left is 8 dB louder in the left ear at 400 Hz and 13 dB at
  700 Hz, against 3.4 and 3.0 dB in intense.

The speaker angle (`bighrtf:azimuth`) goes from 15° to 90° to each side of
the front, in steps of 5 degrees, plus 47°, the angle intense was tuned
at, where separated plays too. The height (`bighrtf:elevation`) is −15°, 0°, 15° or 30°: these are the
heights SADIE II measured between −20° and 40°, so no response is
interpolated. A value off the grid goes to the nearest point. Each head has the two voices at each of the 68
angles, generated by `scripts/make-hrir.py`. For a SOFA file, BigSound
builds the same grid when it loads the file. The voices correct the timbre
of each angle. Intense brings center and side to the same curves at every
angle, so changing the angle changes the width more than the timbre. Much
of the height cue lives in the timbre, and every voice loses a good part of
it.

The amount (`bighrtf:amount`, 0 to 1) mixes the direct sound with the sound
of the virtual speakers: 0 is direct sound only, 1 is HRTF only. The
default is 0.5, half of each. Adding two versions of the same sound with
different delays creates a comb filter, with deep notches. So the direct
sound passes through a delay of 99 samples at 48 kHz (2.07 ms), and each
set of responses was shifted so that this delay cancels least in the mix.
The measure is what the mix loses against the sum of the powers of its two
parts, with the center, at 25 %, 50 % and 75 % HRTF, in 1/3 octaves from
100 Hz to 10 kHz. The mix gains follow the amount (1 − q for the direct
sound, q for the HRTF). They are scaled so that the loudness, measured with
pink noise, goes in a straight line, in dB, from that of the direct sound
to that of the HRTF. A plain mix would sit up to 1.7 dB below both ends.
The scaling uses the mean power of the sets of each voice.

Measured on the 272 sets that come with BigSound, at 25 %, 50 % and 75 %:
the loudness stays between that of the ends. The worst cancellation of the
mix, with the center, is 2.8 dB, and it never exceeds what the set itself already cancels between
the speaker on the same side and the one on the other. Without the delay,
the mix would cancel up to 11 dB beyond that. On a card at 44.1 kHz the
delay comes out, by calculation, at 91 samples, 0.04 sample away from where
the convolver places the resampled set.

The depth buttons are shortcuts. Each sets its voice at 47° and keeps the
height: Soft is mode 1, the separated voice with 0.3 of the HRTF; Natural
is mode 3, the separated voice with 0.5; Intense is mode 2, the intense
voice with 0.5. Off turns the HRTF off without touching the angle or the
amount.

### The other speakers of 7.1

A headphone whose graph holds a voicing takes the eight channels of 7.1
([architecture.md](architecture.md#51-and-71-on-headphones)). The front pair
takes the way of stereo sound. The center and the low-frequency channel join
it 3 dB down on each side, as in a stereo downmix. The sides and the rears
have sets of their own, one pair at 100° and one at 140°, inside the ranges
ITU-R BS.2051 gives them (90° to 110°, 120° to 150°): the measured
responses under the one equalizer of the separated set at 47°, so every
speaker has the timbre of the front. They hold the same angle at every
Speaker angle and height, and play with no direct sound, which would pull
them to the front. They enter after the bass, the treble enhancement, the
width and the crossfeed, and share the equalizer, the correction, the
compressor and the limiter with the front.

Pink noise in one of them reaches the ears with the power it has through
the direct path, and its gain follows the mode and the amount as the mean
level of the front's mix does, so the balance between front and back holds at
every setting. A head model from a SOFA file has the front only: its sides and
rears are the KEMAR's.

### The profiles

The Headphones profile uses the Soft depth on the KEMAR, the separated
voice with 30 % HRTF, with the voice's own curve on (`bighrtf:voice`),
which BigVoice, a second BigEq after the blend, plays at every depth but
Off: the part of the reference timbre the separated and intense sets leave
out, tuned for the center timbre they share, with no preamp of its own.
It adds the synthetic bass at 67 % and the treble enhancement at 33 %. The
equalizer stays flat for the person's own curve; the crossfeed and the
compression stay off. The other device profiles use the Natural depth,
the separated voice with half HRTF and half direct sound (amount 0.5),
without its curve and with a flat equalizer; Studio Reference leaves
spatialization off. Every bundled profile places the speakers at 47° and
at height 0°. A profile saved before these controls existed plays
at the angle it did, 30° in mode 1 and 47° in mode 2, at height 0° and
with the full HRTF.

How the responses were generated, and how close they come to the reference
measurements, is in [VALIDATION.md](VALIDATION.md#hrtf-impulse-responses).

## Headphone and hearing correction

Between BigEq and BigLoud, each output has one corrector per channel. It
has a preamp and up to 16 bands. Each band is off, a bell, a bass shelf or
a treble shelf, with its own frequency, Q and gain, in the cookbook (RBJ)
filters BigEq uses. The headphone correction, imported from an Equalizer
APO file, plays the same on both channels, in the first bands. The hearing
adjustment puts a one-octave bell at each tone of the test, each ear its
own, in the next six bands, and the preamps add up.

A band that changes shape goes down to 0 dB, where it does not change the
sound, changes shape there and goes up to the new gain. So importing,
replacing or removing a correction does not click. Without a correction,
the corrector lets the sound through untouched, sample for sample, and runs
no filter. With 10 bands it costs about 38 ns per sample on each channel
([measurement](VALIDATION.md#cost-of-processing-in-the-device)).

The hearing adjustment compares each tone the test found with a normal
ear's threshold at that frequency (ISO 389-7's free field, 500 Hz as
earphones measure it) and with the headphone correction's level there, since
the test plays without it. The mean of the two ears, less its median across
the tones, is the shape both ears share, and each ear's half of their
difference is its own; each follows NAL-R's 0.31 dB per dB past a dead zone
(10 dB for the shared shape, which also holds the headphones' own response,
2.5 dB for an ear's difference), and each ear's mean difference at 500 Hz,
1 kHz and 2 kHz adds 0.15 dB per dB past the same 2.5 dB. A tone either ear
did not confirm gets 0 dB in both, and a difference between the ears counts
up to 40 dB. The person's change by hand adds to each band, and each band
stays within ±20 dB. The six bells' own gains are solved so the summed curve
passes through those gains at the tones.

Both preamps drop by the same trim, so the highest point of either ear's
cascade, measured from 20 Hz to 20 kHz, stays where the headphone correction
alone had it, or at 0 dB without one. While any band boosts, BigLoud's
limiter plays with its ceiling at −1 dB or lower. The comparison on the
hearing page plays no hearing band, with the level the bands add over pink
noise, less the trim, on the preamps instead.

While the headphone correction plays, the profile plays without its own
equalizer curve on that output. The hearing adjustment does not change
that.

## Volume and protection (BigLoud)

The compressor raises the loudness: it squeezes the peaks and makes up the
gain (makeup). The makeup gain applies in full with the RMS level above
−40 dBFS and fades out below −50 dBFS, with a smooth transition between
the two. So silence, room noise and hiss do not rise with it.

On a microphone the compressor stays off and Even out runs in its place
(`bigloud:even`, 0 to 1). It brings a voice to one loudness, as a radio does,
in two parts:

- A ride follows the average of the last 6 s of voice and brings it to
  -18 LUFS: up by at most 36 dB at 40 dB/s, down by at most 18 dB at 60 dB/s.
  Words more than 4 dB louder than that average lower the gain at once, and
  become the new average after 3 s. Words more than 4 dB softer wait 2 s of
  voice, or half of what was heard while that is shorter, since they may be
  somebody farther away. It never follows a syllable: a gain that does flattens
  the voice and pumps.
- A compressor then takes 2.5:1 of what lies more than 4 dB over the target,
  with a 10 ms attack and a 200 ms release.

The voice ends near -21 LUFS on one channel, which plays from two speakers at
-18 LUFS, the loudness AES TD1008 gives speech. A share of 0.63, the middle of
the slider, already brings the voice all the way; more raises the ratio, up to
4:1. Where the automatic volume is on, `bigloud:ride` brings the voice all the
way whatever the share, and the share only presses its loud words.

A recording starts from the gain the last one ended with, by at most 15 dB up,
so its first words already play near their loudness.

Only a voiced sound moves the ride: one that repeats at 70 to 400 Hz, over
-65 LUFS and 10 dB over the noise between the words. Breaths, keys and pauses
keep the gain the voice had, and a lift never takes the noise past -50 LUFS. A
whisper alone is not raised. Somebody else speaking near the microphone is a
voice, and is raised like one once they speak alone for those 2 s.

The limiter looks 1.5 ms ahead and detects inter-sample peaks with 4×
oversampling (BS.1770-4). The output stays at the ceiling, within 0.1 dB,
and the limiter adds about 1.6 ms of latency (77 samples at 48 kHz).

The limiter's release (5 to 200 ms) is the time the gain takes to come back
after a peak. Shorter, the music sounds denser and louder, with the quiet
instruments further forward. Longer, it sounds cleaner: a held bass 6 dB
over the ceiling distorts 2.4 times less at 50 ms than at 10 ms (4.5 % THD
against 11 %). The profiles leave the limiter off, since holding the peaks
took the impact out of loud tracks; turned on, it plays at −1 dBTP with a
50 ms release. Bluetooth holds it on at −1.5 dBTP, where its codecs clip.

With the limiter off, as every profile but Bluetooth plays it, the sound is only
delayed, by the same 77 samples, and it goes past 0 dBFS when the source
does.

## Original sound

Original sound passes the sound through no module: the device has no chain,
and what the program plays reaches the card sample for sample, without
delay. On a Bluetooth device only BigLoud stays, with the compressor at 1:1
and the limiter on at −1.5 dBTP. It adds the limiter's 1.6 ms and nothing
else. The controls do not apply while the device is in Original sound.

| Profile | Delay BigSound adds, at 48 kHz |
|---|---|
| Original sound | none |
| Original sound on Bluetooth | 77 samples, 1.6 ms (the limiter) |
| Studio Reference and the other profiles | 176 samples, 3.7 ms (the HRTF direct sound and the limiter) |

Switching Original sound on or off takes the chain out of the device's
converter or puts it back, and the sound stops for about a tenth of a
second ([measurement](VALIDATION.md#original-sound)).
