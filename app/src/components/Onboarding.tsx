import { useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowLeft,
  ArrowRight,
  ChevronRight,
  MessageCircle,
  Pencil,
  Plus,
  Radio,
  RefreshCw,
  Search,
  Settings,
  ShieldAlert,
  ShieldCheck,
  SlidersHorizontal,
  Ticket,
  Users,
  Volume2,
  VolumeX,
  Wifi,
} from "lucide-react";
import {
  call,
  errText,
  type ConnectionMode,
  type FirewallStatus,
  type Id,
  type NetworkDiagnostics,
  type SpaceView,
  type VoiceQuality,
} from "@/ipc";
import { useApp } from "@/state/store";
import { spaceDisplayName } from "@/lib/space";
import { playStatusSound } from "@/lib/statusSounds";
import { enableDirectConnection, fixFirewallAndReconnect, setConnectionMode } from "@/lib/relay";
import { joinVoice } from "@/lib/actions";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Avatar, RelayMark, RingMark } from "./common";
import { CreateSpaceForm, JoinForm, useSubmit } from "./forms";
import { WelcomeField } from "./WelcomeField";
import "./welcome.css";

function Signature() {
  const [text, setText] = useState("HALKA");
  const timer = useRef(0);
  useEffect(() => {
    const reset = () => {
      clearInterval(timer.current);
      setText("HALKA");
    };
    document.addEventListener("visibilitychange", reset);
    return () => {
      clearInterval(timer.current);
      document.removeEventListener("visibilitychange", reset);
    };
  }, []);
  function scramble() {
    if (matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    clearInterval(timer.current);
    const frames = ["∩Λ⋮Κ∆", "HΛ∥Κ∆", "HA∟Κ∆", "HALK∆", "HALKA"];
    let i = 0;
    setText(frames[i]);
    timer.current = window.setInterval(() => {
      setText(frames[++i]);
      if (i === frames.length - 1) clearInterval(timer.current);
    }, 48);
  }
  return (
    <span className="welcome-sign" onPointerEnter={scramble}>
      <RingMark size={22} className="text-copper" />
      <span className="sr-only">Halka</span>
      <span aria-hidden>{text}</span>
    </span>
  );
}

function NetworkCapsule() {
  const active = useApp((s) => s.snap!.active_relay_only);
  const settings = useApp((s) => s.snap!.settings);
  const online = useApp((s) => s.snap!.online);
  const mode: ConnectionMode = settings.connection_mode ?? (settings.relay_only ? "relay_only" : "auto");
  const [diag, setDiag] = useState<NetworkDiagnostics | null>(null);
  const [fw, setFw] = useState<FirewallStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [statusMsg, setStatusMsg] = useState<{ kind: "ok" | "err"; text: string } | null>(null);

  const load = () => {
    call("network_diagnostics").then(setDiag).catch(() => {});
    call("firewall_status").then(setFw).catch(() => {});
  };
  useEffect(load, [active, mode]);

  const modeLabel = active ? "Yalnızca Relay" : mode === "direct_only" ? "Kesin Doğrudan" : "Doğrudan + Relay";
  const fwWarn = !active && fw?.supported && !fw.allowed;

  return (
    <Popover onOpenChange={(o) => o && load()}>
      <PopoverTrigger asChild>
        <button
          type="button"
          className={cn(
            "flex h-8 items-center gap-2 rounded-full border px-3 text-xs transition-colors",
            active
              ? "border-live/35 bg-live-soft text-live"
              : fwWarn
              ? "border-warn/40 bg-paper-2 text-warn hover:border-warn"
              : "border-line bg-paper-0/80 text-ink-2 hover:border-line-2 hover:text-ink-1",
          )}
        >
          <span className={cn("size-1.5 rounded-full", online ? (active ? "bg-live" : fwWarn ? "bg-warn" : "bg-live") : "bg-ink-3")} />
          <span className="font-medium">{modeLabel}</span>
          {diag && !active && (
            <span className="num text-2xs text-ink-3">
              · {diag.direct_peers}D / {diag.relay_peers}R
            </span>
          )}
          {fwWarn && <ShieldAlert className="size-3.5 text-warn" />}
        </button>
      </PopoverTrigger>
      <PopoverContent align="end" className="glass w-80 space-y-3 p-3.5 text-xs">
        <div className="flex items-center justify-between">
          <span className="font-semibold text-ink-1">Bağlantı ve Güvenlik Duvarı</span>
          <button type="button" onClick={load} className="text-ink-3 hover:text-ink-1" aria-label="Yenile">
            <RefreshCw className="size-3.5" />
          </button>
        </div>
        <div className="grid grid-cols-3 gap-1 rounded-md bg-paper-0 p-1">
          {(
            [
              ["auto", "Otomatik"],
              ["direct_only", "Doğrudan"],
              ["relay_only", "Relay"],
            ] as [ConnectionMode, string][]
          ).map(([m, label]) => (
            <button
              key={m}
              type="button"
              disabled={busy}
              onClick={() => {
                setBusy(true);
                setStatusMsg(null);
                void setConnectionMode(m, false)
                  .then((res) => {
                    if (res) {
                      setDiag(res);
                      if (m === "direct_only" && res.direct_peers > 0) {
                        setStatusMsg({ kind: "ok", text: `Doğrudan bağlantı kuruldu (${res.direct_peers} eş).` });
                      }
                    }
                    load();
                  })
                  .catch((e) => {
                    const text = errText(e);
                    setStatusMsg({ kind: "err", text });
                    useApp.getState().toast("error", text);
                    load();
                  })
                  .finally(() => setBusy(false));
              }}
              className={cn(
                "rounded py-1 font-medium transition-colors",
                mode === m ? "bg-paper-2 text-ink-1 ring-1 ring-copper/60" : "text-ink-3 hover:text-ink-1",
              )}
            >
              {label}
            </button>
          ))}
        </div>
        {diag && (
          <div className="grid grid-cols-2 gap-2 rounded-md border border-line bg-paper-0/70 p-2.5 text-[11px]">
            <div>
              <div className="text-ink-3">NAT Tipi</div>
              <div className="font-medium text-ink-1">
                {diag.nat_mapping_varies === null ? "Ölçülüyor…" : diag.nat_mapping_varies ? "Simetrik NAT" : "Koni NAT"}
              </div>
            </div>
            <div>
              <div className="text-ink-3">Güvenlik Duvarı</div>
              <div className={cn("font-medium", fw?.allowed ? "text-live" : "text-warn")}>
                {!fw ? "…" : !fw.supported ? "Sistem" : fw.allowed ? "İzinli" : "Kural eksik"}
              </div>
            </div>
          </div>
        )}
        <div className="flex flex-wrap gap-1.5">
          {fw?.supported && !fw.allowed && (
            <Button
              size="sm"
              className="flex-1"
              disabled={busy}
              onClick={() => {
                setBusy(true);
                setStatusMsg(null);
                void fixFirewallAndReconnect()
                  .then((res) => {
                    if (res) setDiag(res);
                    load();
                    const text = res && res.direct_peers > 0
                      ? `Güvenlik duvarı izni eklendi · ${res.direct_peers} doğrudan eş.`
                      : "Güvenlik duvarı izni eklendi ve doğrudan bağlantı yoklandı.";
                    setStatusMsg({ kind: "ok", text });
                    useApp.getState().toast("info", text);
                  })
                  .catch((e) => {
                    const text = errText(e);
                    setStatusMsg({ kind: "err", text });
                    useApp.getState().toast("error", text);
                    load();
                  })
                  .finally(() => setBusy(false));
              }}
            >
              <ShieldCheck className="size-3.5" /> İzin Ekle
            </Button>
          )}
          <Button
            size="sm"
            variant="outline"
            className="flex-1"
            disabled={busy}
            onClick={() => {
              setBusy(true);
              setStatusMsg(null);
              void enableDirectConnection()
                .then((res) => {
                  if (res) {
                    setDiag(res);
                    setStatusMsg({
                      kind: "ok",
                      text:
                        res.direct_peers > 0
                          ? `Doğrudan bağlantı aktif (${res.direct_peers} doğrudan, ${res.relay_peers} relay).`
                          : "Doğrudan UDP yolu yeniden yoklandı.",
                    });
                  }
                  load();
                })
                .catch((e) => {
                  const text = errText(e);
                  setStatusMsg({ kind: "err", text });
                  useApp.getState().toast("error", text);
                  load();
                })
                .finally(() => setBusy(false));
            }}
          >
            <Wifi className="size-3.5" /> {active ? "Doğrudana Geç" : "Yeniden Dene"}
          </Button>
        </div>
        {statusMsg && (
          <p className={cn("text-[11px] leading-snug", statusMsg.kind === "err" ? "text-danger" : "text-live")}>
            {statusMsg.text}
          </p>
        )}
      </PopoverContent>
    </Popover>
  );
}

function VoiceQualityPill() {
  const settings = useApp((s) => s.snap!.settings);
  const q: VoiceQuality = settings.voice_quality ?? "clear";
  const label = q === "studio" ? "112 kbps · Stüdyo" : q === "balanced" ? "48 kbps · Dengeli" : "72 kbps · Fullband";
  const next: Record<VoiceQuality, VoiceQuality> = { balanced: "clear", clear: "studio", studio: "balanced" };
  const pick = (voice_quality: VoiceQuality) => {
    const updated = { ...settings, voice_quality };
    useApp.setState((s) => (s.snap ? { snap: { ...s.snap, settings: updated } } : {}));
    void call("set_settings", { settings: updated }).catch((e) => useApp.getState().toast("error", errText(e)));
  };
  return (
    <button
      type="button"
      title="Ses kalitesi profilini değiştir"
      onClick={() => pick(next[q])}
      className="flex h-8 items-center gap-1.5 rounded-full border border-line bg-paper-0/80 px-2.5 font-mono text-[11px] text-ink-2 transition-colors hover:border-copper/60 hover:text-ink-1"
    >
      <SlidersHorizontal className="size-3 text-copper" />
      <span className="num">{label}</span>
    </button>
  );
}

function NameForm({ initial, done, cancel }: { initial: string; done(): void; cancel?: () => void }) {
  const [name, setName] = useState(initial);
  const { busy, error, run } = useSubmit(() => call("set_name", { name: name.trim() }), done);
  return (
    <form
      className="grid max-w-sm gap-2"
      onSubmit={(event) => {
        event.preventDefault();
        if (name.trim()) void run();
      }}
    >
      <label htmlFor="welcome-name" className="text-sm text-ink-2">
        Arkadaşların seni nasıl görsün?
      </label>
      <input
        id="welcome-name"
        className="field"
        autoFocus
        maxLength={32}
        placeholder="Adın"
        value={name}
        onChange={(e) => setName(e.target.value)}
      />
      {error && (
        <p role="alert" className="text-danger">
          {error}
        </p>
      )}
      <div className="flex gap-2">
        <Button disabled={busy || !name.trim()}>
          {initial ? "Kaydet" : "Devam"} <ArrowRight />
        </Button>
        {cancel && (
          <Button type="button" variant="ghost" onClick={cancel}>
            Vazgeç
          </Button>
        )}
      </div>
    </form>
  );
}

function PortalCard({ space, meId, isLast, onEnter }: { space: SpaceView; meId: Id; isLast: boolean; onEnter: (id: Id) => void }) {
  const title = spaceDisplayName(space, meId);
  const unread = space.channels.reduce((n, c) => n + c.unread, 0);
  const voiceUsers = space.channels.flatMap((c) => c.voice);
  const directCount = space.members.filter((m) => m.conn === "direct").length;
  const relayCount = space.members.filter((m) => m.conn === "relay").length;

  return (
    <button
      onClick={() => onEnter(space.id)}
      className={cn(
        "group relative flex flex-col justify-between gap-3 rounded-xl border p-3.5 text-left transition-all duration-150",
        isLast
          ? "border-copper/45 bg-paper-2/75 hover:border-copper hover:bg-paper-2"
          : "border-line bg-paper-0/80 hover:border-line-2 hover:bg-paper-2/80",
      )}
    >
      <div className="flex items-start justify-between gap-2">
        <div className="flex min-w-0 items-center gap-2.5">
          <span
            className={cn(
              "grid size-9 shrink-0 place-items-center rounded-lg border",
              space.is_dm ? "border-copper/35 bg-copper-soft text-copper" : "border-line bg-paper-2 text-ink-2",
            )}
          >
            {space.is_dm ? <MessageCircle className="size-4" /> : <RingMark size={17} />}
          </span>
          <div className="min-w-0">
            <div className="flex items-center gap-1.5">
              <span className="truncate text-[13px] font-semibold tracking-tight text-ink-1">{title}</span>
              {space.relay_required && <RelayMark />}
            </div>
            <div className="mt-0.5 flex items-center gap-2 text-[11px] text-ink-3">
              <span className="inline-flex items-center gap-1">
                <Users className="size-3" /> {space.members.length}
              </span>
              {(directCount > 0 || relayCount > 0) && (
                <span className="num font-mono text-[10px]">
                  {directCount > 0 && <span className="text-live">{directCount}D</span>}
                  {directCount > 0 && relayCount > 0 && " · "}
                  {relayCount > 0 && <span className="text-warn">{relayCount}R</span>}
                </span>
              )}
            </div>
          </div>
        </div>
        <div className="flex items-center gap-1.5">
          {unread > 0 && (
            <span className="num rounded-full bg-copper px-1.5 py-0.5 text-[10px] font-semibold text-copper-ink">
              {unread > 99 ? "99+" : unread}
            </span>
          )}
          <ChevronRight className="size-4 text-ink-3 transition-transform duration-150 group-hover:translate-x-0.5 group-hover:text-ink-1" />
        </div>
      </div>

      <div className="flex items-center justify-between gap-2 border-t border-line pt-2 text-[11px]">
        {voiceUsers.length > 0 ? (
          <div className="flex items-center gap-2 text-live">
            <span className="flex -space-x-1.5">
              {voiceUsers.slice(0, 4).map((id) => {
                const m = space.members.find((x) => x.id === id);
                return <Avatar key={id} id={id} name={m?.name ?? "?"} size={18} className="ring-2 ring-paper-1" />;
              })}
            </span>
            <span className="num font-medium">{voiceUsers.length} kişi seste</span>
          </div>
        ) : (
          <span className="text-ink-3">{space.is_dm ? "Özel sohbet" : `${space.channels.length} kanal`}</span>
        )}
        {isLast && <span className="font-mono text-[10px] tracking-wider text-copper uppercase">Son açık</span>}
      </div>
    </button>
  );
}

export function Onboarding() {
  const { me, spaces } = useApp((s) => s.snap!);
  const lastId = useApp((s) => s.space);
  const sounds = useApp((s) => s.statusSounds);
  const [step, setStep] = useState<"choose" | "name" | "create" | "join">("choose");
  const [filter, setFilter] = useState<"all" | "spaces" | "dms">("all");
  const [search, setSearch] = useState("");
  const [quickCode, setQuickCode] = useState("");
  const [joinBusy, setJoinBusy] = useState(false);
  const [dmBusy, setDmBusy] = useState(false);
  const needsName = !me.name.trim() || me.name === "Anonim";

  const { regular, dms, liveRooms } = useMemo(() => {
    const reg: SpaceView[] = [];
    const dm: SpaceView[] = [];
    const live: { space: SpaceView; channelId: Id; channelName: string; count: number; names: string[] }[] = [];
    for (const s of spaces) {
      (s.is_dm ? dm : reg).push(s);
      for (const c of s.channels) {
        if (c.kind === "voice" && c.voice.length > 0) {
          live.push({
            space: s,
            channelId: c.id,
            channelName: c.name,
            count: c.voice.length,
            names: c.voice.map((id) => s.members.find((m) => m.id === id)?.name ?? "?"),
          });
        }
      }
    }
    return { regular: reg, dms: dm, liveRooms: live };
  }, [spaces]);

  const visibleSpaces = useMemo(() => {
    const base = filter === "spaces" ? regular : filter === "dms" ? dms : spaces;
    const q = search.trim().toLowerCase();
    const filtered = q ? base.filter((s) => spaceDisplayName(s, me.id).toLowerCase().includes(q)) : base;
    return [...filtered].sort((a, b) => (a.id === lastId ? -1 : b.id === lastId ? 1 : 0));
  }, [filter, regular, dms, spaces, lastId, search, me.id]);

  const cue = () => {
    if (useApp.getState().statusSounds) void playStatusSound("join");
  };
  function enter(id: Id, channel?: Id) {
    cue();
    useApp.getState().select(id, channel);
  }
  async function startDm() {
    if (dmBusy) return;
    setDmBusy(true);
    try {
      const id = await call("create_dm", { name: "Özel Sohbet", relayRequired: false });
      cue();
      useApp.getState().select(id);
    } catch (e) {
      useApp.getState().toast("error", errText(e));
    } finally {
      setDmBusy(false);
    }
  }
  async function quickJoin(e: React.FormEvent) {
    e.preventDefault();
    const code = quickCode.trim();
    if (!code || joinBusy) return;
    setJoinBusy(true);
    try {
      const id = await call("join_space", { code });
      setQuickCode("");
      cue();
      useApp.getState().select(id);
    } catch (err) {
      useApp.getState().toast("error", errText(err));
    } finally {
      setJoinBusy(false);
    }
  }

  return (
    <main className="welcome">
      <div className="welcome-scenery" aria-hidden="true">
        <div className="welcome-grid-bg" />
        <WelcomeField />
      </div>

      <div className="welcome-scroll">
        <header className="welcome-tools">
          <Signature />
          <div className="flex flex-wrap items-center gap-2">
            <VoiceQualityPill />
            <NetworkCapsule />
            <Button
              variant="ghost"
              size="icon"
              aria-label="Durum sesleri"
              title={sounds ? "Durum seslerini kapat" : "Durum seslerini aç"}
              aria-pressed={sounds}
              onClick={() => useApp.getState().setStatusSounds(!sounds)}
            >
              {sounds ? <Volume2 /> : <VolumeX />}
            </Button>
            <Button variant="ghost" size="icon" aria-label="Ayarlar" onClick={() => useApp.getState().openDialog("app-settings")}>
              <Settings />
            </Button>
          </div>
        </header>

        <section className="welcome-content">
          <div className="flex flex-wrap items-end justify-between gap-4">
            <div>
              <h1>
                {needsName ? (
                  "Halka’ya hoş geldin"
                ) : (
                  <>
                    Komuta Merkezi, <strong>{me.name}</strong>
                    <Button className="welcome-edit" variant="ghost" size="icon" aria-label="Adını düzenle" onClick={() => setStep("name")}>
                      <Pencil />
                    </Button>
                  </>
                )}
              </h1>
              <p className="text-[13px] text-ink-3">72 kbps Fullband eşler arası ses · şeffaf bağlantı teşhisi · özel ve grup sohbetler.</p>
            </div>
            {step === "choose" && spaces.length > 3 && (
              <div className="relative w-56">
                <Search className="pointer-events-none absolute top-2 left-2.5 size-3.5 text-ink-3" />
                <input
                  value={search}
                  onChange={(e) => setSearch(e.target.value)}
                  placeholder="Alan veya kişi ara…"
                  className="h-8 w-full rounded-full border border-line bg-paper-0/80 pr-3 pl-8 text-xs text-ink-1 placeholder:text-ink-3 focus:border-copper focus:outline-none"
                />
              </div>
            )}
          </div>

          <div className="enter mt-6" key={needsName ? "first" : step}>
            {needsName || step === "name" ? (
              <div className="rounded-xl border border-line bg-paper-0/85 p-5">
                <NameForm
                  initial={needsName ? "" : me.name}
                  done={() => setStep("choose")}
                  cancel={needsName ? undefined : () => setStep("choose")}
                />
              </div>
            ) : step !== "choose" ? (
              <div className="grid max-w-md gap-3 rounded-xl border border-line bg-paper-0/90 p-5">
                <Button variant="ghost" size="sm" className="w-fit" onClick={() => setStep("choose")}>
                  <ArrowLeft /> Geri
                </Button>
                <h2 className="text-base font-semibold tracking-tight">{step === "create" ? "Yeni halka oluştur" : "Davet koduyla katıl"}</h2>
                {step === "create" ? <CreateSpaceForm autoFocus onDone={cue} /> : <JoinForm autoFocus onDone={cue} />}
              </div>
            ) : (
              <div className="space-y-6">
                {liveRooms.length > 0 && (
                  <section aria-label="Canlı ses odaları">
                    <div className="mb-2 flex items-center gap-2">
                      <Radio className="size-3.5 text-live" />
                      <h2 className="welcome-label">Şu An Aktif Odalar</h2>
                    </div>
                    <div className="flex flex-wrap gap-2">
                      {liveRooms.map((r) => (
                        <button
                          key={r.channelId}
                          onClick={() => {
                            enter(r.space.id, r.channelId);
                            void joinVoice(r.space.id, r.channelId);
                          }}
                          className="glass flex items-center gap-2.5 rounded-full py-1.5 pr-3.5 pl-2.5 text-left transition-colors hover:border-live/60"
                        >
                          <span className="relative size-2">
                            <span className="absolute inset-0 rounded-full bg-live" />
                            <span className="absolute inset-0 animate-[pulse-live_2s_ease-in-out_infinite] rounded-full bg-live" />
                          </span>
                          <span className="text-xs font-medium text-ink-1">
                            {spaceDisplayName(r.space, me.id)} · <span className="text-live">{r.channelName}</span>
                          </span>
                          <span className="num text-[11px] text-ink-3">{r.names.slice(0, 3).join(", ")}</span>
                        </button>
                      ))}
                    </div>
                  </section>
                )}

                <section>
                  <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
                    <h2 className="welcome-label">Portallar</h2>
                    {spaces.length > 0 && (
                      <div className="flex items-center gap-1 rounded-full border border-line bg-paper-0/80 p-0.5 text-[11px]">
                        {(
                          [
                            ["all", `Tümü (${spaces.length})`],
                            ["spaces", `Halkalar (${regular.length})`],
                            ["dms", `Özel (${dms.length})`],
                          ] as const
                        ).map(([k, label]) => (
                          <button
                            key={k}
                            onClick={() => setFilter(k)}
                            className={cn(
                              "rounded-full px-3 py-1 transition-colors",
                              filter === k ? "bg-paper-2 font-medium text-ink-1" : "text-ink-3 hover:text-ink-1",
                            )}
                          >
                            {label}
                          </button>
                        ))}
                      </div>
                    )}
                  </div>

                  {visibleSpaces.length === 0 ? (
                    <div className="rounded-xl border border-dashed border-line-2 bg-paper-0/60 px-6 py-12 text-center text-xs text-ink-3">
                      {spaces.length === 0
                        ? "Henüz bir halkaya veya özel sohbete katılmadın. Aşağıdaki komuta çubuğundan hemen başlatabilirsin."
                        : "Eşleşen bir alan bulunamadı."}
                    </div>
                  ) : (
                    <div className="grid grid-cols-[repeat(auto-fill,minmax(250px,1fr))] gap-3">
                      {visibleSpaces.map((s) => (
                        <PortalCard key={s.id} space={s} meId={me.id} isLast={s.id === lastId} onEnter={(id) => enter(id)} />
                      ))}
                    </div>
                  )}
                </section>
              </div>
            )}
          </div>
        </section>
      </div>

      {!needsName && step === "choose" && (
        <div className="welcome-dock">
          <div className="glass flex flex-wrap items-center gap-2 rounded-2xl p-2 sm:flex-nowrap sm:rounded-full">
            <form onSubmit={(e) => void quickJoin(e)} className="flex min-w-0 flex-1 items-center gap-1.5 pl-2">
              <Ticket className="size-4 shrink-0 text-ink-3" />
              <input
                value={quickCode}
                onChange={(e) => setQuickCode(e.target.value)}
                placeholder="Davet kodu yapıştır ve katıl…"
                className="h-8 min-w-0 flex-1 bg-transparent text-xs text-ink-1 placeholder:text-ink-3 focus:outline-none"
              />
              {quickCode.trim() && (
                <Button size="sm" type="submit" disabled={joinBusy} className="rounded-full">
                  {joinBusy ? "Katılınıyor…" : "Katıl"}
                </Button>
              )}
            </form>
            <div className="flex items-center gap-1.5">
              <Button size="sm" variant="outline" className="rounded-full" disabled={dmBusy} onClick={() => void startDm()}>
                <MessageCircle className="size-3.5" /> {dmBusy ? "…" : "Özel Sohbet"}
              </Button>
              <Button size="sm" className="rounded-full" onClick={() => setStep("create")}>
                <Plus className="size-3.5" /> Yeni Halka
              </Button>
            </div>
          </div>
        </div>
      )}
    </main>
  );
}
