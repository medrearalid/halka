// IPC contract between the Rust core (app/src-tauri) and the web UI.
// Source of truth for both sides. Rust mirrors these shapes in crates/core/src/api.rs
// (serde, snake_case fields). Tauri command *argument* names are camelCase on the JS side.

export type Id = string; // lowercase hex of a 32-byte key or hash

export type Perm =
  | "admin" // everything below, bypasses channel privacy
  | "manage_space" // rename space
  | "manage_channels"
  | "manage_roles" // create/edit/assign roles ranked below own highest role
  | "manage_messages" // delete others' messages
  | "kick"
  | "ban"
  | "invite"
  | "send" // text chat
  | "speak" // voice
  | "stream"; // screen share

export interface Me {
  id: Id;
  name: string;
  /** Short, human-comparable safety code derived from the public key, e.g. "KQ4M-7TXA-P2LD". */
  code: string;
  /** Shareable persistent code to add this peer as a friend outside shared servers. */
  friend_code: string;
}

export type ChannelKind = "text" | "voice";

export interface ChannelView {
  id: Id;
  name: string;
  kind: ChannelKind;
  /** null = visible to everyone; otherwise only these roles (+ admins/owner). */
  private_roles: Id[] | null;
  /** Member ids currently connected to this voice channel (voice channels only). */
  voice: Id[];
  /** Member ids currently screen-sharing in this voice channel. */
  streams: Id[];
  unread: number;
  /** Default message lifetime (ms); senders may only shorten it. */
  ttl_ms: number | null;
  left: boolean;
}

export interface RoleView {
  id: Id;
  name: string;
  /** 0xRRGGBB */
  color: number;
  perms: Perm[];
  /** Higher rank outranks lower. Owner is above every role. */
  rank: number;
}

export type ConnKind = "self" | "direct" | "relay" | "none";

export type RelayReason =
  | "space_policy"
  | "local_relay_mode"
  | "peer_relay_mode"
  | "symmetric_nat"
  | "firewall_or_nat"
  | "probing";

export type VoiceQuality = "balanced" | "clear" | "studio";
export type ConnectionMode = "auto" | "direct_only" | "relay_only";

export interface VoiceState {
  channel: Id;
  muted: boolean;
  deafened: boolean;
  streaming: boolean;
}

export interface MemberView {
  id: Id;
  name: string;
  code: string;
  roles: Id[];
  is_owner: boolean;
  online: boolean;
  /** Our link to this member. */
  conn: ConnKind;
  rtt_ms: number | null;
  relay_reason: RelayReason | null;
  /** The member's own link report (ours for us); null from older clients. */
  link: LinkView | null;
  voice: VoiceState | null;
}

export interface LinkView {
  /** Median RTT to the peers they measure (their voice room, else everyone). */
  ms: number | null;
  direct: number;
  relay: number;
  /** They run relay-only: every link to them is relayed. */
  hidden_ip: boolean;
}

export interface InviteView {
  /** invite public key */
  id: Id;
  created_by: Id;
  /** unix ms, null = never */
  expires: number | null;
  max_uses: number | null;
  uses: number;
}

export interface SpaceView {
  id: Id;
  name: string;
  owner: Id;
  /** Members connect only through relays; inactive on this device until relay-only is active. */
  relay_required: boolean;
  is_dm: boolean;
  /** Trust tier limits (bytes): largest attachment; largest image that loads without a click. */
  max_file: number;
  auto_image: number;
  /** Effective space-level permissions of the local user. */
  my_perms: Perm[];
  channels: ChannelView[];
  roles: RoleView[];
  members: MemberView[];
  bans: Id[];
  invites: InviteView[];
}

export interface MessageView {
  id: Id;
  space: Id;
  channel: Id;
  author: Id;
  /** unix ms (author clock) */
  ts: number;
  text: string;
  reply_to: Id | null;
  edited: boolean;
  /** unix ms when the message vanishes everywhere */
  expires: number | null;
  files: FileRef[];
}

export interface FileRef {
  /** blake3 of the plain bytes */
  hash: Id;
  size: number;
  name: string;
  mime: string;
  /** [width, height] when the sender attached a WebP image */
  image: [number, number] | null;
}

export interface AudioDevices {
  inputs: string[];
  outputs: string[];
  input: string | null; // null = system default
  output: string | null;
}

export interface Settings {
  /** Hide your IP from peers: only connect through relays. Requires restart. */
  relay_only: boolean;
  relay_auto: boolean;
  /** Custom relay URLs; empty = built-in public relays. Requires restart. */
  relays: string[];
  noise_suppression: boolean;
  /** 0 = off, 1 = natural, 2 = strong */
  ns_level: number;
  auto_gain_control: boolean;
  mic_gain_db: number;
  voice_quality: VoiceQuality;
  connection_mode: ConnectionMode;
  stream_tree: boolean;
  echo_cancellation: boolean;
  /** Push-to-talk instead of voice activity. */
  push_to_talk: boolean;
  /** KeyboardEvent.code, e.g. "KeyV" (used while window focused) */
  ptt_key: string;
  /** 0..1 voice-activity threshold */
  vad_threshold: number;
  /** Hear people from the side of the ring they sit on. */
  spatial_audio: boolean;
  quick_share_full_screen: boolean;
}

export interface AudioStats {
  quality: VoiceQuality;
  bitrate_bps: number;
  ns_level: number;
  agc: boolean;
  mic_gain_db: number;
  input_rate: number;
  output_rate: number;
  jitter_ms: number;
}

export interface NetworkDiagnostics {
  connection_mode: ConnectionMode;
  active_relay_only: boolean;
  nat_mapping_varies: boolean | null;
  udp_v4: boolean | null;
  udp_v6: boolean | null;
  captive_portal: boolean | null;
  preferred_relay: string | null;
  direct_peers: number;
  relay_peers: number;
}

export interface FirewallStatus {
  supported: boolean;
  allowed: boolean;
  exe: string;
}

export type FriendStatus = "accepted" | "pending_in" | "pending_out";

export interface FriendView {
  id: Id;
  name: string;
  code: string;
  status: FriendStatus;
  online: boolean;
  conn: ConnKind;
  rtt_ms: number | null;
  relay_reason: RelayReason | null;
  link: LinkView | null;
  bio: string;
  orb_color: number;
  photo: Id | null;
  mutual_spaces: Id[];
}

export interface BlockedView {
  id: Id;
  name: string;
  code: string;
  blocked_at: number;
}

export interface Snapshot {
  active_relay_only: boolean;
  me: Me;
  profiles: Record<Id, ProfileView | undefined>;
  spaces: SpaceView[];
  friends: FriendView[];
  blocked: BlockedView[];
  settings: Settings;
  /** the voice channel we're in, if any */
  voice: { space: Id; channel: Id; muted: boolean; deafened: boolean } | null;
  /** true once the network endpoint is up */
  online: boolean;
  stream_routes: Record<Id, Id | null>;
  stream_tree_stats: [number, number] | null;
}

export interface ProfileView {
  orb_color: number;
  bio: string;
  photo: Id | null;
}

export type PhotoEdit = { kind: "keep" | "remove" } | { kind: "replace"; data: string };

// ---------------------------------------------------------------- commands
// invoke<Ret>(name, args). All commands reject with a human-readable string on error.
export interface Commands {
  snapshot: { args: {}; ret: Snapshot };
  set_name: { args: { name: string }; ret: void };
  update_profile: { args: { name: string; orbColor: number; bio: string; photo: PhotoEdit }; ret: void };
  profile_photo: { args: { member: Id; hash: Id }; ret: string };

  create_space: { args: { name: string; relayRequired: boolean }; ret: Id };
  create_dm: { args: { name: string; relayRequired: boolean }; ret: Id };
  /** Accepts a "halka:…" invite code. Resolves with the space id once joined. */
  join_space: { args: { code: string }; ret: Id };
  leave_space: { args: { space: Id }; ret: void };
  transfer_owner: { args: { space: Id; to: Id }; ret: void };
  /** Owner only: ends the halka for every member. */
  delete_space: { args: { space: Id }; ret: void };
  send_friend_request: { args: { target: string }; ret: Id };
  accept_friend: { args: { member: Id }; ret: void };
  remove_friend: { args: { member: Id }; ret: void };
  block_user: { args: { member: Id; nameHint?: string | null }; ret: void };
  unblock_user: { args: { member: Id }; ret: void };
  open_dm_with: { args: { peer: Id }; ret: Id };
  invite_peer_to_space: { args: { space: Id; peer: Id }; ret: void };
  clear_channel_history: { args: { space: Id; channel: Id }; ret: void };
  leave_channel: { args: { space: Id; channel: Id }; ret: void };
  rejoin_channel: { args: { space: Id; channel: Id }; ret: void };
  mark_channel_read: { args: { space: Id; channel: Id }; ret: void };
  mark_space_read: { args: { space: Id }; ret: void };
  /** Owner only, one-way: members may connect only through relays. Revokes existing invites. */
  require_relay: { args: { space: Id }; ret: void };
  rename_space: { args: { space: Id; name: string }; ret: void };
  /** expiresInMs/maxUses null = unlimited. Returns the shareable code. */
  create_invite: {
    args: { space: Id; expiresInMs: number | null; maxUses: number | null };
    ret: string;
  };
  revoke_invite: { args: { space: Id; invite: Id }; ret: void };

  create_channel: {
    args: { space: Id; name: string; kind: ChannelKind; privateRoles: Id[] | null };
    ret: Id;
  };
  update_channel: {
    args: { space: Id; channel: Id; name: string; privateRoles: Id[] | null };
    ret: void;
  };
  delete_channel: { args: { space: Id; channel: Id }; ret: void };

  create_role: {
    args: { space: Id; name: string; color: number; perms: Perm[]; rank: number };
    ret: Id;
  };
  update_role: {
    args: { space: Id; role: Id; name: string; color: number; perms: Perm[]; rank: number };
    ret: void;
  };
  move_role: { args: { space: Id; role: Id; target: Id }; ret: void };
  delete_role: { args: { space: Id; role: Id }; ret: void };
  assign_role: { args: { space: Id; member: Id; role: Id; on: boolean }; ret: void };
  kick: { args: { space: Id; member: Id }; ret: void };
  ban: { args: { space: Id; member: Id; on: boolean }; ret: void };

  /** Newest-last page of messages older than `before` (unix ms, null = latest). Marks channel read. */
  messages: {
    args: { space: Id; channel: Id; before: number | null; limit: number };
    ret: MessageView[];
  };
  send_message: {
    args: { space: Id; channel: Id; text: string; replyTo: Id | null; ttlMs?: number | null; files?: Id[] };
    ret: Id;
  };
  set_channel_ttl: { args: { space: Id; channel: Id; ttlMs: number | null }; ret: void };
  /** Attachments: begin → raw chunks (u32 LE handle ++ bytes) → end. */
  attach_begin: { args: { space: Id; name: string; size: number }; ret: number };
  attach_chunk: { args: ArrayBuffer; ret: void };
  attach_end: { args: { handle: number }; ret: FileRef };
  attach_cancel: { args: { handle: number }; ret: void };
  /** A finished attachment removed before sending. */
  attach_discard: { args: { hash: Id }; ret: void };
  /** Raw bytes of a downloaded, validated inline WebP. */
  file_bytes: { args: { space: Id; msg: Id; hash: Id }; ret: ArrayBuffer };
  file_ready: { args: { hash: Id }; ret: boolean };
  fetch_file: { args: { space: Id; msg: Id; hash: Id }; ret: void };
  /** Saves into Downloads (marked as from the internet); returns the path. */
  save_file: { args: { space: Id; msg: Id; hash: Id }; ret: string };
  reveal_file: { args: { path: string }; ret: void };
  edit_message: { args: { space: Id; message: Id; text: string }; ret: void };
  delete_message: { args: { space: Id; message: Id }; ret: void };

  voice_join: { args: { space: Id; channel: Id }; ret: void };
  voice_leave: { args: {}; ret: void };
  set_muted: { args: { muted: boolean }; ret: void };
  set_deafened: { args: { deafened: boolean }; ret: void };
  /** Push-to-talk key state (only meaningful when settings.push_to_talk). */
  set_ptt: { args: { down: boolean }; ret: void };
  /** 0..2, 1 = unchanged */
  set_peer_volume: { args: { member: Id; volume: number }; ret: void };
  /** Local microphone test outside a room: feeds `levels` for self, sends nothing. */
  mic_test: { args: { on: boolean; loopback?: boolean }; ret: void };
  audio_stats: { args: {}; ret: AudioStats | null };
  network_diagnostics: { args: {}; ret: NetworkDiagnostics };
  force_direct_reconnect: { args: {}; ret: NetworkDiagnostics };
  firewall_status: { args: {}; ret: FirewallStatus };
  fix_firewall: { args: {}; ret: FirewallStatus };
  audio_devices: { args: {}; ret: AudioDevices };
  set_audio_devices: { args: { input: string | null; output: string | null }; ret: void };

  get_settings: { args: {}; ret: Settings };
  set_settings: { args: { settings: Settings }; ret: void };

  // ---- screen share (see "Stream wire format" below)
  capture_sources: { args: {}; ret: CaptureSource[] };
  capture_start: { args: { id: string; source: string; preset: string }; ret: void };
  capture_stop: { args: { id: string }; ret: void };
  capture_preview: { args: { id: string; preview: unknown }; ret: void };
  return_watch_focus: { args: { userInitiated: boolean }; ret: void };
  /** Announce we're sharing in our current voice channel. */
  stream_start: { args: {}; ret: void };
  /** Body is a raw ArrayBuffer packet (NOT json): invoke("stream_packet", packet). */
  stream_packet: { args: ArrayBuffer; ret: void };
  stream_stop: { args: {}; ret: void };
  /** Start receiving a member's stream; packets arrive on `channel` (tauri Channel<ArrayBuffer>). */
  watch: { args: { member: Id; channel: unknown }; ret: void };
  unwatch: { args: { member: Id }; ret: void };

  // ---- self-update (installed builds only; dev builds stay "idle")
  update_status: { args: {}; ret: UpdateStatus };
  /** Check again now. */
  update_retry: { args: {}; ret: void };
  /** Install the downloaded update now, even mid-call. */
  update_restart_now: { args: {}; ret: void };
  /** Relaunch the app (relay-only applies at bind time). */
  restart_app: { args: { resume: string }; ret: void };
  /** The `resume` given to restart_app, once. */
  take_resume: { args: {}; ret: string | null };
}

export type UpdateStatus =
  | { state: "idle" }
  | { state: "checking" }
  | { state: "downloading"; version: string; pct: number | null }
  | { state: "ready"; version: string }
  | { state: "error"; message: string; detail: string };

// ---------------------------------------------------------------- events
// listen(name, e => e.payload)
export interface Events {
  /** Full state; emitted on any change (debounced). */
  snapshot: Snapshot;
  /** New or edited message. */
  message: MessageView;
  /** Messages purged everywhere (deleted or expired). */
  removed: { space: Id; channel: Id; id: Id }[];
  /** Download progress; have === size means ready, size 0 means failed. */
  file_progress: { hash: Id; have: number; size: number };
  /** Voice levels 0..1 by member id (incl. self), ~20 Hz while in a voice channel. */
  levels: Record<Id, number>;
  /** Transient notice for the user. */
  notice: { kind: "info" | "error"; text: string };
  /** A watched stream ended. */
  stream_ended: { member: Id };
  capture_ended: { id: string; error: string | null };
  capture_quick_started: { id: string };
  capture_feedback: { live: boolean };
  watch_fullscreen: { space: Id; channel: Id; member: Id } | null;
  update: UpdateStatus;
}

export interface CaptureSource {
  id: string;
  kind: "monitor" | "window";
  title: string;
  width: number;
  height: number;
  fps: number;
}

// ---------------------------------------------------------------- stream wire format
// Every packet (both directions) is:
//   byte 0      : kind  0 = config (payload = UTF-8 JSON StreamConfig)
//                       1 = key frame chunk, 2 = delta frame chunk
//   bytes 1..9  : u64 little-endian timestamp in microseconds (EncodedVideoChunk.timestamp)
//   bytes 9..   : payload (EncodedVideoChunk data; H.264 in Annex-B so SPS/PPS ride in key frames)
// The sharer sends a config packet before the first key frame and whenever it changes.
// The core re-sends the latest config to each new watcher, then waits for the next key frame.
// The sharer UI must produce a key frame at least every 2 s, and on demand: the core emits the
// `stream_keyframe` event when a new watcher arrives.
export interface StreamConfig {
  codec: string; // e.g. "avc1.64002A", "vp09.00.10.08"
  width: number;
  height: number;
}
export const STREAM_KIND_CONFIG = 0;
export const STREAM_KIND_KEY = 1;
export const STREAM_KIND_DELTA = 2;
export const STREAM_MAX_PACKET = 4 * 1024 * 1024;

export interface ExtraEvents {
  /** Sharer side: please emit a key frame now. */
  stream_keyframe: {};
  /** Sharer side: a watcher's link is saturated; lower the bitrate. */
  stream_congestion: {};
}
