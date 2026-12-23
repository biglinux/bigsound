-- BigSound microphone filter
--
-- Keep libpipewire-module-echo-cancel's capture stream connected to the
-- physical microphone its `echo-cancel-source` is the smart filter of
-- (its filter.smart.target, which BigSound's processing.lua gives the
-- canceler it loads), else the
-- currently selected one. The canceler's own source must not be taken as
-- an upstream target here, otherwise the AEC captures itself and the echo
-- path is never subtracted.

lutils = require ("linking-utils")
log = Log.open_topic ("s-biglinux-aec")

local EC_CAPTURE_NODE_NAME = "echo-cancel-capture"
local EC_SOURCE_NAME = "echo-cancel-source"
local EC_SINK_NODE_NAME = "echo-cancel-sink"
local JAMESDSP_SINK_NAME = "jamesdsp_sink"

local VIRTUAL_SOURCE_NAMES = {
  ["echo-cancel-source"] = true,
  ["echo-cancel-capture"] = true,
  ["echo-cancel-reference"] = true,
  ["output-biglinux"] = true,
}

local function starts_with (text, prefix)
  return type (text) == "string" and text:sub (1, #prefix) == prefix
end

local function json_name (metadata, key)
  if metadata == nil then
    return nil
  end

  local value = metadata:find (0, key)
  if value == nil then
    return nil
  end

  local ok, parsed = pcall (function ()
    return Json.Raw (value):parse ()
  end)
  if ok and type (parsed) == "table"
      and type (parsed ["name"]) == "string" and parsed ["name"] ~= "" then
    return parsed ["name"]
  end
  return nil
end

local function metadata_object (source, name)
  local metadata_om = source:call ("get-object-manager", "metadata")
  return metadata_om:lookup {
    Constraint { "metadata.name", "=", name }
  }
end

local function is_virtual_source_name (name)
  return VIRTUAL_SOURCE_NAMES [name]
      or starts_with (name, "input.pw-loopback")
      or starts_with (name, "output.pw-loopback")
      or starts_with (name, "input.loopback")
      or starts_with (name, "output.loopback")
end

-- ── On-demand AEC gate ──────────────────────────────────────────────
-- The AEC module's streams share one `node.link-group`, so a linked
-- reference tap (`echo-cancel-sink`) drags the whole group, including
-- `echo-cancel-capture` and the physical microphone it is linked to,
-- into RUNNING whenever anything plays audio. The gate below keeps both
-- AEC streams *unlinked* until a recording stream hears the canceler, so
-- its microphone and the canceler idle at zero cost, whatever records
-- another microphone; the link that feeds the first one relinks them.

local function is_real_capture_stream (props)
  if props ["media.class"] ~= "Stream/Input/Audio" then
    return false
  end
  -- Volume meters (plasma-pa, pavucontrol) capture monitors, and
  -- module-internal streams (filter-chain, echo-cancel) always carry a
  -- node.link-group. Neither is a user recording.
  if props ["stream.monitor"] == "true" then
    return false
  end
  -- A program recording what an output plays, as a screen recorder does,
  -- hears no microphone.
  if props ["stream.capture.sink"] == "true" then
    return false
  end
  if props ["node.link-group"] ~= nil then
    return false
  end
  local name = props ["node.name"]
  if name == nil or is_virtual_source_name (name) then
    return false
  end
  return true
end

local function lookup_item (om, id)
  return om:lookup { type = "SiLinkable", Constraint { "id", "=", id, type = "gobject" } }
end

-- Whether a recording stream hears the source `si`: linked to it, or to
-- the source of a filter that records it, whose two nodes share a
-- `node.link-group`. `heard` holds the items already asked about.
-- `gone_id` is a link that is being removed right now, which the object
-- manager still holds.
local function is_recorded (om, si, gone_id, heard)
  if heard [si.id] then
    return false
  end
  heard [si.id] = true
  for silink in om:iterate { type = "SiLink" } do
    local recorder = silink.id ~= gone_id
        and silink.properties:get_int ("out.item.id") == si.id
        and lookup_item (om, silink.properties:get_int ("in.item.id"))
    if recorder then
      if is_real_capture_stream (recorder.properties) then
        return true
      end
      local group = recorder.properties ["node.link-group"]
      if group ~= nil then
        for other in om:iterate { type = "SiLinkable" } do
          if other.properties ["node.link-group"] == group
              and is_recorded (om, other, gone_id, heard) then
            return true
          end
        end
      end
    end
  end
  return false
end

-- Remove every SiLink attached to `si`, mirroring the bookkeeping done
-- by linking/rescan.lua's unhandleLinkable so the linker's peer flags
-- stay consistent and the item can be relinked later.
local function unlink_item (om, si)
  local si_id = si.id
  for silink in om:iterate { type = "SiLink" } do
    local silink_props = silink.properties
    local out_id = silink_props:get_int ("out.item.id")
    local in_id = silink_props:get_int ("in.item.id")
    if out_id == si_id or in_id == si_id then
      local in_flags = lutils:get_flags (in_id)
      local out_flags = lutils:get_flags (out_id)
      if out_id == si_id and in_flags.peer_id == out_id then
        in_flags.peer_id = nil
      elseif in_id == si_id and out_flags.peer_id == in_id then
        out_flags.peer_id = nil
      end
      silink:remove ()
      log:info (silink, "AEC gate: link removed")
    end
  end
  lutils:clear_flags (si_id)
end

local function is_real_capture_source (si)
  local props = si.properties
  local name = props ["node.name"]
  local media_class = props ["media.class"]

  if name == nil or name == "" then
    return false
  end
  if is_virtual_source_name (name) then
    return false
  end
  if media_class ~= "Audio/Source" and media_class ~= "Audio/Duplex" then
    return false
  end
  if props ["item.node.direction"] ~= "output" then
    return false
  end
  if props ["node.virtual"] == "true" or props ["node.link-group"] ~= nil then
    return false
  end
  if starts_with (name, "alsa_output.") or name:find ("%.monitor$") then
    return false
  end

  return true
end

local function lookup_sink_by_name (om, name)
  if name == nil then
    return nil
  end

  for si in om:iterate { type = "SiLinkable" } do
    local props = si.properties
    if props ["node.name"] == name
        and props ["media.class"] == "Audio/Sink" then
      return si
    end
  end
  return nil
end

local function lookup_node_by_name (om, name)
  if name == nil then
    return nil
  end

  for si in om:iterate { type = "SiLinkable" } do
    if si.properties ["node.name"] == name then
      return si
    end
  end
  return nil
end

local function is_canceler_recorded (om, gone_id)
  local canceler = lookup_node_by_name (om, EC_SOURCE_NAME)
  return canceler ~= nil and is_recorded (om, canceler, gone_id, {})
end

local function is_physical_sink (si)
  local props = si.properties
  if props ["media.class"] ~= "Audio/Sink" then
    return false
  end
  -- Bluetooth speakers are physical devices too: without them here a
  -- BT default sink gets no AEC reference retarget and the canceler
  -- subtracts a virtual sink's pre-effect mix, so echo leaks for BT
  -- speaker users.
  local name = props ["node.name"] or ""
  if not (starts_with (name, "alsa_output.")
      or starts_with (name, "bluez_output.")) then
    return false
  end
  if props ["node.virtual"] == "true" then
    return false
  end
  return true
end

-- Pick the physical sink that actually drives the speakers.
-- Preference order:
--   1. The default audio sink, then the configured one, when it is a
--      physical output (i.e. not a virtual sink). WirePlumber passes over a
--      configured output with nothing plugged in, so the default comes first.
--   2. The highest-priority physical sink in the graph.
-- Returning the physical sink (instead of `jamesdsp_sink`) means the
-- AEC reference is captured from the post-effect monitor that matches
-- the digital signal after upstream virtual processors. It cannot observe
-- analog gain, post-DAC hardware DSP, acoustic distortion or device clock drift.
local function lookup_physical_sink (source, om)
  local metadata = metadata_object (source, "default")
  for _, key in ipairs { "default.audio.sink", "default.configured.audio.sink" } do
    local candidate = lookup_sink_by_name (om, json_name (metadata, key))
    if candidate and is_physical_sink (candidate) then
      return candidate
    end
  end

  local best = nil
  local best_priority = -1
  for si in om:iterate { type = "SiLinkable" } do
    if is_physical_sink (si) then
      local props = si.properties
      local priority = tonumber (props ["priority.session"])
          or tonumber (props ["priority.driver"])
          or tonumber (props ["node.id"])
          or 0
      if priority > best_priority then
        best = si
        best_priority = priority
      end
    end
  end
  return best
end

local function lookup_real_source_by_name (om, name)
  if name == nil then
    return nil
  end

  for si in om:iterate { type = "SiLinkable" } do
    if si.properties ["node.name"] == name and is_real_capture_source (si) then
      return si
    end
  end
  return nil
end

local function source_priority (si)
  local props = si.properties
  return tonumber (props ["priority.session"])
      or tonumber (props ["priority.driver"])
      or tonumber (props ["node.id"])
      or 0
end

local function best_real_source (om)
  local best = nil
  local best_priority = -1

  for si in om:iterate { type = "SiLinkable" } do
    if is_real_capture_source (si) then
      local priority = source_priority (si)
      if best == nil or priority > best_priority then
        best = si
        best_priority = priority
      end
    end
  end

  return best
end

-- The microphone `echo-cancel-source` is the smart filter of; nil while it
-- names none. Whatever processing.lua chose, short of one of the canceler's
-- own nodes: its recorders hear the canceler, which must record that one.
local function smart_target_source (om)
  local canceler = lookup_node_by_name (om, EC_SOURCE_NAME)
  local text = canceler and canceler.properties ["filter.smart.target"]
  if text == nil then
    return nil
  end
  local ok, target = pcall (function ()
    return Json.Raw (text):parse ()
  end)
  if not ok or type (target) ~= "table" or is_virtual_source_name (target ["node.name"]) then
    return nil
  end
  local si = lookup_node_by_name (om, target ["node.name"])
  if si and si.properties ["media.class"] == "Audio/Source" then
    return si
  end
  return nil
end

local function selected_real_source (source, om)
  -- The canceler records the microphone whose recorders it takes.
  local target = smart_target_source (om)
  if target then
    return target
  end

  local metadata = metadata_object (source, "default")

  -- The default first: WirePlumber passes over a configured microphone with
  -- nothing plugged in, and recorders get the default. The configured one
  -- (`wpctl set-default`) stands in while the default is a virtual source.
  for _, key in ipairs { "default.audio.source", "default.configured.audio.source" } do
    target = lookup_real_source_by_name (om, json_name (metadata, key))
    if target then
      return target
    end
  end

  return best_real_source (om)
end

SimpleEventHook {
  name = "biglinux/echo-cancel-capture-target",
  after = "linking/find-defined-target",
  before = {
    "linking/find-filter-target",
    "linking/find-default-target",
    "linking/find-best-target",
    "linking/prepare-link",
  },
  interests = {
    EventInterest {
      Constraint { "event.type", "=", "select-target" },
    },
  },
  execute = function (event)
    local source, om, si, si_props, si_flags, target =
        lutils:unwrap_select_target_event (event)

    if target or si_props ["node.name"] ~= EC_CAPTURE_NODE_NAME then
      return
    end

    if not is_canceler_recorded (om) then
      -- Nobody records from the canceler: leave its capture unlinked so
      -- the physical mic can suspend. The aec-gate hooks below schedule a
      -- rescan the moment a recording stream is linked to it.
      log:info (si, "AEC gate: not recorded, capture stays unlinked")
      event:stop_processing ()
      return
    end

    target = selected_real_source (source, om)
    if not target then
      log:warning (si, "no physical source available for echo cancel capture")
      event:stop_processing ()
      return
    end

    if not lutils.canLink (si_props, target) then
      log:warning (si, "selected source is not linkable for echo cancel capture")
      event:stop_processing ()
      return
    end

    local passthrough_compatible, can_passthrough =
        lutils.checkPassthroughCompatibility (si, target)
    if not passthrough_compatible then
      log:warning (si, "selected source passthrough is incompatible")
      event:stop_processing ()
      return
    end

    -- Prevent `linking/get-filter-from-target` from replacing this
    -- physical source with the smart filter of it, the canceler itself.
    si_flags.has_defined_target = true
    si_flags.has_node_defined_target = false
    si_flags.can_passthrough = can_passthrough
    event:set_data ("target", target)
    log:info (si,
      "routing echo cancel capture to "
      .. tostring (target.properties ["node.name"]))
  end
}:register ()

-- Pin the AEC reference to the physical ALSA sink that actually
-- drives the speakers. With `monitor.mode = true`, the AEC module's
-- internal capture stream (`echo-cancel-sink`) follows the default
-- sink, which can be a virtual processor (JamesDSP) rather than the
-- device. Any post-default-sink processor shifts the speaker signal
-- away from that monitor, so the canceler subtracts the wrong
-- reference and echo bleeds through.
--
-- Targeting the ALSA sink monitor instead means the reference is
-- whatever reaches the device's monitor, regardless of how many virtual
-- processors sit upstream. A filter graph inside the device node itself
-- (BigSound's) runs after that monitor.
SimpleEventHook {
  name = "biglinux/echo-cancel-sink-target",
  after = "linking/find-defined-target",
  before = {
    "linking/find-filter-target",
    "linking/find-default-target",
    "linking/find-best-target",
    "linking/prepare-link",
  },
  interests = {
    EventInterest {
      Constraint { "event.type", "=", "select-target" },
    },
  },
  execute = function (event)
    local source, om, si, si_props, si_flags, target =
        lutils:unwrap_select_target_event (event)

    if si_props ["node.name"] ~= EC_SINK_NODE_NAME then
      return
    end

    if not is_canceler_recorded (om) then
      -- Keeping the reference tap linked would drag the module's
      -- link-group (and the physical mic) into RUNNING whenever audio
      -- plays. Gate it together with the capture side.
      log:info (si, "AEC gate: not recorded, reference stays unlinked")
      event:stop_processing ()
      return
    end

    -- Note: do NOT bail when `target` is already set. The AEC module
    -- runs with `monitor.mode = true`, so the default sink is baked
    -- into `target.object` and resolved before this hook fires. We
    -- still want to replace that pre-resolved target with the
    -- physical ALSA sink.
    local candidate = lookup_physical_sink (source, om)
    if not candidate then
      log:info (si, "no physical ALSA sink found, leaving AEC reference as-is")
      return
    end

    if not lutils.canLink (si_props, candidate) then
      log:warning (si, "physical sink is not linkable as AEC reference")
      return
    end

    local passthrough_compatible, can_passthrough =
        lutils.checkPassthroughCompatibility (si, candidate)
    if not passthrough_compatible then
      log:warning (si, "physical sink passthrough incompatible")
      return
    end

    -- Both flags pinned: `has_defined_target` makes the linker treat
    -- our choice as the resolved target; `has_node_defined_target`
    -- makes `linking/find-filter-target` treat it as user-pinned and
    -- skip any smart filter that would otherwise wrap the device.
    si_flags.has_defined_target = true
    si_flags.has_node_defined_target = true
    si_flags.can_passthrough = can_passthrough
    event:set_data ("target", candidate)
    log:info (si,
      "routing AEC reference to "
      .. tostring (candidate.properties ["node.name"]))
  end
}:register ()

-- React to default sink/source changes. `wpctl set-default` (or any
-- other client writing to the `default` metadata) does not emit a
-- `session-item-added`, so the hooks above never re-evaluate. Without
-- this hook, switching the default sink while a stream is already
-- linked leaves the AEC reference pinned to the previous target.
-- Listening on metadata changes closes that gap by asking the linker
-- to re-evaluate every link.
SimpleEventHook {
  name = "biglinux/default-changed-rescan",
  interests = {
    EventInterest {
      Constraint { "event.type", "=", "metadata-changed" },
      Constraint { "metadata.name", "=", "default" },
      Constraint { "event.subject.key", "c",
        "default.configured.audio.sink",
        "default.audio.sink",
        "default.configured.audio.source",
        "default.audio.source",
      },
    },
  },
  execute = function (event)
    event:get_source ():call ("schedule-rescan", "linking")
    log:info ("default audio metadata changed; scheduled rescan")
  end
}:register ()

-- Open the AEC gate: when a link makes a recording stream hear the
-- canceler, schedule a linking rescan so the (still unlinked)
-- echo-cancel-capture and echo-cancel-sink pick up their targets via the
-- gated hooks above.
SimpleEventHook {
  name = "biglinux/aec-gate-link-added",
  interests = {
    EventInterest {
      Constraint { "event.type", "=", "session-item-added" },
      Constraint { "event.session-item.interface", "=", "link" },
    },
  },
  execute = function (event)
    local source = event:get_source ()
    local om = source:call ("get-object-manager", "session-item")
    local capture = lookup_node_by_name (om, EC_CAPTURE_NODE_NAME)
    if capture == nil or lutils:get_flags (capture.id).peer_id ~= nil
        or not is_canceler_recorded (om) then
      return
    end
    source:call ("schedule-rescan", "linking")
    log:info ("AEC gate: the canceler is recorded; scheduled rescan")
  end
}:register ()

-- Close the AEC gate: when no recording stream hears the canceler any
-- more, drop the links of both AEC streams so the module group and the
-- physical mic go idle and suspend. The gated select-target hooks keep
-- them unlinked until the next recording stream is linked.
SimpleEventHook {
  name = "biglinux/aec-gate-link-removed",
  interests = {
    EventInterest {
      Constraint { "event.type", "=", "session-item-removed" },
      Constraint { "event.session-item.interface", "=", "link" },
    },
  },
  execute = function (event)
    local om = event:get_source ():call ("get-object-manager", "session-item")
    if is_canceler_recorded (om, event:get_subject ().id) then
      return
    end
    for _, name in ipairs { EC_CAPTURE_NODE_NAME, EC_SINK_NODE_NAME } do
      local item = lookup_node_by_name (om, name)
      if item ~= nil and lutils:get_flags (item.id).peer_id ~= nil then
        unlink_item (om, item)
        log:info (item, "AEC gate: the canceler is not recorded; unlinked")
      end
    end
  end
}:register ()

SimpleEventHook {
  name = "biglinux/jamesdsp-sink-rescan",
  before = "linking/rescan-trigger",
  interests = {
    EventInterest {
      Constraint { "event.type", "=", "session-item-added" },
      Constraint { "event.session-item.interface", "=", "linkable" },
    },
  },
  execute = function (event)
    local si = event:get_subject ()
    local node = si:get_associated_proxy ("node")
    if node == nil then
      return
    end
    local name = node.properties ["node.name"]
    if name ~= JAMESDSP_SINK_NAME then
      return
    end
    -- When `jamesdsp_sink` materializes after WirePlumber has already
    -- linked `echo-cancel-sink` to a stale target, the AEC reference
    -- stays wrong until the next unrelated rescan; rescan now.
    local source = event:get_source ()
    source:call ("schedule-rescan", "linking")
    log:info ("scheduled rescan after jamesdsp_sink appeared")
  end
}:register ()
