import { useMemo, useState } from "react";
import { Check, Copy, UserPlus } from "lucide-react";
import { call, type Id } from "@/ipc";
import { useApp } from "@/state/store";
import { useSpace } from "@/lib/space";
import { copy, invitePeerToSpace } from "@/lib/actions";
import { Button } from "@/components/ui/button";
import { Avatar, Field, Segmented } from "./common";
import { useSubmit } from "./forms";

const EXPIRY = [
  { value: 3_600_000, label: "1 saat" },
  { value: 86_400_000, label: "1 gün" },
  { value: 7 * 86_400_000, label: "7 gün" },
  { value: 0, label: "Süresiz" },
];
const USES = [
  { value: 1, label: "1 kişi" },
  { value: 5, label: "5" },
  { value: 25, label: "25" },
  { value: 0, label: "Sınırsız" },
];

export function InviteCreator({ compact }: { compact?: boolean }) {
  const space = useSpace();
  const snap = useApp((s) => s.snap!);
  const [expiry, setExpiry] = useState(7 * 86_400_000);
  const [uses, setUses] = useState(0);
  const [code, setCode] = useState<string | null>(null);
  const [invited, setInvited] = useState<Record<Id, boolean>>({});
  const [q, setQ] = useState("");
  const { busy, error, run } = useSubmit(
    () => call("create_invite", { space: space!.id, expiresInMs: expiry || null, maxUses: uses || null }),
    (c) => {
      setCode(c);
      void copy(c, "Davet kodu kopyalandı");
    },
  );

  const candidates = useMemo(() => {
    if (!space) return [];
    const members = new Set(space.members.map((m) => m.id));
    const blocked = new Set(snap.blocked.map((b) => b.id));
    const map = new Map<Id, { id: Id; name: string; online: boolean; sub: string }>();
    for (const f of snap.friends) {
      if (f.status === "accepted" && !members.has(f.id) && !blocked.has(f.id)) {
        map.set(f.id, { id: f.id, name: f.name, online: f.online, sub: f.online ? "Arkadaş · Çevrimiçi" : "Arkadaş" });
      }
    }
    for (const sp of snap.spaces) {
      if (sp.id === space.id) continue;
      for (const m of sp.members) {
        if (m.id !== snap.me.id && !members.has(m.id) && !blocked.has(m.id) && !map.has(m.id)) {
          map.set(m.id, { id: m.id, name: m.name, online: m.online, sub: sp.is_dm ? "Özel sohbet kişisi" : sp.name });
        }
      }
    }
    const clean = q.trim().toLowerCase();
    return [...map.values()]
      .filter((c) => !clean || c.name.toLowerCase().includes(clean))
      .sort((a, b) => Number(b.online) - Number(a.online) || a.name.localeCompare(b.name, "tr"));
  }, [space, snap, q]);

  if (!space) return null;
  return (
    <div className="flex flex-col gap-4">
      {candidates.length > 0 && (
        <div className="space-y-2 rounded-lg border border-line bg-paper-0/70 p-2.5">
          <div className="flex items-center justify-between gap-2">
            <span className="text-2xs font-medium tracking-wider text-ink-3 uppercase">Hızlı kişi ekle</span>
            {candidates.length > 4 && (
              <input
                value={q}
                onChange={(e) => setQ(e.target.value)}
                placeholder="Ara…"
                className="h-6 w-32 rounded border border-line bg-paper-1 px-2 text-2xs focus:border-copper focus:outline-none"
              />
            )}
          </div>
          <ul className="max-h-36 space-y-1 overflow-y-auto pr-0.5">
            {candidates.map((c) => (
              <li key={c.id} className="flex items-center gap-2 rounded-md px-1.5 py-1 hover:bg-paper-2">
                <Avatar id={c.id} name={c.name} size={22} online={c.online} />
                <div className="min-w-0 flex-1 leading-tight">
                  <div className="truncate text-xs font-medium text-ink-1">{c.name}</div>
                  <div className="truncate text-[10px] text-ink-3">{c.sub}</div>
                </div>
                <Button
                  size="xs"
                  variant={invited[c.id] ? "ghost" : "secondary"}
                  disabled={!!invited[c.id]}
                  onClick={() => {
                    setInvited((prev) => ({ ...prev, [c.id]: true }));
                    void invitePeerToSpace(space.id, c.id, c.name).then((ok) => {
                      if (!ok) setInvited((prev) => ({ ...prev, [c.id]: false }));
                    });
                  }}
                >
                  {invited[c.id] ? (
                    <>
                      <Check className="size-3 text-live" /> Gönderildi
                    </>
                  ) : (
                    <>
                      <UserPlus className="size-3" /> Ekle
                    </>
                  )}
                </Button>
              </li>
            ))}
          </ul>
        </div>
      )}

      <div className={compact ? "grid grid-cols-[auto_auto_minmax(0,1fr)] items-end gap-3" : "flex flex-col gap-3"}>
        <Field label="Geçerlilik">
          <Segmented value={expiry} options={EXPIRY} onChange={(v) => (setExpiry(v), setCode(null))} />
        </Field>
        <Field label="Kullanım sınırı">
          <Segmented value={uses} options={USES} onChange={(v) => (setUses(v), setCode(null))} />
        </Field>
        <div className={compact ? "flex justify-end" : "contents"}>
          {!code && (
            <Button onClick={() => void run()} aria-busy={busy}>
              Davet kodu oluştur
            </Button>
          )}
        </div>
        {error && <p className="col-span-3 text-xs text-danger">{error}</p>}
        {code && (
          <div className="enter col-span-3 flex min-w-0 items-center gap-1.5 rounded-md border border-line-2 bg-paper-0 py-1 pr-1 pl-2.5">
            <code className="min-w-0 flex-1 truncate font-mono text-xs text-ink-1" data-selectable>
              {code}
            </code>
            <Button size="sm" variant="secondary" onClick={() => void copy(code, "Davet kodu kopyalandı")}>
              <Copy /> Kopyala
            </Button>
            <Button size="sm" variant="ghost" onClick={() => setCode(null)}>
              Yeni
            </Button>
          </div>
        )}
      </div>
    </div>
  );
}
