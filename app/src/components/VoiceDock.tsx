import { useEffect, useState } from "react";
import { HeadphoneOff, Headphones, Mic, MicOff, MonitorUp, PhoneOff, ShieldCheck, SlidersHorizontal, Volume2, Wifi } from "lucide-react";
import { call, errText, type AudioStats, type ChannelView, type FirewallStatus, type NetworkDiagnostics, type SpaceView, type VoiceQuality } from "@/ipc";
import { useApp } from "@/state/store";
import { has } from "@/lib/space";
import { joinVoice, leaveVoice, shareScreen, toggleDeafen, toggleMute } from "@/lib/actions";
import { enableDirectConnection, fixFirewallAndReconnect } from "@/lib/relay";
import { relayReasonText } from "@/lib/link";
import { cn } from "@/lib/utils";
import { DEAFEN_SHORTCUT, MUTE_SHORTCUT, QUICK_SHARE_SHORTCUT } from "@/lib/shortcutLabels";
import { usesNativeCapture } from "@/media/share";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { IconBtn } from "./common";

const dockBtn =
  "size-9 rounded-full text-ink-2 transition-[background-color,color,transform] duration-150 hover:bg-paper-4/70 hover:text-ink-1 active:scale-95 disabled:opacity-40 [&_svg]:size-[17px]";

/** Floating glass control dock at the foot of the voice stage. */
export function VoiceDock({ space, channel }: { space: SpaceView; channel: ChannelView }) {
  const v = useApp((s) => s.snap!.voice);
  const settings = useApp((s) => s.snap!.settings);
  const sharing = useApp((s) => s.nativeShare || !!s.localStream);
  const treeStats = useApp((s) => s.snap?.stream_tree_stats ?? null);
  const activeRelayOnly = useApp((s) => s.snap?.active_relay_only ?? false);
  const spatial = settings.spatial_audio;
  const joined = v?.channel === channel.id;
  const q: VoiceQuality = settings.voice_quality ?? "clear";

  const [stats, setStats] = useState<AudioStats | null>(null);
  const [diag, setDiag] = useState<NetworkDiagnostics | null>(null);
  const [fw, setFw] = useState<FirewallStatus | null>(null);
  const [netBusy, setNetBusy] = useState(false);

  const loadAudio = () => void call("audio_stats").then(setStats).catch(() => {});
  const loadNet = () => {
    void call("network_diagnostics").then(setDiag).catch(() => {});
    void call("firewall_status").then(setFw).catch(() => {});
  };

  useEffect(() => {
    if (joined) loadNet();
  }, [joined]);

  const setQuality = (voice_quality: VoiceQuality) => {
    const next = { ...settings, voice_quality };
    useApp.setState((s) => (s.snap ? { snap: { ...s.snap, settings: next } } : {}));
    void call("set_settings", { settings: next }).then(loadAudio).catch((e) => useApp.getState().toast("error", errText(e)));
  };

  if (!joined || !v)
    return (
      <div className="glass enter rounded-full p-1">
        <button
          onClick={() => void joinVoice(space.id, channel.id)}
          disabled={!has(space, "speak")}
          className="flex h-9 items-center gap-2 rounded-full bg-copper px-4 text-[13px] font-medium tracking-tight text-copper-ink transition-[background-color,transform] duration-150 hover:bg-copper-2 active:scale-[0.97] disabled:opacity-40"
        >
          <Volume2 className="size-4" /> {v ? "Bu odaya geç" : "Odaya katıl"}
        </button>
      </div>
    );

  const on = "bg-danger-soft text-danger hover:bg-danger-soft hover:text-danger";
  const roomPeers = channel.voice
    .map((id) => space.members.find((m) => m.id === id))
    .filter((m): m is NonNullable<typeof m> => !!m && m.conn !== "self");
  const roomRelays = roomPeers.filter((m) => m.conn === "relay");
  const relayBlocked =
    activeRelayOnly || space.relay_required || (roomPeers.length > 0 && roomPeers.every((m) => m.conn === "relay"));

  return (
    <div role="toolbar" aria-label="Ses kontrolleri" className="glass enter flex items-center gap-0.5 rounded-full p-1">
      <IconBtn label={v.muted ? "Mikrofonu aç" : "Mikrofonu kapat"} shortcut={MUTE_SHORTCUT} onClick={toggleMute} aria-pressed={v.muted} className={cn(dockBtn, v.muted && on)}>
        {v.muted ? <MicOff /> : <Mic />}
      </IconBtn>
      <IconBtn
        label={`${v.deafened ? "Sesi aç" : "Sağırlaştır"} · uzamsal ses ${spatial ? "açık" : "kapalı"}`}
        shortcut={DEAFEN_SHORTCUT}
        onClick={toggleDeafen}
        aria-pressed={v.deafened}
        className={cn(dockBtn, v.deafened && on)}
      >
        {v.deafened ? <HeadphoneOff /> : <Headphones />}
      </IconBtn>
      <IconBtn
        label={
          sharing
            ? treeStats && treeStats[1] > 0
              ? `Paylaşımı durdur · Ağaç (${treeStats[0]} doğrudan + ${treeStats[1]} aktarım)`
              : "Paylaşımı durdur"
            : relayBlocked
            ? "Relay bağlantısında yayın kapalı — doğrudan bağlanmak için tıkla"
            : "Ekranı paylaş"
        }
        shortcut={usesNativeCapture ? QUICK_SHARE_SHORTCUT : undefined}
        onClick={shareScreen}
        disabled={!has(space, "stream")}
        aria-pressed={sharing}
        className={cn(
          dockBtn,
          sharing && "bg-copper-soft text-copper hover:bg-copper-soft hover:text-copper",
          !sharing && relayBlocked && "text-warn/70 hover:text-warn",
        )}
      >
        <MonitorUp />
      </IconBtn>

      <span className="mx-1 h-5 w-px bg-line-2" aria-hidden />

      {/* Quick Audio Quality Popover */}
      <Popover onOpenChange={(o) => o && loadAudio()}>
        <PopoverTrigger asChild>
          <button
            type="button"
            title="Ses kalitesi ve telemetri"
            className="flex h-8 items-center gap-1 rounded-full px-2.5 font-mono text-[11px] text-ink-2 transition-colors hover:bg-paper-4/70 hover:text-ink-1"
          >
            <SlidersHorizontal className="size-3.5 text-copper" />
            <span className="num">{q === "studio" ? "112k" : q === "balanced" ? "48k" : "72k"}</span>
          </button>
        </PopoverTrigger>
        <PopoverContent side="top" className="glass w-72 space-y-2.5 p-3 text-xs">
          <div className="flex items-center justify-between">
            <span className="font-semibold text-ink-1">Ses Kodek Profili</span>
            {stats && (
              <span className="num font-mono text-[10px] text-ink-3">
                {(stats.input_rate / 1000).toFixed(1)} kHz · {stats.jitter_ms} ms tampon
              </span>
            )}
          </div>
          <div className="grid gap-1">
            {(
              [
                ["balanced", "Dengeli · 48 kbps", "Yüksek paket kaybına dayanıklı VoIP"],
                ["clear", "Net · 72 kbps Fullband", "20 kHz kristal konuşma (varsayılan)"],
                ["studio", "Stüdyo · 112 kbps Audio", "Müzik ve tam dinamik aralık"],
              ] as [VoiceQuality, string, string][]
            ).map(([k, title, desc]) => (
              <button
                key={k}
                type="button"
                onClick={() => setQuality(k)}
                className={cn(
                  "rounded-md border px-2.5 py-1.5 text-left transition-colors",
                  q === k ? "border-copper/60 bg-copper-soft text-ink-1" : "border-line bg-paper-0/60 text-ink-2 hover:border-line-2",
                )}
              >
                <div className="font-medium">{title}</div>
                <div className="text-[10px] text-ink-3">{desc}</div>
              </button>
            ))}
          </div>
          <button
            type="button"
            onClick={() => useApp.getState().openDialog("app-settings", "audio")}
            className="w-full text-center text-[11px] text-copper hover:underline"
          >
            Tüm ses ayarlarını aç →
          </button>
        </PopoverContent>
      </Popover>

      {/* Network & Direct-Connect Diagnostics Popover */}
      <Popover onOpenChange={(o) => o && loadNet()}>
        <PopoverTrigger asChild>
          <button
            type="button"
            title="Bağlantı teşhisi ve doğrudan bağlantı"
            className={cn(
              "flex h-8 items-center gap-1 rounded-full px-2.5 font-mono text-[11px] transition-colors hover:bg-paper-4/70",
              roomRelays.length > 0 ? "text-warn" : "text-live",
            )}
          >
            <Wifi className="size-3.5" />
            <span className="num">{roomRelays.length > 0 ? `${roomRelays.length} Relay` : "Doğrudan"}</span>
          </button>
        </PopoverTrigger>
        <PopoverContent side="top" className="glass w-80 space-y-2.5 p-3 text-xs">
          <div className="font-semibold text-ink-1">Oda Bağlantı Teşhisi</div>
          {roomRelays.length === 0 ? (
            <p className="text-live">Bu odadaki tüm bağlantılar doğrudan P2P üzerinden akıyor.</p>
          ) : (
            <div className="space-y-1.5">
              {roomRelays.map((m) => (
                <div key={m.id} className="rounded-md border border-line bg-paper-0/70 px-2.5 py-1.5">
                  <div className="flex items-center justify-between font-medium text-ink-1">
                    <span>{m.name}</span>
                    <span className="num font-mono text-[10px] text-warn">{m.rtt_ms !== null ? `${m.rtt_ms} ms · Relay` : "Relay"}</span>
                  </div>
                  <div className="mt-0.5 text-[11px] text-ink-3">{relayReasonText(m.relay_reason) ?? "Doğrudan yol kurulamadı"}</div>
                </div>
              ))}
            </div>
          )}
          <div className="flex flex-wrap gap-1.5 pt-1">
            {fw?.supported && !fw.allowed && (
              <Button
                size="sm"
                className="flex-1"
                disabled={netBusy}
                onClick={() => {
                  setNetBusy(true);
                  void fixFirewallAndReconnect()
                    .then((r) => {
                      if (r) setDiag(r);
                      loadNet();
                      useApp
                        .getState()
                        .toast("info", r && r.direct_peers > 0 ? `İzin eklendi · ${r.direct_peers} doğrudan eş` : "Güvenlik duvarı izni eklendi ve yoklandı");
                    })
                    .catch((e) => {
                      useApp.getState().toast("error", errText(e));
                      loadNet();
                    })
                    .finally(() => setNetBusy(false));
                }}
              >
                <ShieldCheck className="size-3.5" /> Güvenlik Duvarı İzni
              </Button>
            )}
            <Button
              size="sm"
              variant="outline"
              className="flex-1"
              disabled={netBusy}
              onClick={() => {
                setNetBusy(true);
                void enableDirectConnection()
                  .then((r) => {
                    if (r) setDiag(r);
                    loadNet();
                  })
                  .catch((e) => useApp.getState().toast("error", errText(e)))
                  .finally(() => setNetBusy(false));
              }}
            >
              <Wifi className="size-3.5" /> {diag?.active_relay_only ? "Doğrudana Geç" : "Doğrudan Bağlan"}
            </Button>
          </div>
          <button
            type="button"
            onClick={() => useApp.getState().openDialog("app-settings", "privacy")}
            className="w-full text-center text-[11px] text-ink-3 hover:text-ink-1"
          >
            Bağlantı politikası ayarları →
          </button>
        </PopoverContent>
      </Popover>

      <span className="mx-1 h-5 w-px bg-line-2" aria-hidden />
      <IconBtn label="Odadan ayrıl" onClick={leaveVoice} className={cn(dockBtn, "text-danger hover:bg-danger hover:text-on-media")}>
        <PhoneOff />
      </IconBtn>
    </div>
  );
}
