//! The node: owns identity, storage, the iroh endpoint and all spaces, and exposes the
//! command surface used by the shell. Connection handling lives in `net.rs`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, Weak};

use anyhow::{Context, Result, bail, ensure};
use iroh::address_lookup::MemoryLookup;
use iroh::endpoint::{Connection, presets};
use iroh::{Endpoint, RelayMode, Watcher as _};
use parking_lot::{Mutex, RwLock};
use tokio::sync::{mpsc, oneshot};

use crate::api::{self, ConnKind, Event, Settings, Snapshot};
use crate::id::{self, Id};
use crate::invite::InviteCode;
use crate::msg::{self, Msg, MsgBody, SignedMsg};
use crate::op::{self, ChannelKind, OpBody, SignedOp};
use crate::perm::Perms;
use crate::profile::Profile;
use crate::space::{SpaceLog, create_genesis};
use crate::store::{Store, StoredMsg};
use crate::voice::{Voice, VoiceOptions};
use crate::wire::{self, Frame, Presence};

pub type StreamSink = Arc<dyn Fn(Vec<u8>) + Send + Sync>;

pub(crate) struct Peer {
    pub conn: Connection,
    pub tx: mpsc::Sender<Frame>,
    /// Spaces this connection may talk about (both sides members).
    pub spaces: BTreeSet<Id>,
    /// Remote is joining this space with an invite and isn't a member yet.
    pub joining: Option<Id>,
    /// Who dialed (for deterministic duplicate-connection resolution).
    pub dialer: Id,
    /// The remote's own latest link report and when it arrived.
    pub link: Option<(wire::Link, std::time::Instant)>,
    /// Last time any frame or datagram arrived from this peer.
    pub last_rx: std::time::Instant,
    /// When this connection was established (used to distinguish initial probing from settled relay).
    pub connected_at: std::time::Instant,
}

pub(crate) struct MyVoice {
    pub space: Id,
    pub channel: Id,
    pub muted: bool,
    pub deafened: bool,
    pub streaming: bool,
    pub engine: Option<Voice>,
}

pub(crate) struct Watcher {
    pub tx: mpsc::Sender<WatchPacket>,
    pub skipping: bool,
    /// Delay-based congestion: windowed minimum RTT, the path kind it was measured on, and
    /// when the window started.
    pub base: Option<(u32, bool, std::time::Instant)>,
}

pub(crate) struct WatchPacket {
    pub at: std::time::Instant,
    pub data: Arc<Vec<u8>>,
    pub config: Option<Arc<Vec<u8>>>,
}

pub(crate) struct PendingJoin {
    pub invite: iroh::SecretKey,
    pub done: Option<oneshot::Sender<Result<()>>>,
}

pub(crate) struct St {
    pub name: String,
    pub profiles: HashMap<Id, Profile>,
    pub settings: Settings,
    pub spaces: BTreeMap<Id, SpaceLog>,
    pub peers: HashMap<Id, Peer>,
    /// (space, member) -> remote voice presence
    pub presence: HashMap<(Id, Id), Presence>,
    pub voice: Option<MyVoice>,
    pub joins: HashMap<Id, PendingJoin>,
    pub watchers: HashMap<Id, Watcher>,
    pub stream_config: Option<Arc<Vec<u8>>>,
    /// Sharer side: `child_watcher -> parent_forwarder` for tree-forwarded watchers.
    pub stream_tree: HashMap<Id, Id>,
    pub watching: HashMap<Id, (StreamSink, Arc<Mutex<Option<u64>>>)>,
    /// Watcher side: `sharer -> parent_forwarder` when receiving via tree relay.
    pub stream_via: HashMap<Id, Id>,
    /// Tier-1 forwarder side: `sharer -> child -> packet_sender`.
    pub forward_out: HashMap<Id, HashMap<Id, mpsc::Sender<WatchPacket>>>,
    /// Tier-1 forwarder side: latest config packet per `sharer`.
    pub forward_config: HashMap<Id, Arc<Vec<u8>>>,
    pub online: bool,
    /// Local mic test outside rooms (settings meter); sends nothing.
    pub mic_test: Option<Voice>,
    /// Attachments being written from the UI, by handle.
    pub uploads: HashMap<u32, crate::files::Writer>,
    pub next_upload: u32,
    /// Our finished attachments waiting to be sent (hash -> ref).
    pub staged: HashMap<Id, msg::FileRef>,
    /// Files being downloaded, and the request per (source, hash).
    pub fetching: BTreeSet<Id>,
    pub downloads: HashMap<(Id, Id), crate::files::Download>,
    /// Blocking/friends/channel hygiene
    pub friends: HashMap<Id, crate::store::StoredFriend>,
    pub blocked: HashMap<Id, crate::store::StoredBlocked>,
    pub left_channels: BTreeSet<(Id, Id)>,
    pub cutoffs: HashMap<(Id, Id), u64>,
    pub pending_dm_invites: HashMap<(Id, Id), (String, String)>,
    /// Upload slots per peer.
    pub serving: HashMap<Id, Arc<tokio::sync::Semaphore>>,
}

pub(crate) struct Inner {
    pub key: iroh::SecretKey,
    pub me: Id,
    pub store: Store,
    pub ep: Endpoint,
    pub active_relay_only: bool,
    pub ev: mpsc::UnboundedSender<Event>,
    pub st: Mutex<St>,
    /// Connections that should receive our voice datagrams.
    pub voice_targets: RwLock<Vec<Connection>>,
    pub last_keyframe: Mutex<std::time::Instant>,
    pub last_congestion: Mutex<std::time::Instant>,
    /// Commands may run on a non-runtime thread (Tauri sync commands): spawn through this.
    pub rt: tokio::runtime::Handle,
    /// A message with an earlier deadline than the sweeper is sleeping towards arrived.
    pub expiry_wake: Arc<tokio::sync::Notify>,
}

#[derive(Clone)]
pub struct Node(pub(crate) Arc<Inner>);

impl Inner {
    pub fn emit(&self, e: Event) {
        if matches!(e, Event::StreamCongested) {
            let mut last = self.last_congestion.lock();
            if last.elapsed() < std::time::Duration::from_millis(1500) {
                return;
            }
            *last = std::time::Instant::now();
        }
        if matches!(e, Event::StreamKeyframe) {
            // watchers can ask for key frames; never let them turn the encoder into all-intra
            let mut last = self.last_keyframe.lock();
            if last.elapsed() < std::time::Duration::from_millis(700) {
                return;
            }
            *last = std::time::Instant::now();
        }
        let _ = self.ev.send(e);
    }
    pub fn notice(&self, error: bool, text: impl Into<String>) {
        self.emit(Event::Notice {
            error,
            text: text.into(),
        });
    }
}

impl Node {
    pub async fn start(data_dir: &Path) -> Result<(Node, mpsc::UnboundedReceiver<Event>)> {
        std::fs::create_dir_all(data_dir)?;
        let store = Store::open(&data_dir.join("halka.redb"))?;
        let key = crate::identity::load_or_create(&store)?;
        let me: Id = key.public().into();
        let mut settings: Settings = store
            .meta("settings")?
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let name = store
            .meta("name")?
            .and_then(|b| String::from_utf8(b).ok())
            .unwrap_or_default();
        let profiles = store.load_profiles()?;
        let friends = store.load_friends()?;
        let blocked = store.load_blocked()?;
        let left_channels = store.load_left_channels()?;
        let cutoffs = store.load_cutoffs()?;
        let pending_dm_invites = store.load_pending_dm_invites()?;

        let mut spaces = BTreeMap::new();
        for (sid, ops) in store.load_spaces()? {
            let Some(g) = ops.iter().find(|o| o.id() == sid).cloned() else {
                continue;
            };
            let mut log = SpaceLog::new(g)?;
            log.insert_many(ops);
            if log.state.is_member(&me) {
                spaces.insert(sid, log);
            }
        }

        if auto_relay_expired(&settings, &spaces) {
            settings.relay_only = false;
            settings.relay_auto = false;
            settings.connection_mode = api::ConnectionMode::Auto;
            store.set_meta("settings", &serde_json::to_vec(&settings)?)?;
        } else if settings.relay_only && settings.connection_mode == api::ConnectionMode::Auto {
            settings.connection_mode = api::ConnectionMode::RelayOnly;
        } else if settings.connection_mode == api::ConnectionMode::RelayOnly {
            settings.relay_only = true;
        }

        let lookup = MemoryLookup::new();
        for (m, addr) in store.peer_addrs()? {
            if let Ok(a) = postcard::from_bytes::<iroh::EndpointAddr>(&addr)
                && Id::from(a.id) == m
            {
                lookup.add_endpoint_info(a);
            }
        }
        let ep = bind_with_fallback(&key, &lookup, &settings)
            .await
            .context("ağ başlatılamadı")?;

        let (tx, rx) = mpsc::unbounded_channel();
        let inner = Arc::new(Inner {
            key,
            me,
            store,
            ep,
            active_relay_only: settings.relay_only,
            ev: tx,
            st: Mutex::new(St {
                name,
                profiles,
                settings,
                spaces,
                peers: HashMap::new(),
                presence: HashMap::new(),
                voice: None,
                joins: HashMap::new(),
                watchers: HashMap::new(),
                stream_config: None,
                stream_tree: HashMap::new(),
                watching: HashMap::new(),
                stream_via: HashMap::new(),
                forward_out: HashMap::new(),
                forward_config: HashMap::new(),
                online: false,
                mic_test: None,
                uploads: HashMap::new(),
                next_upload: 0,
                staged: HashMap::new(),
                fetching: BTreeSet::new(),
                downloads: HashMap::new(),
                friends,
                blocked,
                left_channels,
                cutoffs,
                pending_dm_invites,
                serving: HashMap::new(),
            }),
            voice_targets: RwLock::new(Vec::new()),
            rt: tokio::runtime::Handle::current(),
            last_congestion: Mutex::new(std::time::Instant::now()),
            last_keyframe: Mutex::new(
                std::time::Instant::now() - std::time::Duration::from_secs(5),
            ),
            expiry_wake: Arc::new(tokio::sync::Notify::new()),
        });
        {
            let mut st = inner.st.lock();
            if !st.name.trim().is_empty() {
                let n = st.name.clone();
                publish_name(&inner, &mut st, &n);
            }
        }
        crate::net::spawn_background(&inner);
        spawn_expiry(&inner);
        Ok((Node(inner), rx))
    }

    pub fn id(&self) -> Id {
        self.0.me
    }

    pub async fn shutdown(&self) {
        {
            let mut st = self.0.st.lock();
            st.voice = None;
            st.mic_test = None;
            st.peers.clear();
            st.watchers.clear();
            st.stream_tree.clear();
            st.watching.clear();
            st.stream_via.clear();
            st.forward_out.clear();
            st.forward_config.clear();
        }
        self.0.voice_targets.write().clear();
        self.0.ep.close().await;
    }

    // ------------------------------------------------------------------ snapshot

    pub fn snapshot(&self) -> Snapshot {
        let i = &self.0;
        let st = i.st.lock();
        let spaces: Vec<_> = st
            .spaces
            .values()
            .map(|log| space_view(i, &st, log))
            .collect();
        let mut profiles = HashMap::new();
        for id in std::iter::once(i.me)
            .chain(spaces.iter().flat_map(|space| space.members.iter().map(|m| m.id)))
            .chain(st.friends.keys().copied())
        {
            if let Some(profile) = st.profiles.get(&id) {
                profiles.entry(id).or_insert_with(|| profile.view());
            }
        }
        let (friends, blocked) = crate::social::friend_views(i, &st);
        let stream_routes: HashMap<Id, Option<Id>> = st
            .watching
            .keys()
            .map(|sharer| (*sharer, st.stream_via.get(sharer).copied()))
            .collect();
        let stream_tree_stats = st
            .voice
            .as_ref()
            .filter(|v| v.streaming)
            .map(|_| (st.watchers.len() as u32, st.stream_tree.len() as u32));
        Snapshot {
            active_relay_only: i.active_relay_only,
            profiles,
            me: api::Me {
                id: i.me,
                name: st.name.clone(),
                code: api::safety_code(&i.me),
                friend_code: crate::social::friend_code(i.me, i.active_relay_only),
            },
            spaces,
            friends,
            blocked,
            settings: st.settings.clone(),
            voice: st.voice.as_ref().map(|v| api::MyVoice {
                space: v.space,
                channel: v.channel,
                muted: v.muted,
                deafened: v.deafened,
            }),
            online: st.online,
            stream_routes,
            stream_tree_stats,
        }
    }

    // ------------------------------------------------------------------ identity

    pub fn set_name(&self, name: &str) -> Result<()> {
        let name = name.trim();
        op::check_name(name)?;
        let i = &self.0;
        let mut st = i.st.lock();
        i.store.set_meta("name", name.as_bytes())?;
        publish_name(i, &mut st, name);
        drop(st);
        i.emit(Event::Changed);
        Ok(())
    }

    // ------------------------------------------------------------------ spaces

    pub fn create_space(&self, name: &str, relay_required: bool) -> Result<Id> {
        self.create_space_inner(name, relay_required, false)
    }

    pub fn create_dm(&self, name: &str, relay_required: bool) -> Result<Id> {
        let label = if name.trim().is_empty() { "Özel Sohbet" } else { name.trim() };
        self.create_space_inner(label, relay_required, true)
    }

    fn create_space_inner(&self, name: &str, relay_required: bool, is_dm: bool) -> Result<Id> {
        let i = &self.0;
        let name = name.trim();
        let g = create_genesis(&i.key, name)?;
        let mut log = SpaceLog::new(g.clone())?;
        let sid = log.id;
        let mut ops = vec![g];
        let my_name = i.st.lock().name.clone();
        let my_name = if my_name.is_empty() {
            "Kurucu".to_string()
        } else {
            my_name
        };
        let (text_name, voice_name) = if is_dm {
            ("sohbet", "Sesli Arama")
        } else {
            ("genel", "Sohbet")
        };
        for body in [
            OpBody::SetName { name: my_name },
            OpBody::CreateChannel {
                name: text_name.into(),
                kind: ChannelKind::Text,
                private_roles: None,
            },
            OpBody::CreateChannel {
                name: voice_name.into(),
                kind: ChannelKind::Voice,
                private_roles: None,
            },
        ]
        .into_iter()
        .chain(is_dm.then_some(OpBody::MarkDm))
        .chain(relay_required.then_some(OpBody::RequireRelay))
        {
            ops.push(log.author(&i.key, body)?);
        }
        i.store.put_ops(&sid, &ops)?;
        i.st.lock().spaces.insert(sid, log);
        i.emit(Event::Changed);
        Ok(sid)
    }

    pub async fn join_space(&self, code: &str) -> Result<Id> {
        let i = self.0.clone();
        let c = InviteCode::decode(code)?;
        let key = c.key();
        let invite: Id = key.public().into();
        let find = |st: &St| {
            st.spaces
                .iter()
                .find(|(_, l)| l.state.invites.contains_key(&invite))
                .map(|(s, _)| *s)
        };
        {
            let st = i.st.lock();
            if let Some(s) = find(&st).filter(|s| st.spaces[s].state.is_member(&i.me)) {
                return Ok(s);
            }
        }
        ensure!(c.peer != i.me, "bu davet kodunu sen oluşturdun");
        ensure!(!c.relay || i.active_relay_only, RELAY_REQUIRED);
        let (done_tx, done_rx) = oneshot::channel();
        // filed under the invite key until the dialed member tells us the space (net::dial)
        i.st.lock().joins.insert(
            invite,
            PendingJoin {
                invite: key.clone(),
                done: Some(done_tx),
            },
        );
        let proof = id::sign(&key, op::DOMAIN_ADMIT, &op::join_proof_msg(&invite, &i.me));
        let req = wire::JoinReq { invite, proof };
        let dialer = i.clone();
        let peer = c.peer;
        tokio::spawn(async move {
            if let Err(e) = crate::net::dial(&dialer, peer, Some(req)).await {
                tracing::debug!("join dial failed: {e:#}");
                let mut st = dialer.st.lock();
                if let Some(d) = st
                    .joins
                    .values_mut()
                    .find(|j| Id::from(j.invite.public()) == invite)
                    .and_then(|j| j.done.take())
                {
                    let _ = d.send(Err(anyhow::anyhow!(
                        "davet edene ulaşılamadı; çevrimiçi olduğundan emin olup tekrar dene"
                    )));
                }
            }
        });
        let r = tokio::time::timeout(std::time::Duration::from_secs(45), done_rx).await;
        let mut st = i.st.lock();
        st.joins
            .retain(|_, j| Id::from(j.invite.public()) != invite);
        let sid = find(&st);
        if let Some(s) = sid.filter(|s| !st.spaces[s].state.is_member(&i.me)) {
            drop_space_locked(&i, &mut st, s);
        }
        match r {
            Ok(Ok(Ok(()))) => sid.context("halka bulunamadı"),
            Ok(Ok(Err(e))) => Err(e),
            _ => bail!("katılma zaman aşımına uğradı"),
        }
    }

    /// Owner only: ends the space for every member.
    pub fn delete_space(&self, space: Id) -> Result<()> {
        let i = &self.0;
        let mut st = i.st.lock();
        let log = st.spaces.get(&space).context("halka yok")?;
        ensure!(log.state.owner == i.me, "halkayı yalnızca kurucu silebilir");
        author(i, &mut st, space, OpBody::DeleteSpace)?;
        lose_space_locked(i, &mut st, space);
        drop(st);
        i.emit(Event::Changed);
        Ok(())
    }

    pub fn leave_space(&self, space: Id) -> Result<()> {
        let i = &self.0;
        let mut st = i.st.lock();
        let log = st.spaces.get(&space).context("halka yok")?;
        if log.state.owner == i.me {
            ensure!(log.state.is_dm, "kurucu halkadan ayrılamaz");
            if let Some(next_owner) = log.state.members.keys().find(|&&m| m != i.me).copied() {
                author(i, &mut st, space, OpBody::TransferOwner { to: next_owner })?;
            } else {
                author(i, &mut st, space, OpBody::DeleteSpace)?;
                lose_space_locked(i, &mut st, space);
                drop(st);
                i.emit(Event::Changed);
                return Ok(());
            }
        }
        author(i, &mut st, space, OpBody::Leave)?;
        if st.voice.as_ref().is_some_and(|v| v.space == space) {
            leave_voice_locked(i, &mut st);
        }
        drop_space_locked(i, &mut st, space);
        drop(st);
        i.emit(Event::Changed);
        Ok(())
    }

    pub fn transfer_owner(&self, space: Id, to: Id) -> Result<()> {
        self.op(space, OpBody::TransferOwner { to }).map(|_| ())
    }

    /// Generic control-op command (rename, channels, roles, members, invites).
    pub fn op(&self, space: Id, body: OpBody) -> Result<Id> {
        let i = &self.0;
        let del_channel = match &body {
            OpBody::DeleteChannel { channel } => Some(*channel),
            _ => None,
        };
        let mut st = i.st.lock();
        let id = author(i, &mut st, space, body)?;
        if let Some(ch) = del_channel {
            st.left_channels.remove(&(space, ch));
            let _ = i.store.set_channel_left(&space, &ch, false);
            st.cutoffs.remove(&(space, ch));
        }
        crate::net::enforce_access(i, &mut st);
        drop(st);
        if let Some(ch) = del_channel
            && let Ok(removed) = i.store.clear_channel(&space, &ch)
            && !removed.is_empty()
        {
            i.emit(Event::Removed(removed));
        }
        i.emit(Event::Changed);
        Ok(id)
    }

    pub fn create_invite(
        &self,
        space: Id,
        expires_in_ms: Option<u64>,
        max_uses: Option<u32>,
    ) -> Result<String> {
        let i = &self.0;
        let mut code = InviteCode::new(i.me);
        code.relay = i.st.lock().spaces.get(&space).is_some_and(|l| l.state.relay_required);
        let inv = code.key();
        let expires = expires_in_ms.map(|ms| id::now_ms().saturating_add(ms));
        let mut st = i.st.lock();
        author(
            i,
            &mut st,
            space,
            OpBody::CreateInvite {
                key: inv.public().into(),
                expires,
                max_uses,
            },
        )?;
        drop(st);
        i.emit(Event::Changed);
        Ok(code.encode())
    }

    // ------------------------------------------------------------------ messages

    pub fn messages(
        &self,
        space: Id,
        channel: Id,
        before: Option<u64>,
        limit: usize,
    ) -> Result<Vec<api::MessageView>> {
        let i = &self.0;
        {
            let st = i.st.lock();
            let log = st.spaces.get(&space).context("halka yok")?;
            ensure!(log.state.can_view(&i.me, &channel), "bu kanalı göremezsin");
        }
        let page = i
            .store
            .page(&space, &channel, before, limit.clamp(1, 200))?;
        if before.is_none()
            && let Some(last) = page.last()
        {
            i.store.mark_read(&space, &channel, last.msg.ts)?;
            i.emit(Event::Changed);
        }
        Ok(page.into_iter().map(msg_view).collect())
    }

    pub fn send_message(
        &self,
        space: Id,
        channel: Id,
        text: &str,
        reply_to: Option<Id>,
    ) -> Result<Id> {
        self.send_post(space, channel, text, reply_to, None, &[])
    }

    /// `ttl_ms`: the sender's timer; the channel's timer caps it. `files`: staged attachments.
    pub fn send_post(
        &self,
        space: Id,
        channel: Id,
        text: &str,
        reply_to: Option<Id>,
        ttl_ms: Option<u32>,
        files: &[Id],
    ) -> Result<Id> {
        let i = &self.0;
        let (ttl, relay, refs) = {
            let st = i.st.lock();
            let log = st.spaces.get(&space).context("halka yok")?;
            let cap = log.state.channels.get(&channel).context("kanal yok")?.ttl_ms;
            let ttl = match (ttl_ms, cap) {
                (Some(t), Some(c)) => Some(t.min(c)),
                (t, c) => t.or(c),
            };
            let refs = files
                .iter()
                .map(|h| st.staged.get(h).cloned().context("ek bulunamadı"))
                .collect::<Result<Vec<_>>>()?;
            (ttl, log.state.relay_required, refs)
        };
        msg::check_ttl(ttl)?;
        let max = crate::files::tier(relay).max_file;
        ensure!(
            refs.iter().all(|f| f.size <= max),
            "bu halkada dosyalar en fazla {} MB olabilir",
            max >> 20
        );
        let text = text.trim();
        let body = if ttl.is_none() && refs.is_empty() {
            msg::check_text(text)?;
            MsgBody::Text {
                text: text.to_string(),
                reply_to,
            }
        } else {
            if ttl.is_some() && relay {
                for f in &refs {
                    crate::files::move_to_ram(i, &f.hash)?;
                }
            }
            MsgBody::Post {
                text: text.to_string(),
                reply_to,
                ttl_ms: ttl,
                files: refs,
            }
        };
        let id = self.author_msg(space, channel, body)?;
        let mut st = i.st.lock();
        for h in files {
            st.staged.remove(h);
        }
        Ok(id)
    }

    pub fn edit_message(&self, space: Id, message: Id, text: &str) -> Result<()> {
        msg::check_text(text)?;
        let t = self.0.store.msg_view(&message)?.context("mesaj yok")?;
        ensure!(
            t.msg.author == self.0.me,
            "yalnızca kendi mesajını düzenleyebilirsin"
        );
        self.author_msg(
            space,
            t.msg.channel,
            MsgBody::Edit {
                target: message,
                text: text.to_string(),
            },
        )
        .map(|_| ())
    }

    pub fn delete_message(&self, space: Id, message: Id) -> Result<()> {
        let t = self.0.store.msg_view(&message)?.context("mesaj yok")?;
        self.author_msg(space, t.msg.channel, MsgBody::Delete { target: message })
            .map(|_| ())
    }

    fn author_msg(&self, space: Id, channel: Id, body: MsgBody) -> Result<Id> {
        let i = &self.0;
        let m = Msg {
            space,
            channel,
            author: i.me,
            ts: id::now_ms(),
            body,
        };
        let s = SignedMsg::sign(&i.key, &m)?;
        let id = s.id();
        let mut st = i.st.lock();
        crate::net::ingest_msg(i, &mut st, None, s, true)?;
        Ok(id)
    }

    // ------------------------------------------------------------------ voice

    pub fn voice_join(&self, space: Id, channel: Id) -> Result<()> {
        let i = &self.0;
        let mut st = i.st.lock();
        let log = st.spaces.get(&space).context("halka yok")?;
        ensure!(!log.state.locked(i.active_relay_only), RELAY_REQUIRED);
        let c = log.state.channels.get(&channel).context("oda yok")?;
        ensure!(c.kind == ChannelKind::Voice, "bu bir sesli oda değil");
        ensure!(log.state.can_view(&i.me, &channel), "bu odaya giremezsin");
        let can_speak = log.state.can_in(&i.me, &channel, Perms::SPEAK);
        if st.left_channels.remove(&(space, channel)) {
            let _ = i.store.set_channel_left(&space, &channel, false);
        }
        leave_voice_locked(i, &mut st);
        st.mic_test = None;
        let weak: Weak<Inner> = Arc::downgrade(&self.0);
        let send = Box::new(move |dg: Vec<u8>| {
            let Some(i) = weak.upgrade() else { return };
            let dg = bytes::Bytes::from(dg);
            for c in i.voice_targets.read().iter() {
                let _ = c.send_datagram(dg.clone());
            }
        });
        let opts = voice_opts(&st.settings);
        let engine = match Voice::start(&opts, send) {
            Ok(e) => Some(e),
            Err(e) => {
                i.notice(
                    true,
                    format!("Ses aygıtı açılamadı: {e:#}. Dinleyici olarak katıldın."),
                );
                None
            }
        };
        if let Some(e) = &engine {
            e.set_muted(!can_speak);
        }
        st.voice = Some(MyVoice {
            space,
            channel,
            muted: !can_speak,
            deafened: false,
            streaming: false,
            engine,
        });
        crate::net::voice_changed(i, &mut st);
        drop(st);
        i.emit(Event::Changed);
        Ok(())
    }

    pub fn voice_leave(&self) {
        let i = &self.0;
        let mut st = i.st.lock();
        leave_voice_locked(i, &mut st);
        drop(st);
        i.emit(Event::Changed);
    }

    pub fn set_muted(&self, muted: bool) -> Result<()> {
        let i = &self.0;
        let mut st = i.st.lock();
        let (space, channel) = st
            .voice
            .as_ref()
            .map(|v| (v.space, v.channel))
            .context("sesli odada değilsin")?;
        if !muted {
            ensure!(
                st.spaces[&space]
                    .state
                    .can_in(&i.me, &channel, Perms::SPEAK),
                "bu odada konuşma yetkin yok"
            );
        }
        let v = st.voice.as_mut().expect("checked");
        v.muted = muted;
        if let Some(e) = &v.engine {
            e.set_muted(muted);
        }
        crate::net::voice_changed(i, &mut st);
        drop(st);
        i.emit(Event::Changed);
        Ok(())
    }

    pub fn set_deafened(&self, deafened: bool) -> Result<()> {
        let i = &self.0;
        let mut st = i.st.lock();
        let v = st.voice.as_mut().context("sesli odada değilsin")?;
        v.deafened = deafened;
        if let Some(e) = &v.engine {
            e.set_deafened(deafened);
        }
        crate::net::voice_changed(i, &mut st);
        drop(st);
        i.emit(Event::Changed);
        Ok(())
    }

    /// Current voice levels (what the UI receives as `levels`), for tests and diagnostics.
    pub fn debug_levels(&self) -> Vec<(Id, f32)> {
        let st = self.0.st.lock();
        st.voice
            .as_ref()
            .and_then(|v| v.engine.as_ref())
            .map(|e| e.levels(self.0.me))
            .unwrap_or_default()
    }

    /// Unclamped received loudness of `member` in dBFS (diagnostics).
    pub fn debug_peer_db(&self, member: Id) -> Option<f32> {
        self.0
            .st
            .lock()
            .voice
            .as_ref()
            .and_then(|v| v.engine.as_ref())
            .and_then(|e| e.peer_db(member))
    }

    pub fn set_ptt(&self, down: bool) {
        if let Some(e) = self
            .0
            .st
            .lock()
            .voice
            .as_ref()
            .and_then(|v| v.engine.as_ref())
        {
            e.set_ptt(down);
        }
    }

    pub fn set_peer_volume(&self, member: Id, volume: f32) {
        if let Some(e) = self
            .0
            .st
            .lock()
            .voice
            .as_ref()
            .and_then(|v| v.engine.as_ref())
        {
            e.set_volume(member, volume);
        }
    }

    pub fn mic_test(&self, on: bool) -> Result<()> {
        self.mic_test_with(on, false)
    }

    pub fn mic_test_with(&self, on: bool, loopback: bool) -> Result<()> {
        let mut st = self.0.st.lock();
        st.mic_test = None; // close the device before reopening
        if on && st.voice.is_none() {
            let v = Voice::start(&voice_opts(&st.settings), Box::new(|_| {}))?;
            v.set_deafened(!loopback);
            v.set_loopback(loopback);
            st.mic_test = Some(v);
        }
        Ok(())
    }

    pub fn audio_stats(&self) -> Option<api::AudioStats> {
        let st = self.0.st.lock();
        st.voice
            .as_ref()
            .and_then(|v| v.engine.as_ref())
            .or(st.mic_test.as_ref())
            .map(|e| e.stats())
    }

    pub fn network_diagnostics(&self) -> api::NetworkDiagnostics {
        let i = &self.0;
        let report = i.ep.net_report().get();
        let st = i.st.lock();
        let (mut direct_peers, mut relay_peers) = (0u32, 0u32);
        for p in st.peers.values() {
            match crate::net::path_info(&p.conn).0 {
                ConnKind::Direct => direct_peers += 1,
                ConnKind::Relay => relay_peers += 1,
                _ => {}
            }
        }
        api::NetworkDiagnostics {
            connection_mode: st.settings.connection_mode,
            active_relay_only: i.active_relay_only,
            nat_mapping_varies: report.as_ref().and_then(|r| r.mapping_varies_by_dest()),
            udp_v4: report.as_ref().map(|r| r.udp_v4),
            udp_v6: report.as_ref().map(|r| r.udp_v6),
            captive_portal: report.as_ref().and_then(|r| r.captive_portal),
            preferred_relay: report
                .as_ref()
                .and_then(|r| r.preferred_relay.as_ref().map(|u| u.to_string())),
            direct_peers,
            relay_peers,
        }
    }

    pub async fn force_direct_reconnect(&self) -> api::NetworkDiagnostics {
        crate::net::dial_missing_and_reprobe(&self.0).await;
        self.network_diagnostics()
    }

    pub fn audio_devices(&self) -> api::AudioDevices {
        let (inputs, outputs) = crate::voice::devices();
        let st = self.0.st.lock();
        api::AudioDevices {
            inputs,
            outputs,
            input: st.settings.input.clone(),
            output: st.settings.output.clone(),
        }
    }

    pub fn set_audio_devices(&self, input: Option<String>, output: Option<String>) -> Result<()> {
        let mut s = self.settings();
        s.input = input;
        s.output = output;
        self.set_settings(s)?;
        // reopen devices if in a room
        let cur = self
            .0
            .st
            .lock()
            .voice
            .as_ref()
            .map(|v| (v.space, v.channel, v.muted, v.deafened));
        if let Some((sp, ch, muted, deaf)) = cur {
            self.voice_join(sp, ch)?;
            let _ = self.set_muted(muted);
            let _ = self.set_deafened(deaf);
        }
        Ok(())
    }

    pub fn settings(&self) -> Settings {
        self.0.st.lock().settings.clone()
    }

    pub fn set_settings(&self, mut s: Settings) -> Result<()> {
        s.vad_threshold = s.vad_threshold.clamp(0.0, 1.0);
        s.mic_gain_db = s.mic_gain_db.clamp(-12.0, 12.0);
        s.ns_level = s.ns_level.min(2);
        s.noise_suppression = s.ns_level > 0;
        s.relays.retain(|r| r.parse::<iroh::RelayUrl>().is_ok());
        s.relays.truncate(8);
        ensure!(s.ptt_key.len() <= 32, "geçersiz tuş");
        let i = &self.0;
        let mut st = i.st.lock();
        if st.settings.connection_mode != s.connection_mode {
            s.relay_only = s.connection_mode == api::ConnectionMode::RelayOnly;
        } else if st.settings.relay_only != s.relay_only {
            s.connection_mode = if s.relay_only {
                api::ConnectionMode::RelayOnly
            } else {
                api::ConnectionMode::Auto
            };
        }
        i.store.set_meta("settings", &serde_json::to_vec(&s)?)?;
        if let Some(e) = st.voice.as_ref().and_then(|v| v.engine.as_ref()) {
            e.apply(&voice_opts(&s));
        }
        if let Some(e) = st.mic_test.as_ref() {
            e.apply(&voice_opts(&s));
        }
        let reprobe =
            !i.active_relay_only && s.connection_mode == crate::api::ConnectionMode::DirectOnly;
        st.settings = s;
        if st.voice.is_some() {
            crate::net::voice_changed(i, &mut st); // re-pan for the spatial audio switch
        }
        drop(st);
        if reprobe {
            let i = i.clone();
            tokio::spawn(async move {
                crate::net::dial_missing_and_reprobe(&i).await;
            });
        }
        i.emit(Event::Changed);
        Ok(())
    }

    // ------------------------------------------------------------------ screen share

    pub fn stream_start(&self) -> Result<()> {
        self.stream_start_in(None)
    }

    pub fn stream_room(&self) -> Result<Id> {
        let st = self.0.st.lock();
        let v = st.voice.as_ref().context("önce bir sesli odaya katıl")?;
        ensure!(
            st.spaces[&v.space].state.can_in(&self.0.me, &v.channel, Perms::STREAM),
            "bu odada yayın yetkin yok"
        );
        check_stream_network(&self.0, &st, v.space, v.channel)?;
        Ok(v.channel)
    }

    pub fn stream_start_in(&self, channel: Option<Id>) -> Result<()> {
        let i = &self.0;
        let mut st = i.st.lock();
        let v = st.voice.as_ref().context("önce bir sesli odaya katıl")?;
        ensure!(
            channel.is_none_or(|channel| channel == v.channel),
            "ses odası değişti"
        );
        ensure!(
            st.spaces[&v.space]
                .state
                .can_in(&i.me, &v.channel, Perms::STREAM),
            "bu odada yayın yetkin yok"
        );
        check_stream_network(i, &st, v.space, v.channel)?;
        st.voice.as_mut().expect("checked").streaming = true;
        st.stream_config = None;
        st.stream_tree.clear();
        crate::net::voice_changed(i, &mut st);
        drop(st);
        i.emit(Event::Changed);
        Ok(())
    }

    pub fn stream_packet(&self, pkt: Vec<u8>) -> Result<()> {
        ensure!(pkt.len() >= 9 && pkt.len() <= 4 * 1024 * 1024, "bad packet");
        let mut st = self.0.st.lock();
        ensure!(
            st.voice.as_ref().is_some_and(|v| v.streaming),
            "yayın yapmıyorsun"
        );
        let pkt = Arc::new(pkt);
        let now = std::time::Instant::now();
        if pkt[0] == 0 {
            st.stream_config = Some(pkt);
            for w in st.watchers.values_mut() {
                w.skipping = true;
            }
            return Ok(());
        }
        let key = pkt[0] == 1;
        let config = key.then(|| st.stream_config.clone()).flatten();
        let mut want_key = false;
        for w in st.watchers.values_mut() {
            if w.skipping && !key {
                continue;
            }
            match w.tx.try_send(WatchPacket {
                at: now,
                data: pkt.clone(),
                config: config.clone(),
            }) {
                Ok(()) => w.skipping = false,
                Err(_) => {
                    w.skipping = true;
                    want_key = true;
                }
            }
        }
        drop(st);
        if want_key {
            self.0.emit(Event::StreamCongested);
            self.0.emit(Event::StreamKeyframe);
        }
        Ok(())
    }

    /// One screen-share audio datagram (from `voice::StreamAudioEncoder`) to every watcher.
    pub fn stream_audio(&self, dg: Vec<u8>) {
        let st = self.0.st.lock();
        if !st.voice.as_ref().is_some_and(|v| v.streaming) {
            return;
        }
        let dg = bytes::Bytes::from(dg);
        for id in st.watchers.keys() {
            if let Some(p) = st.peers.get(id) {
                let _ = p.conn.send_datagram(dg.clone());
            }
        }
    }

    /// Stream audio from `member` waiting to play here (tests).
    pub fn debug_stream_audio(&self, member: Id) -> usize {
        let st = self.0.st.lock();
        st.voice.as_ref().and_then(|v| v.engine.as_ref()).map_or(0, |e| e.stream_buffered(member))
    }

    pub fn stream_stop(&self) {
        self.stream_stop_in(None);
    }

    pub fn stream_stop_in(&self, channel: Option<Id>) {
        let i = &self.0;
        let mut st = i.st.lock();
        if channel.is_some_and(|channel| st.voice.as_ref().is_none_or(|v| v.channel != channel)) {
            return;
        }
        stop_stream_locked(i.me, &mut st);
        crate::net::voice_changed(i, &mut st);
        drop(st);
        i.emit(Event::Changed);
    }

    pub fn watch(&self, member: Id, sink: StreamSink) -> Result<()> {
        let i = &self.0;
        let mut st = i.st.lock();
        ensure!(
            !crate::social::is_blocked(&st, &member),
            "engellenen kullanıcının yayını izlenemez"
        );
        let v = st.voice.as_ref().context("önce sesli odaya katıl")?;
        let p = st
            .presence
            .get(&(v.space, member))
            .context("bu kişi odada değil")?;
        ensure!(
            p.channel == v.channel
                && p.streaming
                && st.spaces[&v.space].state.can_in(&member, &v.channel, Perms::STREAM),
            "bu kişi şu an yayın yapmıyor"
        );
        let peer = st.peers.get(&member).context("bu kişiye bağlı değilsin")?;
        peer.tx
            .try_send(Frame::Watch { on: true })
            .ok()
            .context("bağlantı meşgul")?;
        st.stream_via.remove(&member);
        st.watching.insert(member, (sink, Arc::new(Mutex::new(None))));
        Ok(())
    }

    pub fn unwatch(&self, member: Id) {
        let mut st = self.0.st.lock();
        st.stream_via.remove(&member);
        st.forward_out.remove(&member);
        st.forward_config.remove(&member);
        if st.watching.remove(&member).is_some()
            && let Some(p) = st.peers.get(&member)
        {
            let _ = p.tx.try_send(Frame::Watch { on: false });
        }
    }
}

// ---------------------------------------------------------------------- helpers

/// Relay-only that a relay-required space's gate turned on ends when no such space is left;
/// relay-only the user chose stays.
fn auto_relay_expired(s: &Settings, spaces: &BTreeMap<Id, SpaceLog>) -> bool {
    s.relay_only && s.relay_auto && !spaces.values().any(|l| l.state.relay_required)
}

/// The UI matches on "relay şart" to offer turning relay on.
const RELAY_REQUIRED: &str = "Bu halkada relay şart: önce IP’ni gizlemelisin";

/// A bad network setting must never brick the app, but a fallback must never drop relay-only
/// either: that would silently hand our IP to peers. So relay-only falls back to the default
/// relays and, failing that, to an offline endpoint the user can fix from settings.
async fn bind_with_fallback(
    key: &iroh::SecretKey,
    lookup: &MemoryLookup,
    settings: &Settings,
) -> Result<Endpoint> {
    let e = match bind(key, lookup, settings).await {
        Ok(ep) => return Ok(ep),
        Err(e) => e,
    };
    if !settings.relays.is_empty() {
        tracing::warn!("bind with custom relays failed: {e:#}");
        let fallback = Settings {
            relays: vec![],
            ..settings.clone()
        };
        if let Ok(ep) = bind(key, lookup, &fallback).await {
            return Ok(ep);
        }
    } else if !settings.relay_only {
        return Err(e);
    }
    if settings.relay_only {
        tracing::warn!("relay-only bind failed, starting offline to keep the IP hidden: {e:#}");
        return bind_offline(key).await;
    }
    bind(key, lookup, &Settings::default()).await
}

/// iroh needs at least one transport, so "offline" is a loopback-only socket: nothing outside
/// this machine can reach it and no address of ours leaves it.
async fn bind_offline(key: &iroh::SecretKey) -> Result<Endpoint> {
    Ok(Endpoint::builder(presets::N0)
        .secret_key(key.clone())
        .alpns(vec![wire::ALPN.to_vec()])
        .clear_ip_transports()
        .clear_relay_transports()
        .bind_addr("127.0.0.1:0")?
        .bind()
        .await?)
}

async fn bind(
    key: &iroh::SecretKey,
    lookup: &MemoryLookup,
    settings: &Settings,
) -> Result<Endpoint> {
    let mut b = Endpoint::builder(presets::N0)
        .secret_key(key.clone())
        .alpns(vec![wire::ALPN.to_vec(), wire::SOCIAL_ALPN.to_vec()])
        .address_lookup(lookup.clone());
    let relays: Vec<iroh::RelayUrl> = settings
        .relays
        .iter()
        .filter_map(|u| u.parse().ok())
        .collect();
    if !relays.is_empty() {
        b = b.relay_mode(RelayMode::custom(relays));
    }
    if settings.relay_only {
        b = b.clear_ip_transports();
    } else {
        // LAN discovery: friends on the same network connect with no internet at all
        b = b.address_lookup(
            iroh_mdns_address_lookup::MdnsAddressLookup::builder().service_name("halka"),
        );
    }
    Ok(b.bind().await?)
}

pub(crate) fn voice_opts(s: &Settings) -> VoiceOptions {
    let ns_level = if !s.noise_suppression { 0 } else { s.ns_level.clamp(1, 2) };
    VoiceOptions {
        input: s.input.clone(),
        output: s.output.clone(),
        noise_suppression: ns_level > 0,
        ns_level,
        auto_gain_control: s.auto_gain_control,
        mic_gain_db: s.mic_gain_db,
        quality: s.voice_quality,
        echo_cancellation: s.echo_cancellation,
        push_to_talk: s.push_to_talk,
        ptt_key: s.ptt_key.clone(),
        vad_threshold: s.vad_threshold,
    }
}

pub(crate) fn publish_name(i: &Inner, st: &mut St, name: &str) {
    st.name = name.to_string();
    let spaces: Vec<_> = st
        .spaces
        .iter()
        .filter(|(_, space)| !space.state.locked(i.active_relay_only))
        .filter_map(|(&id, space)| {
            space
                .state
                .members
                .get(&i.me)
                .filter(|m| m.name != name)
                .map(|_| id)
        })
        .collect();
    for space in spaces {
        let _ = author(i, st, space, OpBody::SetName { name: name.into() });
    }
}

/// Author a control op, persist it and push it to peers.
pub(crate) fn author(i: &Inner, st: &mut St, space: Id, body: OpBody) -> Result<Id> {
    let log = st.spaces.get_mut(&space).context("halka yok")?;
    let s: SignedOp = log.author(&i.key, body)?;
    let id = s.id();
    i.store.put_ops(&space, std::slice::from_ref(&s))?;
    crate::net::broadcast(st, space, None, || Frame::Ops {
        space,
        ops: vec![s.clone()],
    });
    Ok(id)
}

pub(crate) fn stop_stream_locked(me: Id, st: &mut St) {
    if let Some(v) = st.voice.as_mut() {
        v.streaming = false;
    }
    for parent in st.stream_tree.values().copied().collect::<BTreeSet<Id>>() {
        if let Some(p) = st.peers.get(&parent) {
            let _ = p.tx.try_send(Frame::StreamForward {
                sharer: me,
                children: Vec::new(),
            });
        }
    }
    st.watchers.clear();
    st.stream_tree.clear();
    st.stream_config = None;
}

pub(crate) fn check_stream_network(i: &Inner, st: &St, space: Id, channel: Id) -> Result<()> {
    ensure!(
        !i.active_relay_only,
        "Relay modunda ekran paylaşımı devre dışı. Yayın için doğrudan bağlantıya geç (yalnızca güvendiğin kanallarda kullan)."
    );
    ensure!(
        !st.spaces[&space].state.relay_required,
        "Bu halka yalnızca relay kuralına sahip; güvenlik gereği ekran paylaşımı kapalı."
    );
    let mut room_peers = 0usize;
    let mut direct_peers = 0usize;
    let mut settled_relay = false;
    for ((sp, m), p) in &st.presence {
        if *sp == space && p.channel == channel && *m != i.me
            && let Some(peer) = st.peers.get(m)
        {
            room_peers += 1;
            if crate::net::path_info(&peer.conn).0 == ConnKind::Direct {
                direct_peers += 1;
            } else if peer.connected_at.elapsed() >= std::time::Duration::from_secs(2)
                && peer.conn.paths().iter().any(|path| path.is_relay())
            {
                settled_relay = true;
            }
        }
    }
    ensure!(
        room_peers == 0 || direct_peers > 0 || !settled_relay,
        "Odadaki eşlere yalnızca relay üzerinden bağlısın. Yayın açmak sesi kesebilir; doğrudan bağlantıya geç (güvendiğin bir kanal değilse önerilmez)."
    );
    Ok(())
}

pub(crate) fn leave_voice_locked(i: &Inner, st: &mut St) {
    if st.voice.is_none() {
        return;
    }
    stop_stream_locked(i.me, st);
    let watching: Vec<Id> = st.watching.keys().copied().collect();
    for m in watching {
        st.watching.remove(&m);
        st.stream_via.remove(&m);
        st.forward_out.remove(&m);
        st.forward_config.remove(&m);
        if let Some(p) = st.peers.get(&m) {
            let _ = p.tx.try_send(Frame::Watch { on: false });
        }
        i.emit(Event::StreamEnded(m));
    }
    let space = st.voice.as_ref().map(|v| v.space);
    st.voice = None;
    i.voice_targets.write().clear();
    if let Some(space) = space {
        crate::net::broadcast(st, space, None, || Frame::Presence { space, voice: None });
    }
}

/// We are no longer in `space` (kicked, banned or the owner deleted it): leave and tell the user.
/// A deleted space keeps its proof, so members who were offline learn of it when they reconnect.
pub(crate) fn lose_space_locked(i: &Inner, st: &mut St, space: Id) {
    let Some(log) = st.spaces.get(&space) else {
        return;
    };
    let name = log.state.name.clone();
    let deleted = log.state.deleted;
    if deleted && let Some(proof) = log.removal_proof(&i.me) {
        let _ = i.store.set_meta(&tomb_key(&space), &postcard::to_stdvec(&proof).unwrap_or_default());
    }
    if st.voice.as_ref().is_some_and(|v| v.space == space) {
        leave_voice_locked(i, st);
    }
    drop_space_locked(i, st, space);
    i.notice(
        true,
        if deleted {
            format!("“{name}” halkası silindi.")
        } else {
            format!("“{name}” halkasından çıkarıldın.")
        },
    );
}

pub(crate) fn tomb_key(space: &Id) -> String {
    format!("tomb/{}", data_encoding::HEXLOWER.encode(&space.0))
}

pub(crate) fn drop_space_locked(i: &Inner, st: &mut St, space: Id) {
    st.spaces.remove(&space);
    st.presence.retain(|(s, _), _| *s != space);
    st.left_channels.retain(|(s, _)| *s != space);
    st.cutoffs.retain(|(s, _), _| *s != space);
    st.pending_dm_invites.retain(|(_, s), _| *s != space);
    let _ = i.store.delete_space(&space);
    crate::net::enforce_access(i, st);
}

/// Purges messages when their time is up, waking early when a sooner deadline arrives.
fn spawn_expiry(i: &Arc<Inner>) {
    let weak = Arc::downgrade(i);
    tokio::spawn(async move {
        loop {
            let Some(i) = weak.upgrade() else { return };
            let now = id::now_ms();
            match i.store.expire(now) {
                Ok(gone) if !gone.is_empty() => {
                    i.emit(Event::Removed(gone));
                    i.emit(Event::Changed);
                }
                Ok(_) => {}
                Err(e) => tracing::warn!("expiry sweep failed: {e:#}"),
            }
            let wait = i
                .store
                .next_expiry()
                .ok()
                .flatten()
                .map_or(60_000, |e| e.saturating_sub(now).clamp(20, 60_000));
            let wake = i.expiry_wake.clone();
            drop(i);
            tokio::select! {
                _ = tokio::time::sleep(std::time::Duration::from_millis(wait)) => {}
                _ = wake.notified() => {}
            }
        }
    });
}

pub(crate) fn msg_view(m: StoredMsg) -> api::MessageView {
    api::MessageView {
        id: m.id,
        space: m.msg.space,
        channel: m.msg.channel,
        author: m.msg.author,
        ts: m.msg.ts,
        text: m.text,
        reply_to: m.reply_to,
        edited: m.edited,
        expires: m.expires,
        files: m.files,
    }
}

fn space_view(i: &Inner, st: &St, log: &SpaceLog) -> api::SpaceView {
    let s = &log.state;
    let me = i.me;
    let mut channels: Vec<_> = s
        .channels
        .iter()
        .filter(|(cid, _)| s.can_view(&me, cid))
        .collect();
    channels.sort_by_key(|(_, c)| c.order);
    let in_voice = |cid: &Id| -> (Vec<Id>, Vec<Id>) {
        let mut voice = Vec::new();
        let mut streams = Vec::new();
        if let Some(v) = st
            .voice
            .as_ref()
            .filter(|v| v.space == s.id && v.channel == *cid)
        {
            voice.push(me);
            if v.streaming {
                streams.push(me);
            }
        }
        for ((sp, m), p) in &st.presence {
            if *sp == s.id && p.channel == *cid && st.peers.contains_key(m) {
                voice.push(*m);
                if p.streaming && s.can_in(m, cid, Perms::STREAM) {
                    streams.push(*m);
                }
            }
        }
        voice.sort();
        streams.sort();
        (voice, streams)
    };
    let channels = channels
        .into_iter()
        .map(|(cid, c)| {
            let (voice, streams) = if c.kind == ChannelKind::Voice {
                in_voice(cid)
            } else {
                (vec![], vec![])
            };
            let left = st.left_channels.contains(&(s.id, *cid));
            api::ChannelView {
                id: *cid,
                name: c.name.clone(),
                kind: c.kind,
                private_roles: c
                    .private_roles
                    .as_ref()
                    .map(|r| r.iter().copied().collect()),
                voice,
                streams,
                unread: if left {
                    0
                } else {
                    i.store.unread(&s.id, cid, &me).unwrap_or(0)
                },
                ttl_ms: c.ttl_ms,
                left,
            }
        })
        .collect();
    let mut roles: Vec<api::RoleView> = s
        .roles
        .iter()
        .map(|(id, r)| api::RoleView {
            id: *id,
            name: r.name.clone(),
            color: r.color,
            perms: r.perms.names(),
            rank: r.rank,
        })
        .collect();
    roles.sort_by_key(|r| std::cmp::Reverse(r.rank));
    let net_report = i.ep.net_report().get();
    let symmetric_nat = net_report
        .as_ref()
        .and_then(|r| r.mapping_varies_by_dest())
        == Some(true);
    let members = s
        .members
        .iter()
        .map(|(m, mm)| {
            let (online, conn, rtt, link, relay_reason) = if *m == me {
                (true, ConnKind::Me, None, Some(crate::net::my_link(i, st)), None)
            } else if let Some(p) = st.peers.get(m).filter(|p| p.spaces.contains(&s.id)) {
                let (kind, rtt) = crate::net::path_info(&p.conn);
                let fresh = p.link.filter(|(_, at)| at.elapsed() < std::time::Duration::from_secs(6));
                let link_view = fresh.map(|(l, _)| l);
                let reason = if kind == ConnKind::Relay {
                    if s.relay_required {
                        Some(api::RelayReason::SpacePolicy)
                    } else if i.active_relay_only {
                        Some(api::RelayReason::LocalRelayMode)
                    } else if link_view.is_some_and(|l| l.hidden_ip) {
                        Some(api::RelayReason::PeerRelayMode)
                    } else if p.connected_at.elapsed() < std::time::Duration::from_secs(4) {
                        Some(api::RelayReason::Probing)
                    } else if symmetric_nat {
                        Some(api::RelayReason::SymmetricNat)
                    } else {
                        Some(api::RelayReason::FirewallOrNat)
                    }
                } else {
                    None
                };
                (true, kind, rtt, link_view, reason)
            } else {
                (false, ConnKind::None, None, None, None)
            };
            let voice = if *m == me {
                st.voice
                    .as_ref()
                    .filter(|v| v.space == s.id)
                    .map(|v| api::VoiceState {
                        channel: v.channel,
                        muted: v.muted,
                        deafened: v.deafened,
                        streaming: v.streaming,
                    })
            } else if online {
                st.presence.get(&(s.id, *m)).map(|p| api::VoiceState {
                    channel: p.channel,
                    muted: p.muted,
                    deafened: p.deafened,
                    streaming: p.streaming,
                })
            } else {
                None
            };
            api::MemberView {
                id: *m,
                name: mm.name.clone(),
                code: api::safety_code(m),
                roles: mm.roles.iter().copied().collect(),
                is_owner: *m == s.owner,
                online,
                conn,
                rtt_ms: rtt,
                relay_reason,
                link,
                voice,
            }
        })
        .collect();
    api::SpaceView {
        id: s.id,
        name: s.name.clone(),
        owner: s.owner,
        relay_required: s.relay_required,
        is_dm: s.is_dm,
        max_file: crate::files::tier(s.relay_required).max_file,
        auto_image: crate::files::tier(s.relay_required).auto_image,
        my_perms: s.perms(&me).names(),
        channels,
        roles,
        members,
        bans: s.bans.iter().copied().collect(),
        invites: s
            .invites
            .iter()
            .map(|(k, v)| api::InviteView {
                id: *k,
                created_by: v.created_by,
                expires: v.expires,
                max_uses: v.max_uses,
                uses: v.uses,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_auto_reverts_only_when_gate_opened_it() {
        let none = BTreeMap::new();
        let auto = Settings { relay_only: true, relay_auto: true, ..Settings::default() };
        assert!(auto_relay_expired(&auto, &none));
        let manual = Settings { relay_only: true, ..Settings::default() };
        assert!(!auto_relay_expired(&manual, &none));
        let key = iroh::SecretKey::generate();
        let mut log = SpaceLog::new(crate::space::create_genesis(&key, "Gizli").unwrap()).unwrap();
        log.author(&key, OpBody::RequireRelay).unwrap();
        let spaces = BTreeMap::from([(Id::ZERO, log)]);
        assert!(!auto_relay_expired(&auto, &spaces), "still in a relay-required space");
    }

    #[tokio::test]
    async fn relay_only_never_opens_ip_sockets() {
        let key = iroh::SecretKey::generate();
        let relay_only = Settings {
            relay_only: true,
            ..Settings::default()
        };
        let ep = bind_with_fallback(&key, &MemoryLookup::new(), &relay_only)
            .await
            .unwrap();
        assert!(ep.bound_sockets().is_empty());
        ep.close().await;

        // the last-resort fallback only listens on loopback
        let ep = bind_offline(&key).await.unwrap();
        let socks = ep.bound_sockets();
        assert!(!socks.is_empty() && socks.iter().all(|a| a.ip().is_loopback()));
        assert!(ep.addr().relay_urls().next().is_none());
        ep.close().await;

        // control: the default setup does open IP sockets, so the checks above mean something
        let ep = bind_with_fallback(&key, &MemoryLookup::new(), &Settings::default())
            .await
            .unwrap();
        assert!(!ep.bound_sockets().is_empty());
        ep.close().await;
    }
}
