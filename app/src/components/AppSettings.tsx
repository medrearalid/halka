import { useEffect, useMemo, useState } from "react";
import { Check, ChevronsUpDown, Keyboard, Mic, RefreshCw, ShieldAlert, ShieldCheck, User, Wifi, X } from "lucide-react";
import { call, errText, type AudioDevices, type AudioStats, type ConnectionMode, type FirewallStatus, type NetworkDiagnostics, type Settings, type VoiceQuality } from "@/ipc";
import { useApp } from "@/state/store";
import { levelRef } from "@/lib/levels";
import { fail, unblockUser } from "@/lib/actions";
import { cn } from "@/lib/utils";
import { DEAFEN_SHORTCUT, MUTE_SHORTCUT, QUICK_SHARE_SHORTCUT, WATCH_FULLSCREEN_SHORTCUT } from "@/lib/shortcutLabels";
import { usesNativeCapture } from "@/media/share";
import { enableDirectConnection, fixFirewallAndReconnect, setConnectionMode } from "@/lib/relay";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { Slider } from "@/components/ui/slider";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Avatar, ConnExplainer, Field, Kbd } from "./common";
import { Group, PaneTitle, Row, SettingsLayout, type Tab } from "./SettingsLayout";
import { AppVersion } from "./UpdatePill";

type TabId = "profile" | "audio" | "shortcuts" | "privacy";
const TABS: Tab<TabId>[] = [
  { id: "profile", label: "Profil", icon: <User /> },
  { id: "audio", label: "Ses ve görüntü", icon: <Mic /> },
  { id: "shortcuts", label: "Kısayollar", icon: <Keyboard /> },
  { id: "privacy", label: "Gizlilik ve ağ", icon: <ShieldCheck /> },
];

function saveSettings(p: Partial<Settings>) {
  const cur = useApp.getState().snap?.settings;
  if (!cur) return;
  const next = { ...cur, ...p };
  // optimistic: reflect immediately, the next snapshot confirms
  useApp.setState((s) => (s.snap ? { snap: { ...s.snap, settings: next } } : {}));
  void call("set_settings", { settings: next }).catch(fail);
}

export function keyLabel(code: string) {
  if (code.startsWith("Key")) return code.slice(3);
  if (code.startsWith("Digit")) return code.slice(5);
  const map: Record<string, string> = { Space: "Boşluk", ShiftLeft: "Sol Shift", ShiftRight: "Sağ Shift", ControlLeft: "Sol Ctrl", AltLeft: "Sol Alt", CapsLock: "Caps Lock", Backquote: "`", Tab: "Tab" };
  return map[code] ?? code;
}

export function AppSettings({ initialTab }: { initialTab?: string }) {
  const [tab, setTab] = useState<TabId>(
    initialTab === "audio" || initialTab === "shortcuts" || initialTab === "privacy" ? initialTab : "profile",
  );
  return (
    <SettingsLayout title="Uygulama ayarları" subtitle="Bu cihaz için" tabs={TABS} tab={tab} setTab={setTab}>
      {tab === "profile" && <Profile />}
      {tab === "audio" && <Audio />}
      {tab === "shortcuts" && <Shortcuts />}
      {tab === "privacy" && <Privacy />}
    </SettingsLayout>
  );
}

function Shortcuts() {
  const fullScreen = useApp((s) => s.snap!.settings.quick_share_full_screen);
  return (
    <>
      <PaneTitle title="Kısayollar" />
      <Group>
        <Row label="Mikrofonu aç/kapat"><Kbd>{MUTE_SHORTCUT}</Kbd></Row>
        <Row label="Sağırlaştırmayı aç/kapat"><Kbd>{DEAFEN_SHORTCUT}</Kbd></Row>
        {usesNativeCapture && (
          <>
            <Row label="Hızlı ekran paylaşımı" desc="Yayını başlatır veya durdurur. Halka arka plandayken de çalışır.">
              <Kbd>{QUICK_SHARE_SHORTCUT}</Kbd>
            </Row>
            <Row label="Tüm ekranı paylaş" desc="Kapalıyken öndeki pencere, açıkken o pencerenin bulunduğu ekran paylaşılır.">
              <Switch checked={fullScreen} onCheckedChange={(value) => saveSettings({ quick_share_full_screen: value })} aria-label="Hızlı paylaşımda tüm ekranı paylaş" />
            </Row>
            <Row label="Yayını tam ekran izle" desc="Ses odandaki yayını öne getirir. Aynı tuşlarla veya Esc ile önceki pencereye dönersin.">
              <Kbd>{WATCH_FULLSCREEN_SHORTCUT}</Kbd>
            </Row>
          </>
        )}
      </Group>
    </>
  );
}

function Profile() {
  const me = useApp((s) => s.snap!.me);
  return (
    <>
      <PaneTitle title="Profil" />
      <Group>
        <div className="flex items-center gap-3 py-3">
          <Avatar id={me.id} name={me.name} size={40} />
          <span className="min-w-0 flex-1 truncate text-sm font-medium">{me.name}</span>
          <Button variant="secondary" onClick={(e) => useApp.getState().openProfile(me.id, undefined, e.currentTarget)}>
            <User /> Profili aç
          </Button>
        </div>
      </Group>
      <AppVersion />
    </>
  );
}

function DevicePicker({ label, value, options, onChange }: { label: string; value: string | null; options: string[]; onChange: (v: string | null) => void }) {
  return (
    <Field label={label}>
      <DropdownMenu>
        <DropdownMenuTrigger className="field flex items-center gap-2 text-left data-[state=open]:border-copper">
          <span className="min-w-0 flex-1 truncate">{value ?? "Sistem varsayılanı"}</span>
          <ChevronsUpDown className="size-3.5 text-ink-3" />
        </DropdownMenuTrigger>
        <DropdownMenuContent align="start" className="w-(--radix-dropdown-menu-trigger-width)">
          {[null, ...options].map((o) => (
            <DropdownMenuItem key={o ?? "_default"} onSelect={() => onChange(o)}>
              <span className="min-w-0 flex-1 truncate">{o ?? "Sistem varsayılanı"}</span>
              {o === value && <Check className="text-copper" />}
            </DropdownMenuItem>
          ))}
        </DropdownMenuContent>
      </DropdownMenu>
    </Field>
  );
}

function Audio() {
  const settings = useApp((s) => s.snap!.settings);
  const statusSounds = useApp((s) => s.statusSounds);
  const meId = useApp((s) => s.snap!.me.id);
  const inVoice = useApp((s) => !!s.snap!.voice);
  const [dev, setDev] = useState<AudioDevices | null>(null);
  const [stats, setStats] = useState<AudioStats | null>(null);
  const [vad, setVad] = useState(settings.vad_threshold);
  const [gainDb, setGainDb] = useState(settings.mic_gain_db ?? 0);
  const [loopback, setLoopback] = useState(false);
  const [capturing, setCapturing] = useState(false);
  const meter = useMemo(() => levelRef(meId), [meId]);

  useEffect(() => {
    call("audio_devices").then(setDev, fail);
  }, []);
  useEffect(() => setVad(settings.vad_threshold), [settings.vad_threshold]);
  useEffect(() => setGainDb(settings.mic_gain_db ?? 0), [settings.mic_gain_db]);

  // Outside a room, run a local mic test so the threshold meter (and optional loopback) is live.
  useEffect(() => {
    if (inVoice) return;
    call("mic_test", { on: true, loopback }).then(() => call("audio_stats").then(setStats).catch(() => {})).catch(() => {});
    return () => void call("mic_test", { on: false }).catch(() => {});
  }, [inVoice, loopback]);

  useEffect(() => {
    if (!inVoice) return;
    call("audio_stats").then(setStats).catch(() => {});
  }, [inVoice, settings.voice_quality, settings.ns_level, settings.auto_gain_control]);

  useEffect(() => {
    if (!capturing) return;
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.code !== "Escape") saveSettings({ ptt_key: e.code });
      setCapturing(false);
    };
    // mouse side buttons are popular PTT keys; the core polls them globally
    const onMouse = (e: MouseEvent) => {
      if (e.button !== 3 && e.button !== 4) return;
      e.preventDefault();
      saveSettings({ ptt_key: e.button === 3 ? "Mouse4" : "Mouse5" });
      setCapturing(false);
    };
    window.addEventListener("keydown", onKey, { capture: true });
    window.addEventListener("mousedown", onMouse, { capture: true });
    return () => {
      window.removeEventListener("keydown", onKey, { capture: true });
      window.removeEventListener("mousedown", onMouse, { capture: true });
    };
  }, [capturing]);

  const setDevices = (input: string | null, output: string | null) => {
    setDev((d) => (d ? { ...d, input, output } : d));
    void call("set_audio_devices", { input, output }).catch(fail);
  };

  return (
    <>
      <PaneTitle title="Ses ve görüntü" />
      <Group title="Aygıtlar">
        <div className="grid grid-cols-2 gap-3 py-3 max-[700px]:grid-cols-1">
          {dev ? (
            <>
              <DevicePicker label="Mikrofon" value={dev.input} options={dev.inputs} onChange={(v) => setDevices(v, dev.output)} />
              <DevicePicker label="Hoparlör / kulaklık" value={dev.output} options={dev.outputs} onChange={(v) => setDevices(dev.input, v)} />
            </>
          ) : (
            [0, 1].map((i) => (
              <div key={i} className="flex flex-col gap-1.5">
                <div className="flex h-4 items-center"><div className="skeleton h-3 w-20" /></div>
                <div className="skeleton h-[30px]" />
              </div>
            ))
          )}
        </div>
      </Group>
      <Group title="Ses efektleri">
        <Row label="Durum sesleri" desc="Bağlantı, ses odası ve susturma değişikliklerinde kısa bir ses çal.">
          <Switch checked={statusSounds} onCheckedChange={useApp.getState().setStatusSounds} aria-label="Durum sesleri" />
        </Row>
      </Group>
      <Group title="Ses kalitesi ve işleme">
        <div className="border-b border-line py-3">
          <div className="mb-2 flex items-center justify-between text-[13px]">
            <div>
              <div className="font-medium text-ink-1">Ses kodek profili</div>
              <p className="text-xs text-ink-3">Tüm profiller 48 kHz kübik yeniden örnekleme ve tam bant (20 kHz) Opus kullanır.</p>
            </div>
            {stats && (
              <span className="num rounded bg-paper-3 px-2 py-0.5 font-mono text-[11px] text-ink-2">
                {Math.round(stats.bitrate_bps / 1000)} kbps · {(stats.input_rate / 1000).toFixed(1)} kHz
              </span>
            )}
          </div>
          <div className="grid grid-cols-3 gap-1.5 rounded-lg bg-paper-0 p-1">
            {(
              [
                ["balanced", "Dengeli", "48 kbps · Düşük bant"],
                ["clear", "Net (Önerilen)", "72 kbps · Fullband"],
                ["studio", "Stüdyo", "112 kbps · Müzik/Yayın"],
              ] as [VoiceQuality, string, string][]
            ).map(([q, title, sub]) => (
              <button
                key={q}
                type="button"
                onClick={() => saveSettings({ voice_quality: q })}
                className={cn(
                  "rounded-md px-2.5 py-2 text-left transition-colors",
                  (settings.voice_quality ?? "clear") === q ? "bg-paper-2 text-ink-1 ring-1 ring-copper/60" : "text-ink-3 hover:bg-paper-2/60 hover:text-ink-1",
                )}
              >
                <div className="text-xs font-medium">{title}</div>
                <div className="num text-[10px] text-ink-3">{sub}</div>
              </button>
            ))}
          </div>
        </div>

        <div className="border-b border-line py-3">
          <div className="mb-2 flex items-center justify-between text-[13px]">
            <div>
              <div className="font-medium text-ink-1">Akıllı gürültü engelleme (RNNoise)</div>
              <p className="text-xs text-ink-3">Doğal mod ses sıcaklığını korur; güçlü mod mekanik klavye ve fanı tamamen keser.</p>
            </div>
          </div>
          <div className="grid grid-cols-3 gap-1.5 rounded-lg bg-paper-0 p-1">
            {(
              [
                [0, "Kapalı"],
                [1, "Doğal (%72)"],
                [2, "Güçlü (%100)"],
              ] as [number, string][]
            ).map(([lvl, label]) => {
              const cur = settings.noise_suppression === false ? 0 : (settings.ns_level ?? 1);
              return (
                <button
                  key={lvl}
                  type="button"
                  onClick={() => saveSettings({ ns_level: lvl, noise_suppression: lvl > 0 })}
                  className={cn(
                    "rounded-md px-2.5 py-1.5 text-center text-xs font-medium transition-colors",
                    cur === lvl ? "bg-paper-2 text-ink-1 ring-1 ring-copper/60" : "text-ink-3 hover:bg-paper-2/60 hover:text-ink-1",
                  )}
                >
                  {label}
                </button>
              );
            })}
          </div>
        </div>

        <Row label="Otomatik ses dengeleme (AGC)" desc="Kısık mikrofonları konuşma seviyesine taşır. Harici ses kartında kapatabilirsin.">
          <Switch checked={settings.auto_gain_control ?? true} onCheckedChange={(v) => saveSettings({ auto_gain_control: v })} aria-label="Otomatik ses dengeleme" />
        </Row>
        <div className="border-b border-line py-3">
          <div className="mb-2 flex items-center justify-between text-[13px]">
            <span>Mikrofon kazancı</span>
            <span className="num font-mono text-xs text-ink-2">{gainDb > 0 ? `+${gainDb.toFixed(1)}` : gainDb.toFixed(1)} dB</span>
          </div>
          <Slider
            min={-12}
            max={12}
            step={0.5}
            value={[gainDb]}
            onValueChange={([v]) => setGainDb(v)}
            onValueCommit={([v]) => saveSettings({ mic_gain_db: v })}
            aria-label="Mikrofon kazancı"
          />
        </div>
        <Row label="Uzamsal ses" desc="Odadakileri çemberde oturdukları yönden duyarsın: soldakini solundan, sağdakini sağından.">
          <Switch checked={settings.spatial_audio} onCheckedChange={(v) => saveSettings({ spatial_audio: v })} aria-label="Uzamsal ses" />
        </Row>
        <Row label="Yankı engelleme" desc="Hoparlör kullanıyorsan açık tut.">
          <Switch checked={settings.echo_cancellation} onCheckedChange={(v) => saveSettings({ echo_cancellation: v })} aria-label="Yankı engelleme" />
        </Row>
        {!inVoice && (
          <Row label="Kendini dinle (Döngü testi)" desc="İşlenmiş ve Opus ile kodlanmış sesini canlı kulaklığından duy.">
            <Switch checked={loopback} onCheckedChange={setLoopback} aria-label="Kendini dinle" />
          </Row>
        )}
      </Group>
      <Group title="Giriş modu">
        <Row label="Bas-konuş" desc="Yalnızca tuşa basılıyken iletilir. Pencere odaktayken çalışır.">
          <Switch checked={settings.push_to_talk} onCheckedChange={(v) => saveSettings({ push_to_talk: v })} aria-label="Bas-konuş" />
        </Row>
        {settings.push_to_talk && (
          <Row label="Bas-konuş tuşu">
            <Button
              variant="outline"
              size="sm"
              data-key-capture={capturing ? "" : undefined}
              onClick={() => setCapturing(true)}
              className={cn("min-w-[120px] font-mono", capturing && "border-copper text-copper")}
            >
              {capturing ? "Bir tuşa bas…" : keyLabel(settings.ptt_key)}
            </Button>
          </Row>
        )}
        <div className={cn("py-3", settings.push_to_talk && "opacity-50")}>
          <div className="mb-2 flex items-center justify-between text-[13px]">
            <span>Konuşma algılama eşiği</span>
            <span className="num text-xs text-ink-3">{Math.round(vad * 100)}%</span>
          </div>
          <div ref={meter} className="relative mb-2 h-2 overflow-hidden rounded-full bg-paper-4">
            <div className="absolute inset-y-0 left-0 w-full origin-left bg-ink-3 will-change-transform" style={{ transform: "scaleX(var(--lvl))" }} />
            <div
              className="absolute inset-y-0 left-0 w-full origin-left bg-live will-change-transform"
              style={{ transform: "scaleX(var(--lvl))", clipPath: `inset(0 0 0 ${vad * 100}%)` }}
            />
            <div className="absolute inset-y-0 w-px bg-ink-1" style={{ left: `${vad * 100}%` }} />
          </div>
          <Slider
            min={0}
            max={1}
            step={0.01}
            value={[vad]}
            disabled={settings.push_to_talk}
            onValueChange={([v]) => setVad(v)}
            onValueCommit={([v]) => saveSettings({ vad_threshold: v })}
            aria-label="Konuşma algılama eşiği"
          />
          <p className="mt-2 text-2xs text-ink-3">
            {inVoice ? "Yeşil kısım eşiği geçen sesin; çizginin sağında kalınca iletilir." : "Canlı seviyeyi görmek için bir ses odasına katıl."}
          </p>
        </div>
      </Group>
    </>
  );
}

function Privacy() {
  const settings = useApp((s) => s.snap!.settings);
  const active = useApp((s) => s.snap!.active_relay_only);
  const [url, setUrl] = useState("");
  const [diag, setDiag] = useState<NetworkDiagnostics | null>(null);
  const [fw, setFw] = useState<FirewallStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [msg, setMsg] = useState<string | null>(null);
  const valid = /^https?:\/\/[^\s]+$/i.test(url.trim()) && !settings.relays.includes(url.trim());
  const mode: ConnectionMode = settings.connection_mode ?? (settings.relay_only ? "relay_only" : "auto");

  const refreshDiag = () => {
    call("network_diagnostics").then(setDiag).catch(() => {});
    call("firewall_status").then(setFw).catch(() => {});
  };
  useEffect(refreshDiag, [active, mode]);

  const handleEnableDirect = async () => {
    setBusy(true);
    setMsg(null);
    try {
      const res = await enableDirectConnection();
      if (res) {
        setDiag(res);
        setMsg(
          res.direct_peers > 0
            ? `Doğrudan bağlantı aktif (${res.direct_peers} doğrudan, ${res.relay_peers} relay).`
            : res.nat_mapping_varies
            ? "Simetrik NAT tespit edildi; bazı eşler için relay gerekebilir."
            : "Doğrudan UDP yolu yeniden yoklandı.",
        );
      }
      refreshDiag();
    } catch (e) {
      setMsg(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const handleFixFw = async () => {
    setBusy(true);
    setMsg(null);
    try {
      const res = await fixFirewallAndReconnect();
      if (res) setDiag(res);
      const fwNow = await call("firewall_status");
      setFw(fwNow);
      setMsg(
        fwNow.allowed
          ? res && res.direct_peers > 0
            ? `Güvenlik duvarı izni eklendi (${res.direct_peers} doğrudan, ${res.relay_peers} relay).`
            : "Windows Güvenlik Duvarı izni eklendi ve doğrudan bağlantı yoklandı."
          : "Güvenlik duvarı izni doğrulanamadı.",
      );
    } catch (e) {
      setMsg(errText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <PaneTitle title="Gizlilik ve ağ" />
      <Group title="Bağlantı politikası">
        <div className="py-3">
          <div className="grid grid-cols-3 gap-1.5 rounded-lg bg-paper-0 p-1">
            {(
              [
                ["auto", "Otomatik", "Önce doğrudan P2P, gerekirse relay"],
                ["direct_only", "Kesin Doğrudan", "Doğrudan P2P öncelikli · düşük gecikme"],
                ["relay_only", "Yalnızca Relay", "IP adresini eşlerden tamamen gizler"],
              ] as [ConnectionMode, string, string][]
            ).map(([m, title, desc]) => (
              <button
                key={m}
                type="button"
                disabled={busy}
                onClick={() => {
                  setBusy(true);
                  setMsg(null);
                  void setConnectionMode(m, false)
                    .then((res) => {
                      if (res) setDiag(res);
                      refreshDiag();
                    })
                    .catch((e) => {
                      setMsg(errText(e));
                      fail(e);
                      refreshDiag();
                    })
                    .finally(() => setBusy(false));
                }}
                className={cn(
                  "rounded-md px-2.5 py-2 text-left transition-colors",
                  mode === m ? "bg-paper-2 text-ink-1 ring-1 ring-copper/60" : "text-ink-3 hover:bg-paper-2/60 hover:text-ink-1",
                )}
              >
                <div className="text-xs font-medium">{title}</div>
                <div className="text-[10px] leading-snug text-ink-3">{desc}</div>
              </button>
            ))}
          </div>
          {settings.relay_only && settings.relay_auto && (
            <p className="mt-2 text-xs text-ink-3">Relay şart bir halka için açıldı; o halkadan ayrılınca kendiliğinden kapanır.</p>
          )}
        </div>
        <Row label="P2P ağaç yayın aktarımı" desc="3+ izleyicide yüksek bitrate yayınları doğrudan bağlı eşler arasında dağıtır (4K/yüksek FPS).">
          <Switch checked={settings.stream_tree ?? true} onCheckedChange={(v) => saveSettings({ stream_tree: v })} aria-label="P2P ağaç yayın aktarımı" />
        </Row>
        <ConnExplainer className="border-b border-line py-2.5" />
      </Group>

      <Group title="Doğrudan bağlantı teşhisi ve güvenlik duvarı">
        <div className="space-y-3 py-3">
          {diag && (
            <div className="grid grid-cols-2 gap-2 rounded-lg border border-line bg-paper-0 p-3 text-xs sm:grid-cols-4">
              <div>
                <div className="text-2xs text-ink-3">Bağlı eşler</div>
                <div className="num mt-0.5 font-medium text-ink-1">
                  <span className="text-live">{diag.direct_peers} doğrudan</span> · <span className="text-warn">{diag.relay_peers} relay</span>
                </div>
              </div>
              <div>
                <div className="text-2xs text-ink-3">NAT türü</div>
                <div className="mt-0.5 font-medium text-ink-1">
                  {diag.nat_mapping_varies === null ? "Ölçülüyor…" : diag.nat_mapping_varies ? "Simetrik NAT (Zor)" : "Koni NAT (Uygun)"}
                </div>
              </div>
              <div>
                <div className="text-2xs text-ink-3">UDP erişimi</div>
                <div className="mt-0.5 font-medium text-ink-1">
                  {diag.udp_v4 === null ? "…" : diag.udp_v4 ? "IPv4 Açık" : "IPv4 Kapalı"}
                  {diag.udp_v6 ? " · IPv6" : ""}
                </div>
              </div>
              <div>
                <div className="text-2xs text-ink-3">Güvenlik duvarı</div>
                <div className={cn("mt-0.5 flex items-center gap-1 font-medium", fw?.allowed ? "text-live" : "text-warn")}>
                  {fw?.allowed ? <ShieldCheck className="size-3.5" /> : <ShieldAlert className="size-3.5" />}
                  <span>{!fw ? "…" : !fw.supported ? "Sistem varsayılanı" : fw.allowed ? "İzinli" : "Kural eksik"}</span>
                </div>
              </div>
            </div>
          )}

          <div className="flex flex-wrap items-center gap-2">
            {fw?.supported && !fw.allowed && (
              <Button size="sm" variant="default" disabled={busy} onClick={() => void handleFixFw()}>
                <ShieldCheck className="size-3.5" /> Güvenlik duvarı izni ver
              </Button>
            )}
            <Button size="sm" variant={active ? "default" : "outline"} disabled={busy} onClick={() => void handleEnableDirect()}>
              <Wifi className="size-3.5" /> {active ? "Doğrudan bağlantıya geç" : "Doğrudan bağlantıyı yeniden dene"}
            </Button>
            <Button size="sm" variant="ghost" disabled={busy} onClick={refreshDiag}>
              <RefreshCw className="size-3.5" /> Yenile
            </Button>
          </div>
          {msg && <p className="text-xs text-ink-2">{msg}</p>}
        </div>
      </Group>

      <Group title="Özel relay’ler">
        <div className="py-3">
          <p className="mb-3 text-xs text-ink-3">
            Boş bırakırsan yerleşik herkese açık relay’ler kullanılır. <span className="text-warn">Değişiklikler yeniden başlatınca geçerli olur.</span>
          </p>
          {settings.relays.length > 0 && (
            <ul className="mb-3 rounded-md border border-line">
              {settings.relays.map((r) => (
                <li key={r} className="flex h-8 items-center gap-2 border-b border-line pr-1 pl-2.5 last:border-b-0">
                  <span className="min-w-0 flex-1 truncate font-mono text-xs" data-selectable>
                    {r}
                  </span>
                  <button aria-label="Kaldır" onClick={() => saveSettings({ relays: settings.relays.filter((x) => x !== r) })} className="grid size-6 place-items-center rounded text-ink-3 hover:bg-paper-3 hover:text-danger">
                    <X className="size-3.5" />
                  </button>
                </li>
              ))}
            </ul>
          )}
          <form
            className="flex gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              if (!valid) return;
              saveSettings({ relays: [...settings.relays, url.trim()] });
              setUrl("");
            }}
          >
            <input className="field font-mono text-xs" placeholder="https://relay.ornek.net" value={url} onChange={(e) => setUrl(e.target.value)} aria-label="Relay adresi" />
            <Button type="submit" variant="secondary" disabled={!valid}>
              Ekle
            </Button>
          </form>
        </div>
      </Group>

      <BlockedGroup />
    </>
  );
}

function BlockedGroup() {
  const blocked = useApp((s) => s.snap!.blocked);
  return (
    <Group title={`Engellenen kullanıcılar (${blocked.length})`}>
      <div className="py-3">
        {blocked.length === 0 ? (
          <p className="text-xs text-ink-3">Engellenmiş kimse yok. Bir kullanıcıyı engellediğinde sesi, yayını ve arkadaşlık/DM istekleri kesilir.</p>
        ) : (
          <ul className="rounded-md border border-line">
            {blocked.map((b) => (
              <li key={b.id} className="flex h-9 items-center gap-2 border-b border-line px-2.5 last:border-b-0">
                <div className="min-w-0 flex-1">
                  <div className="truncate text-xs font-medium text-ink-1">{b.name}</div>
                  <div className="font-mono text-[10px] text-ink-3">{b.code}</div>
                </div>
                <Button size="xs" variant="secondary" onClick={() => void unblockUser(b.id)}>
                  Engeli kaldır
                </Button>
              </li>
            ))}
          </ul>
        )}
      </div>
    </Group>
  );
}
