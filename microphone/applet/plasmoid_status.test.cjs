// Exercise the applet's reading of its commands without a Plasma session.
const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { resolve } = require("node:path");
const { runInNewContext } = require("node:vm");
const { test } = require("node:test");

const applet = (file) => readFileSync(resolve(__dirname,
  "br.com.biglinux.micnoise/contents", file), "utf8");
const source = applet("ui/main.qml");
const Status = {};
runInNewContext(applet("code/status.js"), Status);

const microphone = (extra) => JSON.stringify({
  mic_enabled: true, output_enabled: false, audio_available: true,
  mic_running: true, output_running: false, ...extra,
});

test("a status that cannot be read is told apart from one that can", () => {
  assert.equal(Status.parseMicrophone("{broken"), null);
  assert.equal(Status.parseMicrophone("{}"), null);
  assert.equal(Status.parseMicrophone(microphone()).micEnabled, true);
});

test("the settings shown are those the status carries", () => {
  const state = Status.parseMicrophone(microphone({
    mic_own_settings: true,
    model_fallback: "voxlock-voice-missing",
    settings: {
      noise_reduction: { enabled: true, model: 11, strength: 0.75, only_my_voice: true },
      echo_cancel: { mode: "off" },
    },
  }));
  assert.equal(state.micRunning, true);
  assert.equal(state.model, "dfn3");
  assert.equal(state.intensity, 75);
  assert.equal(state.denoiserEnabled, true);
  assert.equal(state.onlyMyVoice, true);
  assert.equal(state.ownSettings, true);
  assert.equal(state.echo, "off");
  assert.equal(state.fallback, "voxlock-voice-missing");
});

// Warn on a mark that keeps a filter out, never on a microphone with
// nothing to filter: none in use, a Bluetooth one, or every filter off.
test("the applet warns on a fault, not on nothing to filter", () => {
  const attention = (extra) => Status.needsAttention(Status.parseMicrophone(microphone(extra)));
  assert.equal(attention({ mic_running: false, mic_fault: null }), false);
  assert.equal(attention({ mic_running: false, mic_fault: "spa_aec_gtcrn" }), true);
  assert.equal(attention({}), false);
  assert.equal(attention({ audio_available: false }), true);
  assert.equal(attention({ output_enabled: true }), true);
  assert.equal(attention({ output_enabled: true, output_running: true }), false);
});

// The exit statuses of docs/microphone/cli.md: 16 is a change saved
// that the microphones do not follow yet (EXIT_UNPUBLISHED).
test("each exit status of a change has its own outcome", () => {
  const outcomes = [0, 10, 11, 12, 15, 16, 1, 127].map((code) => Status.actionFailure(code));
  assert.deepEqual(outcomes,
    ["", "package", "slow", "record", "busy", "saved", "failed", "failed"]);
});

test("only my voice says what keeps it off", () => {
  const show = (extra) => Status.parseVoicePrint(JSON.stringify({
    installed: true, realtime: true, voice: true, ...extra,
  }));
  assert.equal(show({}), "ready");
  assert.equal(show({ installed: false }), "package");
  assert.equal(show({ realtime: false }), "slow");
  assert.equal(show({ voice: false }), "record");
  assert.equal(show({ realtime: null }), "unknown");
  assert.equal(Status.parseVoicePrint("{broken"), "unknown");
});

test("the output is shown only for a device BigSound processes", () => {
  const output = (extra) => Status.parseOutput(JSON.stringify({
    processing: true, device: "alsa_output.analog", device_description: "Speakers",
    profile: "BigSound", ...extra,
  }));
  assert.deepEqual({ ...output({}) },
    { processing: true, device: "Speakers", profile: "BigSound", keptOut: false });
  assert.equal(output({ kept_out: true }).keptOut, true);
  assert.equal(output({ device: "" }), null);
  assert.equal(Status.parseOutput("processing: on"), null);
});

test("a program is listed with what its switch shows", () => {
  const listed = (entry, filter = "running") => Status.parsePrograms(JSON.stringify({
    filter, programs: [{ program: "firefox", name: "Firefox", playing: true,
      cleaned: false, remembered: false, window_choice: false, ...entry }],
  }));
  const entry = (extra) => ({ ...listed(extra).programs[0] });
  assert.deepEqual(entry({}), { program: "firefox", name: "Firefox", playing: true,
    remembered: false, denoised: false, byWindow: false });
  // The saved choice, before the filter follows it and after it is forgotten.
  assert.equal(entry({ remembered: true }).denoised, true);
  assert.equal(entry({ cleaned: true }).denoised, false);
  // A sound chosen or refused in the window wins, and only the window changes it.
  assert.deepEqual(
    [entry({ cleaned: true, window_choice: true }).denoised,
      entry({ remembered: true, window_choice: true }).denoised,
      entry({ remembered: true, window_choice: true }).byWindow],
    [true, false, true]);
  assert.equal(listed({}).broken, false);
  assert.equal(listed({}, "fault").broken, true);
  assert.equal(Status.parsePrograms("filter: running"), null);
});

test("a program's change tells a filter that cannot follow from a refusal", () => {
  const on = { program: "firefox", enabled: true };
  const kept = [{ program: "firefox", remembered: true }];
  assert.equal(Status.programFailure(1, on, kept), "filter");
  // Refused before it was saved, such as past the limit of remembered programs.
  assert.equal(Status.programFailure(1, on, []), "failed");
  assert.equal(Status.programFailure(1, { ...on, enabled: false }, kept), "failed");
  assert.equal(Status.programFailure(16, on, kept), "filter");
  assert.equal(Status.programFailure(15, on, kept), "busy");
  assert.equal(Status.programFailure(0, on, kept), "");
});

// A program names itself: whatever it says stays one argument of the shell.
test("a program's name is one word of the shell", (t) => {
  const { spawnSync } = require("node:child_process");
  for (const name of ["firefox", "my app", "it's", "a'; echo injected; '", "$(echo no)", "`id`", "--help", "a\\b\""]) {
    const run = spawnSync("sh", ["-c", `printf %s ${Status.shellWord(name)}`], { encoding: "utf8" });
    assert.equal(run.stdout, name);
  }
});

test("the filter of what is heard says whether it takes noise out", () => {
  const state = (noise) => Status.parseMicrophone(microphone({
    settings: { output_filter: { noise_reduction: noise } },
  })).voiceDenoise;
  assert.equal(state({ enabled: true }), true);
  assert.equal(state({ enabled: false }), false);
});

// Every bundled profile reads on screen by the title BigSound's window gives it.
test("each bundled profile has a title", () => {
  const profiles = readFileSync(resolve(__dirname,
    "../../crates/core/src/profiles.rs"), "utf8");
  const bundled = profiles.match(/fn bundled_profile[\s\S]*?\n    \}\n/);
  assert.ok(bundled, "the bundled profiles must be found");
  const names = [...bundled[0].matchAll(/=> "([^"]+)"/g)].map((m) => m[1])
    .filter((name) => name !== "Studio Reference");
  const card = applet("ui/OutputCard.qml");
  for (const name of [...names, "original"])
    assert.ok(card.includes(`case "${name}":`), `no title for ${name}`);
});

// The watcher, run as the applet runs it, wakes for a file replaced through a
// temporary one and the lock touched, as every save does.
for (const [folder, saved] of [
  ["biglinux-microphone", "settings.json"],
  ["bigsound", "enabled"],
  ["bigsound", "device-controls.json"],
  ["bigsound", "microphone-chains.json"],
  ["bigsound", "voice-programs.json"],
]) {
  test(`the watcher reports a save of ${saved}`, { timeout: 10000 }, async (t) => {
    const { spawn, spawnSync } = require("node:child_process");
    const { mkdtempSync, mkdirSync, writeFileSync, renameSync, rmSync } = require("node:fs");
    const { tmpdir } = require("node:os");
    if (spawnSync("sh", ["-c", "command -v inotifywait"]).status !== 0) {
      t.skip("inotifywait is not installed");
      return;
    }
    const watch = source.match(/readonly property string watchCommand: ("(?:[^"\\]|\\.)*")/);
    assert.ok(watch, "the watch command must be found");
    const command = JSON.parse(watch[1]).replace(/^sh -c '/, "").replace(/'$/, "");
    const config = mkdtempSync(resolve(process.env.TMPDIR || tmpdir(), "applet-watch-"));
    t.after(() => rmSync(config, { recursive: true, force: true }));
    mkdirSync(resolve(config, "biglinux-microphone"));
    mkdirSync(resolve(config, "bigsound"));
    const dir = resolve(config, folder);
    const watcher = spawn("sh", ["-c", command], { env: { ...process.env, XDG_CONFIG_HOME: config } });
    t.after(() => watcher.kill());
    let printed = "";
    watcher.stdout.on("data", (chunk) => { printed += chunk; });
    const ended = new Promise((done) => watcher.on("exit", (code) => done(code)));
    await new Promise((done) => setTimeout(done, 500));
    writeFileSync(resolve(dir, ".lock"), "");
    writeFileSync(resolve(dir, `${saved}.tmp-1-0`), "{}");
    renameSync(resolve(dir, `${saved}.tmp-1-0`), resolve(dir, saved));
    let timer;
    const late = new Promise((done) => { timer = setTimeout(() => done("no event within 3 s"), 3000); });
    const code = await Promise.race([ended, late]);
    clearTimeout(timer);
    assert.equal(code, 0);
    assert.equal(printed.trim(), saved);
  });
}
