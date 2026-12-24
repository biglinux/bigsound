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
  mic_running: true, output_running: false, mic_state: "idle",
  canceller: { loaded: false, reason: "off", fault: null }, ...extra,
});

test("a status that cannot be read is told apart from one that can", () => {
  assert.equal(Status.parseMicrophone("{broken"), null);
  assert.equal(Status.parseMicrophone("{}"), null);
  assert.equal(Status.parseMicrophone(microphone()).micEnabled, true);
});

test("the status says what runs and what stands in for a model", () => {
  const state = Status.parseMicrophone(microphone({ model_fallback: "voxlock-voice-missing" }));
  assert.equal(state.micRunning, true);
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
  // WirePlumber without BigSound's scripts tells no canceler.
  assert.equal(attention({ canceller: null }), true);
});

test("a filter of what is heard that failed is not the microphone's", () => {
  const state = Status.parseMicrophone(microphone({ output_enabled: true }));
  assert.equal(Status.needsAttention(state), true);
  assert.equal(Status.micNeedsAttention(state), false);
});

test("a computer without a microphone is told apart from one unfiltered", () => {
  const present = (extra) => Status.parseMicrophone(microphone({ mic_running: false, ...extra })).micPresent;
  assert.equal(present({ mic_state: null }), false);
  assert.equal(present({}), true);
});

// The exit statuses of docs/microphone/cli.md: 16 is a change saved
// that the microphones do not follow yet (EXIT_UNPUBLISHED). 3 is bigsound's,
// a choice WirePlumber's scripts read only once restarted.
test("each exit status of a change has its own outcome", () => {
  const outcomes = [0, 3, 15, 16, 1, 127].map((code) => Status.actionFailure(code));
  assert.deepEqual(outcomes, ["", "outdated", "busy", "saved", "failed", "failed"]);
});

const heard = (programs, filter = "running") =>
  Status.parsePrograms(JSON.stringify({ filter, programs }));
const program = (name, streams, remembered = false) =>
  ({ program: name.toLowerCase(), name, remembered, streams });
const sound = (serial, cleaned = false, media = "") => ({ serial, cleaned, media });
const rows = (parsed) => Array.from(parsed.rows, (row) => ({ ...row }));

test("each sound a program plays has its own switch", () => {
  const listed = rows(heard([program("Brave", [sound(7, true), sound(9)])]));
  assert.deepEqual(listed.map((row) => [row.key, row.serial, row.number, row.denoised]),
    [["s:7", 7, 1, true], ["s:9", 9, 2, false]]);
  // "Always in Brave" is offered once, under its last sound, when one is clean.
  assert.deepEqual(listed.map((row) => row.offerAlways), [false, true]);
  assert.equal(rows(heard([program("Brave", [sound(7)])]))[0].offerAlways, false);
});

test("sounds that read differently are not numbered", () => {
  const listed = rows(heard([program("Firefox",
    [sound(1, false, "Lecture"), sound(2, false, "Song"), sound(3, false, "Song")])]));
  assert.deepEqual(listed.map((row) => [row.media, row.number]),
    [["Lecture", 0], ["Song", 1], ["Song", 2]]);
});

test("a remembered program that plays nothing can be forgotten", () => {
  const listed = rows(heard([program("Vlc", [], true), program("Zoom", [], false)]));
  assert.deepEqual(listed.map((row) => [row.key, row.serial, row.denoised, row.offerAlways]),
    [["p:vlc", -1, true, false]]);
});

test("what cannot be read is told apart, and only a whole number names a sound", () => {
  assert.equal(heard([]).broken, false);
  assert.equal(heard([], "fault").broken, true);
  assert.equal(Status.parsePrograms("filter: running"), null);
  const listed = rows(heard([program("Brave", [sound("1; echo"), sound(-1), sound(1.5), sound(4)])]));
  assert.deepEqual(listed.map((row) => row.serial), [4]);
});

test("a change tells a filter that cannot follow from a refusal", () => {
  const always = { program: "firefox", serial: -1, enabled: true, always: true };
  const kept = heard([program("Firefox", [sound(5)], true)]).programs;
  assert.equal(Status.programFailure(1, always, kept), "filter");
  // Refused before it was saved, such as past the limit of remembered programs.
  assert.equal(Status.programFailure(1, always, []), "failed");
  assert.equal(Status.programFailure(1, { ...always, enabled: false }, kept), "failed");
  assert.equal(Status.programFailure(16, always, kept), "filter");
  assert.equal(Status.programFailure(15, always, kept), "busy");
  assert.equal(Status.programFailure(0, always, kept), "");
});

test("a sound that ended before its change is not a failure", () => {
  const one = { program: "firefox", serial: 5, enabled: true, always: false };
  const playing = heard([program("Firefox", [sound(5)])]).programs;
  assert.equal(Status.programFailure(1, one, playing), "failed");
  assert.equal(Status.programFailure(1, one, []), "");
  // Nothing was read after it: the failure still shows.
  assert.equal(Status.programFailure(1, one, null), "failed");
});

test("a choice the running scripts cannot read asks for their restart", () => {
  const one = { program: "firefox", serial: 5, enabled: true, always: false };
  const always = { ...one, serial: -1, always: true };
  const playing = heard([program("Firefox", [sound(5)], true)]).programs;
  assert.equal(Status.programFailure(3, one, playing), "outdated");
  assert.equal(Status.programFailure(3, { ...always, enabled: false }, playing), "outdated");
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

// The watcher, run as the applet runs it, wakes for a file replaced through a
// temporary one and the lock touched, as every save does.
for (const [folder, saved] of [
  ["biglinux-microphone", "settings.json"],
  ["bigsound", "enabled"],
  ["bigsound", "device-controls.json"],
  ["bigsound", "microphone-chains.json"],
  ["bigsound", "voice-programs.json"],
  ["bigsound/faults", "1234-55d0"],
  ["bigsound/faults", "reset-1700000000123456789"],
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
    mkdirSync(resolve(config, "bigsound/faults"), { recursive: true });
    const dir = resolve(config, folder);
    const watcher = spawn("sh", ["-c", command], { env: { ...process.env, XDG_CONFIG_HOME: config, XDG_RUNTIME_DIR: config } });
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

// The controls wait for the answers counted in `awaited`: a read given up
// for a new one counts as one answer, not as the two asked for before.
test("a read that never answered leaves only the new one awaited", () => {
  const taken = ["read", "answered", "lose"].map((name) =>
    source.match(new RegExp(`^    function ${name}\\(.*?^    }`, "ms"))[0]).join("\n");
  let now = 0, released = 0;
  const executable = {
    connectedSources: [],
    exec(name) { this.connectedSources.push(name); },
    disconnectSource(name) { this.connectedSources = this.connectedSources.filter((each) => each !== name); },
  };
  const applet = {
    executable, Date: { now: () => now }, asked: {}, readAgain: {}, awaited: {},
    statusCommand: "status", programsCommand: "programs",
    release() { released += 1; },
  };
  runInNewContext(taken, applet);
  applet.read("status");
  now = 9000;
  applet.awaited = { status: applet.read("status") };
  assert.equal(applet.awaited.status, 2);
  now = 11000;
  assert.equal(applet.read("status"), 1);
  applet.answered("status");
  assert.equal(released, 1);
});
