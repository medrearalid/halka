//! Friend system, blocking, friend codes and peer-to-peer social handshake (`halka/social/1`).
//!
//! Friends reuse Halka's serverless iroh identities:
//! - Any shared-space member can be added directly by `Id` over the existing `halka/1` link.
//! - Strangers outside shared spaces connect via shareable `halka-kisi:...` codes over `SOCIAL_ALPN`.
//! - Accepted friends keep a persistent `halka/1` link (for presence, profiles, photos and 1-click DMs)
//!   even before they share any space.
//! - Blocked peers are persisted in redb: incoming social handshakes, DM auto-invites, friend requests,
//!   outgoing/incoming voice audio and screen-share watches from them are refused/muted.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use iroh::endpoint::{Connection, RecvStream, SendStream};

use crate::api::{BlockedView, ConnKind, Event, FriendStatusView, FriendView};
use crate::id::{self, Id};
use crate::invite::InviteCode;
use crate::node::{Inner, Node, St};
use crate::op;
use crate::store::{FriendStatus, StoredBlocked, StoredFriend};
use crate::wire::{self, Frame, SocialPacket, SocialReply};

const FRIEND_CODE_PREFIX: &str = "halka-kisi:";
const MAX_SOCIAL_PACKET: usize = 16 * 1024;
const SOCIAL_TIMEOUT: Duration = Duration::from_secs(6);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FriendCode {
    pub peer: Id,
    pub relay: bool,
}

impl FriendCode {
    pub fn encode(&self) -> String {
        let flag: &[u8] = if self.relay { &[1] } else { &[] };
        let b = [&self.peer.0[..], flag].concat();
        format!(
            "{FRIEND_CODE_PREFIX}{}",
            data_encoding::BASE64URL_NOPAD.encode(&b)
        )
    }

    pub fn decode(s: &str) -> Result<FriendCode> {
        let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        if let Some(body) = clean
            .strip_prefix(FRIEND_CODE_PREFIX)
            .or_else(|| clean.strip_prefix("halka-u:"))
        {
            let b = data_encoding::BASE64URL_NOPAD
                .decode(body.as_bytes())
                .context("arkadaş kodu bozuk")?;
            ensure!(
                b.len() == 32 || b.get(32..) == Some(&[1][..]),
                "arkadaş kodu eksik ya da geçersiz"
            );
            return Ok(FriendCode {
                peer: Id(b[..32].try_into()?),
                relay: b.len() > 32,
            });
        }
        if let Ok(peer) = Id::parse(&clean) {
            return Ok(FriendCode { peer, relay: false });
        }
        bail!("geçersiz arkadaş kodu veya kullanıcı kimliği")
    }
}

pub fn friend_code(peer: Id, relay: bool) -> String {
    FriendCode { peer, relay }.encode()
}

pub(crate) fn is_accepted_friend(st: &St, id: &Id) -> bool {
    !st.blocked.contains_key(id)
        && st
            .friends
            .get(id)
            .is_some_and(|f| f.status == FriendStatus::Accepted)
}

pub(crate) fn is_blocked(st: &St, id: &Id) -> bool {
    st.blocked.contains_key(id)
}

pub(crate) fn shares_any_space(st: &St, me: &Id, remote: &Id) -> bool {
    st.spaces
        .values()
        .any(|l| l.state.is_member(me) && l.state.is_member(remote))
}

fn my_profile_triple(i: &Inner, st: &St) -> (String, u32, String) {
    let name = if st.name.trim().is_empty() {
        "Halka Kullanıcısı".to_string()
    } else {
        st.name.clone()
    };
    let p = st.profiles.get(&i.me);
    let view = p.map(|x| x.view());
    let color = view.as_ref().map_or(0x9f76fa, |v| v.orb_color);
    let bio = view.map_or_else(String::new, |v| v.bio);
    (name, color, bio)
}

fn sanitize_name(name: &str, id: &Id) -> String {
    let clean: String = name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(op::MAX_NAME)
        .collect();
    if clean.is_empty() {
        crate::api::safety_code(id)
    } else {
        clean
    }
}

fn sanitize_bio(bio: &str) -> String {
    bio.trim()
        .chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .take(160)
        .collect()
}

fn store_friend_locked(i: &Inner, st: &mut St, id: Id, rec: StoredFriend) {
    let _ = i.store.put_friend(id, &rec);
    st.friends.insert(id, rec);
}

fn known_name_for(st: &St, id: &Id) -> Option<String> {
    if let Some(f) = st.friends.get(id)
        && !f.name.trim().is_empty()
    {
        return Some(f.name.clone());
    }
    for log in st.spaces.values() {
        if let Some(m) = log.state.members.get(id) {
            return Some(m.name.clone());
        }
        if let Some(n) = log.state.former.get(id) {
            return Some(n.clone());
        }
    }
    None
}

async fn write_social<T: serde::Serialize>(s: &mut SendStream, v: &T) -> Result<()> {
    let b = postcard::to_stdvec(v)?;
    ensure!(b.len() <= MAX_SOCIAL_PACKET, "social packet too large");
    s.write_all(&(b.len() as u32).to_le_bytes()).await?;
    s.write_all(&b).await?;
    Ok(())
}

async fn read_social<T: serde::de::DeserializeOwned>(r: &mut RecvStream) -> Result<T> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len).await?;
    let len = u32::from_le_bytes(len) as usize;
    ensure!(len <= MAX_SOCIAL_PACKET, "social packet exceeds limit");
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf).await?;
    Ok(postcard::from_bytes(&buf)?)
}

pub(crate) async fn accept_social(i: Arc<Inner>, conn: Connection) -> Result<()> {
    let remote = Id::from(conn.remote_id());
    ensure!(remote != i.me, "self");
    if is_blocked(&i.st.lock(), &remote) {
        conn.close(1u32.into(), b"blocked");
        return Ok(());
    }
    let (mut send, mut recv) =
        tokio::time::timeout(SOCIAL_TIMEOUT, conn.accept_bi()).await??;
    let pkt: SocialPacket =
        tokio::time::timeout(SOCIAL_TIMEOUT, read_social(&mut recv)).await??;
    let reply = handle_incoming_social(&i, &conn, remote, pkt);
    let _ = tokio::time::timeout(SOCIAL_TIMEOUT, write_social(&mut send, &reply)).await;
    let _ = send.finish();
    tokio::time::sleep(Duration::from_millis(200)).await;
    conn.close(0u32.into(), b"done");
    Ok(())
}

fn handle_incoming_social(
    i: &Arc<Inner>,
    conn: &Connection,
    remote: Id,
    pkt: SocialPacket,
) -> SocialReply {
    let mut st = i.st.lock();
    if is_blocked(&st, &remote) {
        return SocialReply::Rejected;
    }
    let _ = i.store.put_peer_addr(
        &remote,
        &postcard::to_stdvec(&crate::net::remote_addr(conn)).unwrap_or_default(),
    );
    let (my_name, my_color, my_bio) = my_profile_triple(i, &st);
    match pkt {
        SocialPacket::FriendReq {
            name,
            orb_color,
            bio,
            relay,
        } => {
            let reply = apply_incoming_friend_req(i, &mut st, remote, &name, orb_color, &bio, relay);
            match reply {
                IncomingReqOutcome::Accepted => SocialReply::Accepted {
                    name: my_name,
                    orb_color: my_color,
                    bio: my_bio,
                },
                IncomingReqOutcome::Pending => SocialReply::Pending,
            }
        }
        SocialPacket::FriendAccept {
            name,
            orb_color,
            bio,
        } => {
            apply_incoming_friend_accept(i, &mut st, remote, &name, orb_color, &bio);
            SocialReply::Ok
        }
        SocialPacket::FriendRemove => {
            apply_incoming_friend_remove(i, &mut st, remote);
            SocialReply::Ok
        }
        SocialPacket::DmInvite { space_name: _, code } => {
            if !is_accepted_friend(&st, &remote) && !shares_any_space(&st, &i.me, &remote) {
                return SocialReply::Rejected;
            }
            drop(st);
            let i2 = i.clone();
            i.rt.spawn(async move {
                let _ = accept_dm_invite(i2, remote, code).await;
            });
            SocialReply::Ok
        }
    }
}

pub(crate) enum IncomingReqOutcome {
    Pending,
    Accepted,
}

pub(crate) fn apply_incoming_friend_req(
    i: &Arc<Inner>,
    st: &mut St,
    remote: Id,
    raw_name: &str,
    orb_color: u32,
    raw_bio: &str,
    relay: bool,
) -> IncomingReqOutcome {
    let name = sanitize_name(raw_name, &remote);
    let bio = sanitize_bio(raw_bio);
    let color = orb_color & 0xff_ff_ff;
    let now = id::now_ms();
    match st.friends.get(&remote).map(|f| f.status) {
        Some(FriendStatus::Accepted) => {
            let rec = StoredFriend {
                status: FriendStatus::Accepted,
                name,
                orb_color: color,
                bio,
                relay,
                updated_at: now,
            };
            store_friend_locked(i, st, remote, rec);
            i.emit(Event::Changed);
            IncomingReqOutcome::Accepted
        }
        Some(FriendStatus::PendingOut) => {
            let rec = StoredFriend {
                status: FriendStatus::Accepted,
                name: name.clone(),
                orb_color: color,
                bio,
                relay,
                updated_at: now,
            };
            store_friend_locked(i, st, remote, rec);
            i.emit(Event::Changed);
            i.notice(false, format!("{name} ile artık arkadaşsınız"));
            let i2 = i.clone();
            i.rt.spawn(async move {
                let _ = crate::net::dial(&i2, remote, None).await;
            });
            IncomingReqOutcome::Accepted
        }
        Some(FriendStatus::PendingIn) => {
            let rec = StoredFriend {
                status: FriendStatus::PendingIn,
                name,
                orb_color: color,
                bio,
                relay,
                updated_at: now,
            };
            store_friend_locked(i, st, remote, rec);
            i.emit(Event::Changed);
            IncomingReqOutcome::Pending
        }
        None => {
            let rec = StoredFriend {
                status: FriendStatus::PendingIn,
                name: name.clone(),
                orb_color: color,
                bio,
                relay,
                updated_at: now,
            };
            store_friend_locked(i, st, remote, rec);
            i.emit(Event::Changed);
            i.notice(false, format!("{name} arkadaşlık isteği gönderdi"));
            IncomingReqOutcome::Pending
        }
    }
}

pub(crate) fn apply_incoming_friend_accept(
    i: &Arc<Inner>,
    st: &mut St,
    remote: Id,
    raw_name: &str,
    orb_color: u32,
    raw_bio: &str,
) {
    let Some(cur) = st.friends.get(&remote).cloned() else {
        return;
    };
    if !matches!(
        cur.status,
        FriendStatus::PendingOut | FriendStatus::Accepted
    ) {
        return;
    }
    let name = sanitize_name(raw_name, &remote);
    let was_pending = cur.status == FriendStatus::PendingOut;
    let rec = StoredFriend {
        status: FriendStatus::Accepted,
        name: name.clone(),
        orb_color: orb_color & 0xff_ff_ff,
        bio: sanitize_bio(raw_bio),
        relay: cur.relay,
        updated_at: id::now_ms(),
    };
    store_friend_locked(i, st, remote, rec);
    i.emit(Event::Changed);
    if was_pending {
        i.notice(false, format!("{name} arkadaşlık isteğini kabul etti"));
    }
    let i2 = i.clone();
    i.rt.spawn(async move {
        let _ = crate::net::dial(&i2, remote, None).await;
    });
}

pub(crate) fn apply_incoming_friend_remove(i: &Inner, st: &mut St, remote: Id) {
    if st.friends.remove(&remote).is_some() {
        let _ = i.store.remove_friend(&remote);
        crate::net::enforce_access(i, st);
        i.emit(Event::Changed);
    }
}

pub(crate) async fn send_social_packet(
    i: &Arc<Inner>,
    remote: Id,
    pkt: SocialPacket,
) -> Result<SocialReply> {
    let conn = tokio::time::timeout(
        Duration::from_secs(10),
        i.ep.connect(remote.key()?, wire::SOCIAL_ALPN),
    )
    .await
    .context("arkadaşlık bağlantısı zaman aşımına uğradı")??;
    let (mut send, mut recv) =
        tokio::time::timeout(SOCIAL_TIMEOUT, conn.open_bi()).await??;
    tokio::time::timeout(SOCIAL_TIMEOUT, write_social(&mut send, &pkt)).await??;
    let _ = send.finish();
    let reply: SocialReply =
        tokio::time::timeout(SOCIAL_TIMEOUT, read_social(&mut recv)).await??;
    conn.close(0u32.into(), b"done");
    Ok(reply)
}

pub(crate) async fn dispatch_friend_request(i: Arc<Inner>, target: Id) {
    let (pkt, cur_status) = {
        let st = i.st.lock();
        let Some(f) = st.friends.get(&target) else {
            return;
        };
        if f.status != FriendStatus::PendingOut || is_blocked(&st, &target) {
            return;
        }
        let (name, orb_color, bio) = my_profile_triple(&i, &st);
        if let Some(peer) = st.peers.get(&target)
            && peer.joining.is_none()
        {
            let _ = peer.tx.try_send(Frame::FriendReq {
                name,
                orb_color,
                bio,
            });
            return;
        }
        (
            SocialPacket::FriendReq {
                name,
                orb_color,
                bio,
                relay: i.active_relay_only,
            },
            f.status,
        )
    };
    if cur_status != FriendStatus::PendingOut {
        return;
    }
    if let Ok(reply) = send_social_packet(&i, target, pkt).await {
        match reply {
            SocialReply::Accepted {
                name,
                orb_color,
                bio,
            } => {
                let mut st = i.st.lock();
                if !is_blocked(&st, &target) {
                    apply_incoming_friend_accept(&i, &mut st, target, &name, orb_color, &bio);
                }
            }
            SocialReply::Rejected => {
                let mut st = i.st.lock();
                apply_incoming_friend_remove(&i, &mut st, target);
                i.notice(true, "Arkadaşlık isteği karşı tarafça kabul edilmedi");
            }
            SocialReply::Pending | SocialReply::Ok => {}
        }
    }
}

pub(crate) async fn accept_dm_invite(i: Arc<Inner>, from: Id, code: String) -> Result<Id> {
    let c = InviteCode::decode(&code)?;
    ensure!(c.peer == from, "davet gönderenle eşleşmiyor");
    ensure!(
        !c.relay || i.active_relay_only,
        "Bu özel sohbet için relay modu gerekli"
    );
    let invite_key = c.key();
    let invite_id: Id = invite_key.public().into();
    {
        let st = i.st.lock();
        ensure!(!is_blocked(&st, &from), "engellenen kullanıcı");
        ensure!(
            is_accepted_friend(&st, &from) || shares_any_space(&st, &i.me, &from),
            "tanınmayan kullanıcıdan otomatik sohbet daveti reddedildi"
        );
        if let Some((sid, _)) = st
            .spaces
            .iter()
            .find(|(_, l)| l.state.invites.contains_key(&invite_id) && l.state.is_member(&i.me))
        {
            return Ok(*sid);
        }
        if st.joins.contains_key(&invite_id) {
            bail!("zaten katılınıyor");
        }
    }
    let sid = Node(i.clone()).join_space(&code).await?;
    let name = known_name_for(&i.st.lock(), &from).unwrap_or_else(|| crate::api::safety_code(&from));
    i.notice(false, format!("{name} seninle özel sohbet başlattı"));
    Ok(sid)
}

pub(crate) fn deliver_pending_dm_invites_locked(i: &Arc<Inner>, st: &St, remote: Id) {
    let matches: Vec<(Id, String, String)> = st
        .pending_dm_invites
        .iter()
        .filter(|((peer, space), _)| *peer == remote && st.spaces.contains_key(space))
        .map(|((_, space), (space_name, code))| (*space, space_name.clone(), code.clone()))
        .collect();
    if matches.is_empty() {
        return;
    }
    if let Some(p) = st.peers.get(&remote)
        && p.joining.is_none()
    {
        for (_, space_name, code) in matches {
            let _ = p.tx.try_send(Frame::DmInvite { space_name, code });
        }
    } else {
        let i2 = i.clone();
        i.rt.spawn(async move {
            for (space, space_name, code) in matches {
                if let Ok(SocialReply::Ok) = send_social_packet(
                    &i2,
                    remote,
                    SocialPacket::DmInvite { space_name, code },
                )
                .await
                {
                    let mut st = i2.st.lock();
                    st.pending_dm_invites.remove(&(remote, space));
                    let _ = i2.store.remove_pending_dm_invite(&remote, &space);
                }
            }
        });
    }
}

pub(crate) fn clear_delivered_dm_invite(i: &Inner, st: &mut St, peer: &Id, space: &Id) {
    if st.pending_dm_invites.remove(&(*peer, *space)).is_some() {
        let _ = i.store.remove_pending_dm_invite(peer, space);
    }
}

impl Node {
    pub fn send_friend_request(&self, target: &str) -> Result<Id> {
        let i = &self.0;
        let code = FriendCode::decode(target)?;
        ensure!(code.peer != i.me, "kendini arkadaş olarak ekleyemezsin");
        ensure!(
            !code.relay || i.active_relay_only,
            "Bu kullanıcı yalnızca relay ile bağlantı kabul ediyor"
        );
        let mut st = i.st.lock();
        if st.blocked.contains_key(&code.peer) {
            bail!("Engellediğin bir kullanıcıya istek gönderemezsin; önce engelini kaldır");
        }
        if let Some(cur) = st.friends.get(&code.peer) {
            match cur.status {
                FriendStatus::Accepted => bail!("Bu kullanıcı zaten arkadaşın"),
                FriendStatus::PendingOut => return Ok(code.peer),
                FriendStatus::PendingIn => {
                    drop(st);
                    self.accept_friend(code.peer)?;
                    return Ok(code.peer);
                }
            }
        }
        let cached_name = known_name_for(&st, &code.peer)
            .unwrap_or_else(|| crate::api::safety_code(&code.peer));
        let rec = StoredFriend {
            status: FriendStatus::PendingOut,
            name: cached_name,
            orb_color: 0x9f76fa,
            bio: String::new(),
            relay: code.relay,
            updated_at: id::now_ms(),
        };
        store_friend_locked(i, &mut st, code.peer, rec);
        drop(st);
        i.emit(Event::Changed);
        let i2 = i.clone();
        let peer = code.peer;
        i.rt.spawn(async move {
            dispatch_friend_request(i2, peer).await;
        });
        Ok(code.peer)
    }

    pub fn accept_friend(&self, member: Id) -> Result<()> {
        let i = &self.0;
        let mut st = i.st.lock();
        ensure!(!st.blocked.contains_key(&member), "engellenen kullanıcı");
        let cur = st
            .friends
            .get(&member)
            .cloned()
            .context("bekleyen arkadaşlık isteği bulunamadı")?;
        let now = id::now_ms();
        let name = if cur.name.trim().is_empty() {
            known_name_for(&st, &member).unwrap_or_else(|| crate::api::safety_code(&member))
        } else {
            cur.name
        };
        let rec = StoredFriend {
            status: FriendStatus::Accepted,
            name,
            orb_color: cur.orb_color,
            bio: cur.bio,
            relay: cur.relay,
            updated_at: now,
        };
        store_friend_locked(i, &mut st, member, rec);
        let (my_name, my_color, my_bio) = my_profile_triple(i, &st);
        if let Some(peer) = st.peers.get(&member)
            && peer.joining.is_none()
        {
            let _ = peer.tx.try_send(Frame::FriendAccept {
                name: my_name.clone(),
                orb_color: my_color,
                bio: my_bio.clone(),
            });
        }
        drop(st);
        i.emit(Event::Changed);
        let i2 = i.clone();
        i.rt.spawn(async move {
            let _ = send_social_packet(
                &i2,
                member,
                SocialPacket::FriendAccept {
                    name: my_name,
                    orb_color: my_color,
                    bio: my_bio,
                },
            )
            .await;
            let _ = crate::net::dial(&i2, member, None).await;
        });
        Ok(())
    }

    pub fn remove_friend(&self, member: Id) -> Result<()> {
        let i = &self.0;
        let mut st = i.st.lock();
        let removed = st.friends.remove(&member).is_some();
        let _ = i.store.remove_friend(&member);
        if let Some(peer) = st.peers.get(&member)
            && peer.joining.is_none()
        {
            let _ = peer.tx.try_send(Frame::FriendRemove);
        }
        crate::net::enforce_access(i, &mut st);
        drop(st);
        if removed {
            i.emit(Event::Changed);
            let i2 = i.clone();
            i.rt.spawn(async move {
                let _ = send_social_packet(&i2, member, SocialPacket::FriendRemove).await;
            });
        }
        Ok(())
    }

    pub fn block_user(&self, member: Id, name_hint: Option<String>) -> Result<()> {
        let i = &self.0;
        ensure!(member != i.me, "kendini engelleyemezsin");
        self.unwatch(member);
        let mut st = i.st.lock();
        let resolved_name = name_hint
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| known_name_for(&st, &member))
            .unwrap_or_else(|| crate::api::safety_code(&member));
        let had_friend = st.friends.remove(&member).is_some();
        if had_friend {
            let _ = i.store.remove_friend(&member);
            if let Some(peer) = st.peers.get(&member)
                && peer.joining.is_none()
            {
                let _ = peer.tx.try_send(Frame::FriendRemove);
            }
        }
        let rec = StoredBlocked {
            name: resolved_name,
            blocked_at: id::now_ms(),
        };
        i.store.put_blocked(member, &rec)?;
        st.blocked.insert(member, rec);
        st.pending_dm_invites.retain(|(p, _), _| *p != member);
        crate::net::enforce_access(i, &mut st);
        if st.voice.is_some() {
            crate::net::voice_changed_quiet_pub(i, &mut st);
        }
        drop(st);
        i.emit(Event::Changed);
        Ok(())
    }

    pub fn unblock_user(&self, member: Id) -> Result<()> {
        let i = &self.0;
        let mut st = i.st.lock();
        if st.blocked.remove(&member).is_some() {
            i.store.remove_blocked(&member)?;
            if st.voice.is_some() {
                crate::net::voice_changed_quiet_pub(i, &mut st);
            }
            drop(st);
            i.emit(Event::Changed);
        }
        Ok(())
    }

    pub fn invite_peer_to_space(&self, space: Id, peer: Id) -> Result<()> {
        let i = &self.0;
        ensure!(peer != i.me, "kendini davet edemezsin");
        {
            let st = i.st.lock();
            ensure!(!is_blocked(&st, &peer), "engellenen kullanıcı davet edilemez");
            let log = st.spaces.get(&space).context("halka yok")?;
            ensure!(!log.state.is_member(&peer), "bu kişi zaten burada");
            ensure!(
                !log.state.relay_required || i.active_relay_only,
                "bu halka için relay gerekli"
            );
        }
        let code = self.create_invite(space, Some(7 * 86_400_000), Some(1))?;
        let mut st = i.st.lock();
        let space_name = st
            .spaces
            .get(&space)
            .map(|l| l.state.name.clone())
            .unwrap_or_else(|| "Özel Sohbet".to_string());
        st.pending_dm_invites
            .insert((peer, space), (space_name.clone(), code.clone()));
        let _ = i
            .store
            .put_pending_dm_invite(&peer, &space, &space_name, &code);
        deliver_pending_dm_invites_locked(i, &st, peer);
        drop(st);
        i.emit(Event::Changed);
        Ok(())
    }

    pub fn open_dm_with(&self, peer: Id) -> Result<Id> {
        let i = &self.0;
        ensure!(peer != i.me, "kendinle özel sohbet açamazsın");
        {
            let st = i.st.lock();
            ensure!(!is_blocked(&st, &peer), "engellenen kullanıcıya mesaj atılamaz");
            if let Some((sid, _)) = st.spaces.iter().find(|(_, l)| {
                l.state.is_dm
                    && l.state.is_member(&i.me)
                    && l.state.is_member(&peer)
                    && l.state.members.len() <= 2
            }) {
                return Ok(*sid);
            }
        }
        let title = {
            let st = i.st.lock();
            known_name_for(&st, &peer).unwrap_or_else(|| "Özel Sohbet".to_string())
        };
        let space = self.create_dm(&title, i.active_relay_only)?;
        self.invite_peer_to_space(space, peer)?;
        Ok(space)
    }

    pub fn clear_channel_history(&self, space: Id, channel: Id) -> Result<()> {
        let i = &self.0;
        {
            let mut st = i.st.lock();
            let log = st.spaces.get(&space).context("halka yok")?;
            ensure!(log.state.channels.contains_key(&channel), "kanal yok");
            let now = id::now_ms();
            i.store.set_cutoff(&space, &channel, now)?;
            st.cutoffs.insert((space, channel), now);
        }
        let removed = i.store.clear_channel(&space, &channel)?;
        if !removed.is_empty() {
            i.emit(Event::Removed(removed));
        }
        i.emit(Event::Changed);
        Ok(())
    }

    pub fn leave_channel(&self, space: Id, channel: Id) -> Result<()> {
        let i = &self.0;
        {
            let mut st = i.st.lock();
            let log = st.spaces.get(&space).context("halka yok")?;
            ensure!(log.state.channels.contains_key(&channel), "kanal yok");
            if st
                .voice
                .as_ref()
                .is_some_and(|v| v.space == space && v.channel == channel)
            {
                crate::node::leave_voice_locked(i, &mut st);
            }
            i.store.set_channel_left(&space, &channel, true)?;
            st.left_channels.insert((space, channel));
            let now = id::now_ms();
            i.store.set_cutoff(&space, &channel, now)?;
            st.cutoffs.insert((space, channel), now);
        }
        let removed = i.store.clear_channel(&space, &channel)?;
        if !removed.is_empty() {
            i.emit(Event::Removed(removed));
        }
        i.emit(Event::Changed);
        Ok(())
    }

    pub fn rejoin_channel(&self, space: Id, channel: Id) -> Result<()> {
        let i = &self.0;
        {
            let mut st = i.st.lock();
            let log = st.spaces.get(&space).context("halka yok")?;
            ensure!(log.state.channels.contains_key(&channel), "kanal yok");
            i.store.set_channel_left(&space, &channel, false)?;
            st.left_channels.remove(&(space, channel));
            let ids: Vec<Id> = st
                .peers
                .iter()
                .filter(|(_, p)| p.spaces.contains(&space) && p.joining.is_none())
                .map(|(m, _)| *m)
                .collect();
            for m in ids {
                crate::net::send_summaries_pub(i, &mut st, m);
            }
        }
        i.emit(Event::Changed);
        Ok(())
    }

    pub fn mark_channel_read(&self, space: Id, channel: Id) -> Result<()> {
        let i = &self.0;
        i.store.mark_read(&space, &channel, id::now_ms())?;
        i.emit(Event::Changed);
        Ok(())
    }

    pub fn mark_space_read(&self, space: Id) -> Result<()> {
        let i = &self.0;
        let channels: Vec<Id> = {
            let st = i.st.lock();
            let log = st.spaces.get(&space).context("halka yok")?;
            log.state.channels.keys().copied().collect()
        };
        let now = id::now_ms();
        for ch in channels {
            let _ = i.store.mark_read(&space, &ch, now);
        }
        i.emit(Event::Changed);
        Ok(())
    }
}

pub(crate) fn friend_views(i: &Inner, st: &St) -> (Vec<FriendView>, Vec<BlockedView>) {
    let mut friends = Vec::with_capacity(st.friends.len());
    for (&id, rec) in &st.friends {
        let mut mutual_spaces = Vec::new();
        for (sid, log) in &st.spaces {
            if log.state.is_member(&i.me) && log.state.is_member(&id) {
                mutual_spaces.push(*sid);
            }
        }
        let name = known_name_for(st, &id).unwrap_or_else(|| rec.name.clone());
        let (online, conn, rtt_ms, relay_reason, link) = match st.peers.get(&id) {
            Some(p) if p.joining.is_none() => {
                let (kind, rtt) = crate::net::path_info(&p.conn);
                let link_view = p
                    .link
                    .filter(|(_, at)| at.elapsed() < Duration::from_secs(6))
                    .map(|(l, _)| l);
                let reason = if kind == ConnKind::Relay {
                    if i.active_relay_only {
                        Some(crate::api::RelayReason::LocalRelayMode)
                    } else if link_view.is_some_and(|l| l.hidden_ip) {
                        Some(crate::api::RelayReason::PeerRelayMode)
                    } else {
                        Some(crate::api::RelayReason::FirewallOrNat)
                    }
                } else {
                    None
                };
                (true, kind, rtt, reason, link_view)
            }
            _ => (false, ConnKind::None, None, None, None),
        };
        let prof = st.profiles.get(&id).map(|p| p.view());
        friends.push(FriendView {
            id,
            name,
            code: crate::api::safety_code(&id),
            status: match rec.status {
                FriendStatus::Accepted => FriendStatusView::Accepted,
                FriendStatus::PendingIn => FriendStatusView::PendingIn,
                FriendStatus::PendingOut => FriendStatusView::PendingOut,
            },
            online,
            conn,
            rtt_ms,
            relay_reason,
            link,
            bio: prof
                .as_ref()
                .map(|p| p.bio.clone())
                .filter(|b| !b.is_empty())
                .unwrap_or_else(|| rec.bio.clone()),
            orb_color: prof.as_ref().map_or(rec.orb_color, |p| p.orb_color),
            photo: prof.and_then(|p| p.photo),
            mutual_spaces,
        });
    }
    friends.sort_by(|a, b| a.name.cmp(&b.name));

    let mut blocked: Vec<BlockedView> = st
        .blocked
        .iter()
        .map(|(&id, b)| BlockedView {
            id,
            name: b.name.clone(),
            code: crate::api::safety_code(&id),
            blocked_at: b.blocked_at,
        })
        .collect();
    blocked.sort_by(|a, b| b.blocked_at.cmp(&a.blocked_at));
    (friends, blocked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn friend_code_roundtrip() {
        let id = Id([0x42; 32]);
        let direct = FriendCode {
            peer: id,
            relay: false,
        };
        let enc = direct.encode();
        assert!(enc.starts_with("halka-kisi:"));
        assert_eq!(FriendCode::decode(&format!(" {enc}\n")).unwrap(), direct);

        let relay = FriendCode {
            peer: id,
            relay: true,
        };
        let enc_r = relay.encode();
        assert_eq!(FriendCode::decode(&enc_r).unwrap(), relay);

        // Raw hex id also decodes
        assert_eq!(
            FriendCode::decode(&id.hex()).unwrap(),
            FriendCode {
                peer: id,
                relay: false
            }
        );
        assert!(FriendCode::decode("halka:abc").is_err());
        assert!(FriendCode::decode("invalid").is_err());
    }
}
