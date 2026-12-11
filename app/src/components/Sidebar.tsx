import { useMemo, useState, type CSSProperties } from "react";
import {
  ChevronDown,
  ChevronRight,
  ChevronsUpDown,
  Copy,
  Hash,
  HeadphoneOff,
  House,
  Lock,
  LogOut,
  MessageCircle,
  Mic,
  MicOff,
  MonitorUp,
  PhoneOff,
  Plus,
  Radio,
  RotateCcw,
  Search,
  Settings,
  SlidersHorizontal,
  Ticket,
  UserCheck,
  UserPlus,
  UserX,
  Volume2,
  X,
} from "lucide-react";
import { call, errText, type ChannelView, type SpaceView } from "@/ipc";
import { useApp } from "@/state/store";
import { dmPeers, has, memberOf, spaceDisplayName, useSpace } from "@/lib/space";
import { hueOf, initials } from "@/lib/avatar";
import { levelRef } from "@/lib/levels";
import { acceptFriend, copy, joinVoice, leaveVoice, openDmWith, rejoinChannelClean, removeFriend, sendFriendRequest, toggleMute } from "@/lib/actions";
import { MUTE_SHORTCUT } from "@/lib/shortcutLabels";
import { cn } from "@/lib/utils";
import { ContextMenu, ContextMenuTrigger } from "@/components/ui/context-menu";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { Avatar, IconBtn, Kbd, RelayMark } from "./common";
import { ChannelContextMenuContent, PersonContextMenuContent, SpaceContextMenuContent } from "./ContextMenus";

export function Sidebar() {
  const space = useSpace();
  const spaces = useApp((s) => s.snap!.spaces);
  const meId = useApp((s) => s.snap!.me.id);
  const inVoice = useApp((s) => !!s.snap?.voice);
  const [tabOverride, setTabOverride] = useState<"spaces" | "dms" | null>(null);
  const activeTab: "spaces" | "dms" = tabOverride ?? (space?.is_dm ? "dms" : "spaces");
  const { select, openDialog } = useApp.getState();

  const regular = spaces.filter((s) => !s.is_dm);
  const dms = spaces.filter((s) => s.is_dm);
  const friends = useApp((s) => s.snap!.friends);
  const pendingCount = friends.filter((f) => f.status === "pending_in").length;
  const dmUnread = dms.reduce((n, s) => n + s.channels.reduce((a, c) => a + c.unread, 0), 0) + pendingCount;
  const dmVoiceCount = dms.reduce((n, s) => n + s.channels.reduce((a, c) => a + c.voice.length, 0), 0);

  async function quickDm() {
    try {
      const id = await call("create_dm", { name: "Özel Sohbet", relayRequired: false });
      setTabOverride(null);
      select(id);
    } catch (e) {
      useApp.getState().toast("error", errText(e));
    }
  }

  return (
    <div className="flex min-h-0 shrink-0">
      {/* 56px Portal Rail */}
      <nav aria-label="Portal rayı" className="flex w-14 shrink-0 flex-col items-center border-r border-line bg-paper-0 py-2">
        <Tooltip>
          <TooltipTrigger asChild>
            <button
              type="button"
              onClick={() => useApp.setState({ welcome: true })}
              aria-label="Komuta Merkezi (Karşılama)"
              className="grid size-10 place-items-center rounded-xl border border-line bg-paper-1 text-ink-2 transition-all duration-150 hover:rounded-lg hover:border-copper/60 hover:text-copper"
            >
              <House className="size-[18px]" />
            </button>
          </TooltipTrigger>
          <TooltipContent side="right">Komuta Merkezi</TooltipContent>
        </Tooltip>

        <div className="my-2 h-px w-6 bg-line" aria-hidden />

        <Tooltip>
          <TooltipTrigger asChild>
            <button
              type="button"
              onClick={() => {
                setTabOverride("dms");
                if (!space?.is_dm && dms[0]) select(dms[0].id);
              }}
              aria-label="Özel Sohbetler"
              className={cn(
                "relative grid size-10 place-items-center transition-all duration-150",
                activeTab === "dms"
                  ? "rounded-xl bg-copper-soft text-copper ring-1 ring-copper/50"
                  : "rounded-2xl bg-paper-1 text-ink-2 hover:rounded-xl hover:bg-paper-2 hover:text-ink-1",
              )}
            >
              <MessageCircle className="size-[18px]" />
              {dmVoiceCount > 0 && <span className="absolute -bottom-0.5 -right-0.5 size-2.5 rounded-full bg-live ring-2 ring-paper-0" />}
              {dmUnread > 0 && activeTab !== "dms" && (
                <span className="num absolute -top-1 -right-1 grid min-w-4 place-items-center rounded-full bg-copper px-1 text-[9px] font-bold text-copper-ink ring-2 ring-paper-0">
                  {dmUnread > 9 ? "9+" : dmUnread}
                </span>
              )}
            </button>
          </TooltipTrigger>
          <TooltipContent side="right">Özel Sohbetler ({dms.length})</TooltipContent>
        </Tooltip>

        <div className="my-2 h-px w-6 bg-line" aria-hidden />

        <div className="flex min-h-0 flex-1 flex-col items-center gap-2 overflow-y-auto px-1 py-0.5">
          {regular.map((s) => {
            const active = activeTab === "spaces" && space?.id === s.id;
            const unread = s.channels.reduce((n, c) => n + c.unread, 0);
            const liveVoice = s.channels.some((c) => c.voice.length > 0);
            return (
              <ContextMenu key={s.id}>
                <Tooltip>
                  <TooltipTrigger asChild>
                    <ContextMenuTrigger asChild>
                      <button
                        type="button"
                        onClick={() => {
                          setTabOverride(null);
                          select(s.id);
                        }}
                        className="group relative grid size-10 shrink-0 place-items-center"
                      >
                        <span
                          className={cn(
                            "absolute -left-2 w-1 rounded-r-full bg-copper transition-all duration-150",
                            active ? "h-6" : unread > 0 ? "h-2 bg-ink-2 group-hover:h-4" : "h-0 group-hover:h-3",
                          )}
                        />
                        <span
                          className={cn(
                            "grid size-10 place-items-center transition-all duration-150",
                            active ? "rounded-xl bg-paper-2 ring-1 ring-copper/60" : "rounded-2xl bg-paper-1 group-hover:rounded-xl group-hover:bg-paper-2",
                            liveVoice && !active && "ring-1 ring-live/60",
                          )}
                        >
                          <SpaceGlyph space={s} size={24} />
                        </span>
                        {liveVoice && <span className="absolute -right-0.5 -bottom-0.5 size-2.5 rounded-full bg-live ring-2 ring-paper-0" />}
                        {unread > 0 && !active && (
                          <span className="num absolute -top-1 -right-1 grid min-w-4 place-items-center rounded-full bg-copper px-1 text-[9px] font-bold text-copper-ink ring-2 ring-paper-0">
                            {unread > 99 ? "99+" : unread}
                          </span>
                        )}
                      </button>
                    </ContextMenuTrigger>
                  </TooltipTrigger>
                  <TooltipContent side="right">{s.name}</TooltipContent>
                </Tooltip>
                <SpaceContextMenuContent space={s} />
              </ContextMenu>
            );
          })}
        </div>

        <div className="mt-2 flex flex-col items-center gap-1.5 border-t border-line pt-2">
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <button
                type="button"
                aria-label="Halka veya sohbet ekle"
                className="grid size-9 place-items-center rounded-xl border border-dashed border-line-2 text-ink-3 transition-colors hover:border-copper hover:text-copper"
              >
                <Plus className="size-4" />
              </button>
            </DropdownMenuTrigger>
            <DropdownMenuContent side="right" align="end" className="w-44">
              <DropdownMenuItem onSelect={() => openDialog("create-space")}>
                <Plus /> Yeni halka
              </DropdownMenuItem>
              <DropdownMenuItem onSelect={() => void quickDm()}>
                <MessageCircle /> Özel sohbet başlat
              </DropdownMenuItem>
              <DropdownMenuItem onSelect={() => openDialog("join-space")}>
                <Ticket /> Davetle katıl
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>

          <Tooltip>
            <TooltipTrigger asChild>
              <button
                type="button"
                aria-label="Ayarlar"
                onClick={() => openDialog("app-settings")}
                className="grid size-9 place-items-center rounded-xl text-ink-3 transition-colors hover:bg-paper-2 hover:text-ink-1"
              >
                <Settings className="size-4" />
              </button>
            </TooltipTrigger>
            <TooltipContent side="right">Ayarlar</TooltipContent>
          </Tooltip>
        </div>
      </nav>

      {/* 228px Contextual Drawer */}
      <aside className="flex min-h-0 w-[228px] shrink-0 flex-col border-r border-line bg-paper-0/85">
        {activeTab === "dms" ? (
          <DmDrawer spaces={dms} activeId={space?.id ?? null} meId={meId} onSelect={() => setTabOverride(null)} />
        ) : space && !space.is_dm ? (
          <SpaceDrawer space={space} />
        ) : (
          <div className="flex flex-1 flex-col items-center justify-center gap-2 px-4 text-center">
            <p className="text-xs text-ink-3">Soldan bir halka seç veya yeni bir halka oluştur.</p>
            <button
              onClick={() => openDialog("create-space")}
              className="rounded-md border border-line bg-paper-1 px-2.5 py-1 text-xs font-medium text-ink-2 hover:border-line-2 hover:text-ink-1"
            >
              + Yeni halka
            </button>
          </div>
        )}
        {inVoice && <VoiceStatus />}
        <UserBar />
      </aside>
    </div>
  );
}

function SpaceGlyph({ space, size = 20 }: { space: { id: string; name: string }; size?: number }) {
  return (
    <span
      className="space-glyph grid shrink-0 place-items-center rounded-full text-[10px] font-bold"
      style={{ width: size, height: size, "--h": hueOf(space.id) } as CSSProperties}
      aria-hidden
    >
      {initials(space.name).slice(0, 1)}
    </span>
  );
}

function SpaceDrawer({ space }: { space: SpaceView }) {
  const meId = useApp((s) => s.snap!.me.id);
  const { openDialog } = useApp.getState();
  return (
    <>
      <ContextMenu>
        <ContextMenuTrigger asChild>
          <div className="flex h-11 shrink-0 items-center gap-1.5 border-b border-line px-2.5">
            <DropdownMenu>
              <DropdownMenuTrigger className="flex h-8 min-w-0 flex-1 items-center gap-1.5 rounded-md px-1.5 text-left outline-none hover:bg-paper-2 data-[state=open]:bg-paper-2">
                <span className="min-w-0 flex-1 truncate text-[13px] font-semibold tracking-tight">{space.name}</span>
                {space.relay_required && <RelayMark />}
                <ChevronsUpDown className="size-3.5 shrink-0 text-ink-3" />
              </DropdownMenuTrigger>
              <DropdownMenuContent align="start" sideOffset={4} className="w-[210px]">
                {has(space, "invite") && (
                  <DropdownMenuItem onSelect={() => openDialog("invite")}>
                    <UserPlus /> Davet et
                  </DropdownMenuItem>
                )}
                {has(space, "manage_channels") && (
                  <DropdownMenuItem onSelect={() => openDialog("create-channel")}>
                    <Plus /> Kanal oluştur
                  </DropdownMenuItem>
                )}
                <DropdownMenuItem onSelect={() => openDialog("space-settings")}>
                  <SlidersHorizontal /> Halkayı yönet
                </DropdownMenuItem>
                {space.owner !== meId && (
                  <>
                    <DropdownMenuSeparator />
                    <DropdownMenuItem variant="destructive" onSelect={() => openDialog("space-settings", "leave")}>
                      <LogOut /> Halkadan ayrıl
                    </DropdownMenuItem>
                  </>
                )}
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
        </ContextMenuTrigger>
        <SpaceContextMenuContent space={space} />
      </ContextMenu>

      <button
        onClick={() => useApp.getState().setPalette(true)}
        className="mx-2 mt-2 flex h-7 items-center gap-2 rounded-md border border-line bg-paper-1 px-2 text-xs text-ink-3 transition-colors duration-150 hover:border-line-2 hover:text-ink-2"
      >
        <Search className="size-3.5" />
        <span className="flex-1 truncate text-left">Ara ya da atla</span>
        <Kbd>Ctrl K</Kbd>
      </button>

      <ChannelList space={space} />
    </>
  );
}

function DmDrawer({ spaces, activeId, meId, onSelect }: { spaces: SpaceView[]; activeId: string | null; meId: string; onSelect: () => void }) {
  const [busy, setBusy] = useState(false);
  const [addOpen, setAddOpen] = useState(false);
  const [friendCodeInput, setFriendCodeInput] = useState("");
  const [friendsOpen, setFriendsOpen] = useState(true);
  const friends = useApp((s) => s.snap!.friends);
  const myFriendCode = useApp((s) => s.snap!.me.friend_code);
  const { select, openDialog, toast } = useApp.getState();

  const pendingIn = friends.filter((f) => f.status === "pending_in");
  const accepted = friends.filter((f) => f.status === "accepted");

  async function newDm() {
    if (busy) return;
    setBusy(true);
    try {
      const id = await call("create_dm", { name: "Özel Sohbet", relayRequired: false });
      onSelect();
      select(id);
    } catch (e) {
      toast("error", errText(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex h-11 shrink-0 items-center justify-between border-b border-line px-3">
        <span className="text-[13px] font-semibold tracking-tight">Özel & Arkadaşlar</span>
        <div className="flex items-center gap-0.5">
          <IconBtn label="Arkadaş ekle" side="bottom" onClick={() => setAddOpen((v) => !v)} className={cn(addOpen && "bg-paper-2 text-copper")}>
            <UserPlus />
          </IconBtn>
          <IconBtn label="Davet koduyla katıl" side="bottom" onClick={() => openDialog("join-space")}>
            <Ticket />
          </IconBtn>
          <IconBtn label="Yeni özel sohbet" side="bottom" disabled={busy} onClick={() => void newDm()}>
            <Plus />
          </IconBtn>
        </div>
      </div>

      {addOpen && (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            if (!friendCodeInput.trim()) return;
            void sendFriendRequest(friendCodeInput).then((id) => {
              if (id) {
                setFriendCodeInput("");
                setAddOpen(false);
              }
            });
          }}
          className="space-y-1.5 border-b border-line bg-paper-1/60 px-2.5 py-2"
        >
          <input
            value={friendCodeInput}
            onChange={(e) => setFriendCodeInput(e.target.value)}
            placeholder="halka-kisi:... veya kimlik"
            autoFocus
            className="h-7 w-full rounded border border-line bg-paper-0 px-2 text-xs text-ink-1 placeholder:text-ink-3 focus:border-copper focus:outline-none"
          />
          <div className="flex items-center justify-between gap-1">
            <button
              type="button"
              onClick={() => void copy(myFriendCode, "Arkadaş kodun kopyalandı")}
              className="flex items-center gap-1 text-[10.5px] text-ink-3 hover:text-copper"
            >
              <Copy className="size-3" /> Kodumu kopyala
            </button>
            <button type="submit" disabled={!friendCodeInput.trim()} className="rounded bg-copper px-2 py-0.5 text-[11px] font-medium text-copper-ink disabled:opacity-40">
              Ekle
            </button>
          </div>
        </form>
      )}

      <button
        onClick={() => useApp.getState().setPalette(true)}
        className="mx-2 mt-2 flex h-7 items-center gap-2 rounded-md border border-line bg-paper-1 px-2 text-xs text-ink-3 transition-colors duration-150 hover:border-line-2 hover:text-ink-2"
      >
        <Search className="size-3.5" />
        <span className="flex-1 truncate text-left">Ara ya da atla</span>
        <Kbd>Ctrl K</Kbd>
      </button>

      <nav className="min-h-0 flex-1 space-y-3 overflow-y-auto px-2 pt-2.5 pb-2" aria-label="Özel sohbetler ve arkadaşlar">
        {pendingIn.length > 0 && (
          <section>
            <div className="mb-1 px-1 text-2xs font-medium tracking-wider text-copper uppercase">İstekler ({pendingIn.length})</div>
            <ul className="space-y-1">
              {pendingIn.map((f) => (
                <li key={f.id} className="flex items-center gap-1.5 rounded-md border border-copper/30 bg-paper-1 px-2 py-1">
                  <Avatar id={f.id} name={f.name} size={20} online={f.online} />
                  <span className="min-w-0 flex-1 truncate text-xs font-medium text-ink-1">{f.name}</span>
                  <button
                    type="button"
                    aria-label="Kabul et"
                    onClick={() => void acceptFriend(f.id)}
                    className="grid size-5 place-items-center rounded text-live hover:bg-live-soft"
                  >
                    <UserCheck className="size-3.5" />
                  </button>
                  <button
                    type="button"
                    aria-label="Reddet"
                    onClick={() => void removeFriend(f.id, "İstek reddedildi")}
                    className="grid size-5 place-items-center rounded text-ink-3 hover:bg-danger-soft hover:text-danger"
                  >
                    <UserX className="size-3.5" />
                  </button>
                </li>
              ))}
            </ul>
          </section>
        )}

        <section>
          <div className="mb-1 px-1 text-2xs font-medium tracking-wider text-ink-3 uppercase">Sohbetler ({spaces.length})</div>
          {spaces.length === 0 ? (
            <div className="px-2 py-3 text-xs text-ink-3">
              Henüz özel sohbet yok. Sağ üstten başlatabilir veya bir arkadaşa sağ tıklayıp mesaj atabilirsin.
            </div>
          ) : (
            <ul className="flex flex-col gap-0.5">
              {spaces.map((s) => {
                const title = spaceDisplayName(s, meId);
                const others = dmPeers(s, meId);
                const first = others[0];
                const unread = s.channels.reduce((n, c) => n + c.unread, 0);
                const voiceCount = s.channels.reduce((n, c) => n + c.voice.length, 0);
                const active = s.id === activeId;
                return (
                  <li key={s.id}>
                    <ContextMenu>
                      <ContextMenuTrigger asChild>
                        <button
                          onClick={() => {
                            onSelect();
                            select(s.id);
                          }}
                          className={cn(
                            "flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left transition-colors duration-150 hover:bg-paper-2",
                            active ? "bg-paper-2 text-ink-1 shadow-[inset_2px_0_0_var(--copper)]" : "text-ink-2",
                          )}
                        >
                          {first ? (
                            <Avatar id={first.id} name={first.name} size={24} online={others.some((m) => m.online)} />
                          ) : (
                            <span className="grid size-6 shrink-0 place-items-center rounded-full bg-paper-3 text-ink-3">
                              <MessageCircle className="size-3" />
                            </span>
                          )}
                          <span className="min-w-0 flex-1">
                            <span className="block truncate text-[13px] font-medium">{title}</span>
                            <span className="block text-[10px] text-ink-3">
                              {others.length > 1 ? `${s.members.length} kişi` : first?.online ? (first.conn === "direct" ? "Doğrudan" : "Relay") : "Çevrimdışı"}
                            </span>
                          </span>
                          {voiceCount > 0 && <Volume2 className="size-3.5 shrink-0 text-live" />}
                          {unread > 0 && !active && (
                            <span className="num min-w-4 rounded-[4px] bg-copper-soft px-1 text-center text-2xs font-semibold text-copper">
                              {unread > 99 ? "99+" : unread}
                            </span>
                          )}
                        </button>
                      </ContextMenuTrigger>
                      <SpaceContextMenuContent space={s} />
                    </ContextMenu>
                  </li>
                );
              })}
            </ul>
          )}
        </section>

        {accepted.length > 0 && (
          <CollapsibleSection label="Arkadaşlar" count={accepted.length} open={friendsOpen} onToggle={() => setFriendsOpen((v) => !v)}>
            <ul className="flex flex-col gap-0.5">
              {accepted.map((f) => (
                <li key={f.id}>
                  <ContextMenu>
                    <ContextMenuTrigger asChild>
                      <button
                        type="button"
                        onClick={() => {
                          onSelect();
                          void openDmWith(f.id);
                        }}
                        className="flex h-8 w-full items-center gap-2 rounded-md px-2 text-left text-ink-2 transition-colors hover:bg-paper-2 hover:text-ink-1"
                      >
                        <Avatar id={f.id} name={f.name} size={22} online={f.online} />
                        <span className="min-w-0 flex-1">
                          <span className="block truncate text-xs font-medium">{f.name}</span>
                          {f.bio && <span className="block truncate text-[10px] text-ink-3">{f.bio}</span>}
                        </span>
                        <span className={cn("size-1.5 shrink-0 rounded-full", f.online ? (f.conn === "direct" ? "bg-live" : "bg-warn") : "bg-ink-3/50")} />
                      </button>
                    </ContextMenuTrigger>
                    <PersonContextMenuContent id={f.id} nameHint={f.name} codeHint={f.code} />
                  </ContextMenu>
                </li>
              ))}
            </ul>
          </CollapsibleSection>
        )}
      </nav>
    </div>
  );
}

function CollapsibleSection({
  label,
  count,
  open,
  onToggle,
  action,
  children,
}: {
  label: string;
  count: number;
  open: boolean;
  onToggle: () => void;
  action?: React.ReactNode;
  children: React.ReactNode;
}) {
  return (
    <section>
      <div className="group/sec mb-0.5 flex items-center justify-between px-1 py-0.5">
        <button
          type="button"
          onClick={onToggle}
          className="flex min-w-0 flex-1 items-center gap-1 text-left text-2xs font-medium tracking-wider text-ink-3 uppercase hover:text-ink-1"
        >
          {open ? <ChevronDown className="size-3 shrink-0" /> : <ChevronRight className="size-3 shrink-0" />}
          <span>{label}</span>
          <span className="num text-[10px] text-ink-3/70">{count}</span>
        </button>
        {action}
      </div>
      {open && children}
    </section>
  );
}

function ChannelList({ space }: { space: SpaceView }) {
  const active = useApp((s) => s.channel);
  const voiceCh = useApp((s) => s.snap?.voice?.channel);
  const { select, openDialog } = useApp.getState();
  const [query, setQuery] = useState("");
  const [textOpen, setTextOpen] = useState(true);
  const [voiceOpen, setVoiceOpen] = useState(true);
  const [leftOpen, setLeftOpen] = useState(false);

  const q = query.trim().toLowerCase();
  const visibleChannels = space.channels.filter((c) => !c.left);
  const leftChannels = space.channels.filter((c) => c.left);
  const text = visibleChannels.filter((c) => c.kind === "text" && (!q || c.name.toLowerCase().includes(q)));
  const voice = visibleChannels.filter(
    (c) => c.kind === "voice" && (!q || c.name.toLowerCase().includes(q) || c.voice.some((id) => memberOf(space, id)?.name.toLowerCase().includes(q))),
  );
  const activeVoiceRooms = visibleChannels.filter((c) => c.kind === "voice" && c.voice.length > 0);

  const add = has(space, "manage_channels") ? (
    <button
      aria-label="Kanal oluştur"
      onClick={() => openDialog("create-channel")}
      className="grid size-5 place-items-center rounded text-ink-3 opacity-0 transition-opacity group-hover/sec:opacity-100 hover:bg-paper-3 hover:text-ink-1 focus-visible:opacity-100"
    >
      <Plus className="size-3.5" />
    </button>
  ) : null;

  return (
    <nav className="flex min-h-0 flex-1 flex-col px-2 pt-2 pb-2" aria-label="Kanallar">
      {activeVoiceRooms.length > 0 && (
        <div className="mb-2 rounded-lg border border-live/25 bg-live-soft/35 px-2 py-1.5">
          <div className="mb-1 flex items-center gap-1.5 text-[10px] font-medium tracking-wider text-live uppercase">
            <Radio className="size-3" /> Şu An Seste
          </div>
          <div className="space-y-0.5">
            {activeVoiceRooms.map((r) => (
              <button
                key={r.id}
                onClick={() => select(space.id, r.id)}
                className="flex w-full items-center justify-between gap-1 rounded px-1 py-0.5 text-left text-[11px] hover:bg-paper-2/60"
              >
                <span className="truncate font-medium text-ink-1">{r.name}</span>
                <span className="num text-[10px] text-live">{r.voice.length} kişi</span>
              </button>
            ))}
          </div>
        </div>
      )}

      {space.channels.length > 6 && (
        <div className="relative mb-2">
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Kanal veya kişi filtrele…"
            className="h-6 w-full rounded border border-line bg-paper-1 pr-6 pl-2 text-[11px] text-ink-1 placeholder:text-ink-3 focus:border-copper focus:outline-none"
          />
          {query && (
            <button
              type="button"
              aria-label="Filtreyi temizle"
              onClick={() => setQuery("")}
              className="absolute top-1 right-1 grid size-4 place-items-center text-ink-3 hover:text-ink-1"
            >
              <X className="size-3" />
            </button>
          )}
        </div>
      )}

      <div className="min-h-0 flex-1 space-y-3 overflow-y-auto">
        <CollapsibleSection label="Metin" count={text.length} open={textOpen} onToggle={() => setTextOpen((v) => !v)} action={add}>
          <ul className="flex flex-col gap-px">
            {text.map((c) => (
              <li key={c.id}>
                <ContextMenu>
                  <ContextMenuTrigger asChild>
                    <button
                      onClick={() => select(space.id, c.id)}
                      aria-current={c.id === active ? "page" : undefined}
                      className={cn(
                        "group flex h-7 w-full items-center gap-1.5 rounded-md px-2 text-left text-[13px] transition-colors duration-150 hover:bg-paper-2",
                        c.id === active ? "bg-paper-2 text-ink-1 shadow-[inset_2px_0_0_var(--copper)] hover:bg-paper-2" : c.unread ? "font-medium text-ink-1" : "text-ink-2",
                      )}
                    >
                      <Hash className="size-3.5 shrink-0 text-ink-3" />
                      <span className="min-w-0 flex-1 truncate">{c.name}</span>
                      {c.private_roles && <Lock className="size-3 text-ink-3" aria-label="Özel kanal" />}
                      {c.unread > 0 && c.id !== active && (
                        <span className="num min-w-4 rounded-[4px] bg-copper-soft px-1 text-center text-2xs font-semibold text-copper">
                          {c.unread > 99 ? "99+" : c.unread}
                        </span>
                      )}
                    </button>
                  </ContextMenuTrigger>
                  <ChannelContextMenuContent space={space} channel={c} />
                </ContextMenu>
              </li>
            ))}
          </ul>
        </CollapsibleSection>

        <CollapsibleSection label="Ses" count={voice.length} open={voiceOpen} onToggle={() => setVoiceOpen((v) => !v)} action={add}>
          <ul className="flex flex-col gap-0.5">
            {voice.map((c) => (
              <VoiceRow key={c.id} space={space} c={c} active={c.id === active} joined={c.id === voiceCh} />
            ))}
          </ul>
        </CollapsibleSection>

        {leftChannels.length > 0 && (
          <CollapsibleSection label="Ayrılınanlar" count={leftChannels.length} open={leftOpen} onToggle={() => setLeftOpen((v) => !v)}>
            <ul className="flex flex-col gap-0.5">
              {leftChannels.map((c) => (
                <li key={c.id} className="flex h-7 items-center gap-1.5 rounded-md px-2 text-xs text-ink-3 hover:bg-paper-2 hover:text-ink-1">
                  {c.kind === "voice" ? <Volume2 className="size-3 shrink-0" /> : <Hash className="size-3 shrink-0" />}
                  <span className="min-w-0 flex-1 truncate">{c.name}</span>
                  <button
                    type="button"
                    title="Kanala geri katıl"
                    onClick={() => void rejoinChannelClean(space.id, c.id)}
                    className="grid size-5 place-items-center rounded text-ink-3 hover:bg-paper-3 hover:text-copper"
                  >
                    <RotateCcw className="size-3" />
                  </button>
                </li>
              ))}
            </ul>
          </CollapsibleSection>
        )}
      </div>
    </nav>
  );
}

function VoiceRow({ space, c, active, joined }: { space: SpaceView; c: ChannelView; active: boolean; joined: boolean }) {
  const live = c.voice.length > 0;
  return (
    <li>
      <ContextMenu>
        <ContextMenuTrigger asChild>
          <button
            onClick={() => useApp.getState().select(space.id, c.id)}
            onDoubleClick={() => void joinVoice(space.id, c.id)}
            aria-current={active ? "page" : undefined}
            className={cn(
              "flex h-7 w-full items-center gap-1.5 rounded-md px-2 text-left text-[13px] transition-colors duration-150 hover:bg-paper-2",
              active ? "bg-paper-2 text-ink-1 shadow-[inset_2px_0_0_var(--copper)] hover:bg-paper-2" : "text-ink-2",
            )}
          >
            <Volume2 className={cn("size-3.5 shrink-0", joined ? "text-live" : live ? "text-ink-1" : "text-ink-3")} />
            <span className="min-w-0 flex-1 truncate">{c.name}</span>
            {c.private_roles && <Lock className="size-3 text-ink-3" />}
            {c.unread > 0 && <span className="size-1.5 shrink-0 rounded-full bg-copper" role="img" aria-label="Okunmamış mesajlar" />}
            {live && <span className="num text-[11px] font-medium text-live">{c.voice.length}</span>}
          </button>
        </ContextMenuTrigger>
        <ChannelContextMenuContent space={space} channel={c} />
      </ContextMenu>
      {live && (
        <ul className="mt-0.5 mb-1 ml-3.5 flex flex-col gap-px border-l border-line pl-2">
          {c.voice.map((id) => {
            const m = memberOf(space, id);
            const v = m?.voice;
            const streaming = c.streams.includes(id);
            return (
              <li key={id}>
                <ContextMenu>
                  <ContextMenuTrigger asChild>
                    <button
                      type="button"
                      onClick={(e) => useApp.getState().openProfile(id, space.id, e.currentTarget)}
                      className="flex h-6 w-full items-center gap-1.5 rounded px-1.5 text-left text-xs text-ink-2 transition-colors hover:bg-paper-2 hover:text-ink-1"
                    >
                      <Avatar id={id} name={m?.name ?? "?"} size={16} />
                      <span className="min-w-0 flex-1 truncate">{m?.name ?? "…"}</span>
                      {m && m.conn !== "self" && m.conn !== "none" && (
                        <span
                          className={cn("size-1.5 shrink-0 rounded-full", m.conn === "direct" ? "bg-live" : "bg-warn")}
                          title={m.conn === "direct" ? "Doğrudan bağlı" : "Relay üzerinden bağlı"}
                        />
                      )}
                      {streaming && <MonitorUp className="size-3 shrink-0 text-copper" aria-label="Ekran paylaşıyor" />}
                      {v?.deafened ? (
                        <HeadphoneOff className="size-3 shrink-0 text-danger" aria-label="Sağır" />
                      ) : v?.muted ? (
                        <MicOff className="size-3 shrink-0 text-danger" aria-label="Susturulmuş" />
                      ) : null}
                    </button>
                  </ContextMenuTrigger>
                  <PersonContextMenuContent id={id} space={space} member={m} />
                </ContextMenu>
              </li>
            );
          })}
        </ul>
      )}
    </li>
  );
}

/** Biometric voice strip: live level hairline, active codec quality badge, mute and leave. */
function VoiceStatus() {
  const v = useApp((s) => s.snap!.voice!);
  const me = useApp((s) => s.snap!.me);
  const q = useApp((s) => s.snap!.settings.voice_quality ?? "clear");
  const ptt = useApp((s) => s.snap!.settings.push_to_talk && s.snap!.settings.ptt_key);
  const space = useApp((s) => s.snap!.spaces.find((x) => x.id === v.space));
  const room = space?.channels.find((c) => c.id === v.channel);
  const meter = useMemo(() => levelRef(me.id), [me.id]);
  const small = "size-7 [&_svg]:size-3.5";
  const spaceLabel = space ? spaceDisplayName(space, me.id) : "";
  const kbps = q === "studio" ? "112k" : q === "balanced" ? "48k" : "72k";
  return (
    <div className="enter relative flex items-center gap-1 border-t border-line bg-paper-1/60 py-1.5 pr-1.5 pl-2">
      <button
        onClick={() => space && room && useApp.getState().select(space.id, room.id)}
        className="flex min-w-0 flex-1 items-center gap-2 rounded-md px-1 py-1 text-left hover:bg-paper-2"
        aria-label={`${room?.name ?? "Ses odası"} odasına git`}
      >
        <span className="relative size-2 shrink-0">
          <span className="absolute inset-0 rounded-full bg-live" />
          <span className="absolute inset-0 animate-[pulse-live_2s_ease-in-out_infinite] rounded-full bg-live" />
        </span>
        <span className="flex min-w-0 flex-1 flex-col leading-tight" title={`${room?.name ?? ""} · ${spaceLabel}`}>
          <span className="flex items-center gap-1.5">
            <span className="truncate text-xs font-medium text-live">{room?.name ?? "…"}</span>
            <span className="num rounded bg-paper-3 px-1 font-mono text-[9px] text-ink-3">{kbps}</span>
          </span>
          <span className="truncate text-2xs text-ink-3">{spaceLabel}</span>
        </span>
        {ptt && <Kbd>{ptt.replace(/^Key|^Digit/, "")}</Kbd>}
      </button>
      <IconBtn
        label={v.muted ? "Mikrofonu aç" : "Mikrofonu kapat"}
        shortcut={MUTE_SHORTCUT}
        onClick={toggleMute}
        aria-pressed={v.muted}
        className={cn(small, v.muted && "bg-danger-soft text-danger hover:bg-danger-soft hover:text-danger")}
      >
        {v.muted ? <MicOff /> : <Mic />}
      </IconBtn>
      <IconBtn label="Odadan ayrıl" onClick={leaveVoice} className={cn(small, "hover:bg-danger-soft hover:text-danger")}>
        <PhoneOff />
      </IconBtn>
      <div className="absolute inset-x-3 top-0 h-px overflow-hidden" aria-hidden>
        <div ref={meter} className="h-full origin-left bg-live will-change-transform" style={{ transform: "scaleX(var(--lvl))" }} />
      </div>
    </div>
  );
}

function UserBar() {
  const me = useApp((s) => s.snap!.me);
  const online = useApp((s) => s.snap!.online);
  const activeRelay = useApp((s) => s.snap!.active_relay_only);
  const space = useSpace();
  const relayCount = space?.members.filter((m) => m.conn === "relay").length ?? 0;

  return (
    <div className="flex h-12 shrink-0 items-center gap-1.5 border-t border-line px-2">
      <button
        type="button"
        aria-label="Profilim"
        aria-haspopup="dialog"
        onClick={(e) => useApp.getState().openProfile(me.id, undefined, e.currentTarget)}
        className="flex min-w-0 flex-1 items-center gap-2 rounded-md p-1 text-left hover:bg-paper-2"
      >
        <Avatar id={me.id} name={me.name} size={26} online={online} />
        <span className="min-w-0 flex-1 leading-tight">
          <span className="block truncate text-[13px] font-medium tracking-tight">{me.name}</span>
          <span className="block truncate text-2xs text-ink-3">
            {!online ? "Ağa bağlanılıyor…" : activeRelay ? "Yalnızca Relay" : relayCount > 0 ? `${relayCount} eş relay` : "Doğrudan P2P"}
          </span>
        </span>
      </button>
      {relayCount > 0 && !activeRelay && (
        <Tooltip>
          <TooltipTrigger asChild>
            <button
              type="button"
              onClick={() => useApp.getState().openDialog("app-settings", "privacy")}
              className="rounded-full bg-paper-2 px-1.5 py-0.5 font-mono text-[10px] text-warn hover:bg-paper-3"
            >
              Teşhis
            </button>
          </TooltipTrigger>
          <TooltipContent side="top">Neden relay kullanıldığını gör ve doğrudan bağlantıyı dene</TooltipContent>
        </Tooltip>
      )}
    </div>
  );
}

export { SpaceGlyph };
