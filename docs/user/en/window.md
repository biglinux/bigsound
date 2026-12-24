# The BigSound window

This guide goes through the window page by page: what each control shows
and what changes when you use it.

The window has two columns, always in view; its minimum width is 770 px. On
the left is the list of pages, each with its state below its name and, for
Listen and Speak, the volume at the end of the row:

| Page | The state shows | Example |
|---|---|---|
| Listen | where the sound plays, or in how many places | Laptop 72%, 2 places |
| Speak | the microphone in use | Internal microphone 100% |
| Programs | how many programs play, use the microphone and record sound | 2 playing · 1 on the microphone |
| Devices | how many sound cards and Bluetooth headphones are connected | 3 connected |

The window opens on **Listen**. When the sound service stops, or
WirePlumber restarts again and again, a banner at the top of every page
says so, with **Restart the sound service**; once restarting did not help,
**Ask an AI for help**. A plugin that failed is said in the banner of
Listen or Speak, with **Try again**, and the item of that page shows an
error icon in place of its own; a silence, such as the output muted, is
said on Listen's first card with the button that fixes it.

The main menu (☰, or `F10`) has **Save as profile…**, **Import
profile…**, **Export profile…** and **Restore defaults…**; then **Something
wrong with the sound?** and **Support report…**; and **Keyboard Shortcuts**
and **About BigSound**. Restore defaults… asks first and names what goes back
and what stays. Something wrong with the sound? opens "What is happening?",
which lists symptoms and what to do about each one; it is described in
[Troubleshooting](troubleshooting.md#what-is-happening). The report checks
the installation with `bigsound doctor` for whoever helps you; it is
described in [Report a problem](troubleshooting.md#report-a-problem). About
lists, under Credits, the projects that created the models of the voice
filters. The keyboard shortcuts are in the [README](../../../README.md#use).

`bigsound-app --page listen`, `speak`, `programs` or `devices` opens the
window on that page, or brings the window that is already open to it;
`--page help` opens "What is happening?".
`bigsound-app --input` does the same for **Speak**. The settings button of the
BigSound applet, in the Plasma system tray, opens the window.

Every number next to a slider accepts typing: click it, or reach it with
`Tab` and press `Enter`, type the value and confirm with `Enter`; `Esc`
gives up. The accepted range shows below ("From 0% to 200%"), and a number
out of it leaves the value as it was. A muted
volume says **Muted** in place of the percentage, in the warning color;
changing it takes the mute off. Changing an output's volume plays a short
click through it, so you hear how loud it is now; on BigDesktop the click
follows its own sound setting.

The mouse wheel over a slider scrolls the page, so that scrolling down a
page of volumes does not change what passes under the pointer. A slider
responds to the wheel only when it has the keyboard focus, after a click on
it or after you reach it with `Tab`. The arrow keys and screen readers
change the slider as usual.

The window opens at once and follows BigSound's settings without polling:
a change made from the terminal, or a device plugged in, shows as soon as
it happens. It needs no BigSound service, not even for **Voice**. If a
change fails, the window says why (another program changing the settings,
no sound device in use, WirePlumber without BigSound's configuration) and
the controls go back to what the settings keep.

## Listen

![Listen page: Speakers over the accent with Choose another, the pill and the level in blocks, the volume, Adjust to my hearing and Equalizer, Type of device and Night mode, Adjust to my taste and Settings of each output](../../../assets/screenshots/main-light.png)

Listen brings together where the sound plays and how it sounds. The first
card takes the form of Speak's: over the accent, the name of the output in
use with the model below it, and **Choose another**.

**Choose another** opens the list of outputs, each with its icon, name and
model; the one in use has the check mark. On a Bluetooth device the list
warns: "The sound arrives a little late, and the maximum volume is
limited". Choosing an output moves the sound to it. With two outputs or
more, the list ends in **Play on several places…**, which replaces the list
with check boxes, the output in use already checked. Each box applies as
soon as you check or uncheck it: with two or more checked, the sound plays
on all of them; with one, on that one alone. The last box checked cannot be
unchecked. If the output in use is unchecked, the first checked one becomes
the output in use.

With the sound in several places, the card says "2
places" (or however many there are) and their names, and shows a volume for
each place, each with its own processing. A note says the places may play a
little out of sync, with **Adjust the sync**, which shows **Fix the sync**,
from −200 to +200 ms: positive delays the other places, negative delays the
output in use. A sync already set shows at once. The sync stays saved for
the next time. A program you sent to an output in Programs stays on that
output only. The
[command line](command-line.md#play-on-more-than-one-place-at-once) says
how the delay between the outputs is measured.

**Settings of each output**, at the end of the page, opens
[Sound outputs](#sound-outputs-and-microphones), with each output's volume
of each side, connector, **Sync with the picture**, formats on HDMI and
corrections. The link of a TV in Devices opens the same page.

Below the name, a pill says whether the output plays: **Playing** with the
program that plays ("Playing • Firefox"), **Ready • Nothing playing**,
**Muted** or **No sound service**; beside it is the level in blocks, with
its scale in dB. The level reads the sound after the output volume and only
measures while the page is in view and something plays; a hidden or
minimized window measures nothing. With the sound near the maximum, the
card warns: "**Too loud: it may distort.** Turn it down here and up on the
receiver or the speaker."

Then comes the **Volume** of the output in use, with the mute button, and
under it **Adjust to my hearing** and **Equalizer**, which open their pages.
The sound test, which asks **Did you hear the sound?**, is in
[Sound outputs](#sound-outputs-and-microphones). On a Bluetooth device, a
line says: "Bluetooth: the maximum volume is limited and the sound arrives
a little late. To play or record live, use a cable."

When the computer sees why there is no sound, the card gives the reason on
one line, with a button that fixes it. The window checks, in this order,
what it already reads from the sound service:

| The card says | When | The button |
|---|---|---|
| No sound device found | there is no sound card or Bluetooth device that plays, and no card would give sound in another mode | **See the devices** opens Devices |
| No sound: the sound card … is off / only records now | there is no output, and the card's mode is the reason | **Check the sound card** leads to the button that fixes it in Cards to check |
| No sound: nothing is plugged in where … plays | the card says nothing is plugged in for the mode of the output in use, such as an HDMI port with no screen | **Check the sound card** |
| No sound: … is muted | the output in use is muted | **Unmute** |
| No sound: the volume is at 0% | the volume of the output in use is 0% | **Show the volume** puts the focus on the volume |
| … is muted | the only program that plays is muted | **Unmute** unmutes the program |
| … is at 0% | the only program that plays is at 0% | **See the program in Programs** opens Programs |

A default output that is neither a sound card nor a Bluetooth device, such
as a filter, is not checked. The line goes away as soon as the reason no
longer applies.


While a Bluetooth headset is the output in use and a program records its
microphone, the headset is in its call mode, which plays music muffled. The
card then says "The headset's microphone is in a call" with **Use …**, named
after another microphone: it becomes the microphone in use, the programs
recording the headset move to it, and the headset goes back to its mode for
music.

Right under it, a card says what BigSound optimizes the output for:
"Optimized for Laptop speakers", who chose it ("Chosen by BigSound" or
"Chosen by you") and what the type does. **Change** opens the list of
types: **Automatic** (named after the type it picks), Laptop speakers,
Headphones, Bluetooth speaker, TV or monitor, Speakers and **Original sound
(no enhancements)**, and the profiles you saved. While you chose the
type, **Back to automatic** gives the output Automatic's pick again. What each type does is in [Profiles](profiles.md).

An output BigSound does not recognize plays the original sound, and the
card asks **Speaker or headphones?** instead, with **Speaker**,
**Headphones** and **Other…**, which opens the same list; the answer stays
remembered for the device on that socket. Its row in
[Sound outputs](#sound-outputs-and-microphones) can also dismiss the
question.

After the card, **Night mode** lowers explosions and other sudden bursts while dialogue
stays in front: a peak stage at 4:1 above −12 dBFS, without makeup gain;
while it is on, the volume holds steady as if **Steady volume** were at A
lot or more.

**Original sound (no enhancements)** is how a device's enhancements are
turned off: "BigSound leaves the sound of this device alone; no delay". On
a Bluetooth device it says "No enhancements; only Bluetooth's protection
against distortion stays". Chosen, the card says "No enhancements:
night mode, equalizer and adjustments are off", Sound outputs marks its row
with **In use · Original sound**, and Night mode, **Adjust to my hearing**,
the **Equalizer** and Adjust to my taste are unavailable: BigSound refuses
to change them. Choose another type of device to adjust the sound again.
What Original sound does is in [Profiles](profiles.md#original-sound).

With the enhancements off for every device, from the command line
(`bigsound disable`) or an earlier version of BigSound, Listen says
**Enhancements are off** ("Every device plays the original sound"), with
**Turn on enhancements**. A banner at the top of the page says when
WirePlumber is without BigSound's configuration or a plugin failed, with
the button that fixes it; **Try again** clears a plugin's mark and loads
the processing again. The same banner appears when a marked plugin leaves
a microphone without its filters.

Last come **Adjust to my taste**, which opens the page described below, and
**Settings of each output**.

## Adjust to my taste

![Adjust to my taste: the output in use, Voices and volume, Bass, and Enveloping sound with its fine settings](../../../assets/screenshots/advanced-light.png)

The page is for the output in use, named at the top over **Everything at
normal** or what you changed, with **Back to normal**. Each sound appears
once, its amount first and its finer settings, closed, under it:

1. **Voices and volume**: **Make voices clearer** and **Steady volume**,
   which say their amount in words: **Off**, **A little**, **Medium** or
   **A lot**. Clearer voices raises the presence and air of voices, heard
   from A little on; steady volume brings one video or scene close to the
   volume of the next over a few seconds (a loudness leveler, EBU R128).
2. **Bass**, in words, which strengthens the bass the speaker plays and
   recreates what it cannot.
3. **Enveloping sound**: Off, Soft, Natural or Intense, with the line that
   says what the choice does and, on headphones, that
   [films and games in 5.1 or 7.1](profiles.md#films-and-games-in-51-and-71)
   play all around you; **Fine enveloping sound settings** hold the head
   model, **Amount** and **Speaker angle**.
4. **Equalizer**, which opens the [Equalizer](#equalizer).
5. **Stereo and protection**: **Stereo width** and **Clipping protection**;
   **Fine settings** hold **Output ceiling**, **Protection release** and
   **Input gain**.
6. **My profiles**: **Save as profile…** and **Saved profiles**, the page
   of the profiles you saved. A click on one plays it; each has a ⋮ menu,
   also opened with a right click, with Rename…, Export… and Delete. Delete
   asks first, because the profile's settings are lost and there is no way
   to undo it. **Import…** is at the top of that page.

The sliders with continuous values mark the value of the optimization in
use, and their number accepts typing.

## Speak

![Speak page: Internal microphone with Choose another over the accent, Ready and the level in blocks, Volume, Even out, the tiles Hear my voice, Adjust volume and Equalizer; then Reduce background noise with its intensity and voice detection, Reduce room echo and Only my voice](../../../assets/screenshots/speak-light.png)

Speak is the page of the microphone in use; its title is **Audio input**.
The first card shows the microphone's name, such as "Internal microphone",
with the model below it, over the accent color.

**Choose another** opens the
list of microphones, **Speak through**, each with its icon, name and model;
the one in use has the check mark. Choosing one starts recording from it.
With two microphones or more, the list ends in **Adjust each
microphone…**, which opens **Microphones**, where each one has its own
volume and settings (see [Microphones](#sound-outputs-and-microphones)).

Below the name, a pill says **Ready** with what the level means: "Good
level", "Low", "Almost too loud" or "Too loud", also while no program
records the microphone: Speak keeps it open to read it, and the system's
microphone indicator shows BigSound using it; or "Muted", "No input" or
"No sound service". Beside it the level lights up in blocks over a scale
from −30 to 0 dB. Then come:
- **Volume**, the microphone's volume.
- **Adjust the volume automatically**, the switch that is also in
  [the ⌄ of each microphone](#the--of-each-microphone). It works without
  **Reduce background noise** too: BigSound then takes the noise out only of
  what it listens to for finding your voice, not of what programs record.
- **Even out** (ⓘ): brings your voice to the ideal volume, as on the radio;
  at 0% it is off. A soft voice comes up and a loud one comes down in about
  a second, more as you raise the control, and your words keep their natural
  shape. Breaths and noises between them do not move it. Somebody
  speaking near the microphone is raised too: **Only my voice** keeps them
  out. While Even out is on, **Adjust the volume automatically** never takes
  the microphone past 100%, where the sound could distort.
- **Hear my voice**, which plays the microphone 2 s later on the output in
  use and turns into **Stop listening**. It stays on until you turn it off
  or close BigSound. Use headphones: through speakers, the sound goes back
  into the microphone.
- **Adjust volume**, which opens [Adjust volume](#adjust-volume).
- **Equalizer**, which opens the [voice's equalizer](#voice-equalizer).

Under the card, one card per filter:
- **Reduce background noise**, with a switch: on, "Removes fan, keyboard,
  traffic and room noise", and its tile takes the accent color; off, the
  microphone goes through untouched, for music or sound you want to
  record. While it runs, **Quality** chooses the AI model: **Light**,
  DeepFilterNet3 ("AI model DFN3: light on the processor"), or **High
  quality**, the 48 kHz DPDFNet-2, which removes more for some 5 times the
  processor. Either also silences the microphone while you do not speak,
  about 66 ms of delay in all. With the optional `voice-isolator-native`
  package and a processor with AVX2 and FMA, **Maximum**, the Inworld Voice
  Isolator ("AI model Voice Isolator: removes everything but your voice,
  using about 4 processor cores"), keeps the voice alone, quieter voices
  around it removed too, with about 140 ms of delay and no voice detection:
  the model itself silences the pauses. **Pause in silence**, off at first,
  lets it rest from a second after you stop speaking until you speak again,
  which saves processing and battery; a very quiet voice may be cut.
  **Maximum (GPU)** runs it on
  a graphics card with Vulkan 1.3 instead, using little of the processor,
  which must have F16C; it stays unavailable while no card here runs it.
  While the filter is off, a microphone set to Maximum plays Light's graph,
  which costs little. Turning it on turns the microphone filters
  on, if they were off. **Intensity** says how much of the noise goes;
  less keeps the voice more natural. **Voice
  detection**: "Mutes the sound while no one speaks. 1 keeps quiet voices;
  5 mutes more and may cut faint words." Changing the quality sets it to
  the level that suits the model: 3 on Light, 1 on High quality. With
  Light and one of its
  settings made on the command line (`dfn-snr-gate`, `dfn-post-filter` or
  `dfn-startup-mute`), a line says
  "Values set on the command line replace the recommended ones for the
  DFN3 model.", with **Back to default**.
- **Reduce room echo**: "Removes from the recording the sound you hear on
  speakers connected to the computer". Its menu holds **Automatic**, which
  removes it when the microphone can hear the speakers and not with
  headphones, **Always** and **Off**; a tag beside the title says what it
  does now: "People on the call do not hear their own voice back", "Off
  with headphones" or "Stopped".
- **Only my voice** (experimental), "Removes the voices of other people".
  It uses VoxLock (it learns from 3 s of your voice; about 36 ms of delay,
  one whole processor core), which removes the other voices but not the
  noise. It is independent of the noise filter: with the noise filter on, it
  cleans the sound first and VoxLock lets only your voice through; with it
  off, VoxLock runs alone.

With no settings of yours, Even out starts at 50%, Reduce background noise
on Light at 100% intensity, and Reduce room echo on Automatic.

### Only my voice

Only my voice needs the `voxlock-native` package and a computer that runs
VoxLock without delaying the sound. The window asks
`biglinux-microphone-cli voice-print show` about this each time Speak
appears and after you record or delete the voice; the first question after
you install or update the package measures the processor for a few seconds.
Without the package, the switch is unavailable and the line says "It needs
the voxlock-native package, which is not installed."; on a computer that is
too slow, "This computer is too slow to use it without delaying the voice.".

Turning Only my voice on without a recorded voice opens **Record your
voice**: read the text on the card aloud, alone. The meter shows the level,
the bar fills only while it hears a voice, up to 6 s of voice (20 s at
most), and the line below says "Listening to your voice…" or, in bold,
"Speak a little louder". **Cancel**, closing the dialog or closing the
window stop the recording and keep the voice there was. At the end, "Your
voice was recorded" turns Only my voice on, with **Done**, which closes, and
**Record again**. If it heard too little voice, or the recording failed,
the page says why, with **Try again**. The recording stays on this computer
only, in `~/.local/share/voxlock-native/voice.f32`. With a recorded voice,
the switch applies at once.

With Only my voice in use, **Record again** and **Delete my voice** appear
below it. Delete asks first ("Delete your voice?"): Only my voice turns off
on every microphone, and the voice is deleted. The noise filter stays as it
was.

If the package is removed or the voice disappears after you turned it on,
the microphone plays without Only my voice, with the noise filter chosen
alone, and the card says why: "Other voices get through: no voice is
recorded for Only my voice.", with **Record your voice**, or "Other voices
get through: Only my voice is not installed (the voxlock-native
package).".

When a plugin fails and takes the filters off the microphone in use, a
banner at the top of Speak says which one, as in Listen, with **Try
again**.

These controls change the filters the microphone in use plays: those of
every microphone, or its own, if it has them. In that case, the page says
"Only for …, which has filters of its own". Reduce room echo is every
microphone's.

### Voice equalizer

**Equalizer**, on Speak, opens the voice's: **Natural** ("Your voice as it
is", none of your own points), **Podcast** ("More body and presence, as on the
radio") or **Custom** ("Shaped by you in the equalizer"), and twelve points from −20 to +20 dB over the spectrum of what the
microphone records, with the same rules as the [Equalizer](#equalizer).

With Natural chosen, **Automatic tone**, on by default, corrects a boomy,
muffled or harsh sound. It learns from about one minute of your voice on each
microphone while programs record, ignoring quieter voices, and what it learned
plays from the next recording on: the tone never changes during one. It cuts
at most 6 dB, boosts at most 3 dB and leaves everything above 8 kHz alone. The
points show what plays; moving one makes the curve yours. It learns only on
microphones whose volume adjusts automatically.

### Enveloping sound's fine settings

They hold the head model, **Amount**, from 0 to 100% (50% by default),
which says how far the sound comes out of the head by mixing the direct
sound with that of the virtual speakers, and the **Speaker angle** of the
virtual speakers. Speaker angle stops only at the measured angles and shows
the angle in degrees ("47°"). The angle applies when you release the slider, or
half a second after the last arrow key; a typed angle goes to the nearest
measured angle. While the sound loads at the new angle, about 1 second, a
spinner turns next to the number. With depth on Off, the two
sliders are unavailable and the group says they apply with Soft, Natural
or Intense. What each one does to the sound is in
[Profiles](profiles.md#depth).

## Equalizer

**Equalizer**, in Adjust to my taste, opens this page. Twelve points, from
32 Hz to 16 kHz, each from −20 to +20 dB, over the curve they make and the
live spectrum of the sound that comes out, already equalized. The curve
passes through each point: neighbors do not add up, and the lowest and the
highest points are shelves. Drag a point to move its frequency and gain, or
choose it and type its frequency, gain and width. A point moved past what
the curve can reach with its neighbors where they are stops at the farthest
it reaches, and the caption says the neighbors limit it: move them too to
take it further. The curve is computed with the same filters that play the
sound, and the caption says its range.

**Curve** plays **Standard**, the profile's, **Flat**, or **Custom**, the
last one you shaped, which stays kept while another plays. Flat shows
only while Standard is not flat already, as with a profile of yours. **Automatic
volume** lowers the sound as much as the points raise it, so a boost
changes the tone and not the loudness.

Where the sound gets too loud at a frequency the points raise, a line says
so and **Lower these points** lowers them; **Undo** brings them back.

**Correct my headphones**, at the end of the Equalizer while the output in
use may have headphones on it (not a laptop's speakers or a screen), plays
on it the correction for your headphone model. On [autoeq.app](https://autoeq.app), choose the model and
the **Equalizer APO (ParametricEQ)** format, and download the
`ParametricEQ.txt`; then use **Import…** and choose the file. The line says
what applies, such as "Correction for Sennheiser HD 600 applied · 10
filters". The switch turns the correction off without forgetting it,
**Replace…** imports another and the trash can removes it. BigSound neither
downloads nor ships corrections: the file is the one you chose.

BigSound reads from the file the `Preamp` line and up to 10 `PK`, `LSC`
and `HSC` filters (`LS` and `HS` with Q), each with `Fc` from 10 Hz to
20 kHz, `Gain` from −20 to 20 dB and `Q` from 0.1 to 10, and the preamp
from −30 to 12 dB; comment lines and `OFF` filters do not count. A file
with anything else (another filter type, `Channel`, `Include`, a value out
of range, more than 10 filters, more than 64 KiB) is refused whole, with
the line and the reason.

While the correction plays, the profile stops playing its own equalizer
curve on this output: the curve of the Headphones profile is for headphones
in general, and the file already corrects this pair. The bands you changed
on this output still apply. When the correction is off or removed, the
curve comes back.

## Programs

![Programs page: the cards of a game, of a radio with the cover art and the track that plays, and of Computer alerts, and that of a recorder](../../../assets/screenshots/programs-light.png)

**Playing** has one card per program that plays, in the order they
started, and **Computer alerts** at the end. **Recording** appears when a
program records, with one card for each. With nothing playing or recording,
the page shows the **Nothing playing** card, and Computer alerts stays
below it. In the sidebar, Programs says how many play and how many record:
"2 playing · 1 on the microphone".

A Playing card has, on its first line:

- the program's icon and name, and next to the name what it plays;
- below the name, the meter of its sound with the level word ("Good level",
  "Too loud"), "Silent" when nothing sounds and "Muted" when the program is
  muted;
- the mute and the volume with the percentage.

And on the second:

- **Playing on: Speakers**, which opens the menu of where the program
  plays. The menu starts with "Always the device in use (now …)", the
  default.
- The media player buttons, when one matches the program (see below).
- **Voice**, which turns the voice filter on for that program only;
  with it on, **Turn on every time in this program** appears (see
  [Voice in programs](clearer-voice.md)).
- **Volume of each side** (or **Volume of each channel**), on a sound with
  two sides or more: shows a volume for each side, with the percentage that
  accepts typing. The card's volume keeps the difference between the sides.

In a narrow window the volume moves to a line of its own, below the name.

The **Computer alerts** card is the volume every alert and notification
sound starts with. Its meter shows the alert that plays.

The card of a program that records has its name, what it hears ("Listening
to Internal microphone" or "Recording what plays on Speakers"), the red dot
with "Using the microphone" or "Recording sound" and the meter of the sound it receives. Below:

- **Record from**, with the microphones and "What plays on …" for each
  output; with processing on, that choice says "(without BigSound's
  enhancements)", because the recording receives the sound before
  processing. The output in use that plays the Original sound has no such
  note: whoever records it hears what it plays.
- **Volume of this recording**, with the mute, which says how much the
  program hears of you or of what plays.
- **Volume of each side**, as on the Playing cards.

When a media player (MPRIS) matches the program, the card uses what the
player says:

- Next to the name appear the title, the artist and the album, the parts
  the player reports, and "· Paused" when paused. A long text ends in "…";
  resting the pointer on it shows the whole text.
- In place of the icon appears the album cover, when the player points to a
  file on the computer. A cover on the internet is not downloaded: the card
  keeps the program's icon.
- When the program presents itself only with the executable's name, the
  card uses the name and icon the player gives itself.
- The open card has the previous track, play or pause, and next track
  buttons. Previous and next appear when the player has a list to go
  through, and are grayed out when there is no track to go to.

Without a player, the card shows next to the name the title the program
itself gives the sound, when it gives one.

## Sound outputs and Microphones

These pages do what pavucontrol does. Every volume is the same row: the
device's name and detail, "In use", the tools and, below, the mute, the
slider from 0 to 200% with a mark at 100% and the sound level inside it.
The number accepts typing, and its tooltip shows the value in dB; the
slider's tooltip shows the peak of the incoming sound, in dBFS ("Peak:
−12.3 dBFS"). Above 100%, the note "Above 100%, the sound may distort."
leads to **Clipping protection**.

On an input, and on the output in use when it plays the Original sound or
with **Clipping protection** off, the row shows **Reached full scale** as
soon as the sound reaches the maximum (0 dBFS), which is when it distorts:
"The sound is distorting; turn the volume down". The mark stays until you
click it. With the protection on, as Bluetooth outputs always have it, it
does not appear: BigSound's limiter holds the sound below the maximum.

On an input a program records, a line below the volume says what the level
means, with the words of the Speak meter: "No sound" up to −60 dBFS, "Low"
up to −42 dBFS, "Good level" up to −6 dBFS, "Almost too loud" up to
−3 dBFS and, above that, "Too loud". The level it reads falls slowly after
each peak, so the word does not change between one syllable and the next.
When muted, or when no one records anymore, the line goes away.

**Sound outputs** lists the outputs in the system's order; Configure shows
one of them alone, as its page:

- The radio button, or the name, puts an output in use without moving it.
- **Test the sound**, on the row of the output in use, "Plays a short
  sound, at a moderate volume": one second of 440 Hz at −20 dBFS, which goes
  through the processing and the output volume. Then the row asks **Did you
  hear the sound?**, with **Yes** and **No**. **No** gives the reason the
  window sees, with the button that fixes it (the same list as on the first
  card of Listen); if it sees none, it says the computer is playing on that
  output and at what volume, and asks you to check that the TV, the speaker
  or the headphones are on with their volume up, with **Try another
  device**, which opens **Choose another** in Listen.
- **More settings** opens, first, on every device but a Bluetooth one,
  **Name**: type what you want to call the device and press `Enter`. Every program shows that name once the sound
  service restarts, which the window asks about first; **Original name**
  gives the device its own name back. Then comes **Volume of each side** (on
  a two-channel device) or **Volume of each speaker** (on one with more channels, such as
  5.1); a one-channel device has no such part. When on, it gives a volume
  to each channel of the current profile, and on an output each channel has
  **Test**: a one-second sound on that channel only, which goes through the
  processing. On an input with more than two channels it is called
  **Volume of each channel**. Then come the connector, **Sync with the
  picture**, which delays or advances the sound from −500 to 500 ms, and,
  on HDMI or S/PDIF, the formats the device decodes. Below, read only, the
  **Format in use**, in which PipeWire opened the device, such as "2
  channels, 48 kHz, S32LE"; a device no one uses stays suspended and shows
  "none, nothing playing". Microphones has the same line.
- On the output in use, unless it is built-in speakers or a screen, **More
  settings** also has **Adjust to my hearing**, described below.
- An output BigSound does not recognize asks "Speaker or headphones?".
- Play on several places is in the output list, in [Listen](#listen).

**Adjust to my hearing** opens a page that tunes the sound of the output in
use for each ear. Before a test it says what the test does, and **Start the
test** opens it. With the headphones on, you first change the volume until a
beep in both ears is quiet but easy to hear, and then leave the volume alone.
Beeps of three short pulses then rise in one ear, then in the other, at six
pitches (1, 2, 4 and 8 kHz, then 500 and 250 Hz); press **Heard**, or the
space bar, as soon as you hear one. Each pitch is found twice: the beep rises
in 5 dB steps until you press, drops 10 dB and rises again in 2 dB steps, and
when the two answers differ a third one decides. The first ear takes 1 kHz
once more to check. The beeps play from −80 to −20 dBFS, and nothing is kept
until **Use this adjustment**.

Each ear's six bands then follow how each pitch compares with what a normal
ear hears there and with the other ear, at the slopes of NAL-R, a rule hearing
aids are fitted with: an ear that hears a pitch less gets more of it, and two
ears that both hear like a normal ear get nothing. A pitch an ear did not
hear, or whose answers differed, is named, and you can test only that pitch
again. Both ears go down together so that nothing plays louder than the
headphones played before, and while the adjustment raises any band, the
limiter holds the peaks 1 dB under full scale.

The page then has a switch that plays the adjustment or keeps it without
playing it; **Compare**, which switches between the sound with and without
it at the same loudness; and one graph per ear, where touching a point
raises or lowers it 1 dB per press, within ±20 dB, and **Back to the test's
value** undoes that. **Test this sound again**, **Take the whole test again**
and **Remove the adjustment** come last.

During the test the output plays without BigSound's effects and without the
headphone correction, so each beep reaches one ear as the headphones play
it. Changing the volume pauses the test and puts the test's volume back;
changing the output in use or the connector stops it, because the levels no
longer compare. The result stays saved for that output and connector. This
is not a medical exam: the test balances what each ear hears with these
headphones and does not measure your hearing.

No correction plays on Original sound or with processing off.

**Microphones**, from **Adjust each microphone…** in Speak's Choose another, lists the inputs with the same
controls:

- Bluetooth headphones that play music have their microphone off so the
  music plays better; it appears below the inputs, as "Microphone of …",
  with **Use this microphone**, which puts the headphones in conversation
  mode.
- The ⌄ of each microphone handles the volume for your voice and the
  filters of that microphone only; it is described in
  [The microphone filters](#the-microphone-filters).
- **The sound that plays, for recording** has one row per output. Its
  volume and mute apply only to whoever records that output, and the row
  says who records it now. Whoever records an output receives the sound
  before BigSound: with processing on, the row says "without BigSound's
  enhancements", except on the output in use that plays the Original sound.

**Cards to check** appears above the list, in Sound outputs and in
Microphones, when the profile of a card is the reason it gives no sound
there, or gives worse sound than it could; also with the list empty. Each
line gives the card and the cause, and **Turn on** or **Use** switches the
card to the profile that fixes it. The change applies at once and you can
undo it in [Devices](#devices); the line goes away when PipeWire shows the
new profile. The causes and the choice of profile are in
[Troubleshooting](troubleshooting.md#no-sound-on-an-output-or-input).

The sound level is measured only on the rows of the page in view, on an
output that plays or on an input a program records. With the window hidden
or minimized, or on another page, nothing is measured.

## Devices

![Devices page: the cards of TV or monitor, internal audio, Bluetooth headphones with the codec and the microphone switch, and Connect Bluetooth headphones](../../../assets/screenshots/devices-light.png)

Whoever arrives from **Didn't find your device?**, at the end of the list
of **Choose another** on Listen or Speak, sees at the top, above the cards,
**Looking for a microphone?** or **Looking for where the sound plays?**. When
a card has a mode that would give the device, the note names the card and
the mode ("On “Bluetooth headphones”, choose “Listening and speaking” in Mode
of this device.") and the focus goes to that card's mode. With none, it says
to plug the device in or turn it on, and the focus goes to **Connect
Bluetooth headphones…**. A screen reader reads the note on arrival, and the
note goes away when you leave Devices.

Devices shows one card for each sound card and each Bluetooth headphone or
speaker, in two columns, or in one with the window below 840 px. The
sidebar item counts the cards: "3 connected", "1 connected" or "None
connected".

Each card has the icon, the name and, below it, the model: the chip of an
internal card ("Realtek ALC257"), the name of a Bluetooth device
("WH-1000XM4") or, on a video output, the screen and the connector
("AVR-X1700H · HDMI / DisplayPort"). **Mode of this device** decides which
outputs and inputs the card offers. The modes are named by their use, with
the technical name below in the list: first **Off**, then the modes with a
microphone, then the ones that only play and, last, **Separate channels
(advanced)**. On a Bluetooth device, **Listening and speaking** and
**Listening only**. On the other cards, the name says what the output plays
and what the input records: **Sound and microphone**, or **Headphones and
microphone** on a USB microphone, webcam or headset, whose output is the
headphone one; **Sound only, no microphone**; **Only microphone, nothing
plays**; **5.1 speakers** and **7.1 speakers**; **Digital stereo output**
and **5.1 surround for a receiver**; on a video output, **Stereo** and
**5.1 surround**, and **Stereo, output 2** on the card's second output. A
mode with no known name shows its technical name. The digital modes the
system makes up for USB microphones, webcams and headsets, which have no
digital connector, do not appear. A mode the card cannot use now appears
grayed out in the list, with "(unavailable)", and cannot be chosen.

- On a Bluetooth device, a line below the mode says what it costs: "Better
  sound; the headphones' microphone stays off" on Listening only, and "For calls; the sound loses
  quality" on Listening and speaking.
- When the mode in use has no microphone and no other device has one, the
  card warns "This mode has no microphone: your voice does not reach
  calls." and offers the mode with a microphone ("Use Sound and
  microphone"). Only one card warns, and a wired card comes before the
  Bluetooth headphones, whose microphone makes the music worse.
- If the mode in use has become unavailable, the card warns: "This mode is
  not available now. Turn on the TV or the receiver and check the HDMI
  cable." On a Bluetooth device the warning says to connect the headphones
  again, and on the other cards to check the cable; in both cases, or to
  choose another mode.
- On a TV or monitor with an output, **Receiver formats and speaker test,
  in Sound outputs** opens More settings for that output.
- On a Bluetooth device, **Wireless sound quality (codec)** chooses among
  the codecs the headphones accept in the mode in use, each with what it
  does below its name ("Standard: works with every headphone", "Voice in
  calls, good"); Opus, which only works between two computers with
  PipeWire, does not appear. **Turn on the headset's microphone by itself**
  (`bluetooth.autoswitch-to-headset-profile`, from WirePlumber) moves the
  headphones to Listening and speaking "When a program asks for it". There
  is only one switch: with more than one pair of Bluetooth headphones, each
  card shows it and the line says "on every Bluetooth headset". Without
  Bluetooth headphones with a microphone connected, it does not appear.

The last card, **Connect Bluetooth headphones…**, "Opens the system's
Bluetooth": the BigDesktop settings there and, elsewhere, the Plasma
Bluetooth module, Blueman or the GNOME panel, whichever is installed first. Without any of them, the card does not
appear.

With no sound card and no Bluetooth device, the page shows **No sound
device**, "The computer found no sound card, speaker or headphones. Connect
speakers, headphones or Bluetooth headphones.", with the same Bluetooth
button.

Below the cards, **All outputs in mono** (`node.features.audio.mono`, from
WirePlumber) makes both sides play the same sound, useful for people who
hear with one ear only.

## The microphone filters

The microphone filter cleans the voice before any program records it. It
appears in two places: in [Speak](#speak), with the filters the microphone
in use plays, and in the ⌄ of each microphone, in Microphones, with the
volume for your voice, **Listen to the microphone** and the filters of that
microphone only. The settings live in `~/.config/biglinux-microphone`, the
same ones the tray applet and `biglinux-microphone-cli` change.

### The ⌄ of each microphone

After the connector, the ⌄ of a microphone has:

- **Adjust the volume automatically**, on from the start: while a program
  records, the volume follows the voice nearest the microphone, and quieter
  voices, such as a colleague at another desk, barely raise it. Nothing
  needs to be measured first. If you change the volume yourself, it waits
  3 s and adjusts to your voice again. If you turn down the gain knob on the
  microphone itself, it recognizes your voice and makes up for it after some
  seconds of speech, usually within half a minute. Turned off, "The volume stays where
  you leave it". A microphone in a pro-audio mode starts with it off.
  Somebody talking as loud and as near as you is taken for you: for that,
  use **Only my voice**.
- **Keep the volume between two limits**, for whoever wants to bound it:
  the volume stays between **Minimum volume (%)** and **Maximum volume
  (%)**, from 0 to 300%. When you turn it on, the limits start 20 points
  below and above the current volume; **Apply volume limits** saves the
  ones you change. **Even out** comes first, since another volume would undo
  what it does: while it is on, a limit above 100% counts as 100%, and a
  microphone with no volume control of its own stays at 100% whatever the
  limits. Only the microphone in use is followed: on another one,
  the line says "while in use".
- **Volume for your voice**, which says whether the volume has already been
  adjusted for your voice, with **Adjust volume**. With the automatic
  volume on, measuring is optional: it only makes the volume start right.
  With the microphone muted, the button is unavailable.
- **Listen to the microphone**, which plays the microphone 2 s later on the
  output in use, so you hear how it sounds. Use headphones: through
  speakers, the sound goes back into the microphone. It stops when you turn
  it off, when the microphone goes away or when the window closes; if it
  stops by itself, the line says why ("Stopped: …").
- **Filters of this microphone**: **Noise filter**, **Quality** (Light,
  High quality or, where it runs, Maximum, on the processor or on the graphics card), **Intensity**, **Only my voice**, which asks for and
  records the voice as in [Speak](#only-my-voice), and **More filters**, with **Even
  out loud and quiet speech** and the **Equalizer** with **Adjust equalizer**. The microphone follows the
  filters of every microphone until you change a filter here: the change
  gives it filters of its own, which start from those of every microphone,
  and Speak then changes its own. The line says which applies ("Follows the
  filters of every microphone" or "This microphone's own settings"), and
  **Back to default** makes the microphone follow those of every microphone
  again. A note says when the microphone records another way: "The filters
  run after echo cancellation", "Records without filters" or the failure
  that left it without filters. On a microphone the filters cannot reach,
  such as one in a pro-audio mode, the line says "BigSound's filters do not
  reach this microphone".

### Adjust volume

**Adjust volume** measures your voice and sets the volume of that
microphone. Click **Start** and keep talking, at your usual loudness and
distance, until the bar fills. The first quarter sets the volume, once it
heard at least 3 seconds of voice and the volume has reached it; the rest
learns the timbre of your voice, up to 20 seconds of speech in all. During the
measurement the microphone plays only the noise filter, at High quality and
100%, and its voice detector silences everything else, even where the
microphone's filters are off, so only your voice sets the volume. **Even
out**, the equalizer and the other filters change the sound after it, so
they stay off until the microphone goes back to its settings at the end. The volume never goes up while your
voice already reads loud, and it ends with the loudest moments of your
voice at "Good level" on the meter. On a microphone BigSound's filters do
not reach, the dialog says so while it listens, and other sounds can move
the volume too. Then "Your microphone is adjusted"
appears, with **Done** and **Adjust again**. If the measurement did not hear
a voice, or heard less than 3 seconds of it in 20 seconds, BigSound tries to
put the volume back to what it was, and "I could not adjust the microphone"
appears, with the reason and **Try again**. **Cancel**, or closing the dialog,
stops the measurement and tries to restore the earlier volume and settings.
Once the volume is set, the button reads **Finish now**: it, or closing the
dialog, keeps the volume and saves no timbre.

The timbre is how [the automatic volume](#the--of-each-microphone) tells
your voice from another when you turn the microphone itself down. It is 18
numbers for each microphone, how strong your voice is on average from its
lowest to its highest tones: no recording, and nothing of what you say.
BigSound keeps it, with the tone **Automatic tone** learned, in
`~/.local/state/biglinux-microphone/voice-curves.json` (under
`$XDG_STATE_HOME` where that is set), which only your user account can read. It stays on this computer and is not sent anywhere.
Without **Adjust volume**, the automatic volume, whose switch names the file
too, learns the same summary from the nearest voice while a program records,
whoever is speaking. Once **Adjust volume** has saved yours, only speech
like it refines it. To forget it, delete the file while no program records.

## The tray applet

The **BigSound** applet, in the Plasma system tray, keeps the everyday
switches one click away. A middle click on its icon turns the microphone
filter on or off without opening it, and the icon stays in the tray while
everything is off. The settings button at the top of the
applet opens this window, where every other setting is.

- **Microphone filter**: the filter's main switch.
- **Remove noise from what you hear**: each sound that plays now, with its own
  switch, as on **Programs**: two tabs of a browser are two sounds, numbered
  when the browser does not name them. A switch there lasts until the sound
  ends. **Always in** the program cleans its sounds from now on, next times
  too: clear it to stop. Turning one sound off does not stop the next ones.
  Programs chosen before that play nothing are listed too, to forget them. Only
  voices are kept, so use it for calls, classes and videos, not for music or
  games.
