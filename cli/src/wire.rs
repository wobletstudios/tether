use crate::core::journal::Revision;
use crate::core::tree::Id;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const PROTOCOL: u32 = 8;

pub const DESTROY: i64 = 0;
pub const LEAVE_ALONE: i64 = -1;

const HEADER_LENGTH_BYTES: usize = 4;

#[derive(Debug, PartialEq)]
pub struct Frame<Header> {
    pub header: Header,
    pub payload: Vec<u8>,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum FromPlugin {
    Hello {
        protocol: u32,
        #[serde(default)]
        launch: Option<String>,
        #[serde(default)]
        place: String,
        #[serde(default)]
        resume: Option<Resume>,
    },
    Ready,
    Tree {
        #[serde(default)]
        anchors: Vec<Uploaded>,
    },
    /// A stretch of the payload of the delivery that follows: of the change numbered `seq`, or
    /// of a join's upload when zero.
    Part {
        #[serde(default)]
        seq: u64,
    },
    Fetched(Fetched),
    Change(Change),
    Applied {
        revision: Revision,
    },
}

/// What a window that dropped while live sends to pick up where it was: the session its welcome
/// named, the revision of the last patch it applied, and the change it sent without an answer.
#[derive(Debug, Deserialize, PartialEq)]
pub struct Resume {
    pub session: String,
    pub revision: Revision,
    #[serde(default)]
    pub awaiting: Option<u64>,
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct Uploaded {
    pub id: Id,
    pub found: bool,
    #[serde(default)]
    pub roots: Vec<UploadedRoot>,
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct UploadedRoot {
    pub name: String,
    pub class: String,
    #[serde(default)]
    pub shape: Vec<u32>,
}

#[derive(Debug, Default, Deserialize, PartialEq)]
pub struct Change {
    pub base: Revision,
    pub seq: u64,
    #[serde(default)]
    pub removed: Vec<i64>,
    #[serde(default)]
    pub moved: Vec<(i64, i64)>,
    #[serde(default)]
    pub updated: Vec<Carried>,
    #[serde(default)]
    pub delivery: Delivery,
}

/// An instance the tree holds whose state Studio sent again: `carrier` is the position of its
/// copy in the delivery.
#[derive(Debug, Deserialize, PartialEq)]
pub struct Carried {
    pub id: Id,
    pub carrier: usize,
}

/// Where a delivery's instance or the tree's is found: a positive number is the id of an instance
/// the tree holds, a negative one names the position `-1 - address` in the delivery, and zero is
/// nothing.
pub type Address = i64;

/// The address of a position in a delivery.
pub fn address_of(position: usize) -> Address {
    -1 - position as i64
}

/// The position in a delivery an address names, when it names one.
pub fn position_of(address: Address) -> Option<usize> {
    usize::try_from(-1 - address).ok()
}

/// The instances a message carries in its payload, the same in every message that carries any:
/// how the payload is cut into separately serialized segments, where each top-level instance of
/// those belongs, and the references the bytes do not hold. Each instance has a position, counted
/// from zero in the order the sender walked them, a parent before everything below it.
#[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Delivery {
    #[serde(default)]
    pub count: usize,
    #[serde(default)]
    pub segments: Vec<usize>,
    #[serde(default)]
    pub pieces: Vec<Placed>,
    #[serde(default)]
    pub refs: Vec<Pointed>,
}

/// A top-level instance of a segment, in the order the segments hold them: `at` is its position
/// and `under` the address of its parent, or nothing when the message says where it belongs. It
/// fills the positions from `at` on with everything below it, in the order walked, skipping the
/// positions other pieces fill.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Placed {
    pub at: usize,
    #[serde(default)]
    pub under: Address,
}

/// A reference the bytes do not hold, from one address to another.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pointed {
    pub from: Address,
    pub property: String,
    pub to: Address,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ToPlugin {
    Welcome {
        protocol: u32,
        project: String,
        session: String,
        mode: &'static str,
        refs: BTreeMap<&'static str, Vec<&'static str>>,
        ignored: BTreeMap<&'static str, Vec<&'static str>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        resumed: Option<Resumed>,
    },
    Pull {
        anchors: Vec<Anchor>,
    },
    Fetch {
        wanted: Vec<Wanted>,
    },
    Bind {
        revision: Revision,
        anchors: Vec<Bound>,
    },
    Patch(Patch),
    Joined,
    Settled {
        seq: u64,
        ids: Vec<i64>,
    },
    Notice {
        level: &'static str,
        text: String,
    },
    Writing {
        waiting: bool,
    },
}

/// Tells a window its session resumed, and whether to send again the change it is awaiting an
/// answer to, which tether never received.
#[derive(Debug, Serialize, PartialEq)]
pub struct Resumed {
    pub resend: bool,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Anchor {
    pub id: Id,
    pub path: Vec<Step>,
    pub open: bool,
    pub names: Vec<String>,
    /// Whether the project names a terrain under this anchor, the only way a terrain is synced.
    pub terrain: bool,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Step {
    pub name: String,
    pub class: String,
}

/// The places from `from` up to `to` in the plugin's walk of one root under a fixed instance,
/// counted from zero, which Studio is asked to send while joining.
#[derive(Debug, Serialize, PartialEq)]
pub struct Wanted {
    pub anchor: Id,
    pub root: usize,
    pub from: usize,
    pub to: usize,
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct Fetched {
    #[serde(default)]
    pub outward: Vec<Outward>,
    #[serde(default)]
    pub delivery: Delivery,
}

/// A reference from an instance Studio sent to one it walked but did not send, which has no id
/// yet for an address to name: `at` is the position in the delivery, and the target is a place
/// in a walk.
#[derive(Debug, Deserialize, PartialEq)]
pub struct Outward {
    pub at: usize,
    pub property: String,
    pub anchor: Id,
    pub root: usize,
    pub place: usize,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Bound {
    pub id: Id,
    pub roots: Vec<Vec<i64>>,
}

#[derive(Debug, Default, Serialize, PartialEq)]
pub struct Patch {
    pub revision: Revision,
    pub removed: Vec<i64>,
    pub moved: Vec<(Id, Id)>,
    pub updated: Vec<UpdatedOut>,
    pub ids: Vec<i64>,
    pub delivery: Delivery,
}

#[derive(Debug, Default, Serialize, PartialEq)]
pub struct UpdatedOut {
    pub id: Id,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attributes: Option<BTreeMap<String, Value>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub carried: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub carrier: Option<usize>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub replace: bool,
}

pub fn encoded(header: &impl Serialize, payload: &[u8]) -> Vec<u8> {
    let header = serde_json::to_vec(header).unwrap_or_default();
    let mut bytes = Vec::with_capacity(HEADER_LENGTH_BYTES + header.len() + payload.len());
    bytes.extend((header.len() as u32).to_le_bytes());
    bytes.extend(header);
    bytes.extend(payload);
    bytes
}

pub fn decoded<Header: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Result<Frame<Header>, String> {
    let (length, rest) = bytes
        .split_first_chunk::<HEADER_LENGTH_BYTES>()
        .ok_or("a message is shorter than its length prefix")?;
    let length = u32::from_le_bytes(*length) as usize;
    if rest.len() < length {
        return Err("a message is shorter than its header says".to_string());
    }
    let (header, payload) = rest.split_at(length);
    Ok(Frame {
        header: serde_json::from_slice(header).map_err(|error| error.to_string())?,
        payload: payload.to_vec(),
    })
}

pub fn runs(ids: &[i64]) -> Vec<i64> {
    let mut runs: Vec<i64> = Vec::new();
    for &id in ids {
        if let [.., start, count] = runs.as_mut_slice() {
            let continues = if *start > 0 {
                id == *start + *count
            } else {
                id == *start
            };
            if continues {
                *count += 1;
                continue;
            }
        }
        runs.extend([id, 1]);
    }
    runs
}

pub fn is_tagged_plainly(value: &rbx_dom_weak::types::Variant) -> bool {
    use rbx_dom_weak::types::Variant;
    matches!(
        value,
        Variant::Bool(_)
            | Variant::Int32(_)
            | Variant::Int64(_)
            | Variant::Float32(_)
            | Variant::Float64(_)
            | Variant::String(_)
            | Variant::Vector2(_)
            | Variant::Vector3(_)
            | Variant::Color3(_)
            | Variant::Color3uint8(_)
            | Variant::UDim(_)
            | Variant::UDim2(_)
            | Variant::CFrame(_)
            | Variant::Enum(_)
            | Variant::BrickColor(_)
            | Variant::ContentId(_)
            | Variant::NumberRange(_)
            | Variant::Rect(_)
    )
}

/// The delivery of one segment that holds `placed` of `dom` whole, each under the address
/// beside it, as a plugin would describe it.
#[cfg(test)]
pub fn delivery_of(
    dom: &rbx_dom_weak::WeakDom,
    placed: &[(rbx_dom_weak::types::Ref, Address)],
    length: usize,
) -> Value {
    let mut count = 0;
    let mut pieces = Vec::new();
    for &(root, under) in placed {
        pieces.push(serde_json::json!({ "at": count, "under": under }));
        count += 1 + dom.descendants_of(root).skip(1).count();
    }
    serde_json::json!({ "count": count, "segments": [length], "pieces": pieces, "refs": [] })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_frame_is_a_length_a_json_header_and_the_rest() {
        let bytes = encoded(&json!({ "type": "applied", "revision": 7 }), &[0, 255, 10]);

        assert_eq!(&bytes[..4], [31, 0, 0, 0]);
        let frame: Frame<FromPlugin> = decoded(&bytes).unwrap();
        assert_eq!(frame.header, FromPlugin::Applied { revision: 7 });
        assert_eq!(frame.payload, [0, 255, 10]);
    }

    #[test]
    fn a_frame_cut_short_is_refused() {
        assert_eq!(
            decoded::<Value>(&[1, 0]).unwrap_err(),
            "a message is shorter than its length prefix"
        );
        assert_eq!(
            decoded::<Value>(&[9, 0, 0, 0, b'{', b'}']).unwrap_err(),
            "a message is shorter than its header says"
        );
    }

    #[test]
    fn what_luau_sends_for_an_empty_table_reads_as_nothing() {
        let change: FromPlugin = serde_json::from_value(json!({
            "type": "change", "base": 3, "seq": 1, "removed": [], "moved": [],
            "updated": [{ "id": 40, "carrier": 1 }],
            "delivery": {
                "count": 2, "segments": [], "pieces": [{ "at": 0, "under": 12 }, { "at": 1 }],
                "refs": [{ "from": -2, "property": "PrimaryPart", "to": -1 }]
            }
        }))
        .unwrap();

        let FromPlugin::Change(change) = change else {
            panic!("not a change");
        };
        assert_eq!(change.delivery.pieces[0].under, 12);
        assert_eq!(change.delivery.pieces[1].under, 0);
        assert_eq!(change.updated[0].carrier, 1);
        assert_eq!(position_of(change.delivery.refs[0].from), Some(1));
        assert_eq!(position_of(change.delivery.refs[0].to), Some(0));
        assert_eq!(position_of(12), None);
        assert_eq!(address_of(1), -2);
    }

    #[test]
    fn a_message_to_the_plugin_names_its_type_and_leaves_out_what_is_empty() {
        let patch = ToPlugin::Patch(Patch {
            revision: 4,
            updated: vec![UpdatedOut {
                id: 9,
                source: Some("return 1".to_string()),
                ..UpdatedOut::default()
            }],
            ..Patch::default()
        });

        assert_eq!(
            serde_json::to_value(&patch).unwrap(),
            json!({
                "type": "patch", "revision": 4, "removed": [], "moved": [], "ids": [],
                "delivery": { "count": 0, "segments": [], "pieces": [], "refs": [] },
                "updated": [{ "id": 9, "source": "return 1" }]
            })
        );
    }

    #[test]
    fn ids_that_count_up_fold_into_runs_and_markers_repeat() {
        assert_eq!(runs(&[5, 6, 7, 20, 21, 9]), [5, 3, 20, 2, 9, 1]);
        assert_eq!(runs(&[0, 0, 0, -1, -1, 4]), [0, 3, -1, 2, 4, 1]);
        assert_eq!(runs(&[]), Vec::<i64>::new());
    }
}
