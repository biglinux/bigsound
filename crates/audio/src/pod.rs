// SPDX-License-Identifier: GPL-3.0-or-later
//! The SPA pod shapes every param in this crate is written in and read from.

use pipewire::spa;
use spa::pod::{Value, ValueArray};

use crate::route::Availability;

pub(crate) fn property(key: u32, value: Value) -> spa::pod::Property {
    spa::pod::Property {
        key,
        flags: spa::pod::PropertyFlags::empty(),
        value,
    }
}

pub(crate) fn serialize(value: &Value) -> Result<Vec<u8>, String> {
    spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), value)
        .map(|(bytes, _)| bytes.into_inner())
        .map_err(|error| format!("{error}"))
}

/// The value a pod's bytes hold, or `None` when they are not a pod this
/// crate can read.
///
/// The bytes come from the PipeWire server, and libspa's parser divides and
/// subtracts sizes the pod declares without checking them: a `Choice` whose
/// children are zero bytes wide (a Bluetooth card's param as it goes away)
/// panics it, and a panic inside a PipeWire callback aborts the process. The
/// sizes are checked here first, and such a pod is refused.
#[must_use]
pub fn pod_value(bytes: &[u8]) -> Option<Value> {
    if !well_formed(bytes, 0) {
        return None;
    }
    #[expect(
        clippy::disallowed_methods,
        reason = "the owner: the sizes libspa trusts are checked above"
    )]
    spa::pod::deserialize::PodDeserializer::deserialize_any_from(bytes)
        .ok()
        .map(|(_, value)| value)
}

/// How deep containers nest before a pod is refused: params nest a few levels.
const MAX_DEPTH: u32 = 32;

/// The `u32` at `at` in native order.
fn word(bytes: &[u8], at: usize) -> Option<u32> {
    let end = at.checked_add(4)?;
    Some(u32::from_ne_bytes(bytes.get(at..end)?.try_into().ok()?))
}

/// Whether the pod at the start of `bytes`, and every pod it contains, has
/// the sizes libspa's parser divides and subtracts by.
fn well_formed(bytes: &[u8], depth: u32) -> bool {
    let (Some(size), Some(kind)) = (word(bytes, 0), word(bytes, 4)) else {
        return false;
    };
    let Some(body) = usize::try_from(size)
        .ok()
        .and_then(|size| bytes.get(8..size.checked_add(8)?))
    else {
        return false;
    };
    if depth > MAX_DEPTH {
        return false;
    }
    match kind {
        spa::sys::SPA_TYPE_String => !body.is_empty(),
        // A type, padding and a 32- or 64-bit address: libspa panics on others.
        spa::sys::SPA_TYPE_Pointer => body.len() == 12 || body.len() == 16,
        // The child's size and type, then its values; an empty one reads as
        // none whatever its type.
        spa::sys::SPA_TYPE_Array => body.len() == 8 || values_fit(body, 0, 8),
        // The choice's type and flags, then the child's size and type and
        // its values.
        spa::sys::SPA_TYPE_Choice => values_fit(body, 8, 16),
        spa::sys::SPA_TYPE_Struct => children_well_formed(body, 0, 0, depth),
        // An object's type and id, then each property's key and flags.
        spa::sys::SPA_TYPE_Object => body.len() >= 8 && children_well_formed(body, 8, 8, depth),
        // A sequence's unit and padding, then each control's offset and type.
        spa::sys::SPA_TYPE_Sequence => body.len() >= 8 && children_well_formed(body, 8, 8, depth),
        _ => width(kind).is_none_or(|width| body.len() == width),
    }
}

/// The width libspa reads a value of `kind` at, whatever a pod declares;
/// `None` for a type of no fixed width.
fn width(kind: u32) -> Option<usize> {
    match kind {
        spa::sys::SPA_TYPE_None => Some(0),
        spa::sys::SPA_TYPE_Bool
        | spa::sys::SPA_TYPE_Id
        | spa::sys::SPA_TYPE_Int
        | spa::sys::SPA_TYPE_Float => Some(4),
        spa::sys::SPA_TYPE_Long
        | spa::sys::SPA_TYPE_Double
        | spa::sys::SPA_TYPE_Fd
        | spa::sys::SPA_TYPE_Rectangle
        | spa::sys::SPA_TYPE_Fraction => Some(8),
        _ => None,
    }
}

/// Whether the child of an array or choice, its size and type at `child`
/// in `body` and its values from `values` on, is of a fixed width as wide
/// as it says, and its values fill the body: libspa reads as many as fit at
/// that width and pads by what it read, so any other ends off the pod.
fn values_fit(body: &[u8], child: usize, values: usize) -> bool {
    let declared = word(body, child).and_then(|size| usize::try_from(size).ok());
    let width = word(body, child + 4)
        .and_then(width)
        .filter(|width| *width > 0);
    match (body.len().checked_sub(values), declared, width) {
        (Some(bytes), Some(declared), Some(width)) => declared == width && bytes % width == 0,
        _ => false,
    }
}

/// Whether each pod in `body`, after `skip` leading bytes and with `prefix`
/// bytes before each one, is well formed and ends with its padding to 8
/// bytes inside `body`: libspa takes the padding with each one, and SPA's
/// builder counts it in every container's size.
fn children_well_formed(body: &[u8], skip: usize, prefix: usize, depth: u32) -> bool {
    let mut at = skip;
    while at < body.len() {
        let Some(pod) = at.checked_add(prefix).and_then(|start| body.get(start..)) else {
            return false;
        };
        let Some(size) = word(pod, 0).and_then(|size| usize::try_from(size).ok()) else {
            return false;
        };
        if !well_formed(pod, depth + 1) {
            return false;
        }
        let Some(next) = size
            .checked_add(8)
            .and_then(|whole| whole.checked_next_multiple_of(8))
            .and_then(|whole| at.checked_add(prefix)?.checked_add(whole))
        else {
            return false;
        };
        if next > body.len() {
            return false;
        }
        at = next;
    }
    true
}

pub(crate) fn as_int(value: &Value) -> Option<i32> {
    match value {
        Value::Int(number) => Some(*number),
        _ => None,
    }
}

/// The numbers inside a `profiles` or `devices` array. Absent or of another
/// shape reads as empty, which the callers treat as "the card did not say".
pub(crate) fn as_ints(value: &Value) -> Vec<i32> {
    match value {
        Value::ValueArray(ValueArray::Int(numbers)) => numbers.clone(),
        // A card with one entry sends a bare Int rather than an array of one,
        // and dropping it would lose the profile-device number a write needs.
        Value::Int(number) => vec![*number],
        _ => Vec::new(),
    }
}

pub(crate) fn as_availability(value: &Value) -> Availability {
    match value {
        Value::Id(id) => match id.0 {
            spa::sys::SPA_PARAM_AVAILABILITY_yes => Availability::Yes,
            spa::sys::SPA_PARAM_AVAILABILITY_no => Availability::No,
            _ => Availability::Unknown,
        },
        _ => Availability::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pod of `kind` holding `body`, padded to 8 bytes as the server sends it.
    fn pod(kind: u32, body: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&u32::try_from(body.len()).unwrap_or(0).to_ne_bytes());
        bytes.extend_from_slice(&kind.to_ne_bytes());
        bytes.extend_from_slice(body);
        bytes.resize(bytes.len().next_multiple_of(8), 0);
        bytes
    }

    fn words(values: &[u32]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_ne_bytes())
            .collect()
    }

    /// `Props` with one property, its value `value`.
    fn props_with(value: &[u8]) -> Vec<u8> {
        let mut body = words(&[spa::sys::SPA_TYPE_OBJECT_Props, spa::sys::SPA_PARAM_Props]);
        body.extend_from_slice(&words(&[spa::sys::SPA_PROP_bluetoothAudioCodec, 0]));
        body.extend_from_slice(value);
        pod(spa::sys::SPA_TYPE_Object, &body)
    }

    /// Guards: regression: a `Choice` of zero-sized children, as a Bluetooth
    /// card's param can arrive while it goes away, made libspa divide by zero
    /// inside the PipeWire thread and abort the desktop's host.
    #[test]
    fn zero_sized_choice_is_refused() {
        let choice = pod(
            spa::sys::SPA_TYPE_Choice,
            &words(&[spa::sys::SPA_CHOICE_Enum, 0, 0, spa::sys::SPA_TYPE_Id]),
        );
        assert!(pod_value(&props_with(&choice)).is_none());
    }

    /// A well-formed choice still reads, so the check refuses only what
    /// libspa cannot parse.
    #[test]
    fn choice_of_ids_reads() {
        let choice = pod(
            spa::sys::SPA_TYPE_Choice,
            &words(&[
                spa::sys::SPA_CHOICE_Enum,
                0,
                4,
                spa::sys::SPA_TYPE_Id,
                1,
                1,
                2,
            ]),
        );
        let Some(Value::Object(object)) = pod_value(&props_with(&choice)) else {
            panic!("a well-formed Props object did not read");
        };
        assert_eq!(object.properties.len(), 1);
    }

    /// Truncated and empty input is refused, not read past its end.
    #[test]
    fn truncated_pods_are_refused() {
        let whole = props_with(&pod(spa::sys::SPA_TYPE_Int, &words(&[7])));
        for cut in [0, 4, 8, whole.len() - 8] {
            assert!(pod_value(&whole[..cut]).is_none(), "{cut} bytes read");
        }
        assert!(pod_value(&whole).is_some());
    }

    /// Guards: regression: sizes libspa does not check but trusts. A pointer
    /// of another width panics it, a fixed-size value it reads at its own
    /// width whatever the pod declares, and an object or sequence shorter
    /// than its header makes it subtract past zero.
    #[test]
    fn sizes_libspa_trusts_are_refused() {
        let refused = [
            props_with(&pod(spa::sys::SPA_TYPE_Pointer, &words(&[0, 0]))),
            props_with(&pod(spa::sys::SPA_TYPE_Pointer, &words(&[0, 0, 0, 0, 0]))),
            props_with(&pod(spa::sys::SPA_TYPE_Int, &words(&[7, 0, 0, 0, 0, 0]))),
            props_with(&pod(spa::sys::SPA_TYPE_Bool, &[])),
            props_with(&pod(spa::sys::SPA_TYPE_Long, &words(&[7]))),
            pod(spa::sys::SPA_TYPE_Object, &words(&[0])),
            pod(spa::sys::SPA_TYPE_Sequence, &[]),
        ];
        for bytes in refused {
            assert!(pod_value(&bytes).is_none(), "{bytes:?} read");
        }
        let pointer = pod(spa::sys::SPA_TYPE_Pointer, &words(&[0, 0, 0, 0]));
        assert!(pod_value(&props_with(&pointer)).is_some());
    }

    /// Guards: regression: libspa takes as many values of an array or choice
    /// as fit at their type's width and pads by what it read, so one whose
    /// declared sizes disagree leaves it short of the pod's end, reading the
    /// next property's key and flags as a pod (a Pointer here) and panicking.
    #[test]
    fn values_libspa_reads_short_are_refused() {
        let wide_ints = pod(
            spa::sys::SPA_TYPE_Choice,
            &words(&[
                spa::sys::SPA_CHOICE_Enum,
                0,
                8,
                spa::sys::SPA_TYPE_Int,
                1,
                2,
                3,
                4,
            ]),
        );
        let mut ragged = words(&[4, spa::sys::SPA_TYPE_Int, 1, 2]);
        ragged.extend_from_slice(&[3, 0]);
        let ragged_ints = pod(spa::sys::SPA_TYPE_Array, &ragged);
        for value in [wide_ints, ragged_ints] {
            let mut body = value;
            body.extend_from_slice(&words(&[0, spa::sys::SPA_TYPE_Pointer]));
            body.extend_from_slice(&pod(spa::sys::SPA_TYPE_Int, &words(&[7])));
            assert!(pod_value(&props_with(&body)).is_none(), "{body:?} read");
        }
        let ints = pod(
            spa::sys::SPA_TYPE_Array,
            &words(&[4, spa::sys::SPA_TYPE_Int, 1, 2, 3]),
        );
        assert!(pod_value(&props_with(&ints)).is_some());
    }

    /// Guards: regression: libspa takes each child of a struct with its
    /// padding, so a struct whose size leaves out its last child's padding
    /// ends past it, and it reads the next property as a pod and panics.
    #[test]
    fn container_short_of_padding_is_refused() {
        let mut body = words(&[
            12,
            spa::sys::SPA_TYPE_Struct,
            4,
            spa::sys::SPA_TYPE_Int,
            7,
            0,
        ]);
        body.extend_from_slice(&words(&[0, spa::sys::SPA_TYPE_Pointer]));
        body.extend_from_slice(&pod(spa::sys::SPA_TYPE_Int, &words(&[7])));
        assert!(pod_value(&props_with(&body)).is_none());
        let whole = pod(
            spa::sys::SPA_TYPE_Struct,
            &pod(spa::sys::SPA_TYPE_Int, &words(&[7])),
        );
        assert!(pod_value(&props_with(&whole)).is_some());
    }
}
