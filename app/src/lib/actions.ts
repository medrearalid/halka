// User-level actions shared by buttons, shortcuts and the command palette.
import { call, errText, type Id } from "@/ipc";
import { useApp } from "@/state/store";
import { isSharing, stopShare } from "@/media/share";

const fail = (e: unknown) => useApp.getState().toast("error", errText(e));

export function toggleMute() {
  const v = useApp.getState().snap?.voice;
  if (!v) return;
  void call("set_muted", { muted: !v.muted }).catch(fail);
}

export function toggleDeafen() {
  const v = useApp.getState().snap?.voice;
  if (!v) return;
  void call("set_deafened", { deafened: !v.deafened }).catch(fail);
}

export async function joinVoice(space: Id, channel: Id) {
  const s = useApp.getState();
  s.select(space, channel);
  if (s.snap?.voice?.channel === channel) return;
  stopShare();
  try {
    await call("voice_join", { space, channel });
  } catch (e) {
    fail(e);
  }
}

export function leaveVoice() {
  stopShare();
  void call("voice_leave").catch(fail);
}

export function shareScreen() {
  if (!useApp.getState().snap?.voice) {
    useApp.getState().toast("info", "Ekran paylaşmak için önce bir ses odasına katıl");
    return;
  }
  if (isSharing()) stopShare();
  else useApp.getState().openDialog("share");
}

export async function copy(text: string, what = "Kopyalandı") {
  try {
    await navigator.clipboard.writeText(text);
    useApp.getState().toast("info", what);
  } catch {
    useApp.getState().toast("error", "Panoya kopyalanamadı");
  }
}

export async function openDmWith(peer: Id) {
  try {
    const id = await call("open_dm_with", { peer });
    useApp.getState().closeDialog();
    useApp.getState().select(id);
    return id;
  } catch (e) {
    fail(e);
    return null;
  }
}

export async function invitePeerToSpace(space: Id, peer: Id, label?: string) {
  try {
    await call("invite_peer_to_space", { space, peer });
    useApp.getState().toast("info", label ? `${label} sohbete eklendi` : "Davet gönderildi");
    return true;
  } catch (e) {
    fail(e);
    return false;
  }
}

export async function sendFriendRequest(target: string) {
  const clean = target.trim();
  if (!clean) return null;
  try {
    const id = await call("send_friend_request", { target: clean });
    useApp.getState().toast("info", "Arkadaşlık isteği gönderildi");
    return id;
  } catch (e) {
    fail(e);
    return null;
  }
}

export async function acceptFriend(member: Id) {
  try {
    await call("accept_friend", { member });
    useApp.getState().toast("info", "Arkadaş eklendi");
  } catch (e) {
    fail(e);
  }
}

export async function removeFriend(member: Id, label = "Arkadaşlıktan çıkarıldı") {
  try {
    await call("remove_friend", { member });
    useApp.getState().toast("info", label);
  } catch (e) {
    fail(e);
  }
}

export async function blockUser(member: Id, nameHint?: string) {
  try {
    await call("block_user", { member, nameHint });
    useApp.getState().toast("info", `${nameHint ?? "Kullanıcı"} engellendi`);
  } catch (e) {
    fail(e);
  }
}

export async function unblockUser(member: Id) {
  try {
    await call("unblock_user", { member });
    useApp.getState().toast("info", "Engel kaldırıldı");
  } catch (e) {
    fail(e);
  }
}

export async function clearChannelClean(space: Id, channel: Id) {
  try {
    await call("clear_channel_history", { space, channel });
    useApp.setState((s) => {
      const msgs = { ...s.msgs };
      if (msgs[channel]) msgs[channel] = { ...msgs[channel], items: [], hasMore: false, loaded: true };
      return { msgs };
    });
    useApp.getState().toast("info", "Kanal geçmişi cihazından temizlendi");
  } catch (e) {
    fail(e);
  }
}

export async function leaveChannelClean(space: Id, channel: Id) {
  try {
    const s = useApp.getState();
    if (s.snap?.voice?.channel === channel) stopShare();
    await call("leave_channel", { space, channel });
    useApp.getState().purgeLocalChannel(space, channel);
    useApp.getState().toast("info", "Kanaldan ayrılındı ve veriler temizlendi");
  } catch (e) {
    fail(e);
  }
}

export async function rejoinChannelClean(space: Id, channel: Id) {
  try {
    await call("rejoin_channel", { space, channel });
    useApp.getState().select(space, channel);
  } catch (e) {
    fail(e);
  }
}

export async function leaveSpaceClean(spaceId: Id) {
  const s = useApp.getState();
  const sp = s.snap?.spaces.find((x) => x.id === spaceId);
  if (s.snap?.voice?.space === spaceId) stopShare();
  try {
    await call("leave_space", { space: spaceId });
    useApp.setState((cur) => {
      const msgs = { ...cur.msgs };
      const lastChannel = { ...cur.lastChannel };
      delete lastChannel[spaceId];
      for (const c of sp?.channels ?? []) delete msgs[c.id];
      return { msgs, lastChannel };
    });
    s.toast("info", sp?.is_dm ? "Özel sohbetten ayrılındı ve veriler silindi" : "Halkadan ayrılındı");
  } catch (e) {
    fail(e);
  }
}

export { fail };
