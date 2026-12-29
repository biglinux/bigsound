//! Read-only, event-driven graph cache for the AGC control thread.
//! No capture, timer, subprocess or volume write occurs on this PipeWire loop.
//! Volume writes stay with WirePlumber (wpctl), preserving ALSA route/mixer
//! policy; the volume and mute WirePlumber leaves on each microphone are read
//! back from the node's `Props` here, as `wpctl get-volume` reports them.
use super::sources::{CHAIN_NODES, Source, is_virtual_source};
use crate::pipeline::{EC_CAPTURE_NODE_NAME, EC_SOURCE_NAME};
use bigsound_core::metadata::Capturing;
use pipewire as pw;
use pw::spa::{
    param::ParamType,
    pod::{Pod, Value, ValueArray},
};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// Keep listeners and proxies on their owning thread; drop the listener first.
type Metadata = (pw::metadata::MetadataListener, pw::metadata::Metadata);
type Followed = (pw::node::NodeListener, pw::node::Node);

#[derive(Default)]
struct State {
    ready: bool,
    cookie: Option<u32>,
    nodes: BTreeMap<u32, (Source, bool)>,
    links: BTreeMap<u32, (u32, u32)>,
    /// The programs linked to a source that record it now (see
    /// [`follow_recorder`]).
    recording: BTreeSet<u32>,
    defaults: BTreeMap<u32, Option<String>>,
    /// What each hardware source reports in its `Props`.
    volumes: BTreeMap<u32, Reading>,
    /// Each channel's part of the loudest one's `wpctl` fraction, for the
    /// hardware sources whose channels differ.
    balances: BTreeMap<u32, Vec<f32>>,
    /// The text of the `capturing` entry of BigSound's runtime metadata, by
    /// metadata id.
    capturing: BTreeMap<u32, String>,
    /// How many times `capturing` changed.
    capturing_revision: u64,
    /// The `node.name` of the microphone this watch actuates; the default
    /// microphone while `None`.
    target: Option<String>,
}

/// A source's volume, as its `Props` report it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Reading {
    /// The `wpctl` fraction of the loudest channel.
    pub(crate) volume: f32,
    pub(crate) muted: bool,
    /// The part of the volume, linear, PipeWire applies itself for what the
    /// hardware mixer lacks. Its converter does so after the filter graph it
    /// runs.
    pub(crate) software: f32,
    /// How many channels the volume holds.
    pub(crate) channels: usize,
}

/// Channels this close to the loudest one are level with it: `wpctl` writes
/// steps of a hundredth.
const EVEN_CHANNELS: f32 = 0.99;

/// The cache, and what wakes whoever waits on it.
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    on_change: Box<dyn Fn() + Send + Sync>,
}

impl Shared {
    fn touch(&self) {
        self.changed.notify_all();
        (self.on_change)();
    }
}
impl State {
    /// What the script's `capturing` text tells of microphone `name`.
    fn told(&self, name: &str) -> Option<Capturing> {
        let told = Capturing::parse(self.capturing.values().next()?);
        Capturing::of(&told, name).map(|(_, entry)| entry.clone())
    }

    fn named(&self, name: &str) -> Option<Source> {
        if !self.ready {
            return None;
        }
        let mut matches = self.nodes.values().filter(|(s, _)| s.node_name == name);
        let (source, _) = matches.next()?;
        if matches.next().is_some() || source.object_serial.is_none() {
            return None;
        }
        let mut source = source.clone();
        source.core_cookie = Some(self.cookie?);
        Some(source)
    }
    fn actuated(&self) -> Option<Source> {
        let name = match &self.target {
            Some(target) => target.as_str(),
            None if self.defaults.len() == 1 => self.defaults.values().next()?.as_deref()?,
            None => return None,
        };
        let source = self.named(name)?;
        self.nodes
            .get(&source.node_id)
            .filter(|(_, hardware)| *hardware)?;
        Some(source)
    }
    /// Whether a program records the actuated microphone, from it or from the
    /// canceler that takes it.
    fn has_consumer(&self) -> bool {
        let Some(microphone) = self.actuated() else {
            return false;
        };
        let name = |id: &u32| self.nodes.get(id).map(|(node, _)| node.node_name.as_str());
        let canceled = self.links.values().any(|(output, input)| {
            *output == microphone.node_id && name(input) == Some(EC_CAPTURE_NODE_NAME)
        });
        self.links.values().any(|(output, input)| {
            (*output == microphone.node_id || canceled && name(output) == Some(EC_SOURCE_NAME))
                && self.recording.contains(input)
        })
    }

    /// The program link `id` takes a source's sound to, no part of the chain.
    fn recorder_of(&self, id: u32) -> Option<u32> {
        let (output, input) = self.links.get(&id)?;
        let (source, hardware) = self.nodes.get(output)?;
        let (program, _) = self.nodes.get(input)?;
        ((*hardware || source.node_name == EC_SOURCE_NAME)
            && !CHAIN_NODES.contains(&program.node_name.as_str()))
        .then_some(*input)
    }
}

pub(crate) struct SourceWatch {
    shared: Arc<Shared>,
    stop: pw::channel::Sender<()>,
    worker: Option<JoinHandle<()>>,
}
impl SourceWatch {
    /// Connect and require the first complete reading within two seconds, for
    /// one-off users such as calibration, actuating the microphone named
    /// `microphone`, or the default one.
    pub(crate) fn start(microphone: Option<&str>) -> Result<Self, String> {
        let watch = Self::connect(|| {})?;
        let ready = watch.shared.state.lock().is_ok_and(|mut state| {
            state.target = microphone.map(str::to_owned);
            state.ready
        });
        if ready {
            Ok(watch)
        } else {
            Err("PipeWire graph initialization timed out or failed".into())
        }
    }

    /// A watch actuating `microphone` at `volume`, or `muted`, with no PipeWire
    /// behind it.
    #[cfg(test)]
    pub(crate) fn of_microphone(microphone: &Source, volume: f32, muted: bool) -> Self {
        let mut state = State {
            ready: true,
            cookie: microphone.core_cookie,
            target: Some(microphone.node_name.clone()),
            ..State::default()
        };
        state
            .nodes
            .insert(microphone.node_id, (microphone.clone(), true));
        let reading = Reading {
            volume,
            muted,
            software: 1.0,
            channels: 1,
        };
        state.volumes.insert(microphone.node_id, reading);
        Self {
            shared: Arc::new(Shared {
                state: Mutex::new(state),
                changed: Condvar::new(),
                on_change: Box::new(|| {}),
            }),
            stop: pw::channel::channel().0,
            worker: None,
        }
    }

    /// Whether the connection behind this watch is still being served.
    pub(crate) fn is_alive(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|worker| !worker.is_finished())
    }

    /// Connect for a daemon that keeps the watch, and give the first reading up
    /// to two seconds; a late reading is not a failure while connected.
    /// Reconnecting while WirePlumber starts stops it announcing `default` changes.
    /// `on_change` runs on the watch's thread after every change to the cache.
    pub(crate) fn connect(on_change: impl Fn() + Send + Sync + 'static) -> Result<Self, String> {
        let shared = Arc::new(Shared {
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
            on_change: Box::new(on_change),
        });
        let (stop, receiver) = pw::channel::channel();
        let worker_shared = shared.clone();
        let worker = thread::Builder::new()
            .name("agc-source-watch".into())
            .spawn(move || {
                // Also invalidates the cache on panic while unwinding this worker.
                struct Invalidate(Arc<Shared>);
                impl Drop for Invalidate {
                    fn drop(&mut self) {
                        if let Ok(mut s) = self.0.state.lock() {
                            s.ready = false;
                        }
                        self.0.touch();
                    }
                }
                let _guard = Invalidate(worker_shared.clone());
                if let Err(error) = serve(&worker_shared, receiver) {
                    log::debug!("AGC graph watch: {error}");
                }
            })
            .map_err(|e| e.to_string())?;
        let watch = Self {
            shared,
            stop,
            worker: Some(worker),
        };
        if watch
            .wait_for(Duration::from_secs(2), |s| s.ready.then_some(()))
            .is_none()
            && !watch.is_alive()
        {
            return Err("PipeWire graph initialization failed".into());
        }
        Ok(watch)
    }

    /// Block until `ready` holds for the cache or `timeout` passes, and return
    /// what it held. The worker wakes this on every change, and on exit.
    fn wait_for<T>(&self, timeout: Duration, ready: impl Fn(&State) -> Option<T>) -> Option<T> {
        let deadline = Instant::now() + timeout;
        let mut state = self.shared.state.lock().ok()?;
        loop {
            if let Some(found) = ready(&state) {
                return Some(found);
            }
            let left = deadline.checked_duration_since(Instant::now())?;
            if !self.is_alive() {
                return None;
            }
            state = self.shared.changed.wait_timeout(state, left).ok()?.0;
        }
    }

    /// The hardware microphone this watch actuates: the one it was started
    /// for, else the default one.
    pub(crate) fn actuated(&self) -> Option<Source> {
        self.shared.state.lock().ok()?.actuated()
    }

    /// What BigSound's WirePlumber script tells each microphone plays: the
    /// text of `capturing`, `None` while it tells none, and its revision.
    pub(crate) fn capturing(&self) -> (Option<String>, u64) {
        self.shared.state.lock().map_or((None, 0), |state| {
            let text = state.capturing.values().next().cloned();
            (text, state.capturing_revision)
        })
    }

    /// What BigSound's WirePlumber script tells of microphone `name`, a
    /// `node.name`, once `accept` takes it, and the revision of the text that
    /// told it; `None` when it did not within `timeout`.
    pub(crate) fn wait_told(
        &self,
        name: &str,
        timeout: Duration,
        accept: impl Fn(&Capturing) -> bool,
    ) -> Option<(Capturing, u64)> {
        self.wait_for(timeout, |state| {
            let told = state.told(name).filter(&accept)?;
            Some((told, state.capturing_revision))
        })
    }

    /// What BigSound's WirePlumber script tells of microphone `name` now, and
    /// the revision of the text that tells it.
    pub(crate) fn told(&self, name: &str) -> (Option<Capturing>, u64) {
        self.shared.state.lock().map_or((None, 0), |state| {
            (state.told(name), state.capturing_revision)
        })
    }

    /// The revision of `capturing`, which grows with every new text.
    pub(crate) fn capturing_revision(&self) -> u64 {
        self.shared
            .state
            .lock()
            .map_or(0, |state| state.capturing_revision)
    }

    /// What `source` reports, while it is still the actuated microphone of
    /// this graph generation.
    pub(crate) fn reading(&self, source: &Source) -> Option<Reading> {
        let state = self.shared.state.lock().ok()?;
        state
            .actuated()
            .filter(|current| source.same_generation(current))?;
        state.volumes.get(&source.node_id).copied()
    }

    /// Each channel's part of the loudest one, `None` while `source` reports
    /// them equal.
    pub(crate) fn balance(&self, source: &Source) -> Option<Vec<f32>> {
        let state = self.shared.state.lock().ok()?;
        state.balances.get(&source.node_id).cloned()
    }

    /// Wait up to `timeout` for `source` to report `volume`, after a write, and
    /// return what it reports by then.
    pub(crate) fn settled_volume(
        &self,
        source: &Source,
        volume: f32,
        timeout: Duration,
    ) -> Option<Reading> {
        self.wait_for(timeout, |state| {
            let reading = state.volumes.get(&source.node_id).copied()?;
            ((reading.volume - volume).abs() < 0.005 || reading.muted).then_some(reading)
        })
        .or_else(|| self.reading(source))
    }
    /// Wait up to `timeout` for `source` to report a volume: its `Props`
    /// arrive after the graph reading [`Self::start`] waits for.
    pub(crate) fn wait_for_volume(&self, source: &Source, timeout: Duration) {
        self.wait_for(timeout, |state| state.volumes.get(&source.node_id).copied());
    }
    pub(crate) fn is_current(&self, source: &Source) -> bool {
        self.actuated().is_some_and(|s| source.same_generation(&s))
    }
    /// The node to meter `hardware` through: itself, of the same generation,
    /// as its graph runs in its converter (or the canceler's that takes its
    /// recorders).
    pub(crate) fn meter_source(&self, hardware: &Source) -> Option<Source> {
        let state = self.shared.state.lock().ok()?;
        if !hardware.same_generation(&state.actuated()?) {
            return None;
        }
        state.named(&hardware.node_name)
    }
    pub(crate) fn has_consumer(&self) -> bool {
        self.shared.state.lock().is_ok_and(|s| s.has_consumer())
    }
}
impl Drop for SourceWatch {
    fn drop(&mut self) {
        let _ = self.stop.send(()); // one shutdown message; no periodic wake-up
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn serve(shared: &Arc<Shared>, stop: pw::channel::Receiver<()>) -> Result<(), String> {
    pw::init();
    let main_loop = pw::main_loop::MainLoopRc::new(None).map_err(|e| e.to_string())?;
    let _stop = stop.attach(main_loop.loop_(), {
        let quit = main_loop.downgrade();
        move |()| {
            if let Some(main_loop) = quit.upgrade() {
                main_loop.quit();
            }
        }
    });
    let context = pw::context::ContextRc::new(&main_loop, None).map_err(|e| e.to_string())?;
    let core = context.connect_rc(None).map_err(|e| e.to_string())?;
    let registry = core.get_registry_rc().map_err(|e| e.to_string())?;
    let boot = Rc::new(RefCell::new(None));
    let _core_listeners = watch_core(&core, &boot, shared, &main_loop);
    let binder = Binder {
        registry,
        core: core.clone(),
        boot: boot.clone(),
        metadata: Rc::new(RefCell::new(BTreeMap::new())),
        followed: Rc::new(RefCell::new(BTreeMap::new())),
    };
    let _registry = follow_registry(binder, shared, &main_loop);
    *boot.borrow_mut() = Some(core.sync(0).map_err(|e| e.to_string())?);
    main_loop.run();
    Ok(())
}

/// Keep the cache in step with the registry. A global that leaves the cached
/// view incomplete marks it not ready and quits the loop.
fn follow_registry(
    binder: Binder,
    shared: &Arc<Shared>,
    main_loop: &pw::main_loop::MainLoopRc,
) -> pw::registry::Listener {
    let registry = binder.registry.clone();
    let removed_meta = binder.metadata.clone();
    let removed_nodes = binder.followed.clone();
    let added = shared.clone();
    let removed = shared.clone();
    let quit = main_loop.downgrade();
    registry
        .add_listener_local()
        .global(move |global| {
            let Some(props) = global.props else { return };
            let Some(healthy) = binder.cache_global(global, props, &added) else {
                return;
            };
            if !healthy {
                if let Ok(mut s) = added.state.lock() {
                    s.ready = false;
                }
                if let Some(m) = quit.upgrade() {
                    m.quit();
                }
            }
            added.touch();
        })
        .global_remove(move |id| {
            if let Ok(mut s) = removed.state.lock() {
                s.nodes.remove(&id);
                s.links.remove(&id);
                s.recording.remove(&id);
                s.defaults.remove(&id);
                s.volumes.remove(&id);
                s.balances.remove(&id);
                if s.capturing.remove(&id).is_some() {
                    s.capturing_revision += 1;
                }
            }
            removed_meta.borrow_mut().remove(&id);
            removed_nodes.borrow_mut().remove(&id);
            removed.touch();
        })
        .register()
}

/// What the registry listener binds proxies with, and the proxies it keeps.
struct Binder {
    registry: pw::registry::RegistryRc,
    core: pw::core::CoreRc,
    boot: Rc<RefCell<Option<pw::spa::utils::result::AsyncSeq>>>,
    metadata: Rc<RefCell<BTreeMap<u32, Metadata>>>,
    followed: Rc<RefCell<BTreeMap<u32, Followed>>>,
}

impl Binder {
    /// Bind a metadata object and keep in the cache what `follow` takes from
    /// its key `wanted` on subject 0: the metadata's id and the value, `None`
    /// once the key is gone; `follow` says whether the cache changed. Returns
    /// false if binding or the follow-up sync fails, which leaves the cache
    /// incomplete. That sync completes after the metadata's initial
    /// properties, so a cache waiting on it is never ready without them.
    fn bind_metadata(
        &self,
        global: &pw::registry::GlobalObject<&pw::spa::utils::dict::DictRef>,
        shared: &Arc<Shared>,
        wanted: &'static str,
        follow: impl Fn(&mut State, u32, Option<&str>) -> bool + 'static,
    ) -> bool {
        let Ok(proxy) = self.registry.bind::<pw::metadata::Metadata, _>(global) else {
            return false;
        };
        let id = global.id;
        let owner = shared.clone();
        let listener = proxy
            .add_listener_local()
            .property(move |subject, key, _, value| {
                if subject == 0
                    && key.is_none_or(|key| key == wanted)
                    && let Ok(mut s) = owner.state.lock()
                    && follow(&mut s, id, key.and(value))
                {
                    drop(s);
                    owner.touch();
                }
                0
            })
            .register();
        self.metadata.borrow_mut().insert(id, (listener, proxy));
        let Ok(sequence) = self.core.sync(0) else {
            return false;
        };
        *self.boot.borrow_mut() = Some(sequence);
        true
    }

    /// Cache a new global and bind what it needs. Every branch answers the
    /// same question, whether the cached view is still whole; `None` when the
    /// cache is poisoned.
    fn cache_global(
        &self,
        global: &pw::registry::GlobalObject<&pw::spa::utils::dict::DictRef>,
        props: &pw::spa::utils::dict::DictRef,
        shared: &Arc<Shared>,
    ) -> Option<bool> {
        let mut s = shared.state.lock().ok()?;
        if global.type_ == pw::types::ObjectType::Node {
            let healthy = cache_node(&mut s, global.id, props);
            let hardware = s
                .nodes
                .get(&global.id)
                .is_some_and(|(_, hardware)| *hardware);
            drop(s); // never hold a cache mutex while binding a proxy
            if hardware {
                follow_volume(global, shared, &self.registry, &self.followed);
            }
            Some(healthy)
        } else if global.type_ == pw::types::ObjectType::Link {
            let healthy = cache_link(&mut s, global.id, props);
            let recorder = s.recorder_of(global.id);
            drop(s); // never hold a cache mutex while binding a proxy
            if let Some(recorder) = recorder
                && !self.followed.borrow().contains_key(&recorder)
            {
                follow_recorder(recorder, shared, &self.registry, &self.followed);
            }
            Some(healthy)
        } else if global.type_ == pw::types::ObjectType::Metadata
            && props.get("metadata.name") == Some("default")
        {
            if s.defaults.len() >= 8 {
                return Some(false);
            }
            s.defaults.insert(global.id, None);
            s.ready = false;
            drop(s); // never hold a cache mutex while binding a proxy
            Some(
                self.bind_metadata(global, shared, "default.audio.source", |s, id, value| {
                    s.defaults
                        .insert(id, value.and_then(bigsound_audio::metadata_name));
                    true
                }),
            )
        } else if global.type_ == pw::types::ObjectType::Metadata
            && props.get("metadata.name") == Some(bigsound_core::metadata::METADATA)
        {
            drop(s); // never hold a cache mutex while binding a proxy
            Some(self.bind_metadata(
                global,
                shared,
                bigsound_core::metadata::CAPTURING,
                follow_capturing,
            ))
        } else {
            Some(true)
        }
    }
}

/// Bind a hardware source and keep its volume and mute in the cache. A node
/// that cannot be bound simply has no reading, which readers treat as a failed
/// readback.
fn follow_volume(
    global: &pw::registry::GlobalObject<&pw::spa::utils::dict::DictRef>,
    shared: &Arc<Shared>,
    registry: &pw::registry::RegistryRc,
    store: &Rc<RefCell<BTreeMap<u32, Followed>>>,
) {
    let Ok(node) = registry.bind::<pw::node::Node, _>(global) else {
        return;
    };
    let id = global.id;
    let owner = shared.clone();
    let listener = node
        .add_listener_local()
        .param(move |_, kind, _, _, pod| {
            if kind != ParamType::Props {
                return;
            }
            let Some((reading, balance)) = pod.and_then(volume_reading) else {
                return;
            };
            if let Ok(mut s) = owner.state.lock() {
                s.volumes.insert(id, reading);
                match balance {
                    Some(balance) => s.balances.insert(id, balance),
                    None => s.balances.remove(&id),
                };
            }
            owner.touch();
        })
        .register();
    node.subscribe_params(&[ParamType::Props]);
    store.borrow_mut().insert(id, (listener, node));
}

/// Bind node `id`, linked to a source, and keep in the cache whether it
/// records: a paused program keeps its links and stops running, and a volume
/// meter, passive or marked so, would have the daemon hold the microphone open.
fn follow_recorder(
    id: u32,
    shared: &Arc<Shared>,
    registry: &pw::registry::RegistryRc,
    store: &Rc<RefCell<BTreeMap<u32, Followed>>>,
) {
    let global = pw::registry::GlobalObject {
        id,
        permissions: pw::permissions::PermissionFlags::empty(),
        type_: pw::types::ObjectType::Node,
        version: 0,
        props: None::<pw::properties::PropertiesBox>,
    };
    let Ok(node) = registry.bind::<pw::node::Node, _>(&global) else {
        return;
    };
    let owner = shared.clone();
    // An event of a state change alone carries no properties.
    let meter = Cell::new(false);
    let listener = node
        .add_listener_local()
        .info(move |info| {
            if info.change_mask().contains(pw::node::NodeChangeMask::PROPS) {
                let is_true = |key| {
                    info.props()
                        .and_then(|props| props.get(key))
                        .is_some_and(|value| value == "true")
                };
                meter.set(is_true("node.passive") || is_true("stream.monitor"));
            }
            let recording =
                info.as_raw().state == pw::sys::pw_node_state_PW_NODE_STATE_RUNNING && !meter.get();
            let changed = owner.state.lock().is_ok_and(|mut s| {
                if recording {
                    s.recording.insert(id)
                } else {
                    s.recording.remove(&id)
                }
            });
            if changed {
                owner.touch();
            }
        })
        .register();
    store.borrow_mut().insert(id, (listener, node));
}

/// What a source's `Props` say of its volume, and each channel's part of the
/// loudest one where they differ.
fn volume_reading(pod: &Pod) -> Option<(Reading, Option<Vec<f32>>)> {
    let Value::Object(object) = bigsound_audio::pod_value(pod.as_bytes())? else {
        return None;
    };
    let mut levels = Vec::new();
    let mut mute = None;
    let mut software = Vec::new();
    for property in object.properties {
        match (property.key, property.value) {
            (pw::spa::sys::SPA_PROP_channelVolumes, Value::ValueArray(ValueArray::Float(v))) => {
                levels = v;
            }
            (pw::spa::sys::SPA_PROP_softVolumes, Value::ValueArray(ValueArray::Float(v))) => {
                software = v;
            }
            (pw::spa::sys::SPA_PROP_mute, Value::Bool(muted)) => mute = Some(muted),
            _ => {}
        }
    }
    // `wpctl` shows the cube root of a channel's linear volume.
    for level in &mut levels {
        *level = level.max(0.0).cbrt();
    }
    let (loudest, volume) = levels
        .iter()
        .copied()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.total_cmp(b))
        .filter(|(_, volume)| volume.is_finite())?;
    let reading = Reading {
        volume,
        muted: mute?,
        software: software
            .get(loudest)
            .copied()
            .filter(|v| v.is_finite())
            .unwrap_or(1.0),
        channels: levels.len(),
    };
    let balance = (volume > 0.0)
        .then(|| {
            levels
                .iter()
                .map(|level| level / volume)
                .collect::<Vec<_>>()
        })
        .filter(|parts| parts.iter().any(|part| *part < EVEN_CHANNELS));
    Some((reading, balance))
}

/// Follow the core itself: its cookie identifies this graph generation, its
/// `done` for our boot sequence is what makes the cache readable, and any error
/// but a node gone before it was bound means a subscription failed, which
/// leaves the view incomplete.
fn watch_core(
    core: &pw::core::CoreRc,
    boot: &Rc<RefCell<Option<pw::spa::utils::result::AsyncSeq>>>,
    shared: &Arc<Shared>,
    main_loop: &pw::main_loop::MainLoopRc,
) -> (pw::core::Listener, bigsound_audio::CoreErrors) {
    let done_boot = boot.clone();
    let info_state = shared.clone();
    let done_state = shared.clone();
    let error_state = shared.clone();
    let quit = main_loop.downgrade();
    let listener = core
        .add_listener_local()
        .info(move |info| {
            if let Ok(mut s) = info_state.state.lock() {
                s.cookie = Some(info.cookie());
            }
        })
        .done(move |id, seq| {
            if id == pw::core::PW_ID_CORE
                && *done_boot.borrow() == Some(seq)
                && let Ok(mut s) = done_state.state.lock()
            {
                s.ready = true;
                drop(s);
                done_state.touch();
            }
        })
        .register();
    let errors = bigsound_audio::listen_core_errors(core, move |_, result, _| {
        if result == -libc::ENOENT {
            return; // its removal comes from the registry
        }
        // Any failed subscription makes our view incomplete: fail closed.
        if let Ok(mut s) = error_state.state.lock() {
            s.ready = false;
        }
        if let Some(main_loop) = quit.upgrade() {
            main_loop.quit();
        }
    });
    (listener, errors)
}

/// Cache one node global. Returns false when the cache already holds its cap:
/// a truncated view is a torn view, and the caller fails closed rather than
/// answering questions from half a graph.
fn cache_node(s: &mut State, id: u32, props: &pw::spa::utils::dict::DictRef) -> bool {
    if s.nodes.len() >= 4096 {
        return false;
    }
    let Some(name) = props
        .get("node.name")
        .filter(|n| !n.is_empty() && n.len() <= 4096)
    else {
        return true; // a node without a usable name is not an error, just not ours
    };
    let hardware = props.get("media.class") == Some("Audio/Source") && !is_virtual_source(name);
    s.nodes.insert(
        id,
        (
            Source {
                node_id: id,
                node_name: name.into(),
                description: props
                    .get("node.description")
                    .unwrap_or(name)
                    .chars()
                    .take(4096)
                    .collect(),
                object_serial: props
                    .get("object.serial")
                    .and_then(|v| v.parse::<u64>().ok())
                    .map(|n| n.to_string()),
                core_cookie: None,
            },
            hardware,
        ),
    );
    true
}

/// Cache one link global, under the same cap rule as `cache_node`.
fn cache_link(s: &mut State, id: u32, props: &pw::spa::utils::dict::DictRef) -> bool {
    if s.links.len() >= 16384 {
        return false;
    }
    let output = props.get("link.output.node").and_then(|n| n.parse().ok());
    let input = props.get("link.input.node").and_then(|n| n.parse().ok());
    if let (Some(output), Some(input)) = (output, input) {
        s.links.insert(id, (output, input));
    }
    true
}

/// Keep `told`, the `capturing` text of metadata `id` (`None` once it is
/// gone), and count it when it is new; whether it was.
fn follow_capturing(s: &mut State, id: u32, told: Option<&str>) -> bool {
    if s.capturing.get(&id).map(String::as_str) == told {
        return false;
    }
    match told {
        Some(text) => s.capturing.insert(id, text.to_owned()),
        None => s.capturing.remove(&id),
    };
    s.capturing_revision += 1;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    fn source(id: u32, name: &str) -> Source {
        Source {
            node_id: id,
            node_name: name.into(),
            description: name.into(),
            object_serial: Some(id.to_string()),
            core_cookie: None,
        }
    }
    #[test]
    fn cache_refuses_ambiguous_or_recycled_state() {
        let mut s = State {
            ready: true,
            cookie: Some(10),
            ..State::default()
        };
        s.nodes.insert(1, (source(1, "mic"), true));
        s.defaults.insert(2, Some("mic".into()));
        let before = s.actuated().unwrap();
        s.cookie = Some(11);
        assert!(!before.same_generation(&s.actuated().unwrap()));
        s.defaults.insert(3, Some("mic".into()));
        assert!(s.actuated().is_none());
        s.defaults.remove(&3);
        s.nodes.insert(4, (source(4, "mic"), true));
        assert!(s.actuated().is_none());
    }
    #[test]
    fn named_microphone_actuated_over_default() {
        let mut s = State {
            ready: true,
            cookie: Some(10),
            target: Some("usb".into()),
            ..State::default()
        };
        s.nodes.insert(1, (source(1, "mic"), true));
        s.defaults.insert(2, Some("mic".into()));
        assert!(s.actuated().is_none());
        s.nodes.insert(3, (source(3, "usb"), false));
        assert!(s.actuated().is_none());
        s.nodes.insert(3, (source(3, "usb"), true));
        assert_eq!(s.actuated().unwrap().node_id, 3);
        s.defaults.insert(4, Some("usb".into()));
        assert_eq!(s.actuated().unwrap().node_id, 3);
    }
    /// The rows: what is linked, which programs record, and whether that is
    /// somebody recording the default microphone.
    #[test]
    fn only_recorders_of_the_microphone_count() {
        const MIC: u32 = 1;
        const OTHER: u32 = 2;
        const METER: u32 = 3;
        const PROGRAM: u32 = 4;
        const EC_CAPTURE: u32 = 5;
        const EC_SOURCE: u32 = 6;
        type Row<'a> = (&'a str, &'a [(u32, u32)], &'a [u32], bool);
        let rows: [Row; 9] = [
            ("nothing linked", &[], &[], false),
            ("its own meter", &[(MIC, METER)], &[], false),
            (
                "a recorder",
                &[(MIC, METER), (MIC, PROGRAM)],
                &[PROGRAM],
                true,
            ),
            ("a meter or a paused one", &[(MIC, PROGRAM)], &[], false),
            (
                "another microphone's",
                &[(OTHER, PROGRAM)],
                &[PROGRAM],
                false,
            ),
            ("the canceler loaded", &[(MIC, EC_CAPTURE)], &[], false),
            (
                "through the canceler",
                &[(MIC, EC_CAPTURE), (EC_SOURCE, PROGRAM)],
                &[PROGRAM],
                true,
            ),
            (
                "paused behind the canceler",
                &[(MIC, EC_CAPTURE), (EC_SOURCE, PROGRAM)],
                &[],
                false,
            ),
            (
                "the canceler of another microphone",
                &[(OTHER, EC_CAPTURE), (EC_SOURCE, PROGRAM)],
                &[PROGRAM],
                false,
            ),
        ];
        for (what, links, recording, expected) in rows {
            let mut s = State {
                ready: true,
                cookie: Some(10),
                ..State::default()
            };
            for (id, name, hardware) in [
                (MIC, "alsa_input.mic", true),
                (OTHER, "alsa_input.other", true),
                (
                    METER,
                    crate::services::audio_monitor::METER_NODE_NAME,
                    false,
                ),
                (PROGRAM, "Firefox", false),
                (EC_CAPTURE, EC_CAPTURE_NODE_NAME, false),
                (EC_SOURCE, EC_SOURCE_NAME, false),
            ] {
                s.nodes.insert(id, (source(id, name), hardware));
            }
            s.defaults.insert(9, Some("alsa_input.mic".into()));
            s.links.extend((20..).zip(links.iter().copied()));
            s.recording.extend(recording);
            assert_eq!(s.has_consumer(), expected, "{what}");
            s.ready = false;
            assert!(!s.has_consumer(), "{what}, with half a graph");
        }
    }

    /// Guards: regression: a new `capturing` text left uncounted, the revision the level daemon
    /// reads its bounds again on.
    #[test]
    fn capturing_revision_counts_new_text() {
        let mut s = State::default();
        assert!(follow_capturing(&mut s, 7, Some("{}")));
        assert!(!follow_capturing(&mut s, 7, Some("{}")));
        assert!(follow_capturing(
            &mut s,
            7,
            Some(r#"{"mic":{"graph":"voice"}}"#)
        ));
        assert!(follow_capturing(&mut s, 7, None));
        assert!(!follow_capturing(&mut s, 7, None));
        assert_eq!((s.capturing_revision, s.capturing.len()), (3, 0));
    }

    /// What the script tells of one microphone, keyed by its name alone or
    /// with its Route, and nothing once its entry is gone.
    #[test]
    fn told_reads_one_microphone() {
        let mut s = State::default();
        assert_eq!(s.told("alsa_input.a"), None);
        let both = r#"{"alsa_input.a::mic": {"graph": "voice", "calibrating": true},
                      "alsa_input.b": {"graph": "original"}}"#;
        follow_capturing(&mut s, 7, Some(both));
        assert!(s.told("alsa_input.a").is_some_and(|told| told.calibrating));
        let b = s.told("alsa_input.b").expect("the second microphone");
        assert_eq!((b.graph.as_str(), b.calibrating), ("original", false));
        follow_capturing(
            &mut s,
            7,
            Some(r#"{"alsa_input.b": {"graph": "original"}}"#),
        );
        assert_eq!(s.told("alsa_input.a"), None);
    }
}
