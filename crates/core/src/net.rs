//! Connections: admission gate, dialing, reconciliation, live fan-out, voice datagrams and
//! screen-share GOP streams.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use tokio::sync::mpsc;

use crate::api::{ConnKind, Event};
use crate::id::{self, Id};
use crate::msg::{self, MsgBody, SignedMsg};
use crate::node::{Inner, Peer, St, WatchPacket, Watcher, msg_view};
use crate::op::{self, OpBody, SignedOp};
use crate::perm::Perms;
use crate::wire::{self, Frame, MAX_FRAME, MAX_HELLO};

const OP_BUCKET: u64 = 32;
const MSG_BUCKET: u64 = 86_400_000;
const SEND_QUEUE: usize = 1024;
const RESYNC_EVERY: Duration = Duration::from_secs(90);
const MAX_OPS_PER_FRAME: usize = 256;
const MAX_MSGS_PER_FRAME: usize = 256;

/// Token bucket for per-peer flood protection.
struct Rate {
    tokens: f64,
    last: Instant,
    per_sec: f64,
    burst: f64,
}

impl Rate {
    fn new(per_sec: f64, burst: f64) -> Rate {
        Rate {
            tokens: burst,
            last: Instant::now(),
            per_sec,
            burst,
        }
    }
    fn allow(&mut self, cost: f64) -> bool {
        let now = Instant::now();
        self.tokens = (self.tokens + now.duration_since(self.last).as_secs_f64() * self.per_sec)
            .min(self.burst);
        self.last = now;
        if self.tokens >= cost {
            self.tokens -= cost;
            true
        } else {
            false
        }
    }
}

pub(crate) fn spawn_background(i: &Arc<Inner>) {
    // accept loop
    let a = i.clone();
    tokio::spawn(async move {
        // bound concurrent handshakes so strangers can't exhaust us with half-open connections
        let gate = Arc::new(tokio::sync::Semaphore::new(32));
        while let Some(inc) = a.ep.accept().await {
            let Ok(permit) = gate.clone().try_acquire_owned() else {
                inc.refuse();
                continue;
            };
            let a = a.clone();
            tokio::spawn(async move {
                if let Err(e) = accept(a, inc, permit).await {
                    tracing::debug!("incoming rejected: {e:#}");
                }
            });
        }
    });
    // online flag
    let o = i.clone();
    tokio::spawn(async move {
        tokio::select! {
            _ = o.ep.online() => {}
            _ = o.ep.closed() => return,
        }
        o.st.lock().online = true;
        o.emit(Event::Changed);
    });
    // dialer with per-member exponential backoff
    let d = i.clone();
    tokio::spawn(async move {
        let mut backoff: HashMap<Id, (Instant, Duration)> = HashMap::new();
        let mut social_backoff: HashMap<Id, (Instant, Duration)> = HashMap::new();
        let mut tick = tokio::time::interval(Duration::from_secs(2));
        loop {
            tick.tick().await;
            if d.ep.is_closed() {
                return; // releases Inner (and the database) after shutdown
            }
            let (targets, pending_friends, pending_dms): (Vec<Id>, Vec<Id>, Vec<Id>) = {
                let st = d.st.lock();
                let mut t = BTreeSet::new();
                for log in st.spaces.values().filter(|l| !l.state.locked(d.active_relay_only)) {
                    t.extend(
                        log.state
                            .members
                            .keys()
                            .filter(|m| **m != d.me && !st.peers.contains_key(m))
                            .copied(),
                    );
                }
                for (id, f) in &st.friends {
                    if *id != d.me
                        && !st.peers.contains_key(id)
                        && f.status == crate::store::FriendStatus::Accepted
                        && !crate::social::is_blocked(&st, id)
                        && (!f.relay || d.active_relay_only)
                    {
                        t.insert(*id);
                    }
                }
                let pf: Vec<Id> = st
                    .friends
                    .iter()
                    .filter(|(id, f)| {
                        f.status == crate::store::FriendStatus::PendingOut
                            && !crate::social::is_blocked(&st, id)
                            && (!f.relay || d.active_relay_only)
                    })
                    .map(|(id, _)| *id)
                    .collect();
                let mut dm_peers = BTreeSet::new();
                for (peer, _) in st.pending_dm_invites.keys() {
                    if !crate::social::is_blocked(&st, peer) {
                        dm_peers.insert(*peer);
                    }
                }
                (t.into_iter().collect(), pf, dm_peers.into_iter().collect())
            };
            let now = Instant::now();
            for m in targets {
                let (next, wait) = backoff
                    .get(&m)
                    .copied()
                    .unwrap_or((now, Duration::from_secs(3)));
                if now < next {
                    continue;
                }
                backoff.insert(m, (now + wait, (wait * 2).min(Duration::from_secs(30))));
                let d = d.clone();
                tokio::spawn(async move {
                    let _ = dial(&d, m, None).await;
                });
            }
            for m in pending_friends {
                let (next, wait) = social_backoff
                    .get(&m)
                    .copied()
                    .unwrap_or((now, Duration::from_secs(5)));
                if now < next {
                    continue;
                }
                social_backoff.insert(m, (now + wait, (wait * 2).min(Duration::from_secs(45))));
                let d = d.clone();
                tokio::spawn(async move {
                    crate::social::dispatch_friend_request(d, m).await;
                });
            }
            for m in pending_dms {
                let (next, wait) = social_backoff
                    .get(&m)
                    .copied()
                    .unwrap_or((now, Duration::from_secs(4)));
                if now < next {
                    continue;
                }
                social_backoff.insert(m, (now + wait, (wait * 2).min(Duration::from_secs(30))));
                let st = d.st.lock();
                crate::social::deliver_pending_dm_invites_locked(&d, &st, m);
            }
            {
                let st = d.st.lock();
                backoff.retain(|m, _| !st.peers.contains_key(m));
                social_backoff.retain(|m, _| {
                    st.friends
                        .get(m)
                        .is_some_and(|f| f.status == crate::store::FriendStatus::PendingOut)
                        || st.pending_dm_invites.keys().any(|(p, _)| p == m)
                });
            }
        }
    });
    // periodic: resync, voice levels, connection-quality refresh
    let p = i.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(50));
        let mut n: u64 = 0;
        loop {
            tick.tick().await;
            if p.ep.is_closed() {
                return;
            }
            n += 1;
            let levels = {
                let st = p.st.lock();
                st.voice
                    .as_ref()
                    .and_then(|v| v.engine.as_ref())
                    .or(st.mic_test.as_ref())
                    .map(|e| e.levels(p.me))
            };
            if let Some(l) = levels {
                p.emit(Event::Levels(l));
            }
            if n % 40 == 0 && !p.st.lock().peers.is_empty() {
                let stale_conns: Vec<Connection> = {
                    let st = p.st.lock();
                    let dg = bytes::Bytes::copy_from_slice(&my_link(&p, &st).encode());
                    let mut stale = Vec::new();
                    for peer in st.peers.values() {
                        let _ = peer.conn.send_datagram(dg.clone());
                        if peer.last_rx.elapsed() > Duration::from_secs(28) {
                            stale.push(peer.conn.clone());
                        }
                    }
                    if let Some(v) = &st.voice
                        && let Some(e) = &v.engine
                    {
                        let congested_relay = st.peers.iter().any(|(id, peer)| {
                            st.presence.get(&(v.space, *id)).is_some_and(|pr| pr.channel == v.channel)
                                && matches!(path_info(&peer.conn), (ConnKind::Relay, Some(rtt)) if rtt > 140)
                        });
                        e.set_adaptive_bps(if congested_relay { 52_000 } else { 0 });
                    }
                    stale
                };
                for c in stale_conns {
                    c.close(0u32.into(), b"idle-stale");
                }
                if n % 120 == 0 {
                    p.emit(Event::Changed); // rtt / path type updates every 6s
                }
                if queue_delay_rising(&mut p.st.lock()) {
                    p.emit(Event::StreamCongested);
                }
            }
            if n % 400 == 0 && !p.active_relay_only {
                let need_reprobe = {
                    let st = p.st.lock();
                    st.settings.connection_mode == crate::api::ConnectionMode::DirectOnly
                        && st.peers.values().any(|peer| {
                            path_info(&peer.conn).0 == ConnKind::Relay
                                && !peer.link.as_ref().is_some_and(|(l, _)| l.hidden_ip)
                                && peer.connected_at.elapsed() > Duration::from_secs(6)
                        })
                };
                if need_reprobe {
                    let ep = p.ep.clone();
                    tokio::spawn(async move {
                        ep.network_change().await;
                    });
                }
            }
            if n % (RESYNC_EVERY.as_millis() as u64 / 50) == 0 {
                let mut st = p.st.lock();
                sync_peer_spaces(&p, &mut st);
                let ids: Vec<Id> = st.peers.keys().copied().collect();
                for m in ids {
                    send_summaries(&p, &mut st, m);
                }
            }
        }
    });
}

/// Force an immediate dial to all disconnected members (bypassing backoff), refresh
/// iroh's network report / UDP hole-punching, and in `DirectOnly` mode re-dial any
/// non-`hidden_ip` peer still on Relay.
pub(crate) async fn dial_missing_and_reprobe(i: &Arc<Inner>) {
    if i.ep.is_closed() || i.active_relay_only {
        return;
    }
    let missing: Vec<Id> = {
        let st = i.st.lock();
        let mut t = BTreeSet::new();
        for log in st
            .spaces
            .values()
            .filter(|l| !l.state.locked(i.active_relay_only))
        {
            t.extend(
                log.state
                    .members
                    .keys()
                    .filter(|m| **m != i.me && !st.peers.contains_key(m))
                    .copied(),
            );
        }
        for (id, f) in &st.friends {
            if *id != i.me
                && !st.peers.contains_key(id)
                && f.status == crate::store::FriendStatus::Accepted
                && !crate::social::is_blocked(&st, id)
                && (!f.relay || i.active_relay_only)
            {
                t.insert(*id);
            }
        }
        t.into_iter().collect()
    };
    for m in missing {
        let i = i.clone();
        tokio::spawn(async move {
            let _ = dial(&i, m, None).await;
        });
    }

    i.ep.network_change().await;

    for _ in 0..6 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let settled_direct = {
            let st = i.st.lock();
            !st.peers.is_empty()
                && st.peers.values().all(|p| {
                    path_info(&p.conn).0 == ConnKind::Direct
                        || p.link.as_ref().is_some_and(|(l, _)| l.hidden_ip)
                })
        };
        if settled_direct {
            break;
        }
    }

    let redial: Vec<(Id, Connection)> = {
        let st = i.st.lock();
        if st.settings.connection_mode == crate::api::ConnectionMode::DirectOnly {
            st.peers
                .iter()
                .filter(|(_, p)| {
                    path_info(&p.conn).0 == ConnKind::Relay
                        && !p.link.as_ref().is_some_and(|(l, _)| l.hidden_ip)
                })
                .map(|(id, p)| (*id, p.conn.clone()))
                .collect()
        } else {
            Vec::new()
        }
    };
    if !redial.is_empty() {
        for (m, conn) in redial {
            conn.close(0u32.into(), b"direct-reprobe");
            let i = i.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(120)).await;
                let _ = dial(&i, m, None).await;
            });
        }
        tokio::time::sleep(Duration::from_millis(900)).await;
    }

    i.emit(Event::Changed);
}

pub(crate) fn remote_addr(c: &Connection) -> iroh::EndpointAddr {
    let mut a = iroh::EndpointAddr::new(c.remote_id());
    for p in c.paths().iter() {
        a.addrs.insert(p.remote_addr().clone());
    }
    a
}

pub(crate) fn path_info(c: &Connection) -> (ConnKind, Option<u32>) {
    let paths = c.paths();
    // no selected path yet: report what we have instead of assuming relay
    match paths.iter().find(|p| p.is_selected()).or_else(|| paths.iter().next()) {
        Some(p) => (
            if p.is_relay() {
                ConnKind::Relay
            } else {
                ConnKind::Direct
            },
            Some(p.rtt().as_millis() as u32),
        ),
        None => (ConnKind::Relay, None),
    }
}

/// While we share: a watcher whose RTT climbs well above its recent minimum means our video
/// is filling a queue on the way (typically a relay), long before frames go stale.
fn queue_delay_rising(st: &mut St) -> bool {
    const WINDOW: Duration = Duration::from_secs(30);
    let mut rising = false;
    let St { watchers, peers, .. } = st;
    for (id, w) in watchers.iter_mut() {
        let Some((kind, Some(rtt))) = peers.get(id).map(|p| path_info(&p.conn)) else {
            continue;
        };
        let relay = kind == ConnKind::Relay;
        let base = match w.base {
            Some((b, r, since)) if r == relay && since.elapsed() < WINDOW => b.min(rtt),
            _ => {
                w.base = Some((rtt, relay, Instant::now()));
                rtt
            }
        };
        if let Some(b) = w.base.as_mut() {
            b.0 = base;
        }
        rising |= rtt > base * 2 + 40;
    }
    rising
}

/// Our own link report: links to the voice room we're in (to every peer outside voice, or
/// when we sit in the room alone).
pub(crate) fn my_link(i: &Inner, st: &St) -> wire::Link {
    let room = st.voice.as_ref().map(|v| (v.space, v.channel));
    let in_room = |id: &Id| {
        room.is_none_or(|(s, c)| st.presence.get(&(s, *id)).is_some_and(|p| p.channel == c))
    };
    let mut paths: Vec<_> = st.peers.iter().filter(|(id, _)| in_room(id)).collect();
    if paths.is_empty() {
        paths = st.peers.iter().collect();
    }
    let mut rtts = Vec::new();
    let (mut direct, mut relay) = (0u8, 0u8);
    for (_, p) in paths {
        let (kind, rtt) = path_info(&p.conn);
        match kind {
            ConnKind::Direct => direct = direct.saturating_add(1),
            _ => relay = relay.saturating_add(1),
        }
        rtts.extend(rtt);
    }
    rtts.sort_unstable();
    wire::Link {
        ms: rtts.get(rtts.len() / 2).map(|&r| r.min(u16::MAX as u32 - 1) as u16),
        direct,
        relay,
        hidden_ip: i.active_relay_only,
    }
}

/// Spaces where `m` is a member in our view.
fn shared_spaces(i: &Inner, st: &St, m: &Id) -> Vec<Id> {
    st.spaces
        .iter()
        .filter(|(_, l)| l.state.is_member(m) && !l.state.locked(i.active_relay_only))
        .map(|(s, _)| *s)
        .collect()
}

/// Ensure connected peers' `spaces` sets reflect newly joined/created shared spaces.
pub(crate) fn sync_peer_spaces(i: &Inner, st: &mut St) {
    let updates: Vec<(Id, Vec<Id>)> = st
        .peers
        .keys()
        .map(|m| (*m, shared_spaces(i, st, m)))
        .collect();
    for (m, shared) in updates {
        if let Some(p) = st.peers.get_mut(&m) {
            p.spaces.extend(shared);
        }
    }
}

pub(crate) async fn dial(i: &Arc<Inner>, m: Id, join: Option<wire::JoinReq>) -> Result<()> {
    let (spaces, friend_ok) = {
        let st = i.st.lock();
        if st
            .peers
            .get(&m)
            .is_some_and(|p| p.conn.close_reason().is_none())
            && join.is_none()
        {
            return Ok(());
        }
        (
            shared_spaces(i, &st, &m),
            crate::social::is_accepted_friend(&st, &m),
        )
    };
    let conn = tokio::time::timeout(Duration::from_secs(15), i.ep.connect(m.key()?, wire::ALPN))
        .await
        .context("timeout")??;
    let (mut send, mut recv) = conn.open_bi().await?;
    wire::write_frame(
        &mut send,
        &Frame::Hello {
            spaces,
            join: join.clone(),
        },
    )
    .await?;
    let spaces = loop {
        match tokio::time::timeout(
            Duration::from_secs(10),
            wire::read_frame(&mut recv, MAX_FRAME),
        )
        .await??
        {
            Some(Frame::Welcome { spaces }) => break spaces,
            Some(Frame::Ops { space, ops }) if ops.len() <= MAX_OPS_PER_FRAME => {
                apply_removal_proof(i, space, ops)
            }
            _ => bail!("no welcome"),
        }
    };
    ensure!(!spaces.is_empty() || friend_ok, "remote shares no space with us");
    if let Some(j) = &join {
        ensure!(!spaces.is_empty(), "join refused");
        // now we know which space the invite opens: file the pending join under it
        // before any of its ops can arrive
        let mut st = i.st.lock();
        let joined_space = spaces
            .iter()
            .find(|s| !st.spaces.contains_key(s))
            .copied()
            .unwrap_or(spaces[0]);
        if let Some(p) = st.joins.remove(&j.invite) {
            st.joins.insert(joined_space, p);
        }
    }
    let i2 = i.clone();
    tokio::spawn(async move {
        run_peer(
            i2,
            conn,
            send,
            recv,
            spaces.into_iter().collect(),
            None,
            true,
        )
        .await
    });
    Ok(())
}

async fn accept(
    i: Arc<Inner>,
    inc: iroh::endpoint::Incoming,
    permit: tokio::sync::OwnedSemaphorePermit,
) -> Result<()> {
    let conn = tokio::time::timeout(Duration::from_secs(10), inc).await??;
    if conn.alpn() == wire::SOCIAL_ALPN {
        drop(permit);
        return crate::social::accept_social(i, conn).await;
    }
    let remote: Id = conn.remote_id().into();
    ensure!(remote != i.me, "self");
    let (mut send, mut recv) =
        tokio::time::timeout(Duration::from_secs(5), conn.accept_bi()).await??;
    let hello = tokio::time::timeout(
        Duration::from_secs(5),
        wire::read_frame(&mut recv, MAX_HELLO),
    )
    .await??;
    let Some(Frame::Hello { spaces, join }) = hello else {
        bail!("expected hello")
    };
    let (allowed, joining, friend_ok) = {
        let st = i.st.lock();
        let mut allowed: Vec<Id> = spaces
            .iter()
            .filter(|s| {
                st.spaces.get(s).is_some_and(|l| {
                    l.state.is_member(&remote) && !l.state.locked(i.active_relay_only)
                })
            })
            .copied()
            .collect();
        allowed.truncate(256);
        let mut joining = None;
        if let Some(j) = join {
            ensure!(!crate::social::is_blocked(&st, &remote), "blocked");
            let space = check_join(&st, i.active_relay_only, &remote, &j)?;
            if !allowed.contains(&space) {
                allowed.push(space);
            }
            joining = Some(space);
        }
        let friend_ok = crate::social::is_accepted_friend(&st, &remote);
        (allowed, joining, friend_ok)
    };
    if allowed.is_empty() && !friend_ok {
        // An ex-member who missed their removal gets the proof, so they stop retrying.
        let proof = {
            let st = i.st.lock();
            spaces.iter().find_map(|s| {
                st.spaces
                    .get(s)
                    .and_then(|l| l.removal_proof(&remote))
                    .map(|ops| (*s, ops))
            })
        }
        .or_else(|| {
            // a space the owner deleted: we kept its proof for members who were offline
            spaces.iter().find_map(|s| {
                let b = i.store.meta(&crate::node::tomb_key(s)).ok()??;
                postcard::from_bytes::<Vec<SignedOp>>(&b).ok().map(|ops| (*s, ops))
            })
        });
        if let Some((space, ops)) = proof {
            for chunk in ops.chunks(MAX_OPS_PER_FRAME) {
                wire::write_frame(
                    &mut send,
                    &Frame::Ops {
                        space,
                        ops: chunk.to_vec(),
                    },
                )
                .await?;
            }
            let _ = send.finish();
            let _ = tokio::time::timeout(Duration::from_secs(3), conn.closed()).await;
        }
        conn.close(1u32.into(), b"not a member");
        bail!("{remote:?} shares no space with us");
    }
    wire::write_frame(
        &mut send,
        &Frame::Welcome {
            spaces: allowed.clone(),
        },
    )
    .await?;
    drop(permit);
    run_peer(
        i,
        conn,
        send,
        recv,
        allowed.into_iter().collect(),
        joining,
        false,
    )
    .await;
    Ok(())
}

/// Ops a remote sent instead of a welcome: only ever useful if they prove we were removed.
fn apply_removal_proof(i: &Inner, space: Id, ops: Vec<SignedOp>) {
    let mut st = i.st.lock();
    let Some(log) = st.spaces.get_mut(&space) else {
        return;
    };
    let added = log.insert_many(ops);
    if added.is_empty() {
        return;
    }
    let new: Vec<SignedOp> = added
        .iter()
        .filter_map(|id| log.get(id))
        .map(|e| e.signed.clone())
        .collect();
    let _ = i.store.put_ops(&space, &new);
    if !log.state.is_member(&i.me) {
        crate::node::lose_space_locked(i, &mut st, space);
        i.emit(Event::Changed);
    }
}

/// Admission check for an invite holder; returns the space the invite opens.
fn check_join(st: &St, relay_active: bool, joiner: &Id, j: &wire::JoinReq) -> Result<Id> {
    let log = st
        .spaces
        .values()
        .find(|l| l.state.invites.contains_key(&j.invite))
        .context("unknown invite")?;
    let s = &log.state;
    ensure!(!s.is_member(joiner), "already a member");
    ensure!(!s.locked(relay_active), "relay required");
    ensure!(!s.bans.contains(joiner), "banned");
    let inv = s.invites.get(&j.invite).context("unknown invite")?;
    ensure!(inv.expires.is_none_or(|x| id::now_ms() <= x), "expired");
    ensure!(inv.max_uses.is_none_or(|m| inv.uses < m), "used up");
    ensure!(
        id::verify(
            &j.invite,
            op::DOMAIN_ADMIT,
            &op::join_proof_msg(&j.invite, joiner),
            &j.proof
        ),
        "bad proof"
    );
    Ok(log.id)
}

async fn run_peer(
    i: Arc<Inner>,
    conn: Connection,
    send: SendStream,
    recv: RecvStream,
    spaces: BTreeSet<Id>,
    joining: Option<Id>,
    we_dialed: bool,
) {
    let remote: Id = conn.remote_id().into();
    let dialer = if we_dialed { i.me } else { remote };
    let (tx, rx) = mpsc::channel(SEND_QUEUE);
    let mut spaces = spaces;
    {
        let mut st = i.st.lock();
        if let Some(old) = st.peers.get_mut(&remote) {
            // Two simultaneous connections: keep the one dialed by the smaller id,
            // unless the existing connection is already closed or stale.
            let stale = old.conn.close_reason().is_some()
                || old.last_rx.elapsed() > Duration::from_secs(12);
            let keep_old = !stale && (old.dialer == i.me.min(remote) || joining.is_some());
            if keep_old && old.conn.stable_id() != conn.stable_id() && joining.is_none() {
                old.spaces.extend(spaces);
                conn.close(0u32.into(), b"duplicate");
                return;
            }
            spaces.extend(old.spaces.iter().copied());
            old.conn.close(0u32.into(), b"replaced");
        }
        st.peers.insert(
            remote,
            Peer {
                conn: conn.clone(),
                tx,
                spaces,
                joining,
                dialer,
                link: None,
                last_rx: Instant::now(),
                connected_at: Instant::now(),
            },
        );
        let _ = i.store.put_peer_addr(
            &remote,
            &postcard::to_stdvec(&remote_addr(&conn)).unwrap_or_default(),
        );
        if let Some(sp) = joining {
            // a joiner needs the whole log first
            let ops: Vec<SignedOp> = st.spaces[&sp].entries().map(|e| e.signed.clone()).collect();
            send_ops(&st, remote, sp, ops);
        } else {
            send_summaries(&i, &mut st, remote);
            announce_presence(&st, remote);
            if !we_dialed {
                crate::profile::announce(&i, &st, remote, true);
            }
            crate::social::deliver_pending_dm_invites_locked(&i, &st, remote);
            if let Some(f) = st.friends.get(&remote)
                && f.status == crate::store::FriendStatus::PendingOut
                && !crate::social::is_blocked(&st, &remote)
            {
                let my_color = st.profiles.get(&i.me).map_or(0x9f76fa, |p| p.view().orb_color);
                let my_bio = st.profiles.get(&i.me).map_or_else(String::new, |p| p.view().bio);
                let my_name = if st.name.trim().is_empty() {
                    "Halka Kullanıcısı".to_string()
                } else {
                    st.name.clone()
                };
                send_to(&st, remote, Frame::FriendReq { name: my_name, orb_color: my_color, bio: my_bio });
            }
        }
        if st.voice.is_some() {
            voice_changed(&i, &mut st);
        }
    }
    i.emit(Event::Changed);

    let writer = tokio::spawn(write_loop(send, rx));
    let dg = tokio::spawn(datagram_loop(i.clone(), conn.clone(), remote));
    let uni = tokio::spawn(uni_loop(i.clone(), conn.clone(), remote));
    if let Err(e) = read_loop(&i, &conn, recv, remote).await {
        tracing::debug!("peer {remote:?}: {e:#}");
    }
    conn.close(0u32.into(), b"bye");
    writer.abort();
    dg.abort();
    uni.abort();

    let mut st = i.st.lock();
    if st
        .peers
        .get(&remote)
        .is_some_and(|p| p.conn.stable_id() == conn.stable_id())
    {
        st.peers.remove(&remote);
        st.presence.retain(|(_, m), _| *m != remote);
        detach_watcher(&i, &mut st, remote);
        st.forward_out.remove(&remote);
        st.forward_config.remove(&remote);
        for children in st.forward_out.values_mut() {
            children.remove(&remote);
        }
        let broken_sharers: Vec<Id> = st
            .stream_via
            .iter()
            .filter(|(_, via)| **via == remote)
            .map(|(s, _)| *s)
            .collect();
        for s in broken_sharers {
            st.stream_via.remove(&s);
            if st.watching.contains_key(&s) {
                send_to(&st, s, Frame::WatchDirect);
            }
        }
        if st.watching.remove(&remote).is_some() {
            i.emit(Event::StreamEnded(remote));
        }
        if st.voice.is_some() {
            voice_changed(&i, &mut st);
        }
    }
    drop(st);
    i.emit(Event::Changed);
}

async fn write_loop(mut send: SendStream, mut rx: mpsc::Receiver<Frame>) {
    while let Some(f) = rx.recv().await {
        if wire::write_frame(&mut send, &f).await.is_err() {
            break;
        }
    }
    let _ = send.finish();
}

async fn read_loop(
    i: &Arc<Inner>,
    conn: &Connection,
    mut recv: RecvStream,
    remote: Id,
) -> Result<()> {
    let mut frames = Rate::new(400.0, 2000.0);
    let mut bytes = Rate::new(4.0 * 1024.0 * 1024.0, 16.0 * 1024.0 * 1024.0);
    // each ops frame triggers a replay; bound how hard one peer can make us work
    let mut op_frames = Rate::new(20.0, 200.0);
    let join_deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let f = tokio::select! {
            f = wire::read_frame(&mut recv, MAX_FRAME) => f?,
            _ = conn.closed() => return Ok(()),
        };
        let Some(f) = f else { return Ok(()) };
        let size = postcard::experimental::serialized_size(&f).unwrap_or(0) as f64;
        ensure!(
            frames.allow(1.0) && bytes.allow(size),
            "rate limit exceeded"
        );
        if matches!(f, Frame::Ops { .. }) {
            ensure!(op_frames.allow(1.0), "op rate limit exceeded");
        }
        let joining = {
            let mut st = i.st.lock();
            if let Some(p) = st.peers.get_mut(&remote)
                && p.conn.stable_id() == conn.stable_id()
            {
                p.last_rx = Instant::now();
                p.joining.is_some()
            } else {
                false
            }
        };
        if joining {
            ensure!(Instant::now() < join_deadline, "join took too long");
            if !matches!(f, Frame::Ops { .. }) {
                continue; // a joiner may only send its join op; ignore its early sync chatter
            }
        }
        handle(i, remote, f)?;
    }
}

fn peer_has(st: &St, remote: &Id, space: &Id) -> bool {
    st.peers
        .get(remote)
        .is_some_and(|p| p.spaces.contains(space))
}

fn send_to(st: &St, to: Id, f: Frame) {
    if let Some(p) = st.peers.get(&to)
        && p.tx.try_send(f).is_err()
    {
        // queue full: drop the connection; reconnect + reconciliation will repair state
        p.conn.close(2u32.into(), b"slow");
    }
}

fn send_ops(st: &St, to: Id, space: Id, mut ops: Vec<SignedOp>) {
    // parents first so the receiver can insert without parking
    ops.sort_by_key(|o| o.verify().map(|e| e.op.clock).unwrap_or(u64::MAX));
    for chunk in ops.chunks(MAX_OPS_PER_FRAME) {
        send_to(
            st,
            to,
            Frame::Ops {
                space,
                ops: chunk.to_vec(),
            },
        );
    }
}

/// Send to every connected member of `space` except `skip`.
pub(crate) fn broadcast(st: &St, space: Id, skip: Option<Id>, f: impl Fn() -> Frame) {
    let targets: Vec<Id> = st
        .peers
        .iter()
        .filter(|(m, p)| Some(**m) != skip && p.spaces.contains(&space) && p.joining.is_none())
        .map(|(m, _)| *m)
        .collect();
    for m in targets {
        send_to(st, m, f());
    }
}

fn op_items(st: &St, space: &Id) -> Vec<(u64, Id)> {
    st.spaces
        .get(space)
        .map(|l| l.entries().map(|e| (e.op.clock, e.id)).collect())
        .unwrap_or_default()
}

fn msg_items(i: &Inner, space: &Id, channel: &Id, from: u64, to: u64) -> Vec<(u64, Id)> {
    i.store
        .sync_items(space, channel, from, to)
        .unwrap_or_default()
}

/// Channels whose messages both we and `remote` may read (skipping locally left channels).
fn shared_channels(i: &Inner, st: &St, space: &Id, remote: &Id) -> Vec<Id> {
    let Some(l) = st.spaces.get(space) else {
        return vec![];
    };
    l.state
        .channels
        .keys()
        .filter(|c| {
            !st.left_channels.contains(&(*space, **c))
                && l.state.can_view(&i.me, c)
                && l.state.can_view(remote, c)
        })
        .copied()
        .collect()
}

pub(crate) fn send_summaries_pub(i: &Inner, st: &mut St, remote: Id) {
    send_summaries(i, st, remote);
}

pub(crate) fn send_summaries(i: &Inner, st: &mut St, remote: Id) {
    let Some(p) = st.peers.get(&remote) else {
        return;
    };
    if p.joining.is_some() {
        return;
    }
    let spaces: Vec<Id> = p.spaces.iter().copied().collect();
    for s in spaces {
        let buckets = wire::summarize(op_items(st, &s), OP_BUCKET);
        send_to(st, remote, Frame::OpSummary { space: s, buckets });
        for c in shared_channels(i, st, &s, &remote) {
            let buckets = wire::summarize(msg_items(i, &s, &c, 0, u64::MAX), MSG_BUCKET);
            send_to(
                st,
                remote,
                Frame::MsgSummary {
                    space: s,
                    channel: c,
                    buckets,
                },
            );
        }
    }
}

fn announce_presence(st: &St, remote: Id) {
    if let Some(v) = &st.voice
        && peer_has(st, &remote, &v.space)
    {
        send_to(
            st,
            remote,
            Frame::Presence {
                space: v.space,
                voice: Some(my_presence(v)),
            },
        );
    }
}

fn my_presence(v: &crate::node::MyVoice) -> wire::Presence {
    wire::Presence {
        channel: v.channel,
        muted: v.muted,
        deafened: v.deafened,
        streaming: v.streaming,
    }
}

fn handle(i: &Arc<Inner>, remote: Id, f: Frame) -> Result<()> {
    let mut st = i.st.lock();
    match f {
        Frame::Hello { .. } | Frame::Welcome { .. } => bail!("unexpected handshake frame"),
        Frame::OpSummary { space, buckets } => {
            if !peer_has(&st, &remote, &space) {
                return Ok(());
            }
            let ours = op_items(&st, &space);
            let mine = wire::summarize(ours.iter().copied(), OP_BUCKET);
            for b in wire::diff(&mine, &buckets) {
                let ids = ours
                    .iter()
                    .filter(|(k, _)| k / OP_BUCKET == b)
                    .map(|(_, id)| *id)
                    .collect();
                send_to(
                    &st,
                    remote,
                    Frame::OpIds {
                        space,
                        bucket: b,
                        ids,
                    },
                );
            }
        }
        Frame::OpIds { space, bucket, ids } => {
            ensure!(ids.len() <= 100_000, "bad op ids");
            if !peer_has(&st, &remote, &space) {
                return Ok(());
            }
            let theirs: BTreeSet<Id> = ids.into_iter().collect();
            let log = st.spaces.get(&space).context("space")?;
            let missing: Vec<SignedOp> = log
                .entries()
                .filter(|e| e.op.clock / OP_BUCKET == bucket && !theirs.contains(&e.id))
                .map(|e| e.signed.clone())
                .collect();
            send_ops(&st, remote, space, missing);
        }
        Frame::WantOps { space, ids } => {
            if !peer_has(&st, &remote, &space) {
                return Ok(());
            }
            let log = st.spaces.get(&space).context("space")?;
            let ops: Vec<SignedOp> = ids
                .iter()
                .take(4096)
                .filter_map(|id| log.get(id))
                .map(|e| e.signed.clone())
                .collect();
            send_ops(&st, remote, space, ops);
        }
        Frame::Ops { space, ops } => {
            if !peer_has(&st, &remote, &space) {
                return Ok(());
            }
            ensure!(ops.len() <= MAX_OPS_PER_FRAME, "too many ops");
            ingest_ops(i, &mut st, remote, space, ops)?;
        }
        Frame::MsgSummary {
            space,
            channel,
            buckets,
        } => {
            if !peer_has(&st, &remote, &space) {
                return Ok(());
            }
            if !shared_channels(i, &st, &space, &remote).contains(&channel) {
                return Ok(());
            }
            let ours = msg_items(i, &space, &channel, 0, u64::MAX);
            let cutoff = st.cutoffs.get(&(space, channel)).copied().unwrap_or(0);
            let mine = wire::summarize(ours.iter().copied(), MSG_BUCKET);
            for b in wire::diff(&mine, &buckets) {
                if (b + 1).saturating_mul(MSG_BUCKET) <= cutoff {
                    continue;
                }
                let ids = ours
                    .iter()
                    .filter(|(k, _)| k / MSG_BUCKET == b)
                    .map(|(_, id)| *id)
                    .collect();
                send_to(
                    &st,
                    remote,
                    Frame::MsgIds {
                        space,
                        channel,
                        bucket: b,
                        ids,
                    },
                );
            }
        }
        Frame::MsgIds {
            space,
            channel,
            bucket,
            ids,
        } => {
            ensure!(ids.len() <= 100_000, "bad msg ids");
            if !peer_has(&st, &remote, &space) {
                return Ok(());
            }
            if !shared_channels(i, &st, &space, &remote).contains(&channel) {
                return Ok(());
            }
            let theirs: BTreeSet<Id> = ids.into_iter().collect();
            let from = bucket.saturating_mul(MSG_BUCKET);
            let mine: Vec<Id> =
                msg_items(i, &space, &channel, from, from.saturating_add(MSG_BUCKET))
                    .into_iter()
                    .map(|(_, id)| id)
                    .filter(|id| !theirs.contains(id))
                    .collect();
            let msgs = i.store.get_msgs(&mine)?;
            for chunk in msgs.chunks(MAX_MSGS_PER_FRAME) {
                send_to(
                    &st,
                    remote,
                    Frame::Msgs {
                        space,
                        msgs: chunk.to_vec(),
                        live: false,
                    },
                );
            }
        }
        Frame::Msgs { space, msgs, live } => {
            ensure!(msgs.len() <= MAX_MSGS_PER_FRAME, "bad msgs");
            if !peer_has(&st, &remote, &space) {
                return Ok(());
            }
            for m in msgs {
                if let Err(e) = ingest_msg(i, &mut st, Some(remote), m, live) {
                    tracing::debug!("msg from {remote:?} dropped: {e:#}");
                }
            }
        }
        Frame::Presence { space, voice } => {
            if !peer_has(&st, &remote, &space) {
                return Ok(());
            }
            match voice {
                Some(mut p) => {
                    // a modified client can claim to stream without the permission: don't believe it
                    p.streaming &= may_stream(&st, space, remote, p.channel);
                    let ok = st.spaces.get(&space).is_some_and(|l| {
                        l.state
                            .channels
                            .get(&p.channel)
                            .is_some_and(|c| c.kind == op::ChannelKind::Voice)
                            && l.state.can_view(&remote, &p.channel)
                    });
                    if !ok {
                        return Ok(());
                    }
                    // one voice room at a time per member
                    st.presence.retain(|(_, m), _| *m != remote);
                    if !p.streaming {
                        detach_watcher(i, &mut st, remote);
                        st.forward_out.remove(&remote);
                        st.forward_config.remove(&remote);
                    }
                    st.presence.insert((space, remote), p);
                }
                None => {
                    st.presence.remove(&(space, remote));
                    detach_watcher(i, &mut st, remote);
                }
            }
            // a sharer that stopped (or left) ends our view
            let still = st
                .presence
                .get(&(space, remote))
                .is_some_and(|p| p.streaming);
            if !still {
                st.stream_via.remove(&remote);
                st.forward_out.remove(&remote);
                st.forward_config.remove(&remote);
                if st.watching.remove(&remote).is_some() {
                    i.emit(Event::StreamEnded(remote));
                }
            }
            voice_changed_quiet(i, &mut st);
            drop(st);
            i.emit(Event::Changed);
        }
        Frame::Watch { on } => {
            if !on {
                detach_watcher(i, &mut st, remote);
                drop(st);
                i.emit(Event::Changed);
                return Ok(());
            }
            handle_watch_request(i, &mut st, remote, true)?;
            drop(st);
            i.emit(Event::Changed);
        }
        Frame::WatchDirect => {
            handle_watch_request(i, &mut st, remote, false)?;
            drop(st);
            i.emit(Event::Changed);
        }
        Frame::Keyframe => {
            if st.watchers.contains_key(&remote) || st.stream_tree.contains_key(&remote) {
                drop(st);
                i.emit(Event::StreamKeyframe);
            }
        }
        Frame::StreamForward { sharer, children } => {
            let Some(v) = st.voice.as_ref() else {
                st.forward_out.remove(&sharer);
                return Ok(());
            };
            if children.is_empty() || !st.watching.contains_key(&sharer) || !may_stream(&st, v.space, sharer, v.channel) {
                st.forward_out.remove(&sharer);
                return Ok(());
            }
            let valid: Vec<(Id, Connection)> = children
                .into_iter()
                .filter(|c| {
                    *c != i.me
                        && *c != sharer
                        && st.presence.get(&(v.space, *c)).is_some_and(|p| p.channel == v.channel)
                })
                .filter_map(|c| st.peers.get(&c).map(|p| (c, p.conn.clone())))
                .take(TREE_CHILD_PER_PARENT)
                .collect();
            let entry = st.forward_out.entry(sharer).or_default();
            entry.retain(|id, _| valid.iter().any(|(vid, _)| vid == id));
            let mut need_key = false;
            for (child, conn) in valid {
                if !entry.contains_key(&child) {
                    let (tx, rx) = mpsc::channel(90);
                    entry.insert(child, tx);
                    tokio::spawn(gop_sender(conn, Some(sharer), rx, i.clone()));
                    need_key = true;
                }
            }
            if need_key {
                send_to(&st, sharer, Frame::Keyframe);
            }
        }
        Frame::StreamRoute { sharer, via } => {
            if st.watching.contains_key(&sharer) {
                match via {
                    Some(parent) if st.peers.contains_key(&parent) => {
                        st.stream_via.insert(sharer, parent);
                    }
                    Some(_) => {
                        st.stream_via.remove(&sharer);
                        send_to(&st, sharer, Frame::WatchDirect);
                    }
                    None => {
                        st.stream_via.remove(&sharer);
                    }
                }
                drop(st);
                i.emit(Event::Changed);
            }
        }
        Frame::FriendReq {
            name,
            orb_color,
            bio,
        } => {
            if !crate::social::is_blocked(&st, &remote) {
                let outcome = crate::social::apply_incoming_friend_req(
                    i,
                    &mut st,
                    remote,
                    &name,
                    orb_color,
                    &bio,
                    false,
                );
                if matches!(outcome, crate::social::IncomingReqOutcome::Accepted) {
                    let my_color = st.profiles.get(&i.me).map_or(0x9f76fa, |p| p.view().orb_color);
                    let my_bio = st.profiles.get(&i.me).map_or_else(String::new, |p| p.view().bio);
                    let my_name = if st.name.trim().is_empty() {
                        "Halka Kullanıcısı".to_string()
                    } else {
                        st.name.clone()
                    };
                    send_to(
                        &st,
                        remote,
                        Frame::FriendAccept {
                            name: my_name,
                            orb_color: my_color,
                            bio: my_bio,
                        },
                    );
                }
            }
        }
        Frame::FriendAccept {
            name,
            orb_color,
            bio,
        } => {
            if !crate::social::is_blocked(&st, &remote) {
                crate::social::apply_incoming_friend_accept(
                    i,
                    &mut st,
                    remote,
                    &name,
                    orb_color,
                    &bio,
                );
            }
        }
        Frame::FriendRemove => {
            crate::social::apply_incoming_friend_remove(i, &mut st, remote);
        }
        Frame::DmInvite { space_name: _, code } => {
            if !crate::social::is_blocked(&st, &remote) {
                drop(st);
                let i2 = i.clone();
                i.rt.spawn(async move {
                    let _ = crate::social::accept_dm_invite(i2, remote, code).await;
                });
            }
        }
    }
    Ok(())
}

fn ingest_ops(
    i: &Arc<Inner>,
    st: &mut St,
    remote: Id,
    space: Id,
    ops: Vec<SignedOp>,
) -> Result<()> {
    // Joiner side: the acceptor streams us the whole log for a space we don't have yet.
    if !st.spaces.contains_key(&space) {
        ensure!(st.joins.contains_key(&space), "unsolicited space");
        let g = ops
            .iter()
            .find(|o| o.id() == space)
            .cloned()
            .context("genesis missing")?;
        let mut log = crate::space::SpaceLog::new(g)?;
        log.insert_many(ops.iter().cloned());
        st.spaces.insert(space, log);
        i.store.put_ops(&space, &ops)?;
        maybe_finish_join(i, st, space, remote);
        return Ok(());
    }
    let joiner = st.peers.get(&remote).and_then(|p| p.joining);
    if let Some(js) = joiner {
        ensure!(
            js == space && ops.len() <= 4,
            "joining peer sent unexpected ops"
        );
        ensure!(
            ops.iter()
                .all(|o| o.verify().is_ok_and(|e| e.op.author == remote)),
            "joining peer may only send its own ops"
        );
    }
    let log = st.spaces.get_mut(&space).expect("checked");
    let was_member = log.state.is_member(&remote);
    let added = log.insert_many(ops);
    let missing = log.missing_parents();
    if !missing.is_empty() {
        send_to(
            st,
            remote,
            Frame::WantOps {
                space,
                ids: missing,
            },
        );
    }
    if added.is_empty() {
        maybe_finish_join(i, st, space, remote);
        return Ok(());
    }
    let log = &st.spaces[&space];
    let new: Vec<SignedOp> = added
        .iter()
        .filter_map(|id| log.get(id))
        .map(|e| e.signed.clone())
        .collect();
    i.store.put_ops(&space, &new)?;
    broadcast(st, space, Some(remote), || Frame::Ops {
        space,
        ops: new.clone(),
    });
    // joiner became a member: promote the connection to a full one
    if joiner.is_some() && !was_member && st.spaces[&space].state.is_member(&remote) {
        crate::social::clear_delivered_dm_invite(i, st, &remote, &space);
        if let Some(p) = st.peers.get_mut(&remote) {
            p.joining = None;
        }
        send_summaries(i, st, remote);
        crate::profile::announce(i, st, remote, true);
        // they missed our voice presence while joining; without this they'd never hear the room
        announce_presence(st, remote);
    }
    let mut newly_joined = Vec::new();
    for id in st.spaces[&space].state.members.keys() {
        if st.pending_dm_invites.contains_key(&(*id, space)) {
            newly_joined.push(*id);
        }
    }
    for m in newly_joined {
        crate::social::clear_delivered_dm_invite(i, st, &m, &space);
    }
    if !st.spaces[&space].state.is_member(&i.me) && !st.joins.contains_key(&space) {
        crate::node::lose_space_locked(i, st, space);
    } else {
        enforce_access(i, st);
    }
    maybe_finish_join(i, st, space, remote);
    if st.voice.is_some() {
        voice_changed_quiet(i, st);
    }
    i.emit(Event::Changed);
    Ok(())
}

/// Joiner side: once we hold the log, author our Join op and push it.
fn maybe_finish_join(i: &Arc<Inner>, st: &mut St, space: Id, remote: Id) {
    let Some(j) = st.joins.get(&space) else {
        return;
    };
    if j.done.is_none()
        || st
            .spaces
            .get(&space)
            .is_none_or(|l| l.state.is_member(&i.me))
    {
        return;
    }
    let invite = j.invite.clone();
    let name = if st.name.is_empty() {
        "Yeni üye".to_string()
    } else {
        st.name.clone()
    };
    let proof = id::sign(&invite, op::DOMAIN_JOIN, &op::join_proof_msg(&space, &i.me));
    let log = st.spaces.get_mut(&space).expect("checked");
    // may fail until the chunk carrying our invite arrives; we retry on every ops frame
    let Ok(s) = log.author(
        &i.key,
        OpBody::Join {
            invite: invite.public().into(),
            proof,
            name,
        },
    ) else {
        return;
    };
    let _ = i.store.put_ops(&space, std::slice::from_ref(&s));
    send_to(
        st,
        remote,
        Frame::Ops {
            space,
            ops: vec![s],
        },
    );
    if let Some(d) = st.joins.get_mut(&space).and_then(|j| j.done.take()) {
        let _ = d.send(Ok(()));
    }
    // the acceptor promotes us; ask for history right away
    send_summaries(i, st, remote);
    i.emit(Event::Changed);
}

/// Drop spaces from connections whose remote is no longer a member (kick/ban/leave), and
/// close connections that share nothing anymore.
pub(crate) fn enforce_access(i: &Inner, st: &mut St) {
    let me = i.me;
    let mut close = Vec::new();
    let St {
        peers,
        spaces,
        friends,
        blocked,
        ..
    } = st;
    for (m, p) in peers.iter_mut() {
        if p.joining.is_some() {
            continue;
        }
        // a space switched to relay-only while we bind directly stops syncing right away
        p.spaces.retain(|s| {
            spaces.get(s).is_some_and(|l| {
                l.state.is_member(m) && l.state.is_member(&me) && !l.state.locked(i.active_relay_only)
            })
        });
        let friend_ok = !blocked.contains_key(m)
            && friends
                .get(m)
                .is_some_and(|f| f.status == crate::store::FriendStatus::Accepted);
        if p.spaces.is_empty() && !friend_ok {
            close.push(*m);
        }
    }
    for m in close {
        if let Some(p) = peers.get(&m) {
            // give the writer a moment to flush the op that revoked access, so they learn of it
            let conn = p.conn.clone();
            i.rt.spawn(async move {
                tokio::time::sleep(Duration::from_secs(2)).await;
                conn.close(3u32.into(), b"access revoked");
            });
        }
    }
    if let Some(v) = st.voice.as_ref()
        && st.spaces.get(&v.space).is_some_and(|l| l.state.locked(i.active_relay_only))
    {
        crate::node::leave_voice_locked(i, st);
    }
    let spaces = &st.spaces;
    st.presence
        .retain(|(s, m), _| spaces.get(s).is_some_and(|l| l.state.is_member(m)));
}

pub(crate) fn ingest_msg(
    i: &Inner,
    st: &mut St,
    from: Option<Id>,
    s: SignedMsg,
    live: bool,
) -> Result<()> {
    // deleted content keeps being offered by peers that missed the delete (or haven't updated)
    if i.store.is_deleted(&s.id())? {
        return Ok(());
    }
    let m = s.verify()?;
    if st.left_channels.contains(&(m.space, m.channel)) {
        return Ok(());
    }
    if !matches!(m.body, MsgBody::Delete { .. })
        && m.ts <= st.cutoffs.get(&(m.space, m.channel)).copied().unwrap_or(0)
    {
        return Ok(());
    }
    let blocked_author = crate::social::is_blocked(st, &m.author);
    let log = st.spaces.get(&m.space).context("unknown space")?;
    let state = &log.state;
    msg::authorized(state, &m, id::now_ms())?;
    if let Some(f) = from {
        // live pushes must come from current members; ex-members' history only via reconciliation
        ensure!(
            !live || state.is_member(&m.author),
            "ex-member live message"
        );
        ensure!(
            state.can_view(&f, &m.channel),
            "sender can't see this channel"
        );
    }
    // a channel timer binds what is said now; reconciled history from before it stays valid
    if live
        && matches!(m.body, MsgBody::Text { .. } | MsgBody::Post { .. })
        && let Some(cap) = state.channels.get(&m.channel).and_then(|c| c.ttl_ms)
    {
        ensure!(
            m.expires()
                .is_some_and(|e| e - m.ts <= cap as u64),
            "bu kanalda mesajlar en fazla kanal süresi kadar kalabilir"
        );
    }
    let ram = m.expires().is_some() && state.relay_required;
    let mut hold = None;
    match &m.body {
        MsgBody::Text { .. } | MsgBody::Post { .. } => {}
        MsgBody::Edit { target, .. } => {
            let t = i.store.msg_view(target)?.context("unknown target")?;
            ensure!(t.msg.channel == m.channel, "target in another channel");
            ensure!(t.msg.author == m.author, "only the author may edit");
        }
        MsgBody::Delete { target } => match i.store.msg_view(target)? {
            Some(t) => {
                ensure!(t.msg.channel == m.channel, "target in another channel");
                ensure!(
                    msg::can_delete(state, &m.author, &t.msg.author, &m.channel),
                    "not allowed to delete"
                );
            }
            None if i.store.is_deleted(target)? => {}
            None => hold = Some(*target),
        },
    }
    if hold.is_some() {
        // can't check the right to delete yet: keep (and sync) it, but apply it only once the
        // target shows up, so an unverified delete can never pre-empt (censor) a message
        i.store.hold_delete(&s, &m)?;
        return Ok(());
    }
    let Some(gone) = i.store.put_msg(&s, &m, ram)? else {
        return Ok(());
    };
    if m.expires().is_some() {
        i.expiry_wake.notify_one();
    }
    let state = &st.spaces.get(&m.space).context("unknown space")?.state;
    let channel = m.channel;
    let target = match &m.body {
        MsgBody::Text { .. } | MsgBody::Post { .. } => s.id(),
        MsgBody::Edit { target, .. } | MsgBody::Delete { target } => *target,
    };
    // fan out to members who can read the channel
    let space = m.space;
    let targets: Vec<Id> = st
        .peers
        .iter()
        .filter(|(pm, p)| {
            Some(**pm) != from
                && p.spaces.contains(&space)
                && p.joining.is_none()
                && state.can_view(pm, &channel)
        })
        .map(|(pm, _)| *pm)
        .collect();
    if live {
        for t in targets {
            send_to(
                st,
                t,
                Frame::Msgs {
                    space,
                    msgs: vec![s.clone()],
                    live: true,
                },
            );
        }
    }
    if blocked_author {
        let _ = i.store.mark_read(&m.space, &m.channel, m.ts);
    } else if !gone.is_empty() {
        i.emit(Event::Removed(gone));
    } else if let Some(v) = i.store.msg_view(&target)? {
        i.emit(Event::Message(msg_view(v)));
    }
    if from.is_some() && !blocked_author {
        i.emit(Event::Changed); // unread counts
    }
    if matches!(m.body, MsgBody::Text { .. } | MsgBody::Post { .. }) {
        for (d, dm) in i.store.held_for(&target)? {
            let allowed = dm.channel == m.channel
                && msg::can_delete(state, &dm.author, &m.author, &m.channel);
            let gone = i.store.resolve_held(&target, &d, &dm, allowed)?;
            if !gone.is_empty() {
                i.emit(Event::Removed(gone));
            }
        }
    }
    Ok(())
}

/// Our voice presence changed (or the room's membership did): tell peers and re-layout.
pub(crate) fn voice_changed(i: &Inner, st: &mut St) {
    if let Some(v) = &st.voice {
        let (space, p) = (v.space, my_presence(v));
        broadcast(st, space, None, || Frame::Presence {
            space,
            voice: Some(p.clone()),
        });
    }
    voice_changed_quiet(i, st);
}

pub(crate) fn voice_changed_quiet_pub(i: &Inner, st: &mut St) {
    voice_changed_quiet(i, st);
}

/// Recompute who we exchange audio with and where they sit (stereo pan = seat angle).
fn voice_changed_quiet(i: &Inner, st: &mut St) {
    let Some(v) = &st.voice else {
        i.voice_targets.write().clear();
        return;
    };
    let (space, channel) = (v.space, v.channel);
    let mut others: Vec<Id> = st
        .presence
        .iter()
        .filter(|((s, m), p)| {
            *s == space
                && p.channel == channel
                && st.peers.contains_key(m)
                && !crate::social::is_blocked(st, m)
        })
        .map(|((_, m), _)| *m)
        .collect();
    others.sort();
    // seats: self at 6 o'clock, others clockwise; pan = sin(angle from 12 o'clock)
    let n = others.len() as f32 + 1.0;
    let pans: HashMap<Id, f32> = others
        .iter()
        .enumerate()
        .map(|(k, m)| {
            let angle = std::f32::consts::PI + (k as f32 + 1.0) * std::f32::consts::TAU / n;
            (
                *m,
                if st.settings.spatial_audio {
                    angle.sin() * 0.8
                } else {
                    0.0
                },
            )
        })
        .collect();
    let log = &st.spaces[&space];
    // only exchange audio with people allowed to speak/listen in this room
    let targets: Vec<Connection> = others
        .iter()
        .filter(|m| log.state.can_view(m, &channel))
        .filter_map(|m| st.peers.get(m).map(|p| p.conn.clone()))
        .collect();
    let speakers: HashMap<Id, f32> = pans
        .into_iter()
        .filter(|(m, _)| log.state.can_in(m, &channel, Perms::SPEAK))
        .collect();
    if let Some(e) = &v.engine {
        e.set_layout(speakers);
    }
    *i.voice_targets.write() = targets;
}

async fn datagram_loop(i: Arc<Inner>, conn: Connection, remote: Id) {
    // voice (50/s) plus a watched stream's audio (50/s), with room for bursts
    let mut rate = Rate::new(240.0, 480.0);
    while let Ok(dg) = conn.read_datagram().await {
        let tag = dg.first().copied();
        if !rate.allow(1.0)
            || !matches!(
                tag,
                Some(wire::DG_VOICE | wire::DG_STREAM_AUDIO | wire::DG_LINK | wire::DG_STREAM_AUDIO_FWD)
            )
        {
            continue;
        }
        if tag == Some(wire::DG_LINK) {
            if let Some(l) = wire::Link::decode(&dg)
                && let Some(p) = i.st.lock().peers.get_mut(&remote)
                && p.conn.stable_id() == conn.stable_id()
            {
                p.last_rx = Instant::now();
                p.link = Some((l, Instant::now()));
            }
            continue;
        }
        let st = i.st.lock();
        if crate::social::is_blocked(&st, &remote) {
            continue;
        }
        let Some(v) = &st.voice else { continue };
        if tag == Some(wire::DG_STREAM_AUDIO) {
            if st.watching.contains_key(&remote)
                && may_stream(&st, v.space, remote, v.channel)
                && let Some(e) = &v.engine
            {
                e.receive_stream(remote, &dg);
                if let Some(children) = st.forward_out.get(&remote)
                    && !children.is_empty()
                {
                    let mut fwd = Vec::with_capacity(1 + 32 + dg.len());
                    fwd.push(wire::DG_STREAM_AUDIO_FWD);
                    fwd.extend_from_slice(&remote.0);
                    fwd.extend_from_slice(&dg);
                    let fwd = bytes::Bytes::from(fwd);
                    for child in children.keys() {
                        if let Some(p) = st.peers.get(child) {
                            let _ = p.conn.send_datagram(fwd.clone());
                        }
                    }
                }
            }
            continue;
        }
        if tag == Some(wire::DG_STREAM_AUDIO_FWD) {
            if dg.len() >= 1 + 32 + 4 {
                let mut raw = [0u8; 32];
                raw.copy_from_slice(&dg[1..33]);
                let sharer = Id(raw);
                if st.watching.contains_key(&sharer)
                    && st.stream_via.get(&sharer) == Some(&remote)
                    && may_stream(&st, v.space, sharer, v.channel)
                    && let Some(e) = &v.engine
                {
                    e.receive_stream(sharer, &dg[33..]);
                }
            }
            continue;
        }
        let in_room = st
            .presence
            .get(&(v.space, remote))
            .is_some_and(|p| p.channel == v.channel);
        if in_room && let Some(e) = &v.engine {
            e.receive(remote, &dg); // engine drops peers not in its speaker layout
        }
    }
}

/// Video bytes a sharer may push us: the "maximum" preset tops out at 80 Mbit/s, so this leaves
/// headroom for key frames while a modified client can't flood a watcher's link.
const VIDEO_BYTES_PER_SEC: f64 = 12.0 * 1024.0 * 1024.0;
const VIDEO_BURST_BYTES: f64 = 24.0 * 1024.0 * 1024.0;

/// The sharer is in that voice channel of the space with the stream permission.
fn may_stream(st: &St, space: Id, remote: Id, channel: Id) -> bool {
    st.spaces
        .get(&space)
        .is_some_and(|l| l.state.can_in(&remote, &channel, Perms::STREAM))
}

async fn uni_loop(i: Arc<Inner>, conn: Connection, remote: Id) {
    let profile_reads = Arc::new(tokio::sync::Semaphore::new(4));
    let profile_rate = Arc::new(parking_lot::Mutex::new(Rate::new(8.0, 24.0)));
    let video_rate = Arc::new(parking_lot::Mutex::new(Rate::new(
        VIDEO_BYTES_PER_SEC,
        VIDEO_BURST_BYTES,
    )));
    let file_rate = Arc::new(parking_lot::Mutex::new(Rate::new(16.0, 64.0)));
    while let Ok(mut r) = conn.accept_uni().await {
        let file_rate = file_rate.clone();
        let i = i.clone();
        let conn = conn.clone();
        let profile_reads = profile_reads.clone();
        let profile_rate = profile_rate.clone();
        let video_rate = video_rate.clone();
        tokio::spawn(async move {
            let mut tag = [0u8; 1];
            if matches!(tokio::time::timeout(Duration::from_secs(5), r.read_exact(&mut tag)).await, Ok(Ok(_))) {
                if let Some(p) = i.st.lock().peers.get_mut(&remote)
                    && p.conn.stable_id() == conn.stable_id()
                {
                    p.last_rx = Instant::now();
                }
                match tag[0] {
                    wire::UNI_STREAM => {
                        if !crate::social::is_blocked(&i.st.lock(), &remote) {
                            let _ = read_gop(&i, &mut r, remote, false, &video_rate).await;
                        }
                    }
                    wire::UNI_STREAM_FWD => {
                        if !crate::social::is_blocked(&i.st.lock(), &remote) {
                            let _ = read_gop(&i, &mut r, remote, true, &video_rate).await;
                        }
                    }
                    crate::profile::TAG => {
                        let allowed = profile_rate.lock().allow(1.0);
                        if allowed && let Ok(_permit) = profile_reads.try_acquire() {
                            let _ = crate::profile::receive(&i, &conn, &mut r, remote).await;
                        }
                    }
                    crate::files::TAG => {
                        if file_rate.lock().allow(1.0)
                            && let Err(e) = crate::files::receive(&i, &conn, &mut r, remote).await
                        {
                            tracing::debug!("file stream from {remote:?}: {e:#}");
                        }
                    }
                    _ => {}
                }
            }
            let _ = r.stop(0u32.into());
        });
    }
}

const TREE_ROOT_DIRECT_FANOUT: usize = 2;
const TREE_CHILD_PER_PARENT: usize = 2;

fn send_forward_list(st: &St, me: Id, parent: Id) {
    let children: Vec<Id> = st
        .stream_tree
        .iter()
        .filter(|(_, p)| **p == parent)
        .map(|(c, _)| *c)
        .collect();
    send_to(
        st,
        parent,
        Frame::StreamForward {
            sharer: me,
            children,
        },
    );
}

fn handle_watch_request(i: &Arc<Inner>, st: &mut St, remote: Id, allow_tree: bool) -> Result<()> {
    let v = st
        .voice
        .as_ref()
        .filter(|v| v.streaming)
        .context("not streaming")?;
    let (space, channel) = (v.space, v.channel);
    let same_room = st
        .presence
        .get(&(space, remote))
        .is_some_and(|p| p.channel == channel);
    ensure!(same_room, "watcher not in our room");
    ensure!(
        st.watchers.len() + st.stream_tree.len() < 16,
        "too many watchers"
    );

    if allow_tree && st.settings.stream_tree && st.watchers.len() >= TREE_ROOT_DIRECT_FANOUT {
        let mut best: Option<(u32, Id)> = None;
        for &parent in st.watchers.keys() {
            if parent == remote {
                continue;
            }
            let Some(peer) = st.peers.get(&parent) else {
                continue;
            };
            let (kind, rtt) = path_info(&peer.conn);
            if kind != ConnKind::Direct {
                continue;
            }
            if !st
                .presence
                .get(&(space, parent))
                .is_some_and(|p| p.channel == channel)
            {
                continue;
            }
            let kids = st.stream_tree.values().filter(|&&p| p == parent).count();
            if kids >= TREE_CHILD_PER_PARENT {
                continue;
            }
            let score = rtt.unwrap_or(100) + (kids as u32) * 50;
            if best.is_none_or(|(b, _)| score < b) {
                best = Some((score, parent));
            }
        }
        if let Some((_, parent)) = best {
            st.watchers.remove(&remote);
            if let Some(old_parent) = st.stream_tree.insert(remote, parent)
                && old_parent != parent
            {
                send_forward_list(st, i.me, old_parent);
            }
            send_forward_list(st, i.me, parent);
            send_to(
                st,
                remote,
                Frame::StreamRoute {
                    sharer: i.me,
                    via: Some(parent),
                },
            );
            i.emit(Event::StreamKeyframe);
            return Ok(());
        }
    }

    if let Some(old_parent) = st.stream_tree.remove(&remote) {
        send_forward_list(st, i.me, old_parent);
    }
    let conn = st.peers.get(&remote).context("peer")?.conn.clone();
    let (tx, rx) = mpsc::channel(90);
    st.watchers.insert(
        remote,
        Watcher {
            tx,
            skipping: true,
            base: None,
        },
    );
    let relayed = path_info(&conn).0 == ConnKind::Relay;
    tokio::spawn(gop_sender(conn, None, rx, i.clone()));
    send_to(
        st,
        remote,
        Frame::StreamRoute {
            sharer: i.me,
            via: None,
        },
    );
    if relayed {
        // relayed traffic shares one link to the relay server: start lower
        i.emit(Event::StreamCongested);
    }
    i.emit(Event::StreamKeyframe);
    Ok(())
}

fn detach_watcher(i: &Arc<Inner>, st: &mut St, remote: Id) {
    st.watchers.remove(&remote);
    if let Some(parent) = st.stream_tree.remove(&remote) {
        send_forward_list(st, i.me, parent);
    }
    let orphans: Vec<Id> = st
        .stream_tree
        .iter()
        .filter(|(_, p)| **p == remote)
        .map(|(c, _)| *c)
        .collect();
    for child in orphans {
        st.stream_tree.remove(&child);
        if st.peers.contains_key(&child) {
            let _ = handle_watch_request(i, st, child, false);
        }
    }
}

/// One GOP stream from a sharer we're watching (direct or forwarded via a Tier-1 peer).
/// Supersedes the old GOP once the new key arrives and checks `may_stream` against the sharer.
async fn read_gop(
    i: &Inner,
    r: &mut RecvStream,
    remote: Id,
    is_fwd: bool,
    rate: &parking_lot::Mutex<Rate>,
) -> Result<()> {
    let sharer = if is_fwd {
        let mut raw = [0u8; 32];
        tokio::time::timeout(Duration::from_secs(3), r.read_exact(&mut raw)).await??;
        Id(raw)
    } else {
        remote
    };
    let (sink, current) = {
        let st = i.st.lock();
        let v = st.voice.as_ref().context("not in voice")?;
        ensure!(
            may_stream(&st, v.space, sharer, v.channel),
            "sharer may not stream here"
        );
        if is_fwd {
            ensure!(
                st.stream_via.get(&sharer) == Some(&remote),
                "unexpected stream forwarder"
            );
        }
        st.watching.get(&sharer).cloned().context("not watching")?
    };
    let index = r.id().index();
    let packet = async |r: &mut RecvStream| -> Result<Option<Vec<u8>>> {
        let p = read_stream_packet(r).await?;
        if let Some(p) = &p {
            ensure!(rate.lock().allow(p.len() as f64), "video rate limit exceeded");
        }
        Ok(p)
    };
    let Some(first) = packet(r).await? else { return Ok(()) };
    let (config, key) = if first[0] == 0 {
        let Some(key) = packet(r).await? else { return Ok(()) };
        (Some(first), key)
    } else {
        (None, first)
    };
    ensure!(key[0] == 1, "GOP has no key frame");
    let config_arc = config.clone().map(Arc::new);
    {
        let mut current = current.lock();
        if current.is_some_and(|active| active >= index) {
            return Ok(());
        }
        *current = Some(index);
        if let Some(config) = config {
            sink(config);
        }
        sink(key.clone());
    }
    let forward = |pkt_bytes: Vec<u8>, cfg: Option<Arc<Vec<u8>>>| {
        if is_fwd {
            return;
        }
        let mut st = i.st.lock();
        if let Some(c) = cfg.as_ref() {
            st.forward_config.insert(sharer, c.clone());
        }
        let fwd_cfg = if pkt_bytes[0] == 1 {
            cfg.or_else(|| st.forward_config.get(&sharer).cloned())
        } else {
            None
        };
        if let Some(children) = st.forward_out.get(&sharer)
            && !children.is_empty()
        {
            let arc = Arc::new(pkt_bytes);
            let now = Instant::now();
            for tx in children.values() {
                let _ = tx.try_send(WatchPacket {
                    at: now,
                    data: arc.clone(),
                    config: fwd_cfg.clone(),
                });
            }
        }
    };
    forward(key, config_arc);
    while let Some(pkt) = packet(r).await? {
        {
            let current = current.lock();
            if *current != Some(index) {
                break;
            }
        }
        ensure!(pkt[0] == 2, "unexpected packet in GOP");
        forward(pkt.clone(), None);
        sink(pkt);
    }
    Ok(())
}

async fn read_stream_packet(r: &mut RecvStream) -> Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    if r.read_exact(&mut len).await.is_err() {
        return Ok(None);
    }
    let len = u32::from_le_bytes(len) as usize;
    ensure!((9..=4 * 1024 * 1024).contains(&len), "bad packet length");
    let mut packet = vec![0u8; len];
    r.read_exact(&mut packet).await?;
    Ok(Some(packet))
}

/// Sharer or Tier-1 forwarder side, one task per watcher: each key frame opens a fresh uni stream.
async fn gop_sender(
    conn: Connection,
    forward_sharer: Option<Id>,
    mut rx: mpsc::Receiver<WatchPacket>,
    i: Arc<Inner>,
) {
    let mut cur: Option<SendStream> = None;
    async fn put(s: &mut SendStream, p: &[u8]) -> Result<()> {
        s.write_all(&(p.len() as u32).to_le_bytes()).await?;
        s.write_all(p).await?;
        Ok(())
    }
    while let Some(WatchPacket { at, data: pkt, config }) = rx.recv().await {
        match pkt[0] {
            1 => {
                if let Some(mut s) = cur.take() {
                    let _ = s.finish();
                }
                let Ok(mut s) = conn.open_uni().await else {
                    return;
                };
                // video yields to voice datagrams and control frames on a congested link
                let _ = s.set_priority(-10);
                let ok = async {
                    if let Some(sharer) = forward_sharer {
                        s.write_all(&[wire::UNI_STREAM_FWD]).await?;
                        s.write_all(&sharer.0).await?;
                    } else {
                        s.write_all(&[wire::UNI_STREAM]).await?;
                    }
                    if let Some(c) = &config {
                        put(&mut s, c).await?;
                    }
                    put(&mut s, &pkt).await
                }
                .await;
                if ok.is_ok() {
                    cur = Some(s);
                }
            }
            _ => {
                // stale delta: this watcher is behind; abandon the GOP and wait for a key frame
                let cutoff = if path_info(&conn).0 == ConnKind::Relay {
                    Duration::from_millis(180)
                } else {
                    Duration::from_millis(350)
                };
                if at.elapsed() > cutoff {
                    if let Some(mut s) = cur.take() {
                        let _ = s.reset(0u32.into());
                    }
                    if forward_sharer.is_none() {
                        i.emit(Event::StreamCongested);
                        i.emit(Event::StreamKeyframe);
                    } else if let Some(sharer) = forward_sharer {
                        let st = i.st.lock();
                        send_to(&st, sharer, Frame::Keyframe);
                    }
                    continue;
                }
                if let Some(s) = cur.as_mut()
                    && put(s, &pkt).await.is_err()
                {
                    cur = None;
                }
            }
        }
    }
    if let Some(mut s) = cur {
        let _ = s.finish();
    }
}

#[cfg(test)]
mod held_delete_tests {
    use super::*;
    use crate::msg::Msg;
    use crate::node::Node;

    fn sign(key: &iroh::SecretKey, space: Id, channel: Id, ts: u64, body: MsgBody) -> SignedMsg {
        let m = Msg { space, channel, author: key.public().into(), ts, body };
        SignedMsg::sign(key, &m).unwrap()
    }

    /// A delete that arrives before its target is kept and synced, but applied only if its
    /// author was allowed to delete: an early delete can't censor someone else's message.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn early_delete_cannot_censor() {
        let dir = tempfile::tempdir().unwrap();
        let (a, _ea) = Node::start(&dir.path().join("a")).await.unwrap();
        let (b, _eb) = Node::start(&dir.path().join("b")).await.unwrap();
        let space = a.create_space("Sansür", false).unwrap();
        b.join_space(&a.create_invite(space, None, None).unwrap()).await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while !a.0.st.lock().spaces[&space].state.is_member(&b.id()) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let ch = a.snapshot().spaces[0]
            .channels
            .iter()
            .find(|c| c.kind == crate::op::ChannelKind::Text)
            .unwrap()
            .id;
        let now = id::now_ms();
        let ingest = |s: SignedMsg| ingest_msg(&a.0, &mut a.0.st.lock(), Some(b.id()), s, false).unwrap();
        let items = || -> Vec<Id> {
            a.0.store.sync_items(&space, &ch, 0, u64::MAX).unwrap().into_iter().map(|(_, i)| i).collect()
        };

        // b (no moderation rights) deletes a's message before a's node has seen it
        let t = sign(&a.0.key, space, ch, now, MsgBody::Text { text: "kalmalı".into(), reply_to: None });
        let bad = sign(&b.0.key, space, ch, now + 1, MsgBody::Delete { target: t.id() });
        ingest(bad.clone());
        assert!(items().contains(&bad.id()), "held delete is stored so it converges");
        ingest(t.clone());
        assert!(a.0.store.msg_view(&t.id()).unwrap().is_some(), "message was censored");
        assert!(!items().contains(&bad.id()) && a.0.store.held_for(&t.id()).unwrap().is_empty());

        // the author's own early delete does apply once the target shows up
        let t2 = sign(&b.0.key, space, ch, now + 2, MsgBody::Text { text: "gidecek".into(), reply_to: None });
        let ok = sign(&b.0.key, space, ch, now + 3, MsgBody::Delete { target: t2.id() });
        ingest(ok.clone());
        ingest(t2.clone());
        assert!(a.0.store.msg_view(&t2.id()).unwrap().is_none());
        assert!(items().contains(&ok.id()) && !items().contains(&t2.id()));
        // and the content is refused if offered again
        ingest(t2);
        assert!(!items().contains(&t2_id(&ok)));
        a.shutdown().await;
        b.shutdown().await;
    }

    fn t2_id(d: &SignedMsg) -> Id {
        match postcard::from_bytes::<Msg>(&d.bytes).unwrap().body {
            MsgBody::Delete { target } => target,
            _ => unreachable!(),
        }
    }
}
