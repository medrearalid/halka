import { useEffect, useRef, useState, type ChangeEvent, type ReactNode } from "react";
import { Ban, Copy, MessageCircle, Pencil, Phone, ShieldCheck, UserCheck, UserMinus, UserPlus, UserX, Wifi } from "lucide-react";
import { call, type Id, type Me, type ProfileView } from "@/ipc";
import { acceptFriend, blockUser, copy, joinVoice, openDmWith, removeFriend, sendFriendRequest, unblockUser } from "@/lib/actions";
import { relayReasonText } from "@/lib/link";
import { DEFAULT_ORB, encodePhoto, MAX_BIO, preparePhoto, profileColor } from "@/lib/profile";
import { memberOf, shortId } from "@/lib/space";
import { cn } from "@/lib/utils";
import { useApp } from "@/state/store";
import { Button } from "@/components/ui/button";
import { DialogTitle } from "@/components/ui/dialog";
import { Field } from "./common";
import { useSubmit } from "./forms";
import { OrbAvatar } from "./OrbAvatar";

export function ProfilePanel({ member, space, compact = false, children }: {
  member: Id;
  space: Id | null;
  compact?: boolean;
  children?: ReactNode;
}) {
  const me = useApp((s) => s.snap!.me);
  const online = useApp((s) => s.snap!.online);
  const spaces = useApp((s) => s.snap!.spaces);
  const friend = useApp((s) => s.snap!.friends.find((f) => f.id === member));
  const blocked = useApp((s) => s.snap!.blocked.find((b) => b.id === member));
  const context = spaces.find((item) => item.id === space);
  const profile = useApp((s) => s.snap!.profiles[member]);
  const [editing, setEditing] = useState(false);
  const editButton = useRef<HTMLButtonElement>(null);
  const self = me.id === member;
  const peer = memberOf(context, member);
  const remote = peer ?? (friend
    ? { id: friend.id, name: friend.name, code: friend.code, online: friend.online, conn: friend.conn, rtt_ms: friend.rtt_ms, relay_reason: friend.relay_reason }
    : blocked
      ? { id: blocked.id, name: blocked.name, code: blocked.code, online: false, conn: "none" as const, rtt_ms: null, relay_reason: null }
      : undefined);
  const person = self ? me : remote;
  const Title = compact ? "h2" : DialogTitle;
  if (!person) return <Title className="p-6 text-sm">Profil artık görünmüyor</Title>;

  const mutualSpaces = !self ? spaces.filter((s) => !s.is_dm && s.members.some((m) => m.id === member)) : [];
  const roles = context?.roles.filter((role) => peer?.roles.includes(role.id)) ?? [];
  return (
    <div className={cn(
      "overflow-y-auto overscroll-contain",
      compact ? "max-h-[min(680px,var(--radix-popover-content-available-height))]" : "max-h-[min(680px,calc(100dvh-48px))]",
    )}>
      {self && editing ? (
        <ProfileEditor me={me} profile={profile} compact={compact} onDone={() => {
          setEditing(false);
          requestAnimationFrame(() => editButton.current?.focus());
        }} />
      ) : (
        <>
          <div className={cn("flex min-w-0 items-center border-b border-line bg-paper-2", compact ? "gap-3 px-4 py-3" : "gap-5 px-6 py-6")}>
            <OrbAvatar id={member} name={person.name} size={compact ? 40 : 54} />
            <div className="min-w-0 flex-1">
              {self && <p className="mb-1 text-xs text-ink-3">Profilim</p>}
              <Title className={cn("leading-tight font-semibold wrap-anywhere", compact ? "text-base" : "pr-4 text-[20px]")}>{person.name}</Title>
              <p className="mt-1 flex items-center gap-1.5 text-xs text-ink-2">
                <span aria-hidden className={`size-1.5 rounded-full ${(self ? online : remote?.online) ? "bg-live" : "bg-ink-3"}`} />
                {(self ? online : remote?.online) ? "Çevrimiçi" : "Çevrimdışı"}
                {friend?.status === "accepted" && <span className="rounded bg-live-soft px-1.5 py-px text-[10px] font-medium text-live">Arkadaş</span>}
                {blocked && <span className="rounded bg-danger-soft px-1.5 py-px text-[10px] font-medium text-danger">Engelli</span>}
              </p>
            </div>
            {self && (
              <Button ref={editButton} variant="secondary" size="sm" onClick={() => setEditing(true)} className="mt-5">
                <Pencil /> Düzenle
              </Button>
            )}
          </div>
          <div className={compact ? "space-y-3 px-4 py-3" : "space-y-4 px-6 py-4"}>
            {!self && (
              <div className="flex flex-wrap items-center gap-1.5">
                {!blocked && (
                  <>
                    <Button size="sm" variant="default" onClick={() => void openDmWith(member)}>
                      <MessageCircle className="size-3.5" /> Mesaj at
                    </Button>
                    <Button
                      size="sm"
                      variant="secondary"
                      onClick={() => {
                        void openDmWith(member).then((dmId) => {
                          if (!dmId) return;
                          const dm = useApp.getState().snap?.spaces.find((x) => x.id === dmId);
                          const voice = dm?.channels.find((c) => c.kind === "voice");
                          if (voice) void joinVoice(dmId, voice.id);
                        });
                      }}
                    >
                      <Phone className="size-3.5" /> Sesli ara
                    </Button>
                  </>
                )}
                {!blocked && !friend && (
                  <Button size="sm" variant="outline" onClick={() => void sendFriendRequest(member)}>
                    <UserPlus className="size-3.5" /> Arkadaş ekle
                  </Button>
                )}
                {!blocked && friend?.status === "pending_in" && (
                  <>
                    <Button size="sm" variant="secondary" onClick={() => void acceptFriend(member)}>
                      <UserCheck className="size-3.5 text-live" /> Kabul et
                    </Button>
                    <Button size="sm" variant="ghost" onClick={() => void removeFriend(member, "İstek reddedildi")}>
                      <UserX className="size-3.5" /> Reddet
                    </Button>
                  </>
                )}
                {!blocked && friend?.status === "pending_out" && (
                  <Button size="sm" variant="ghost" onClick={() => void removeFriend(member, "İstek iptal edildi")}>
                    <UserMinus className="size-3.5" /> İsteği iptal et
                  </Button>
                )}
                {!blocked && friend?.status === "accepted" && (
                  <Button size="sm" variant="ghost" onClick={() => void removeFriend(member)}>
                    <UserMinus className="size-3.5" /> Arkadaşlıktan çıkar
                  </Button>
                )}
                {blocked ? (
                  <Button size="sm" variant="secondary" onClick={() => void unblockUser(member)}>
                    <ShieldCheck className="size-3.5 text-live" /> Engeli kaldır
                  </Button>
                ) : (
                  <Button size="sm" variant="ghost" className="text-danger hover:bg-danger-soft hover:text-danger" onClick={() => void blockUser(member, person.name)}>
                    <Ban className="size-3.5" /> Engelle
                  </Button>
                )}
              </div>
            )}
            {(profile?.bio || friend?.bio) && (
              <section>
                <h2 className="mb-1 text-xs font-semibold">Hakkında</h2>
                <p data-selectable className="text-sm leading-relaxed wrap-anywhere whitespace-pre-wrap text-ink-2">{profile?.bio || friend?.bio}</p>
              </section>
            )}
            {(roles.length > 0 || peer?.is_owner) && (
              <section aria-label="Halka rolleri">
                <h2 className="mb-2 text-xs font-semibold">{context?.name} rolleri</h2>
                <ul className="flex flex-wrap gap-1.5">
                  {peer?.is_owner && <li className="rounded-md border px-2 py-0.5 text-xs text-copper">Kurucu</li>}
                  {roles.map((role) => (
                    <li key={role.id} className="flex max-w-full items-center gap-1.5 rounded-md border px-2 py-0.5 text-xs text-ink-2">
                      <span className="size-1.5 shrink-0 rounded-full" style={{ backgroundColor: profileColor(role.color) }} />
                      <span className="truncate">{role.name}</span>
                    </li>
                  ))}
                </ul>
              </section>
            )}
            {!self && mutualSpaces.length > 0 && (
              <section>
                <h2 className="mb-1.5 text-xs font-semibold">Ortak halkalar ({mutualSpaces.length})</h2>
                <div className="flex flex-wrap gap-1">
                  {mutualSpaces.map((sp) => (
                    <button
                      key={sp.id}
                      type="button"
                      onClick={() => {
                        useApp.getState().closeDialog();
                        useApp.getState().select(sp.id);
                      }}
                      className="rounded-md border border-line bg-paper-0 px-2 py-0.5 text-xs text-ink-2 hover:border-copper/60 hover:text-ink-1"
                    >
                      {sp.name}
                    </button>
                  ))}
                </div>
              </section>
            )}
            {!self && remote && remote.online && (
              <section className="rounded-md border border-line bg-paper-0/70 p-2.5 text-xs">
                <div className="flex items-center justify-between gap-2">
                  <span className="flex items-center gap-1.5 font-medium text-ink-1">
                    <Wifi className={cn("size-3.5", remote.conn === "direct" ? "text-live" : "text-warn")} />
                    {remote.conn === "direct" ? "Doğrudan P2P Bağlantı" : "Relay Üzerinden Bağlı"}
                  </span>
                  {remote.rtt_ms !== null && <span className="num font-mono text-[11px] text-ink-3">{remote.rtt_ms} ms</span>}
                </div>
                {remote.conn === "relay" && (
                  <div className="mt-1 flex items-center justify-between gap-2">
                    <span className="text-[11px] text-ink-3">{relayReasonText(remote.relay_reason) ?? "Doğrudan bağlantı kurulamadı"}</span>
                    <button
                      type="button"
                      onClick={() => useApp.getState().openDialog("app-settings", "privacy")}
                      className="shrink-0 text-[11px] font-medium text-copper hover:underline"
                    >
                      Düzelt →
                    </button>
                  </div>
                )}
              </section>
            )}
            <details>
              <summary className="w-fit cursor-pointer rounded text-xs font-medium text-ink-2">Güvenlik ve arkadaşlık kodları</summary>
              <div className="mt-2 space-y-2">
                <div className="flex flex-wrap items-center gap-2">
                  <ShieldCheck aria-hidden className="size-4 text-ink-3" />
                  <code data-selectable className="font-mono tracking-wide">{person.code}</code>
                  <Button size="sm" variant="ghost" onClick={() => void copy(person.code, "Güvenlik kodu kopyalandı")}>
                    <Copy /> Kopyala
                  </Button>
                </div>
                {self && me.friend_code && (
                  <div className="flex flex-wrap items-center gap-2 rounded border border-line bg-paper-0 px-2.5 py-1.5">
                    <span className="text-[11px] text-ink-3">Arkadaş Kodu:</span>
                    <code data-selectable className="min-w-0 flex-1 truncate font-mono text-[11px] text-ink-1">{me.friend_code}</code>
                    <Button size="xs" variant="secondary" onClick={() => void copy(me.friend_code, "Arkadaş kodun kopyalandı")}>
                      <Copy className="size-3" /> Kopyala
                    </Button>
                  </div>
                )}
                <div className="text-[11px] text-ink-3">
                  Kimlik: <code className="font-mono">{shortId(member)}</code> · Eşleşmeyi doğrulamak için kodu karşılaştır.
                </div>
              </div>
            </details>
            {children}
          </div>
        </>
      )}
    </div>
  );
}

export function ProfileEditor({ me, profile, compact = false, inline = false, allowCancel = true, onDone }: {
  me: Me;
  profile?: ProfileView;
  compact?: boolean;
  inline?: boolean;
  allowCancel?: boolean;
  onDone: () => void;
}) {
  const [name, setName] = useState(me.name === "Anonim" ? "" : me.name);
  const [bio, setBio] = useState(profile?.bio ?? "");
  const [color, setColor] = useState(profile?.orb_color ?? DEFAULT_ORB);
  const [photo, setPhoto] = useState<Blob | null>();
  const [photoUrl, setPhotoUrl] = useState<string>();
  const [photoBusy, setPhotoBusy] = useState(false);
  const [photoError, setPhotoError] = useState("");

  useEffect(() => {
    if (!photo) return;
    const url = URL.createObjectURL(photo);
    setPhotoUrl(url);
    return () => URL.revokeObjectURL(url);
  }, [photo]);

  const save = useSubmit(async () => call("update_profile", {
    name: name.trim(),
    bio: bio.trim(),
    orbColor: color,
    photo: photo === undefined ? { kind: "keep" } : photo === null ? { kind: "remove" } : { kind: "replace", data: await encodePhoto(photo) },
  }), onDone);

  async function loadPhoto(event: ChangeEvent<HTMLInputElement>) {
    const file = event.currentTarget.files?.[0];
    event.currentTarget.value = "";
    if (!file) return;
    setPhotoBusy(true);
    setPhotoError("");
    try {
      setPhoto(await preparePhoto(file));
    } catch (error) {
      setPhotoError(error instanceof Error && error.name === "Error" ? error.message : "Fotoğraf okunamadı");
    } finally {
      setPhotoBusy(false);
    }
  }

  const dirty = (name.trim() !== me.name && !!name.trim()) || bio.trim() !== (profile?.bio ?? "") || color !== (profile?.orb_color ?? DEFAULT_ORB) || photo !== undefined;
  const hasPhoto = photo === undefined ? !!profile?.photo : !!photo;
  const Title = inline || compact ? "h2" : DialogTitle;
  return (
    <form className={cn("space-y-4", inline ? "p-1" : "p-6")} onSubmit={(event) => {
      event.preventDefault();
      if (dirty && name.trim() && !photoBusy) void save.run();
    }}>
      <Title className="text-lg font-semibold">Profili düzenle</Title>
      <fieldset disabled={save.busy} className="space-y-4">
        <div className="flex min-w-0 items-center gap-5 rounded-md border bg-paper-2 p-4">
          <OrbAvatar id={me.id} name={name.trim() || me.name} size={56} color={color} photoSrc={photo ? photoUrl ?? null : photo} />
          <div className="min-w-0 flex-1 space-y-2">
            <label className="flex w-fit items-center gap-2 text-xs font-medium">
              <input className="orb-color" type="color" defaultValue={profileColor(color)} onInput={(e) => setColor(Number.parseInt(e.currentTarget.value.slice(1), 16))} />
              Orb rengi
            </label>
            <div className="flex flex-wrap items-center gap-1.5">
              <label className="relative inline-flex h-7 items-center rounded-md bg-paper-3 px-2 text-xs font-medium hover:bg-paper-4 focus-within:outline-2 focus-within:outline-copper">
                {photoBusy ? "Fotoğraf işleniyor…" : "Fotoğraf seç"}
                <input
                  type="file"
                  accept="image/jpeg,image/png,image/webp"
                  aria-label="Profil fotoğrafı seç"
                  className="absolute inset-0 size-full cursor-pointer opacity-0"
                  disabled={photoBusy}
                  onChange={(event) => void loadPhoto(event)}
                />
              </label>
              {hasPhoto && (
                <Button type="button" size="sm" variant="ghost" disabled={photoBusy} onClick={() => {
                  setPhoto(profile?.photo ? null : undefined);
                  setPhotoError("");
                }}>
                  Kaldır
                </Button>
              )}
            </div>
          </div>
        </div>
        {photoError && <p role="alert" className="text-xs text-danger">{photoError}</p>}
        <Field label="Görünen ad">
          <input className="field" value={name} autoFocus required onChange={(e) => setName(Array.from(e.target.value).slice(0, 32).join(""))} />
        </Field>
        <Field label="Hakkında">
          <textarea
            className="field h-auto min-h-20 resize-y py-2"
            value={bio}
            onChange={(e) => setBio(Array.from(e.target.value).slice(0, MAX_BIO).join(""))}
            aria-describedby="profile-bio-count"
          />
        </Field>
        <p id="profile-bio-count" className="-mt-3 text-right text-xs text-ink-3">{Array.from(bio).length}/{MAX_BIO}</p>
      </fieldset>
      {save.error && <p role="alert" className="text-xs text-danger">{save.error}</p>}
      <div className="flex justify-end gap-2">
        {allowCancel && <Button type="button" variant="ghost" disabled={save.busy} onClick={onDone}>Vazgeç</Button>}
        <Button type="submit" disabled={!dirty || !name.trim() || photoBusy || save.busy} aria-busy={save.busy}>Kaydet</Button>
      </div>
    </form>
  );
}
