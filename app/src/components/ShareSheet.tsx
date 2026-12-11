import { useEffect, useState } from "react";
import { AppWindow, Gauge, LoaderCircle, Monitor, ShieldAlert, Wifi } from "lucide-react";
import { DialogDescription, DialogTitle } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { call, errText, type CaptureSource } from "@/ipc";
import { useApp } from "@/state/store";
import { enableDirectConnection } from "@/lib/relay";
import { cancelShareStart, PRESETS, startShare, usesNativeCapture, type SharePreset, type ShareSurface } from "@/media/share";
import { pickEncoderConfig } from "@/media/codec";

const KEY = "halka.share";

function load(): { surface: ShareSurface; preset: SharePreset } {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? "");
    if ((v.surface === "monitor" || v.surface === "window") && Object.hasOwn(PRESETS, v.preset)) return v;
  } catch {
    /* first use or storage unavailable */
  }
  return { surface: "monitor", preset: "balanced" };
}

const SURFACES: { id: ShareSurface; icon: typeof Monitor; title: string; body: string }[] = [
  { id: "monitor", icon: Monitor, title: "Tüm ekran", body: "Oyunlar ve tam ekran uygulamalar" },
  { id: "window", icon: AppWindow, title: "Tek pencere", body: "Yalnızca seçtiğin uygulama görünür" },
];

export function ShareSheet({ onDone }: { onDone: () => void }) {
  const [choice, setChoice] = useState(load);
  const [sources, setSources] = useState<CaptureSource[]>([]);
  const [source, setSource] = useState<string>();
  const [reload, setReload] = useState(0);
  const [loading, setLoading] = useState(usesNativeCapture);
  const [loadError, setLoadError] = useState<string>();
  const [starting, setStarting] = useState(false);
  const [directBusy, setDirectBusy] = useState(false);
  const [error, setError] = useState<string>();
  const snap = useApp((s) => s.snap!);
  const voice = snap.voice;
  const space = snap.spaces.find((s) => s.id === voice?.space);
  const room = space?.channels.find((c) => c.id === voice?.channel);
  const roomPeers =
    room?.voice
      .map((id) => space?.members.find((m) => m.id === id))
      .filter((m): m is NonNullable<typeof m> => !!m && m.id !== snap.me.id) ?? [];
  const relayBlocked =
    snap.active_relay_only || !!space?.relay_required || (roomPeers.length > 0 && roomPeers.every((m) => m.conn === "relay"));
  const streamTree = snap.settings.stream_tree ?? true;
  const visible = sources.filter((item) => item.kind === choice.surface);
  const selected = visible.find((item) => item.id === source);

  useEffect(() => cancelShareStart, []);
  useEffect(() => {
    if (!usesNativeCapture) return;
    let mounted = true;
    void call("capture_sources").then((items) => {
      if (mounted) setSources(items);
    }).catch((error) => {
      if (mounted) setLoadError(errText(error));
    }).finally(() => {
      if (mounted) setLoading(false);
    });
    return () => { mounted = false; };
  }, [reload]);

  const set = (c: Partial<typeof choice>) => {
    const next = { ...choice, ...c };
    setChoice(next);
    try {
      localStorage.setItem(KEY, JSON.stringify(next));
    } catch {
      /* remembered choice is optional */
    }
  };
  const p = PRESETS[choice.preset];
  // warm the hardware encoder while the user decides, so starting the share doesn't hitch
  useEffect(() => {
    if (!usesNativeCapture && p.height) {
      void pickEncoderConfig(Math.round((p.height * 16) / 9), p.height, p.fps, p.bitrate).catch(() => {});
    }
  }, [p]);

  return (
    <div className="flex max-h-[calc(100dvh-32px)] flex-col gap-4 overflow-y-auto p-4">
      <div className="pr-6">
        <DialogTitle className="text-[14px] font-semibold tracking-tight">Ekranını paylaş</DialogTitle>
        <DialogDescription className="mt-1 text-xs text-ink-3">Paylaşacağın ekranı veya pencereyi ve yayın kalitesini seç.</DialogDescription>
      </div>

      <div role="radiogroup" aria-label="Ne paylaşılacak" className="grid grid-cols-2 gap-2">
        {SURFACES.map(({ id, icon: Icon, title, body }) => (
          <button
            key={id}
            role="radio"
            aria-checked={choice.surface === id}
            disabled={starting}
            onClick={() => { set({ surface: id }); setError(undefined); }}
            className="group flex items-center gap-2 rounded-lg border border-line-2 bg-paper-0 p-2.5 text-left transition-colors duration-150 hover:border-ink-3/40 aria-checked:border-copper/60 aria-checked:bg-copper-soft"
          >
            <Icon className="size-4 shrink-0 text-ink-3 transition-colors group-aria-checked:text-copper" strokeWidth={1.5} />
            <span>
              <span className="block text-[13px] font-medium tracking-tight">{usesNativeCapture ? id === "monitor" ? "Ekranlar" : "Pencereler" : title}</span>
              {!usesNativeCapture && <span className="block text-xs text-ink-3">{body}</span>}
            </span>
          </button>
        ))}
      </div>

      {usesNativeCapture && (
        <div className="flex flex-col gap-2">
          <div className="flex items-center justify-between text-xs">
            <span className="font-medium text-ink-2">Kaynak</span>
            <Button size="sm" variant="ghost" disabled={loading || starting} onClick={() => {
              setLoadError(undefined);
              setError(undefined);
              setLoading(true);
              setReload((value) => value + 1);
            }}>Yenile</Button>
          </div>
          {loading || loadError || visible.length === 0 ? (
            <p className="rounded-md border border-line bg-paper-0 px-3 py-4 text-xs text-ink-3" role="status">
              {loading ? "Kaynaklar yükleniyor…" : loadError ?? (choice.surface === "monitor" ? "Paylaşılabilir ekran bulunamadı." : "Paylaşılabilir açık pencere bulunamadı.")}
            </p>
          ) : (
            <div role="radiogroup" aria-label="Paylaşılacak kaynak" className="grid max-h-48 grid-cols-2 gap-2 overflow-y-auto p-0.5">
              {visible.map((item) => {
                const Icon = item.kind === "monitor" ? Monitor : AppWindow;
                return (
                  <button key={item.id} role="radio" aria-checked={selected?.id === item.id} disabled={starting}
                    title={item.title}
                    className="flex min-w-0 items-center gap-2 rounded-md border border-line-2 bg-paper-0 p-2.5 text-left hover:border-ink-3/40 aria-checked:border-copper/60 aria-checked:bg-copper-soft"
                    onClick={() => { setSource(item.id); setError(undefined); }}>
                    <Icon className="size-4 shrink-0 text-ink-3" />
                    <span className="min-w-0">
                      <span className="block truncate text-xs font-medium">{item.title}</span>
                      {!!item.width && <span className="num block text-2xs text-ink-3">{item.width} × {item.height} · {item.fps} Hz</span>}
                    </span>
                  </button>
                );
              })}
            </div>
          )}
        </div>
      )}

      <div className="flex flex-col gap-1.5">
        <div className="flex items-center justify-between text-xs">
          <span className="font-medium text-ink-2">Kalite</span>
          {!!p.bitrate && (
            <span className="num flex items-center gap-1 text-ink-3">
              <Gauge className="size-3" /> en fazla {(p.bitrate / 1e6).toLocaleString("tr-TR", { maximumFractionDigits: 1 })} Mbps
            </span>
          )}
        </div>
        <div role="radiogroup" aria-label="Kalite" className="grid grid-cols-4 gap-1 rounded-md border border-line-2 bg-paper-0 p-0.5">
          {(Object.keys(PRESETS) as SharePreset[]).map((k) => (
            <button
              key={k}
              role="radio"
              aria-checked={choice.preset === k}
              disabled={starting}
              onClick={() => set({ preset: k })}
              className="flex flex-col items-center rounded-[4px] py-1.5 text-ink-2 transition-colors duration-150 hover:text-ink-1 aria-checked:bg-paper-3 aria-checked:text-ink-1"
            >
              <span className="text-xs font-medium">{PRESETS[k].label}</span>
              <span className="num text-2xs text-ink-3">{PRESETS[k].detail}</span>
            </button>
          ))}
        </div>
        {choice.preset === "maximum" && <p className="text-2xs text-ink-3">Kaynağın çözünürlüğü ve yenileme hızı hedeflenir. Cihaz ve bağlantıya göre kalite ayarlanır.</p>}
      </div>

      <div className="flex items-center justify-between gap-3 rounded-lg border border-line bg-paper-0/70 px-3 py-2">
        <div className="min-w-0">
          <div className="text-xs font-medium text-ink-1">P2P Ağaç Yayın Aktarımı</div>
          <p className="text-[11px] text-ink-3">3+ izleyicide yükleme yükünü doğrudan bağlı eşler arasında dağıtır (4K/yüksek FPS).</p>
        </div>
        <Switch
          checked={streamTree}
          disabled={starting || relayBlocked}
          aria-label="P2P ağaç yayın aktarımı"
          onCheckedChange={(v) => {
            const next = { ...snap.settings, stream_tree: v };
            useApp.setState((s) => (s.snap ? { snap: { ...s.snap, settings: next } } : {}));
            void call("set_settings", { settings: next }).catch((e) => setError(errText(e)));
          }}
        />
      </div>

      {relayBlocked && (
        <div className="space-y-2 rounded-lg border border-warn/40 bg-paper-0 p-3 text-xs">
          <div className="flex items-center gap-1.5 font-semibold text-warn">
            <ShieldAlert className="size-4 shrink-0" />
            <span>Relay bağlantısında ekran paylaşımı devre dışı</span>
          </div>
          <p className="leading-relaxed text-ink-2">
            Aktarma sunucusu (Relay) üzerinden yüksek hızlı video yayını ses paketlerini boğup bağlantıyı koparabilir. Yayın açmak için doğrudan P2P bağlantıya geçmelisin.
          </p>
          <p className="rounded bg-paper-2 px-2 py-1.5 text-[11px] text-warn">
            Güvenlik uyarısı: Doğrudan bağlantı IP adresini odadaki kişilerle paylaşır. Güvendiğin kişilerin olmadığı bir kanaldaysan doğrudan bağlantıya geçmen güvenli değildir.
          </p>
          {space?.relay_required ? (
            <p className="text-[11px] text-ink-3">Bu halka kurucu tarafından “Yalnızca Relay” olarak kilitlendiği için doğrudan bağlanılamaz.</p>
          ) : (
            <Button
              size="sm"
              variant="outline"
              disabled={directBusy}
              onClick={async () => {
                setDirectBusy(true);
                setError(undefined);
                try {
                  const res = await enableDirectConnection();
                  if (res && res.direct_peers === 0) {
                    setError("Doğrudan P2P yolu henüz açılamadı (karşı taraf IP gizliyor veya simetrik NAT arkasında olabilir).");
                  }
                } catch (e) {
                  setError(errText(e));
                } finally {
                  setDirectBusy(false);
                }
              }}
            >
              <Wifi className="size-3.5" /> {directBusy ? "Bağlanılıyor…" : "Güvenlik Duvarı İzni & Doğrudan Bağlan"}
            </Button>
          )}
        </div>
      )}

      {error && <p role="alert" className="text-xs text-danger">{error}</p>}
      <div className="flex items-center justify-end gap-2 border-t border-line pt-3">
        <Button variant="secondary" onClick={() => { cancelShareStart(); onDone(); }}>İptal</Button>
        <Button
          disabled={relayBlocked || starting || (usesNativeCapture && (loading || !!loadError || !selected))}
          aria-busy={starting}
          onClick={async () => {
            setStarting(true);
            setError(undefined);
            try {
              if (await startShare({ ...choice, source: selected?.id })) onDone();
            } catch (error) {
              setError(errText(error));
            } finally {
              setStarting(false);
            }
          }}
        >
          {starting && <LoaderCircle className="size-4 animate-spin" aria-hidden />}
          {starting ? "Başlatılıyor…" : "Paylaşmaya başla"}
        </Button>
      </div>
    </div>
  );
}
