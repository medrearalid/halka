//! Views sent to the UI. Mirrors app/src/ipc/contract.ts.

use serde::{Deserialize, Serialize};

use crate::id::Id;
use crate::op::ChannelKind;

#[derive(Clone, Debug, Serialize)]
pub struct ProfileView {
    pub orb_color: u32,
    pub bio: String,
    pub photo: Option<Id>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Me {
    pub id: Id,
    pub name: String,
    pub code: String,
    pub friend_code: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ChannelView {
    pub id: Id,
    pub name: String,
    pub kind: ChannelKind,
    pub private_roles: Option<Vec<Id>>,
    pub voice: Vec<Id>,
    pub streams: Vec<Id>,
    pub unread: u32,
    /// Default message lifetime; senders may only shorten it.
    pub ttl_ms: Option<u32>,
    pub left: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct RoleView {
    pub id: Id,
    pub name: String,
    pub color: u32,
    pub perms: Vec<String>,
    pub rank: u32,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConnKind {
    #[serde(rename = "self")]
    Me,
    Direct,
    Relay,
    None,
}

#[derive(Clone, Debug, Serialize)]
pub struct VoiceState {
    pub channel: Id,
    pub muted: bool,
    pub deafened: bool,
    pub streaming: bool,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VoiceQuality {
    Balanced,
    #[default]
    Clear,
    Studio,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionMode {
    #[default]
    Auto,
    DirectOnly,
    RelayOnly,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RelayReason {
    SpacePolicy,
    LocalRelayMode,
    PeerRelayMode,
    SymmetricNat,
    FirewallOrNat,
    Probing,
}

#[derive(Clone, Debug, Serialize)]
pub struct MemberView {
    pub id: Id,
    pub name: String,
    pub code: String,
    pub roles: Vec<Id>,
    pub is_owner: bool,
    pub online: bool,
    /// Our link to this member.
    pub conn: ConnKind,
    pub rtt_ms: Option<u32>,
    pub relay_reason: Option<RelayReason>,
    /// The member's own link report (ours for us); None from clients that don't send one.
    pub link: Option<crate::wire::Link>,
    pub voice: Option<VoiceState>,
}

#[derive(Clone, Debug, Serialize)]
pub struct InviteView {
    pub id: Id,
    pub created_by: Id,
    pub expires: Option<u64>,
    pub max_uses: Option<u32>,
    pub uses: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct SpaceView {
    pub id: Id,
    pub name: String,
    pub owner: Id,
    /// Members connect only through relays; inactive here until relay-only is on.
    pub relay_required: bool,
    pub is_dm: bool,
    /// Trust tier limits: largest attachment, and largest image that loads without a click.
    pub max_file: u64,
    pub auto_image: u64,
    pub my_perms: Vec<String>,
    pub channels: Vec<ChannelView>,
    pub roles: Vec<RoleView>,
    pub members: Vec<MemberView>,
    pub bans: Vec<Id>,
    pub invites: Vec<InviteView>,
}

#[derive(Clone, Debug, Serialize)]
pub struct MessageView {
    pub id: Id,
    pub space: Id,
    pub channel: Id,
    pub author: Id,
    pub ts: u64,
    pub text: String,
    pub reply_to: Option<Id>,
    pub edited: bool,
    /// Unix ms when the message vanishes everywhere.
    pub expires: Option<u64>,
    pub files: Vec<crate::msg::FileRef>,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub relay_only: bool,
    /// relay_only was turned on by a relay-required space's gate, not by hand: it turns itself
    /// off at the next start once no such space is left.
    pub relay_auto: bool,
    pub relays: Vec<String>,
    pub noise_suppression: bool,
    /// 0 = off, 1 = natural (wet/dry blend), 2 = strong (full RNNoise)
    pub ns_level: u8,
    pub auto_gain_control: bool,
    pub mic_gain_db: f32,
    pub voice_quality: VoiceQuality,
    pub connection_mode: ConnectionMode,
    #[serde(default = "default_true")]
    pub stream_tree: bool,
    pub echo_cancellation: bool,
    pub push_to_talk: bool,
    pub ptt_key: String,
    pub vad_threshold: f32,
    /// Hear people from the side of the ring they sit on (stereo panning).
    pub spatial_audio: bool,
    pub quick_share_full_screen: bool,
    pub input: Option<String>,
    pub output: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            relay_only: false,
            relay_auto: false,
            relays: vec![],
            noise_suppression: true,
            ns_level: 1,
            auto_gain_control: true,
            mic_gain_db: 0.0,
            voice_quality: VoiceQuality::Clear,
            connection_mode: ConnectionMode::Auto,
            stream_tree: true,
            echo_cancellation: true,
            push_to_talk: false,
            ptt_key: "KeyV".into(),
            vad_threshold: 0.3,
            spatial_audio: false,
            quick_share_full_screen: false,
            input: None,
            output: None,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct NetworkDiagnostics {
    pub connection_mode: ConnectionMode,
    pub active_relay_only: bool,
    pub nat_mapping_varies: Option<bool>,
    pub udp_v4: Option<bool>,
    pub udp_v6: Option<bool>,
    pub captive_portal: Option<bool>,
    pub preferred_relay: Option<String>,
    pub direct_peers: u32,
    pub relay_peers: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct AudioStats {
    pub quality: VoiceQuality,
    pub bitrate_bps: u32,
    pub ns_level: u8,
    pub agc: bool,
    pub mic_gain_db: f32,
    pub input_rate: u32,
    pub output_rate: u32,
    pub jitter_ms: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct MyVoice {
    pub space: Id,
    pub channel: Id,
    pub muted: bool,
    pub deafened: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FriendStatusView {
    Accepted,
    PendingIn,
    PendingOut,
}

#[derive(Clone, Debug, Serialize)]
pub struct FriendView {
    pub id: Id,
    pub name: String,
    pub code: String,
    pub status: FriendStatusView,
    pub online: bool,
    pub conn: ConnKind,
    pub rtt_ms: Option<u32>,
    pub relay_reason: Option<RelayReason>,
    pub link: Option<crate::wire::Link>,
    pub bio: String,
    pub orb_color: u32,
    pub photo: Option<Id>,
    pub mutual_spaces: Vec<Id>,
}

#[derive(Clone, Debug, Serialize)]
pub struct BlockedView {
    pub id: Id,
    pub name: String,
    pub code: String,
    pub blocked_at: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Snapshot {
    pub active_relay_only: bool,
    pub profiles: std::collections::HashMap<Id, ProfileView>,
    pub me: Me,
    pub spaces: Vec<SpaceView>,
    pub friends: Vec<FriendView>,
    pub blocked: Vec<BlockedView>,
    pub settings: Settings,
    pub voice: Option<MyVoice>,
    pub online: bool,
    /// For each watched stream `sharer -> via (Some(forwarder) | None for direct)`.
    pub stream_routes: std::collections::HashMap<Id, Option<Id>>,
    /// While sharing: `(direct_root_watchers, tree_forwarded_watchers)`.
    pub stream_tree_stats: Option<(u32, u32)>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AudioDevices {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub input: Option<String>,
    pub output: Option<String>,
}

/// Everything the core pushes to the shell.
#[derive(Debug)]
pub enum Event {
    /// State changed; the shell should send a fresh snapshot (it debounces).
    Changed,
    Message(MessageView),
    /// Messages purged (deleted or expired): (space, channel, id).
    Removed(Vec<(Id, Id, Id)>),
    /// A file transfer advanced: bytes stored so far of `size` (`have == size`: ready).
    FileProgress {
        hash: Id,
        have: u64,
        size: u64,
    },
    Levels(Vec<(Id, f32)>),
    Notice {
        error: bool,
        text: String,
    },
    StreamEnded(Id),
    /// We're sharing and a watcher needs a key frame.
    StreamKeyframe,
    /// We're sharing and a watcher's link can't keep up: lower the encoder bitrate.
    StreamCongested,
}

/// Human-comparable safety code from a public key: 12 Crockford base32 chars, 3 groups.
pub fn safety_code(id: &Id) -> String {
    let h = Id::hash("halka/safety/v1", &id.0);
    let s = data_encoding::BASE32_NOPAD.encode(&h.0[..8]);
    let s: String = s.chars().take(12).collect();
    format!("{}-{}-{}", &s[0..4], &s[4..8], &s[8..12])
}
