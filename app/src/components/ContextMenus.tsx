import {
  Ban,
  BellOff,
  Check,
  Clock,
  Copy,
  CornerUpLeft,
  Download,
  Eraser,
  FolderOpen,
  Hash,
  HeadphoneOff,
  Headphones,
  LogOut,
  MessageCircle,
  Mic,
  MicOff,
  MonitorUp,
  Pencil,
  Phone,
  PhoneOff,
  Plus,
  RefreshCw,
  RotateCcw,
  ShieldAlert,
  ShieldCheck,
  SlidersHorizontal,
  Trash2,
  User,
  UserCheck,
  UserMinus,
  UserPlus,
  UserX,
  Volume2,
  VolumeX,
} from "lucide-react";
import { call, type ChannelView, type Id, type MemberView, type MessageView, type RoleView, type SpaceView } from "@/ipc";
import { useApp } from "@/state/store";
import { dmPeers, has, hex, myRank, outranks, shortId, spaceDisplayName } from "@/lib/space";
import { linkLabel } from "@/lib/link";
import {
  acceptFriend,
  blockUser,
  clearChannelClean,
  copy,
  fail,
  joinVoice,
  leaveChannelClean,
  leaveSpaceClean,
  leaveVoice,
  openDmWith,
  rejoinChannelClean,
  removeFriend,
  sendFriendRequest,
  shareScreen,
  toggleDeafen,
  toggleMute,
  unblockUser,
} from "@/lib/actions";
import { enableDirectConnection } from "@/lib/relay";
import { TTL_OPTIONS } from "./Attachments";
import {
  ContextMenuCheckboxItem,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuLabel,
  ContextMenuSeparator,
  ContextMenuSub,
  ContextMenuSubContent,
  ContextMenuSubTrigger,
} from "@/components/ui/context-menu";
import { Slider } from "@/components/ui/slider";
import { Avatar } from "./common";

/** Rich context menu for any user across Spaces, DMs, Voice Seats, Friends, and Chat messages. */
export function PersonContextMenuContent({
  id,
  nameHint,
  codeHint,
  space,
  member,
}: {
  id: Id;
  nameHint?: string;
  codeHint?: string;
  space?: SpaceView | null;
  member?: MemberView;
}) {
  const snap = useApp((s) => s.snap!);
  const volume = useApp((s) => s.peerVolume[id] ?? 1);
  const meId = snap.me.id;
  const self = id === meId;
  const friend = snap.friends.find((f) => f.id === id);
  const blocked = snap.blocked.some((b) => b.id === id);
  const resolvedMember = member ?? space?.members.find((m) => m.id === id);
  const name = (self ? snap.me.name : resolvedMember?.name ?? friend?.name ?? nameHint) || shortId(id);
  const code = (self ? snap.me.code : resolvedMember?.code ?? friend?.code ?? codeHint) || "";

  const meHidden = snap.active_relay_only;
  const connText = resolvedMember
    ? (linkLabel(resolvedMember, meHidden)?.text ?? (resolvedMember.conn === "self" ? "sen" : "çevrimdışı"))
    : friend
      ? friend.online
        ? friend.conn === "direct"
          ? "Doğrudan"
          : "Relay"
        : "çevrimdışı"
      : "üye";

  const above = space && resolvedMember ? outranks(space, meId, resolvedMember) : false;
  const mine = space ? myRank(space, meId) : -1;
  const assignable: RoleView[] =
    space && resolvedMember && !space.is_dm && has(space, "manage_roles") && (above || self)
      ? [...space.roles].filter((r) => r.rank < mine).sort((a, b) => b.rank - a.rank)
      : [];
  const canKick = !!(space && !space.is_dm && resolvedMember && has(space, "kick") && above);
  const canBan = !!(space && !space.is_dm && resolvedMember && has(space, "ban") && above);

  return (
    <ContextMenuContent className="w-[244px]">
      <ContextMenuLabel className="flex items-center gap-2 py-1.5">
        <Avatar id={id} name={name} size={24} online={self ? snap.online : (resolvedMember?.online ?? friend?.online)} />
        <span className="min-w-0 flex-1">
          <span className="flex items-center gap-1.5 truncate text-[13px] font-medium text-ink-1">
            <span className="truncate">{name}</span>
            {friend?.status === "accepted" && (
              <span className="rounded bg-live-soft px-1 text-[9.5px] font-semibold text-live">Arkadaş</span>
            )}
            {blocked && (
              <span className="rounded bg-danger-soft px-1 text-[9.5px] font-semibold text-danger">Engelli</span>
            )}
          </span>
          <span className="num block truncate font-mono text-[10.5px] font-normal text-ink-3">
            {shortId(id)} · {connText}
          </span>
        </span>
      </ContextMenuLabel>

      <ContextMenuSeparator />
      <ContextMenuItem onSelect={() => useApp.getState().openProfile(id, space?.id ?? null)}>
        <User /> Profili görüntüle
      </ContextMenuItem>
      {!self && !blocked && (
        <>
          <ContextMenuItem onSelect={() => void openDmWith(id)}>
            <MessageCircle /> Özel mesaj gönder
          </ContextMenuItem>
          <ContextMenuItem
            onSelect={() => {
              void openDmWith(id).then((dmId) => {
                if (!dmId) return;
                const dm = useApp.getState().snap?.spaces.find((x) => x.id === dmId);
                const voice = dm?.channels.find((c) => c.kind === "voice");
                if (voice) void joinVoice(dmId, voice.id);
              });
            }}
          >
            <Phone /> Sesli ara
          </ContextMenuItem>
        </>
      )}

      {!self && !blocked && (
        <>
          <ContextMenuSeparator />
          <div className="px-2 py-1.5" onKeyDown={(e) => e.stopPropagation()}>
            <div className="mb-1.5 flex items-center justify-between text-xs text-ink-2">
              <span className="flex items-center gap-1.5">
                {volume === 0 ? <VolumeX className="size-3.5 text-danger" /> : <Volume2 className="size-3.5 text-ink-3" />}
                Ses seviyesi
              </span>
              <span className="num font-mono text-[11px] text-ink-3">{Math.round(volume * 100)}%</span>
            </div>
            <Slider
              min={0}
              max={200}
              step={5}
              value={[Math.round(volume * 100)]}
              onValueChange={([v]) => useApp.getState().setPeerVolume(id, v / 100)}
              aria-label={`${name} ses seviyesi`}
            />
          </div>
          <ContextMenuItem
            onSelect={() => useApp.getState().setPeerVolume(id, volume === 0 ? 1 : 0)}
          >
            {volume === 0 ? <Volume2 /> : <VolumeX />}
            {volume === 0 ? "Yerel sesi aç" : "Yerel olarak sustur"}
          </ContextMenuItem>
        </>
      )}

      {!self && (
        <>
          <ContextMenuSeparator />
          {!blocked && !friend && (
            <ContextMenuItem onSelect={() => void sendFriendRequest(id)}>
              <UserPlus /> Arkadaş ekle
            </ContextMenuItem>
          )}
          {!blocked && friend?.status === "pending_in" && (
            <>
              <ContextMenuItem onSelect={() => void acceptFriend(id)}>
                <UserCheck className="text-live" /> Arkadaşlık isteğini kabul et
              </ContextMenuItem>
              <ContextMenuItem variant="destructive" onSelect={() => void removeFriend(id, "İstek reddedildi")}>
                <UserX /> İsteği reddet
              </ContextMenuItem>
            </>
          )}
          {!blocked && friend?.status === "pending_out" && (
            <ContextMenuItem onSelect={() => void removeFriend(id, "Arkadaşlık isteği iptal edildi")}>
              <UserMinus /> İsteği iptal et
            </ContextMenuItem>
          )}
          {!blocked && friend?.status === "accepted" && (
            <ContextMenuSub>
              <ContextMenuSubTrigger>
                <UserMinus /> Arkadaşlıktan çıkar
              </ContextMenuSubTrigger>
              <ContextMenuSubContent>
                <ContextMenuItem variant="destructive" onSelect={() => void removeFriend(id)}>
                  Evet, {name} arkadaşlıktan çıkarılsın
                </ContextMenuItem>
              </ContextMenuSubContent>
            </ContextMenuSub>
          )}

          {blocked ? (
            <ContextMenuItem onSelect={() => void unblockUser(id)}>
              <ShieldCheck className="text-live" /> Engeli kaldır
            </ContextMenuItem>
          ) : (
            <ContextMenuSub>
              <ContextMenuSubTrigger className="text-danger data-[state=open]:text-danger">
                <Ban /> Engelle
              </ContextMenuSubTrigger>
              <ContextMenuSubContent>
                <ContextMenuItem variant="destructive" onSelect={() => void blockUser(id, name)}>
                  Evet, {name} engellensin
                </ContextMenuItem>
              </ContextMenuSubContent>
            </ContextMenuSub>
          )}
        </>
      )}

      {assignable.length > 0 && space && resolvedMember && (
        <>
          <ContextMenuSeparator />
          <ContextMenuSub>
            <ContextMenuSubTrigger>
              <ShieldCheck /> Roller
            </ContextMenuSubTrigger>
            <ContextMenuSubContent className="w-[200px]">
              {assignable.map((r) => (
                <ContextMenuCheckboxItem
                  key={r.id}
                  checked={resolvedMember.roles.includes(r.id)}
                  onSelect={(e) => e.preventDefault()}
                  onCheckedChange={(on) =>
                    void call("assign_role", { space: space.id, member: id, role: r.id, on }).catch(fail)
                  }
                >
                  <span className="size-1.5 rounded-full" style={{ background: hex(r.color) }} />
                  {r.name}
                </ContextMenuCheckboxItem>
              ))}
            </ContextMenuSubContent>
          </ContextMenuSub>
        </>
      )}

      {(canKick || canBan) && space && (
        <>
          <ContextMenuSeparator />
          {canKick && (
            <ContextMenuSub>
              <ContextMenuSubTrigger className="text-danger data-[state=open]:text-danger">
                Halkadan at
              </ContextMenuSubTrigger>
              <ContextMenuSubContent>
                <ContextMenuItem
                  variant="destructive"
                  onSelect={() => void call("kick", { space: space.id, member: id }).catch(fail)}
                >
                  Evet, {name} çıkarılsın
                </ContextMenuItem>
              </ContextMenuSubContent>
            </ContextMenuSub>
          )}
          {canBan && (
            <ContextMenuSub>
              <ContextMenuSubTrigger className="text-danger data-[state=open]:text-danger">
                Yasakla
              </ContextMenuSubTrigger>
              <ContextMenuSubContent>
                <ContextMenuItem
                  variant="destructive"
                  onSelect={() => void call("ban", { space: space.id, member: id, on: true }).catch(fail)}
                >
                  Evet, kalıcı olarak yasakla
                </ContextMenuItem>
              </ContextMenuSubContent>
            </ContextMenuSub>
          )}
        </>
      )}

      <ContextMenuSeparator />
      {code && (
        <ContextMenuItem onSelect={() => void copy(code, "Güvenlik kodu kopyalandı")}>
          <ShieldCheck /> Güvenlik kodunu kopyala
        </ContextMenuItem>
      )}
      <ContextMenuItem onSelect={() => void copy(id, "Kimlik kopyalandı")}>
        <Copy /> Kimliği kopyala
      </ContextMenuItem>
    </ContextMenuContent>
  );
}

/** Rich context menu for Text or Voice channels (including leave + automatic data purge). */
export function ChannelContextMenuContent({ space, channel }: { space: SpaceView; channel: ChannelView }) {
  const voice = useApp((s) => s.snap?.voice);
  const sharing = useApp((s) => s.nativeShare || !!s.localStream);
  const { select, openDialog } = useApp.getState();
  const isVoice = channel.kind === "voice";
  const joined = voice?.channel === channel.id;
  const canManage = has(space, "manage_channels");

  return (
    <ContextMenuContent className="w-[244px]">
      <ContextMenuLabel className="flex items-center gap-2 py-1.5">
        {isVoice ? <Volume2 className="size-3.5 text-ink-3" /> : <Hash className="size-3.5 text-ink-3" />}
        <span className="min-w-0 flex-1 truncate text-[13px] font-medium text-ink-1">{channel.name}</span>
      </ContextMenuLabel>
      <ContextMenuSeparator />

      {isVoice ? (
        <>
          {joined ? (
            <>
              <ContextMenuItem variant="destructive" onSelect={leaveVoice}>
                <PhoneOff /> Ses odasından ayrıl
              </ContextMenuItem>
              <ContextMenuItem onSelect={toggleMute}>
                {voice.muted ? <Mic /> : <MicOff />}
                {voice.muted ? "Mikrofonu aç" : "Mikrofonu kapat"}
              </ContextMenuItem>
              <ContextMenuItem onSelect={toggleDeafen}>
                {voice.deafened ? <Headphones /> : <HeadphoneOff />}
                {voice.deafened ? "Sağırlaştırmayı kapat" : "Sağırlaştır"}
              </ContextMenuItem>
              <ContextMenuItem onSelect={shareScreen}>
                <MonitorUp /> {sharing ? "Ekran paylaşımını durdur" : "Ekran paylaş"}
              </ContextMenuItem>
            </>
          ) : (
            <ContextMenuItem disabled={!has(space, "speak")} onSelect={() => void joinVoice(space.id, channel.id)}>
              <Volume2 className="text-live" /> Ses odasına katıl
            </ContextMenuItem>
          )}
          <ContextMenuItem onSelect={() => select(space.id, channel.id)}>
            <FolderOpen /> Odayı ve yazışmayı aç
          </ContextMenuItem>
        </>
      ) : (
        <ContextMenuItem onSelect={() => select(space.id, channel.id)}>
          <Hash /> Kanalı aç
        </ContextMenuItem>
      )}

      {channel.unread > 0 && (
        <ContextMenuItem onSelect={() => void call("mark_channel_read", { space: space.id, channel: channel.id }).catch(fail)}>
          <Check /> Okundu olarak işaretle
        </ContextMenuItem>
      )}

      {canManage && !space.is_dm && (
        <>
          <ContextMenuSeparator />
          <ContextMenuSub>
            <ContextMenuSubTrigger>
              <Clock /> Süreli mesaj süresi
            </ContextMenuSubTrigger>
            <ContextMenuSubContent className="w-[160px]">
              <ContextMenuCheckboxItem
                checked={channel.ttl_ms === null}
                onSelect={() => void call("set_channel_ttl", { space: space.id, channel: channel.id, ttlMs: null }).catch(fail)}
              >
                Kapalı
              </ContextMenuCheckboxItem>
              {TTL_OPTIONS.map((o) => (
                <ContextMenuCheckboxItem
                  key={o.ms}
                  checked={channel.ttl_ms === o.ms}
                  onSelect={() => void call("set_channel_ttl", { space: space.id, channel: channel.id, ttlMs: o.ms }).catch(fail)}
                >
                  {o.label}
                </ContextMenuCheckboxItem>
              ))}
            </ContextMenuSubContent>
          </ContextMenuSub>
          <ContextMenuItem onSelect={() => openDialog("space-settings", "channels")}>
            <SlidersHorizontal /> Kanalı düzenle
          </ContextMenuItem>
        </>
      )}

      <ContextMenuSeparator />
      <ContextMenuItem onSelect={() => void copy(channel.name, "Kanal adı kopyalandı")}>
        <Copy /> Kanal adını kopyala
      </ContextMenuItem>

      <ContextMenuSeparator />
      <ContextMenuSub>
        <ContextMenuSubTrigger>
          <Eraser /> Kanal verilerini temizle
        </ContextMenuSubTrigger>
        <ContextMenuSubContent className="w-[230px]">
          <ContextMenuItem variant="destructive" onSelect={() => void clearChannelClean(space.id, channel.id)}>
            <Trash2 /> Mesaj ve ekleri cihazımdan sil
          </ContextMenuItem>
        </ContextMenuSubContent>
      </ContextMenuSub>

      {!space.is_dm && (
        <ContextMenuSub>
          <ContextMenuSubTrigger className="text-danger data-[state=open]:text-danger">
            <LogOut /> Kanaldan ayrıl
          </ContextMenuSubTrigger>
          <ContextMenuSubContent className="w-[240px]">
            <ContextMenuItem variant="destructive" onSelect={() => void leaveChannelClean(space.id, channel.id)}>
              <LogOut /> Ayrıl ve tüm kanal verilerini temizle
            </ContextMenuItem>
          </ContextMenuSubContent>
        </ContextMenuSub>
      )}

      {canManage && !space.is_dm && (
        <ContextMenuSub>
          <ContextMenuSubTrigger className="text-danger data-[state=open]:text-danger">
            <Trash2 /> Kanalı herkes için sil
          </ContextMenuSubTrigger>
          <ContextMenuSubContent className="w-[220px]">
            <ContextMenuItem
              variant="destructive"
              onSelect={() =>
                void call("delete_channel", { space: space.id, channel: channel.id })
                  .then(() => {
                    useApp.getState().purgeLocalChannel(space.id, channel.id);
                    useApp.getState().toast("info", "Kanal silindi");
                  })
                  .catch(fail)
              }
            >
              <Trash2 /> Evet, kanalı kalıcı sil
            </ContextMenuItem>
          </ContextMenuSubContent>
        </ContextMenuSub>
      )}
    </ContextMenuContent>
  );
}

/** Rich context menu for Servers (Halka) and Private Chats (DM / Group DM). */
export function SpaceContextMenuContent({ space }: { space: SpaceView }) {
  const meId = useApp((s) => s.snap!.me.id);
  const unread = space.channels.reduce((n, c) => n + c.unread, 0);
  const leftChannels = space.channels.filter((c) => c.left);
  const title = spaceDisplayName(space, meId);
  const dmOthers = dmPeers(space, meId);
  const singlePeer = space.is_dm && dmOthers.length === 1 ? dmOthers[0] : null;
  const dmVoice = space.is_dm ? space.channels.find((c) => c.kind === "voice") : null;
  const dmText = space.is_dm ? space.channels.find((c) => c.kind === "text") : null;
  const isOwner = space.owner === meId;
  const { select, openDialog } = useApp.getState();

  return (
    <ContextMenuContent className="w-[244px]">
      <ContextMenuLabel className="flex items-center gap-2 py-1.5">
        <span className="truncate text-[13px] font-medium text-ink-1">{title}</span>
        <span className="ml-auto text-[10.5px] font-normal text-ink-3">{space.members.length} kişi</span>
      </ContextMenuLabel>
      <ContextMenuSeparator />

      <ContextMenuItem onSelect={() => select(space.id)}>
        {space.is_dm ? <MessageCircle /> : <FolderOpen />}
        {space.is_dm ? "Özel sohbeti aç" : "Halkayı aç"}
      </ContextMenuItem>

      {space.is_dm && dmVoice && (
        <ContextMenuItem
          onSelect={() => {
            select(space.id, dmVoice.id);
            void joinVoice(space.id, dmVoice.id);
          }}
        >
          <Phone className="text-live" /> Sesli ara
        </ContextMenuItem>
      )}

      {unread > 0 && (
        <ContextMenuItem onSelect={() => void call("mark_space_read", { space: space.id }).catch(fail)}>
          <Check /> Tümünü okundu işaretle
        </ContextMenuItem>
      )}

      {has(space, "invite") && (
        <ContextMenuItem onSelect={() => { select(space.id); openDialog("invite"); }}>
          <UserPlus /> {space.is_dm ? "Kişi ekle" : "Davet et"}
        </ContextMenuItem>
      )}

      {!space.is_dm && has(space, "manage_channels") && (
        <ContextMenuItem onSelect={() => { select(space.id); openDialog("create-channel"); }}>
          <Plus /> Kanal oluştur
        </ContextMenuItem>
      )}

      {!space.is_dm && (
        <>
          <ContextMenuItem onSelect={() => void enableDirectConnection().catch(fail)}>
            <RefreshCw /> Doğrudan bağlantıyı yenile
          </ContextMenuItem>
          <ContextMenuItem onSelect={() => { select(space.id); openDialog("space-settings"); }}>
            <SlidersHorizontal /> Halkayı yönet
          </ContextMenuItem>
        </>
      )}

      {leftChannels.length > 0 && (
        <ContextMenuSub>
          <ContextMenuSubTrigger>
            <RotateCcw /> Ayrılınan kanallar ({leftChannels.length})
          </ContextMenuSubTrigger>
          <ContextMenuSubContent className="w-[200px]">
            {leftChannels.map((c) => (
              <ContextMenuItem key={c.id} onSelect={() => void rejoinChannelClean(space.id, c.id)}>
                {c.kind === "voice" ? <Volume2 /> : <Hash />} {c.name} — geri katıl
              </ContextMenuItem>
            ))}
          </ContextMenuSubContent>
        </ContextMenuSub>
      )}

      {singlePeer && (
        <>
          <ContextMenuSeparator />
          <ContextMenuItem onSelect={() => useApp.getState().openProfile(singlePeer.id, space.id)}>
            <User /> {singlePeer.name} profilini gör
          </ContextMenuItem>
        </>
      )}

      <ContextMenuSeparator />
      <ContextMenuItem onSelect={() => void copy(space.id, "Alan kimliği kopyalandı")}>
        <Copy /> Kimliği kopyala
      </ContextMenuItem>

      {space.is_dm && dmText && (
        <ContextMenuSub>
          <ContextMenuSubTrigger>
            <Eraser /> Sohbet verilerini temizle
          </ContextMenuSubTrigger>
          <ContextMenuSubContent>
            <ContextMenuItem variant="destructive" onSelect={() => void clearChannelClean(space.id, dmText.id)}>
              <Trash2 /> Mesaj ve ekleri temizle
            </ContextMenuItem>
          </ContextMenuSubContent>
        </ContextMenuSub>
      )}

      {(space.is_dm || !isOwner) ? (
        <ContextMenuSub>
          <ContextMenuSubTrigger className="text-danger data-[state=open]:text-danger">
            <LogOut /> {space.is_dm ? "Sohbetten ayrıl" : "Halkadan ayrıl"}
          </ContextMenuSubTrigger>
          <ContextMenuSubContent className="w-[240px]">
            <ContextMenuItem variant="destructive" onSelect={() => void leaveSpaceClean(space.id)}>
              <LogOut /> Ayrıl ve tüm yerel verileri sil
            </ContextMenuItem>
          </ContextMenuSubContent>
        </ContextMenuSub>
      ) : (
        <ContextMenuItem
          variant="destructive"
          onSelect={() => {
            select(space.id);
            openDialog("space-settings", "general");
          }}
        >
          <Trash2 /> Halkayı sil…
        </ContextMenuItem>
      )}
    </ContextMenuContent>
  );
}

/** Rich context menu for a chat message row. */
export function MessageContextMenuContent({
  space,
  m,
  mine,
  canDelete,
  onReply,
  onEdit,
}: {
  space: SpaceView;
  m: MessageView;
  mine: boolean;
  canDelete: boolean;
  onReply: (m: MessageView) => void;
  onEdit: (id: Id) => void;
}) {
  const meId = useApp((s) => s.snap!.me.id);
  const blocked = useApp((s) => s.snap!.blocked.some((b) => b.id === m.author));
  const friend = useApp((s) => s.snap!.friends.find((f) => f.id === m.author));
  const authorMember = space.members.find((x) => x.id === m.author);
  const authorName = authorMember?.name ?? friend?.name ?? shortId(m.author);
  const firstFile = m.files[0];

  return (
    <ContextMenuContent className="w-[232px]">
      <ContextMenuItem onSelect={() => onReply(m)}>
        <CornerUpLeft /> Yanıtla
      </ContextMenuItem>
      {mine && m.text && (
        <ContextMenuItem onSelect={() => onEdit(m.id)}>
          <Pencil /> Düzenle
        </ContextMenuItem>
      )}
      {m.text && (
        <ContextMenuItem onSelect={() => void copy(m.text, "Mesaj kopyalandı")}>
          <Copy /> Metni kopyala
        </ContextMenuItem>
      )}
      {firstFile && (
        <ContextMenuItem
          onSelect={() => {
            void call("file_ready", { hash: firstFile.hash }).then((ready) => {
              if (ready) return call("save_file", { space: space.id, msg: m.id, hash: firstFile.hash }).then(() => useApp.getState().toast("info", "İndirilenlere kaydedildi"));
              return call("fetch_file", { space: space.id, msg: m.id, hash: firstFile.hash }).then(() => useApp.getState().toast("info", "Dosya indiriliyor…"));
            }).catch(fail);
          }}
        >
          <Download /> Ek dosyasını kaydet
        </ContextMenuItem>
      )}
      <ContextMenuItem onSelect={() => void copy(m.id, "Mesaj kimliği kopyalandı")}>
        <Copy /> Mesaj kimliğini kopyala
      </ContextMenuItem>

      {m.author !== meId && (
        <>
          <ContextMenuSeparator />
          <ContextMenuItem onSelect={() => useApp.getState().openProfile(m.author, space.id)}>
            <User /> {authorName} profili
          </ContextMenuItem>
          {!blocked && (
            <ContextMenuItem onSelect={() => void openDmWith(m.author)}>
              <MessageCircle /> Özel mesaj gönder
            </ContextMenuItem>
          )}
          {!blocked && !friend && (
            <ContextMenuItem onSelect={() => void sendFriendRequest(m.author)}>
              <UserPlus /> Arkadaş ekle
            </ContextMenuItem>
          )}
          {blocked ? (
            <ContextMenuItem onSelect={() => void unblockUser(m.author)}>
              <ShieldAlert className="text-live" /> Engeli kaldır
            </ContextMenuItem>
          ) : (
            <ContextMenuSub>
              <ContextMenuSubTrigger className="text-danger data-[state=open]:text-danger">
                <BellOff /> Kullanıcıyı engelle
              </ContextMenuSubTrigger>
              <ContextMenuSubContent>
                <ContextMenuItem variant="destructive" onSelect={() => void blockUser(m.author, authorName)}>
                  Evet, {authorName} engellensin
                </ContextMenuItem>
              </ContextMenuSubContent>
            </ContextMenuSub>
          )}
        </>
      )}

      {canDelete && (
        <>
          <ContextMenuSeparator />
          <ContextMenuSub>
            <ContextMenuSubTrigger className="text-danger data-[state=open]:text-danger">
              <Trash2 /> Mesajı sil
            </ContextMenuSubTrigger>
            <ContextMenuSubContent>
              <ContextMenuItem
                variant="destructive"
                onSelect={() => void call("delete_message", { space: space.id, message: m.id }).catch(fail)}
              >
                <Trash2 /> Evet, kalıcı olarak sil
              </ContextMenuItem>
            </ContextMenuSubContent>
          </ContextMenuSub>
        </>
      )}
    </ContextMenuContent>
  );
}
