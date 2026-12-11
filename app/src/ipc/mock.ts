// In-memory backend for running the UI in a plain browser (`bun run dev`). Loaded only when
// window.__TAURI_INTERNALS__ is absent, via dynamic import, so it never ships in the Tauri hot path.
import type { Backend } from "./index";
import type {
  BlockedView,
  ChannelView,
  FriendView,
  Id,
  MemberView,
  MessageView,
  Perm,
  ProfileView,
  RoleView,
  Settings,
  Snapshot,
  SpaceView,
  UpdateStatus,
} from "./contract";
import { runEncoder, type EncodeLoop } from "@/media/encoder";
import { moveRole } from "@/lib/roleOrder";

const ALL_PERMS: Perm[] = ["admin", "manage_space", "manage_channels", "manage_roles", "manage_messages", "kick", "ban", "invite", "send", "speak", "stream"];
// shortcut: assumes an implicit "everyone" baseline of send/speak/stream; the core decides the real baseline.
const BASE_PERMS: Perm[] = ["send", "speak", "stream"];

function hexId(seed: string): Id {
  let out = "";
  let h = 2166136261;
  for (let i = 0; i < seed.length; i++) h = Math.imul(h ^ seed.charCodeAt(i), 16777619) >>> 0;
  for (let i = 0; out.length < 64; i++) {
    h = Math.imul(h ^ (i + 0x9e37), 16777619) >>> 0;
    h ^= h >>> 13;
    out += (h >>> 0).toString(16).padStart(8, "0");
  }
  return out.slice(0, 64);
}
let seq = 0;
const newId = () => hexId(`n${Date.now()}${++seq}${Math.random()}`);
const delay = (ms = 60) => new Promise((r) => setTimeout(r, ms + Math.random() * 60));

interface Person {
  id: Id;
  name: string;
  online: boolean;
  conn: MemberView["conn"];
  rtt: number | null;
  link?: MemberView["link"];
}
interface MSpace {
  id: Id;
  name: string;
  owner: Id;
  relay_required?: boolean;
  is_dm?: boolean;
  channels: ChannelView[];
  roles: RoleView[];
  members: MemberView[];
  bans: Id[];
  invites: SpaceView["invites"];
}

export function createMockBackend(): Backend {
  const params = new URLSearchParams(location.search);
  const fresh = params.has("onboarding");

  const me: Snapshot["me"] = {
    id: hexId("me-ada"),
    name: fresh ? "Anonim" : "Ada",
    code: "KQ4M-7TXA-P2LD",
    friend_code: `halka-kisi:${hexId("me-ada").slice(0, 44)}`,
  };
  const people: Person[] = [
    { id: me.id, name: me.name, online: true, conn: "self", rtt: null, link: { ms: 31, direct: 3, relay: 2, hidden_ip: false } },
    { id: hexId("deniz"), name: "Deniz", online: true, conn: "direct", rtt: 18, link: { ms: 24, direct: 4, relay: 0, hidden_ip: false } },
    { id: hexId("ece"), name: "Ece Yıldız", online: true, conn: "direct", rtt: 31, link: { ms: 42, direct: 3, relay: 1, hidden_ip: false } },
    { id: hexId("mert"), name: "Mert", online: true, conn: "relay", rtt: 74, link: { ms: 88, direct: 0, relay: 4, hidden_ip: true } },
    { id: hexId("zeynep"), name: "Zeynep", online: true, conn: "direct", rtt: 22 },
    { id: hexId("kaan"), name: "Kaan Aksoy", online: true, conn: "relay", rtt: 96, link: { ms: 140, direct: 1, relay: 3, hidden_ip: false } },
    { id: hexId("selin"), name: "Selin", online: false, conn: "none", rtt: null },
    { id: hexId("burak"), name: "Burak", online: false, conn: "none", rtt: null },
  ];
  const P = Object.fromEntries(people.map((p) => [p.name.split(" ")[0].toLowerCase(), p.id])) as Record<string, Id>;
  const profiles: Snapshot["profiles"] = fresh ? {} : {
    [P.deniz]: { orb_color: 0x70d5bb, bio: "Genellikle akşamları buradayım.", photo: null },
    [P.zeynep]: { orb_color: 0xf2a26d, bio: "", photo: null },
    [P.kaan]: { orb_color: 0x7b9dff, bio: "", photo: null },
  };
  const photos = new Map<Id, string>();

  const mkMember = (id: Id, roles: Id[], owner: Id): MemberView => {
    const p = people.find((x) => x.id === id)!;
    const code = id === me.id ? me.code : id.slice(0, 12).toUpperCase().match(/.{4}/g)!.join("-");
    const relay_reason: MemberView["relay_reason"] =
      p.conn !== "relay" ? null : p.link?.hidden_ip ? "peer_relay_mode" : "firewall_or_nat";
    return { id, name: p.name, code, roles, is_owner: id === owner, online: p.online, conn: p.conn, rtt_ms: p.rtt, relay_reason, link: p.link ?? null, voice: null };
  };
  const ch = (name: string, kind: ChannelView["kind"], extra: Partial<ChannelView> = {}): ChannelView => ({
    id: hexId(`ch-${name}-${kind}-${Math.random()}`),
    name,
    kind,
    private_roles: null,
    voice: [],
    streams: [],
    unread: 0,
    ttl_ms: null,
    left: false,
    ...extra,
  });

  // --- space 1: owned by me
  const r1 = {
    core: { id: hexId("r-core"), name: "Kurucu ekip", color: 0xd9925b, perms: ["admin"] as Perm[], rank: 30 },
    mod: { id: hexId("r-mod"), name: "Moderatör", color: 0x6fb39a, perms: ["manage_messages", "kick", "invite", "manage_channels"] as Perm[], rank: 20 },
    gamer: { id: hexId("r-gamer"), name: "Oyuncu", color: 0x7fa3d6, perms: ["invite"] as Perm[], rank: 10 },
  };
  const s1: MSpace = {
    id: hexId("space-kanka"),
    name: "Kanka Grubu",
    owner: me.id,
    channels: [
      ch("genel", "text"),
      ch("oyun", "text", { unread: 3 }),
      ch("müzik", "text"),
      ch("yönetim", "text", { private_roles: [r1.core.id, r1.mod.id] }),
      ch("Salon", "voice"),
      ch("Oyun odası", "voice"),
    ],
    roles: Object.values(r1),
    members: [],
    bans: [hexId("troll")],
    invites: [
      { id: hexId("inv1"), created_by: me.id, expires: Date.now() + 5 * 86400e3, max_uses: 10, uses: 3 },
      { id: hexId("inv2"), created_by: P.deniz, expires: null, max_uses: null, uses: 12 },
    ],
  };
  s1.members = [
    mkMember(me.id, [], me.id),
    mkMember(P.deniz, [r1.core.id], me.id),
    mkMember(P.ece, [r1.mod.id], me.id),
    mkMember(P.mert, [r1.gamer.id], me.id),
    mkMember(P.zeynep, [r1.gamer.id], me.id),
    mkMember(P.kaan, [], me.id),
    mkMember(P.selin, [r1.mod.id], me.id),
    mkMember(P.burak, [r1.gamer.id], me.id),
  ];
  const salon = s1.channels[4];
  const oyunOdasi = s1.channels[5];
  const putVoice = (sp: MSpace, c: ChannelView, id: Id, extra: Partial<MemberView["voice"] & object> = {}) => {
    const m = sp.members.find((x) => x.id === id)!;
    m.voice = { channel: c.id, muted: false, deafened: false, streaming: false, ...extra };
    c.voice.push(id);
    if (m.voice.streaming) c.streams.push(id);
  };
  putVoice(s1, salon, P.deniz);
  putVoice(s1, salon, P.ece, { muted: true });
  putVoice(s1, salon, P.mert, { streaming: true });
  putVoice(s1, salon, P.zeynep);
  putVoice(s1, oyunOdasi, P.kaan, { deafened: true, muted: true });

  // --- space 2: someone else's, limited perms
  const r2 = { member: { id: hexId("r2-uye"), name: "Üye", color: 0x8fae6b, perms: ["invite"] as Perm[], rank: 5 } };
  const s2: MSpace = {
    id: hexId("space-oyun"),
    name: "Cuma Gecesi",
    owner: P.mert,
    channels: [ch("sohbet", "text", { unread: 12 }), ch("ekran-görüntüleri", "text"), ch("Lobi", "voice")],
    roles: Object.values(r2),
    members: [],
    bans: [],
    invites: [],
  };
  s2.members = [mkMember(me.id, [r2.member.id], P.mert), mkMember(P.mert, [], P.mert), mkMember(P.kaan, [r2.member.id], P.mert), mkMember(P.burak, [], P.mert)];

  const sDm: MSpace = {
    id: hexId("dm-deniz"),
    name: "Deniz",
    owner: me.id,
    is_dm: true,
    channels: [ch("sohbet", "text", { unread: 1 }), ch("Sesli Arama", "voice")],
    roles: [],
    members: [mkMember(me.id, [], me.id), mkMember(P.deniz, [], me.id)],
    bans: [],
    invites: [],
  };

  const spaces: MSpace[] = fresh ? [] : [s1, s2, sDm];
  const activeRelayOnly = localStorage.getItem("halka.mock.relayOnly") === "true";
  let firewallAllowed = localStorage.getItem("halka.mock.fwAllowed") === "true";
  let settings: Settings = {
    relay_only: activeRelayOnly,
    relay_auto: false,
    relays: [],
    noise_suppression: true,
    ns_level: 1,
    auto_gain_control: true,
    mic_gain_db: 0,
    voice_quality: "clear",
    connection_mode: activeRelayOnly ? "relay_only" : "auto",
    stream_tree: true,
    echo_cancellation: true,
    push_to_talk: false,
    ptt_key: "KeyV",
    vad_threshold: 0.18,
    spatial_audio: false,
    quick_share_full_screen: false,
  };
  let voice: Snapshot["voice"] = null;
  let pttDown = false;
  let devices = { inputs: ["Mikrofon (Realtek Audio)", "Kulaklık mikrofonu (USB)", "Yayın mikrofonu"], outputs: ["Hoparlör (Realtek Audio)", "Kulaklık (USB)"], input: null as string | null, output: null as string | null };

  // --- messages
  const messages = new Map<Id, MessageView[]>();
  const lines = [
    "akşam kim var?", "ben 9 gibi gelirim", "yeni harita çok iyi olmuş", "bu linke bakın https://example.org/patch-notes",
    "haha aynen", "ses biraz cızırtılıydı az önce", "şimdi düzeldi galiba", "pizza söyleyelim mi", "olur, ben varım",
    "yarın işim var erken kaçarım", "ekranı paylaşsana", "tamam bir saniye", "bu hafta sonu turnuva var mı?",
    "Cumartesi 21:00 diye konuştuk", "relay üzerinden bağlanınca ping biraz artıyor ama sorun yok",
    "kod eşleşiyor, doğrudan bağlıyız 👍", "müzik kanalına yeni liste attım", "biri bana davet kodu atsın",
    "şu bölümü üç kere denedik ya", "bence önce kaynak toplayalım", "tamam o zaman plan bu", "görüşürüz!",
  ];
  const seed = (c: ChannelView, sp: MSpace, n: number) => {
    const out: MessageView[] = [];
    let t = Date.now() - n * 9 * 60_000;
    const authors = sp.members.map((m) => m.id);
    let author = authors[0];
    for (let i = 0; i < n; i++) {
      if (Math.random() < 0.45) author = authors[Math.floor(Math.random() * authors.length)];
      t += Math.random() < 0.7 ? 20_000 + Math.random() * 120_000 : 15 * 60_000 + Math.random() * 3 * 3600e3;
      t = Math.min(t, Date.now() - (n - i) * 15_000);
      const prev = out[out.length - 1];
      out.push({
        id: newId(),
        space: sp.id,
        channel: c.id,
        author,
        ts: Math.round(t),
        text: lines[(i * 7 + n) % lines.length],
        reply_to: prev && Math.random() < 0.08 ? prev.id : null,
        edited: Math.random() < 0.05,
        expires: null,
        files: [],
      });
    }
    messages.set(c.id, out);
  };
  for (const sp of spaces)
    for (const c of sp.channels) if (c.kind === "text") seed(c, sp, c.name === "genel" ? 180 : c.name === "sohbet" ? 60 : 14);

  // --- events
  const listeners = new Map<string, Set<(p: unknown) => void>>();
  const emit = (name: string, payload: unknown) => listeners.get(name)?.forEach((cb) => cb(payload));
  let snapTimer = 0;
  const changed = () => {
    clearTimeout(snapTimer);
    snapTimer = window.setTimeout(() => emit("snapshot", snapshot()), 30);
  };

  const permsOf = (sp: MSpace): Perm[] => {
    if (sp.owner === me.id) return [...ALL_PERMS];
    const m = sp.members.find((x) => x.id === me.id);
    const set = new Set<Perm>(BASE_PERMS);
    for (const r of sp.roles) if (m?.roles.includes(r.id)) r.perms.forEach((p) => set.add(p));
    if (set.has("admin")) return [...ALL_PERMS];
    return [...set];
  };
  const friends = new Map<Id, FriendView>(
    fresh
      ? []
      : [
          [
            P.deniz,
            {
              id: P.deniz,
              name: "Deniz",
              code: "DNZ4-9XPL-2KMA",
              status: "accepted",
              online: true,
              conn: "direct",
              rtt_ms: 18,
              relay_reason: null,
              link: people.find((x) => x.id === P.deniz)?.link ?? null,
              bio: "Genellikle akşamları buradayım.",
              orb_color: 0x70d5bb,
              photo: null,
              mutual_spaces: [],
            },
          ],
          [
            P.ece,
            {
              id: P.ece,
              name: "Ece Yıldız",
              code: "ECE8-4QWT-7MNB",
              status: "pending_in",
              online: true,
              conn: "direct",
              rtt_ms: 31,
              relay_reason: null,
              link: people.find((x) => x.id === P.ece)?.link ?? null,
              bio: "",
              orb_color: 0xd9925b,
              photo: null,
              mutual_spaces: [],
            },
          ],
        ],
  );
  const blocked = new Map<Id, BlockedView>();

  const snapshot = (): Snapshot => ({
    active_relay_only: activeRelayOnly,
    me: { ...me },
    profiles: structuredClone(profiles),
    spaces: spaces.map((sp) => ({
      ...structuredClone(sp),
      relay_required: !!sp.relay_required,
      is_dm: !!sp.is_dm,
      max_file: (sp.relay_required ? 50 : 500) * 1024 * 1024,
      auto_image: (sp.relay_required ? 8 : 25) * 1024 * 1024,
      my_perms: permsOf(sp),
      channels: structuredClone(sp.channels),
    })),
    friends: [...friends.values()].map((f) => ({
      ...f,
      mutual_spaces: spaces.filter((s) => s.members.some((m) => m.id === f.id)).map((s) => s.id),
    })),
    blocked: [...blocked.values()],
    settings: { ...settings, relays: [...settings.relays] },
    voice: voice && { ...voice },
    online: true,
    stream_routes: {},
    stream_tree_stats: myStreaming ? [1, 0] : null,
  });

  const sp = (id: Id) => {
    const s = spaces.find((x) => x.id === id);
    if (!s) throw "Halka bulunamadı";
    return s;
  };
  const need = (s: MSpace, p: Perm) => {
    const perms = permsOf(s);
    if (!perms.includes(p) && !perms.includes("admin")) throw "Bunun için yetkin yok";
  };
  // attachments live in memory only (bytes by hash), like the real core's sealed blobs
  const blobs = new Map<Id, Uint8Array>();
  const staged = new Map<Id, MessageView["files"][number]>();
  const uploads = new Map<number, { name: string; parts: Uint8Array[] }>();
  let nextUpload = 0;
  const purge = (m: MessageView) => {
    const list = messages.get(m.channel) ?? [];
    messages.set(m.channel, list.filter((x) => x.id !== m.id));
    emit("removed", [{ space: m.space, channel: m.channel, id: m.id }]);
  };
  const findMsg = (id: Id) => {
    for (const list of messages.values()) {
      const m = list.find((x) => x.id === id);
      if (m) return m;
    }
    throw "Mesaj bulunamadı";
  };

  // --- voice simulation
  let levelTimer = 0;
  const talk = new Map<Id, { on: boolean; phase: number }>();
  const tickLevels = () => {
    if (!voice) return;
    const s = spaces.find((x) => x.id === voice!.space);
    const c = s?.channels.find((x) => x.id === voice!.channel);
    if (!s || !c) return;
    const t = performance.now() / 1000;
    const out: Record<Id, number> = {};
    for (const id of c.voice) {
      let st = talk.get(id);
      if (!st) talk.set(id, (st = { on: false, phase: Math.random() * 10 }));
      if (Math.random() < (st.on ? 0.03 : 0.012)) st.on = !st.on;
      const m = s.members.find((x) => x.id === id);
      const muted = id === me.id ? voice.muted || (settings.push_to_talk && !pttDown) : m?.voice?.muted;
      const env = 0.5 + 0.5 * Math.sin(t * 7.3 + st.phase) * Math.sin(t * 2.1 + st.phase * 2);
      out[id] = muted ? 0 : st.on ? 0.25 + 0.65 * Math.abs(env) * (0.7 + 0.3 * Math.random()) : 0.015 * Math.random();
    }
    emit("levels", out);
  };
  const setMyVoice = () => {
    for (const s of spaces) {
      const m = s.members.find((x) => x.id === me.id);
      if (!m) continue;
      for (const c of s.channels) {
        c.voice = c.voice.filter((x) => x !== me.id);
        c.streams = c.streams.filter((x) => x !== me.id);
      }
      m.voice = null;
      if (voice && voice.space === s.id) {
        const c = s.channels.find((x) => x.id === voice!.channel)!;
        m.voice = { channel: c.id, muted: voice.muted, deafened: voice.deafened, streaming: myStreaming };
        c.voice.push(me.id);
        if (myStreaming) c.streams.push(me.id);
      }
    }
    clearInterval(levelTimer);
    if (voice) levelTimer = window.setInterval(tickLevels, 50);
    changed();
  };
  let myStreaming = false;
  let updateStatus: UpdateStatus = { state: "idle" };
  const setUpdate = (u: UpdateStatus) => emit("update", (updateStatus = u));

  // --- fake screen streams for `watch`
  const watching = new Map<Id, { loop: EncodeLoop; stop: () => void }>();
  const fakeStream = (member: Id, deliver: (b: ArrayBuffer) => void) => {
    const W = 1280, H = 720;
    const canvas = new OffscreenCanvas(W, H);
    const g = canvas.getContext("2d")!;
    const name = people.find((p) => p.id === member)?.name ?? "?";
    let n = 0;
    let timer = 0;
    const draw = (t: number) => {
      g.fillStyle = "#16171a";
      g.fillRect(0, 0, W, H);
      g.fillStyle = "#1f2125";
      g.fillRect(0, 0, 220, H);
      g.fillRect(0, 0, W, 36);
      g.fillStyle = "#c58c5c";
      g.fillRect(16, 12, 80, 12);
      const scroll = (t * 40) % 24;
      for (let i = 0; i < 32; i++) {
        const y = 60 + i * 24 - scroll;
        const w = 80 + ((i * 97) % 380);
        g.fillStyle = ["#8fb3d9", "#d9a56f", "#9bc29a", "#c9c3b8"][i % 4];
        g.globalAlpha = 0.75;
        g.fillRect(260 + ((i * 3) % 5) * 24, y, w, 10);
        g.fillRect(260 + w + 40, y, 120 - ((i * 13) % 90), 10);
        g.globalAlpha = 1;
      }
      for (let i = 0; i < 14; i++) {
        g.fillStyle = i === 3 ? "#2c2e33" : "#1f2125";
        g.fillRect(12, 56 + i * 30, 196, 24);
        g.fillStyle = "#6d6a64";
        g.fillRect(24, 64 + i * 30, 60 + ((i * 31) % 100), 8);
      }
      const bx = 860 + Math.sin(t * 0.8) * 120, by = 380 + Math.cos(t * 1.1) * 120;
      g.strokeStyle = "#c58c5c";
      g.lineWidth = 6;
      g.beginPath();
      g.arc(bx, by, 70, 0, Math.PI * 2);
      g.stroke();
      g.fillStyle = "#e8e4dc";
      g.font = "600 28px system-ui, sans-serif";
      g.fillText(`${name} · ekran`, W - 300, H - 40);
      g.font = "500 18px ui-monospace, monospace";
      g.fillText(new Date().toLocaleTimeString("tr-TR"), W - 300, H - 70);
    };
    const t0 = performance.now();
    const frames = new ReadableStream<VideoFrame>({
      start(ctrl) {
        timer = window.setInterval(() => {
          const t = (performance.now() - t0) / 1000;
          draw(t);
          try {
            ctrl.enqueue(new VideoFrame(canvas, { timestamp: Math.round(t * 1e6) }));
          } catch {
            clearInterval(timer);
          }
          n++;
        }, 1000 / 30);
      },
      cancel() {
        clearInterval(timer);
      },
    }, { highWaterMark: 1 });
    const loop = runEncoder(frames, deliver, (msg) => emit("notice", { kind: "error", text: msg }), 30);
    return { loop, stop: () => { clearInterval(timer); loop.stop(); } };
  };

  // --- ambient chatter: someone posts every ~25 s
  if (!fresh)
    setInterval(() => {
      const s = s1;
      const c = Math.random() < 0.6 ? s.channels[0] : s.channels[1];
      const others = s.members.filter((m) => m.id !== me.id && m.online);
      const author = others[Math.floor(Math.random() * others.length)];
      const m: MessageView = { id: newId(), space: s.id, channel: c.id, author: author.id, ts: Date.now(), text: lines[Math.floor(Math.random() * lines.length)], reply_to: null, edited: false, expires: null, files: [] };
      messages.get(c.id)!.push(m);
      c.unread++;
      emit("message", m);
      changed();
    }, 25_000);

  const commands: Record<string, (a: any) => unknown> = {
    snapshot: () => snapshot(),
    set_name: ({ name }) => {
      const n = String(name).trim().slice(0, 32);
      if (!n) throw "İsim boş olamaz";
      me.name = n;
      people[0].name = n;
      for (const s of spaces) {
        const m = s.members.find((x) => x.id === me.id);
        if (m) m.name = n;
      }
      changed();
    },
    update_profile: ({ name, orbColor, bio, photo }) => {
      const about = String(bio).trim();
      if (Array.from(about).length > 160) throw "Biyografi en fazla 160 karakter olabilir";
      if (!Number.isInteger(orbColor) || orbColor < 0 || orbColor > 0xffffff) throw "Geçersiz orb rengi";
      if (photo.kind === "replace" && atob(photo.data).length > 32 * 1024) throw "Profil fotoğrafı çok büyük";
      commands.set_name({ name });
      const profile: ProfileView = { orb_color: orbColor, bio: about, photo: profiles[me.id]?.photo ?? null };
      if (photo.kind === "replace") {
        profile.photo = hexId(photo.data);
        photos.set(me.id, photo.data);
      } else if (photo.kind === "remove") {
        profile.photo = null;
        photos.delete(me.id);
      }
      profiles[me.id] = profile;
    },
    profile_photo: ({ member, hash }) => {
      const photo = photos.get(member);
      if (!photo || profiles[member]?.photo !== hash) throw "Profil fotoğrafı bulunamadı";
      return photo;
    },
    create_space: ({ name, relayRequired }) => {
      const s: MSpace = {
        id: newId(), name: String(name).trim() || "Yeni halka", owner: me.id, relay_required: !!relayRequired,
        channels: [ch("genel", "text"), ch("Salon", "voice")], roles: [], members: [mkMember(me.id, [], me.id)], bans: [], invites: [],
      };
      s.members[0].is_owner = true;
      spaces.push(s);
      messages.set(s.channels[0].id, []);
      changed();
      return s.id;
    },
    create_dm: ({ name, relayRequired }) => {
      const s: MSpace = {
        id: newId(), name: String(name).trim() || "Özel Sohbet", owner: me.id, relay_required: !!relayRequired, is_dm: true,
        channels: [ch("sohbet", "text"), ch("Sesli Arama", "voice")], roles: [], members: [mkMember(me.id, [], me.id)], bans: [], invites: [],
      };
      s.members[0].is_owner = true;
      spaces.push(s);
      messages.set(s.channels[0].id, []);
      changed();
      return s.id;
    },
    join_space: async ({ code }) => {
      await delay(700);
      if (!/^halka:[0-9A-Za-z_-]{8,}$/.test(String(code).trim())) throw "Geçersiz davet kodu";
      const s: MSpace = {
        id: newId(), name: "Mahalle", owner: P.burak, channels: [ch("genel", "text"), ch("Oda", "voice")], roles: [],
        members: [mkMember(me.id, [], P.burak), mkMember(P.burak, [], P.burak)], bans: [], invites: [],
      };
      spaces.push(s);
      seed(s.channels[0], s, 6);
      changed();
      return s.id;
    },
    leave_space: ({ space }) => {
      const i = spaces.findIndex((x) => x.id === space);
      if (i >= 0) {
        for (const c of spaces[i].channels) messages.delete(c.id);
        spaces.splice(i, 1);
      }
      if (voice?.space === space) voice = null;
      setMyVoice();
    },
    transfer_owner: ({ space, to }) => {
      const s = sp(space);
      if (s.owner !== me.id) throw "Kuruculuğu yalnızca kurucu devredebilir";
      s.owner = to;
      for (const m of s.members) m.is_owner = m.id === to;
      changed();
    },
    send_friend_request: ({ target }) => {
      const t = String(target).trim();
      const matched = people.find((p) => p.id === t || `halka-kisi:${p.id.slice(0, 44)}` === t);
      const id = matched?.id ?? hexId(`friend-${t}`);
      if (id === me.id) throw "Kendini arkadaş ekleyemezsin";
      if (blocked.has(id)) throw "Önce engeli kaldır";
      const existing = friends.get(id);
      if (existing?.status === "pending_in") {
        existing.status = "accepted";
      } else if (!existing) {
        friends.set(id, {
          id,
          name: matched?.name ?? `Kişi ${t.slice(0, 8)}`,
          code: id.slice(0, 12).toUpperCase().match(/.{4}/g)!.join("-"),
          status: "pending_out",
          online: matched?.online ?? false,
          conn: matched?.conn ?? "none",
          rtt_ms: matched?.rtt ?? null,
          relay_reason: null,
          link: null,
          bio: "",
          orb_color: 0x9f76fa,
          photo: null,
          mutual_spaces: [],
        });
      }
      changed();
      return id;
    },
    accept_friend: ({ member }) => {
      const f = friends.get(member);
      if (!f) throw "Bekleyen istek bulunamadı";
      f.status = "accepted";
      changed();
    },
    remove_friend: ({ member }) => {
      friends.delete(member);
      changed();
    },
    block_user: ({ member, nameHint }) => {
      friends.delete(member);
      const p = people.find((x) => x.id === member);
      blocked.set(member, {
        id: member,
        name: nameHint || p?.name || member.slice(0, 8),
        code: member.slice(0, 12).toUpperCase().match(/.{4}/g)!.join("-"),
        blocked_at: Date.now(),
      });
      changed();
    },
    unblock_user: ({ member }) => {
      blocked.delete(member);
      changed();
    },
    open_dm_with: ({ peer }) => {
      if (blocked.has(peer)) throw "Engellenen kullanıcıya mesaj atılamaz";
      const existing = spaces.find((s) => s.is_dm && s.members.some((m) => m.id === peer) && s.members.length <= 2);
      if (existing) return existing.id;
      const p = people.find((x) => x.id === peer) ?? friends.get(peer);
      const s: MSpace = {
        id: newId(),
        name: p?.name ?? "Özel Sohbet",
        owner: me.id,
        is_dm: true,
        channels: [ch("sohbet", "text"), ch("Sesli Arama", "voice")],
        roles: [],
        members: [mkMember(me.id, [], me.id)],
        bans: [],
        invites: [],
      };
      s.members[0].is_owner = true;
      if (people.some((x) => x.id === peer)) s.members.push(mkMember(peer, [], me.id));
      spaces.push(s);
      messages.set(s.channels[0].id, []);
      changed();
      return s.id;
    },
    invite_peer_to_space: ({ space, peer }) => {
      const s = sp(space);
      if (blocked.has(peer)) throw "Engellenen kullanıcı davet edilemez";
      if (!s.members.some((m) => m.id === peer) && people.some((x) => x.id === peer)) {
        s.members.push(mkMember(peer, [], s.owner));
      }
      changed();
    },
    clear_channel_history: ({ space, channel }) => {
      const s = sp(space);
      const c = s.channels.find((x) => x.id === channel);
      if (!c) throw "Kanal bulunamadı";
      const list = messages.get(channel) ?? [];
      if (list.length > 0) {
        emit("removed", list.map((m) => ({ space, channel, id: m.id })));
      }
      messages.set(channel, []);
      c.unread = 0;
      changed();
    },
    leave_channel: ({ space, channel }) => {
      const s = sp(space);
      const c = s.channels.find((x) => x.id === channel);
      if (!c) throw "Kanal bulunamadı";
      if (voice?.channel === channel) voice = null;
      const list = messages.get(channel) ?? [];
      if (list.length > 0) {
        emit("removed", list.map((m) => ({ space, channel, id: m.id })));
      }
      messages.set(channel, []);
      c.unread = 0;
      c.left = true;
      setMyVoice();
    },
    rejoin_channel: ({ space, channel }) => {
      const s = sp(space);
      const c = s.channels.find((x) => x.id === channel);
      if (!c) throw "Kanal bulunamadı";
      c.left = false;
      changed();
    },
    mark_channel_read: ({ space, channel }) => {
      const c = sp(space).channels.find((x) => x.id === channel);
      if (c) {
        c.unread = 0;
        changed();
      }
    },
    mark_space_read: ({ space }) => {
      for (const c of sp(space).channels) c.unread = 0;
      changed();
    },
    delete_space: ({ space }) => {
      const s = sp(space);
      if (s.owner !== me.id) throw "Halkayı yalnızca kurucu silebilir";
      spaces.splice(spaces.indexOf(s), 1);
      if (voice?.space === space) voice = null;
      setMyVoice();
      emit("notice", { kind: "info", text: `“${s.name}” halkası silindi.` });
    },
    require_relay: ({ space }) => {
      const s = sp(space);
      if (s.owner !== me.id) throw "Bunu yalnızca kurucu yapabilir";
      s.relay_required = true;
      s.invites = [];
      changed();
    },
    rename_space: ({ space, name }) => {
      const s = sp(space);
      need(s, "manage_space");
      s.name = String(name).trim() || s.name;
      changed();
    },
    create_invite: ({ space, expiresInMs, maxUses }) => {
      const s = sp(space);
      need(s, "invite");
      const id = newId();
      s.invites.push({ id, created_by: me.id, expires: expiresInMs === null ? null : Date.now() + expiresInMs, max_uses: maxUses, uses: 0 });
      changed();
      return `halka:${id.slice(0, 40)}`;
    },
    revoke_invite: ({ space, invite }) => {
      const s = sp(space);
      s.invites = s.invites.filter((x) => x.id !== invite);
      changed();
    },
    create_channel: ({ space, name, kind, privateRoles }) => {
      const s = sp(space);
      need(s, "manage_channels");
      const c = ch(String(name).trim(), kind, { private_roles: privateRoles });
      s.channels.push(c);
      if (kind === "text") messages.set(c.id, []);
      changed();
      return c.id;
    },
    update_channel: ({ space, channel, name, privateRoles }) => {
      const s = sp(space);
      need(s, "manage_channels");
      const c = s.channels.find((x) => x.id === channel);
      if (!c) throw "Kanal bulunamadı";
      c.name = String(name).trim() || c.name;
      c.private_roles = privateRoles;
      changed();
    },
    delete_channel: ({ space, channel }) => {
      const s = sp(space);
      need(s, "manage_channels");
      s.channels = s.channels.filter((x) => x.id !== channel);
      if (voice?.channel === channel) voice = null;
      setMyVoice();
    },
    create_role: ({ space, name, color, perms, rank }) => {
      const s = sp(space);
      need(s, "manage_roles");
      const id = newId();
      s.roles.push({ id, name, color, perms, rank });
      changed();
      return id;
    },
    update_role: ({ space, role, name, color, perms, rank }) => {
      const s = sp(space);
      need(s, "manage_roles");
      const r = s.roles.find((x) => x.id === role);
      if (!r) throw "Rol bulunamadı";
      Object.assign(r, { name, color, perms, rank });
      changed();
    },
    move_role: ({ space, role, target }) => {
      const s = sp(space);
      if (s.owner !== me.id) throw "Rol sırasını yalnızca kurucu değiştirebilir";
      const roles = moveRole(s.roles, space, role, target);
      if (!roles) throw "Geçersiz rol sırası";
      s.roles = roles;
      changed();
    },
    delete_role: ({ space, role }) => {
      const s = sp(space);
      need(s, "manage_roles");
      s.roles = s.roles.filter((x) => x.id !== role);
      for (const m of s.members) m.roles = m.roles.filter((x) => x !== role);
      changed();
    },
    assign_role: ({ space, member, role, on }) => {
      const s = sp(space);
      need(s, "manage_roles");
      const m = s.members.find((x) => x.id === member);
      if (!m) throw "Üye bulunamadı";
      m.roles = on ? [...new Set([...m.roles, role])] : m.roles.filter((x) => x !== role);
      changed();
    },
    kick: ({ space, member }) => {
      const s = sp(space);
      need(s, "kick");
      s.members = s.members.filter((x) => x.id !== member);
      for (const c of s.channels) c.voice = c.voice.filter((x) => x !== member);
      emit("notice", { kind: "info", text: "Üye halkadan çıkarıldı" });
      changed();
    },
    ban: ({ space, member, on }) => {
      const s = sp(space);
      need(s, "ban");
      if (on) {
        s.bans.push(member);
        s.members = s.members.filter((x) => x.id !== member);
        for (const c of s.channels) c.voice = c.voice.filter((x) => x !== member);
      } else s.bans = s.bans.filter((x) => x !== member);
      changed();
    },
    messages: async ({ space, channel, before, limit }) => {
      await delay(before === null ? 120 : 380);
      const s = sp(space);
      const c = s.channels.find((x) => x.id === channel);
      if (!c) throw "Kanal bulunamadı";
      const all = messages.get(channel) ?? [];
      const older = before === null ? all : all.filter((m) => m.ts < before);
      if (c.unread) {
        c.unread = 0;
        changed();
      }
      return structuredClone(older.slice(-limit));
    },
    send_message: ({ space, channel, text, replyTo, ttlMs, files }) => {
      const s = sp(space);
      need(s, "send");
      const c = s.channels.find((x) => x.id === channel);
      if (!c) throw "Kanal bulunamadı";
      const t = String(text).trim();
      const refs = (files ?? []).map((h: Id) => {
        const r = staged.get(h);
        if (!r) throw "Ek bulunamadı";
        staged.delete(h);
        return r;
      });
      if ((!t && refs.length === 0) || t.length > 4000) throw "Mesaj boş ya da çok uzun";
      const ttl = ttlMs != null && c.ttl_ms != null ? Math.min(ttlMs, c.ttl_ms) : (ttlMs ?? c.ttl_ms);
      const ts = Date.now();
      const m: MessageView = { id: newId(), space: s.id, channel, author: me.id, ts, text: t, reply_to: replyTo, edited: false, expires: ttl ? ts + ttl : null, files: refs };
      if (ttl) setTimeout(() => purge(m), ttl);
      const list = messages.get(channel) ?? [];
      list.push(m);
      messages.set(channel, list);
      setTimeout(() => emit("message", m), 40);
      return m.id;
    },
    edit_message: ({ message, text }) => {
      const m = findMsg(message);
      if (m.author !== me.id) throw "Yalnızca kendi mesajını düzenleyebilirsin";
      Object.assign(m, { text, edited: true });
      emit("message", { ...m });
    },
    delete_message: ({ space, message }) => {
      const m = findMsg(message);
      if (m.author !== me.id) need(sp(space), "manage_messages");
      purge(m);
    },
    set_channel_ttl: ({ space, channel, ttlMs }) => {
      const s = sp(space);
      need(s, "manage_channels");
      const c = s.channels.find((x) => x.id === channel);
      if (!c) throw "Kanal bulunamadı";
      c.ttl_ms = ttlMs;
      changed();
    },
    attach_begin: ({ space, name, size }) => {
      const s = sp(space);
      const max = (s.relay_required ? 50 : 500) * 1024 * 1024;
      if (size > max) throw `Bu halkada dosyalar en fazla ${max >> 20} MB olabilir`;
      uploads.set(++nextUpload, { name, parts: [] });
      return nextUpload;
    },
    attach_chunk: (body: ArrayBuffer) => {
      const handle = new DataView(body).getUint32(0, true);
      const u = uploads.get(handle);
      if (!u) throw "Yükleme yok";
      u.parts.push(new Uint8Array(body.slice(4)));
    },
    attach_end: async ({ handle }) => {
      const u = uploads.get(handle);
      if (!u) throw "Yükleme yok";
      uploads.delete(handle);
      const bytes = new Uint8Array(await new Blob(u.parts as BlobPart[]).arrayBuffer());
      const hash = hexId(`f-${u.name}-${bytes.length}-${Math.random()}`);
      blobs.set(hash, bytes);
      const webp = /\.webp$/i.test(u.name);
      let image: [number, number] | null = null;
      if (webp) {
        const bmp = await createImageBitmap(new Blob([bytes], { type: "image/webp" })).catch(() => null);
        if (bmp) image = [bmp.width, bmp.height];
      }
      const ref = { hash, size: bytes.length, name: u.name, mime: webp ? "image/webp" : "application/octet-stream", image };
      staged.set(hash, ref);
      return ref;
    },
    attach_cancel: ({ handle }) => void uploads.delete(handle),
    attach_discard: ({ hash }) => {
      if (staged.delete(hash)) blobs.delete(hash);
    },
    file_ready: ({ hash }) => blobs.has(hash),
    fetch_file: ({ hash }) => {
      const b = blobs.get(hash);
      setTimeout(() => emit("file_progress", { hash, have: b?.length ?? 0, size: b?.length ?? 0 }), 300);
    },
    file_bytes: ({ hash }) => {
      const b = blobs.get(hash);
      if (!b) throw "Dosya henüz inmedi";
      return b.slice().buffer;
    },
    save_file: ({ hash }) => {
      const b = blobs.get(hash);
      if (!b) throw "Dosya henüz inmedi";
      return "C:\\Users\\demo\\Downloads\\dosya";
    },
    reveal_file: () => {},
    voice_join: async ({ space, channel }) => {
      await delay(250);
      const s = sp(space);
      need(s, "speak");
      myStreaming = false;
      voice = { space: s.id, channel, muted: false, deafened: false };
      setMyVoice();
    },
    voice_leave: () => {
      voice = null;
      myStreaming = false;
      setMyVoice();
    },
    set_muted: ({ muted }) => {
      if (voice) voice.muted = muted;
      setMyVoice();
    },
    set_deafened: ({ deafened }) => {
      if (voice) voice.deafened = deafened;
      setMyVoice();
    },
    set_ptt: ({ down }) => void (pttDown = down),
    set_peer_volume: () => {},
    mic_test: () => undefined,
    audio_stats: () => ({
      quality: settings.voice_quality,
      bitrate_bps: settings.voice_quality === "studio" ? 112_000 : settings.voice_quality === "balanced" ? 48_000 : 72_000,
      ns_level: settings.noise_suppression ? settings.ns_level : 0,
      agc: settings.auto_gain_control,
      mic_gain_db: settings.mic_gain_db,
      input_rate: 48_000,
      output_rate: 48_000,
      jitter_ms: 20,
    }),
    network_diagnostics: () => ({
      connection_mode: settings.connection_mode,
      active_relay_only: activeRelayOnly,
      nat_mapping_varies: false,
      udp_v4: true,
      udp_v6: false,
      captive_portal: false,
      preferred_relay: "https://euw1-1.relay.iroh.network/",
      direct_peers: firewallAllowed ? 4 : 3,
      relay_peers: firewallAllowed ? 1 : 2,
    }),
    force_direct_reconnect: async () => {
      await delay(350);
      return {
        connection_mode: settings.connection_mode,
        active_relay_only: activeRelayOnly,
        nat_mapping_varies: false,
        udp_v4: true,
        udp_v6: false,
        captive_portal: false,
        preferred_relay: "https://euw1-1.relay.iroh.network/",
        direct_peers: 4,
        relay_peers: 1,
      };
    },
    firewall_status: () => ({ supported: true, allowed: firewallAllowed, exe: "C:\\Program Files\\Halka\\halka.exe" }),
    fix_firewall: async () => {
      await delay(300);
      firewallAllowed = true;
      localStorage.setItem("halka.mock.fwAllowed", "true");
      return { supported: true, allowed: true, exe: "C:\\Program Files\\Halka\\halka.exe" };
    },
    audio_devices: () => structuredClone(devices),
    set_audio_devices: ({ input, output }) => void (devices = { ...devices, input, output }),
    get_settings: () => ({ ...settings }),
    set_settings: ({ settings: s }) => {
      localStorage.setItem("halka.mock.relayOnly", String(s.relay_only));
      settings = { ...s };
      changed();
    },
    stream_start: () => {
      if (!voice) throw "Önce bir ses odasına katıl";
      myStreaming = true;
      setMyVoice();
    },
    stream_packet: () => {},
    stream_stop: () => {
      myStreaming = false;
      setMyVoice();
    },
    watch: ({ member, channel }) => {
      watching.get(member)?.stop();
      const sink = channel as { onmessage?: (b: ArrayBuffer) => void };
      if (typeof VideoEncoder === "undefined") throw "Bu tarayıcıda WebCodecs yok";
      watching.set(member, fakeStream(member, (b) => sink.onmessage?.(b)));
    },
    unwatch: ({ member }) => {
      watching.get(member)?.stop();
      watching.delete(member);
    },
    update_status: () => updateStatus,
    // fake run: check, download in ~4 s, then ready; ?update=error fails instead
    update_retry: () => {
      const fail = new URLSearchParams(location.search).get("update") === "error";
      setUpdate({ state: "checking" });
      let pct = 0;
      const t = window.setInterval(() => {
        pct += 7;
        if (fail && pct > 40) {
          clearInterval(t);
          setUpdate({ state: "error", message: "Güncelleme sunucusuna ulaşılamadı", detail: "error sending request for url (mock)" });
        } else if (pct >= 100) {
          clearInterval(t);
          setUpdate({ state: "ready", version: "9.9.9" });
        } else setUpdate({ state: "downloading", version: "9.9.9", pct });
      }, 250);
    },
    update_restart_now: () => location.reload(),
    restart_app: ({ resume }) => {
      sessionStorage.setItem("halka.mock.resume", resume);
      location.reload();
    },
    take_resume: () => {
      const r = sessionStorage.getItem("halka.mock.resume");
      sessionStorage.removeItem("halka.mock.resume");
      return r;
    },
  };

  return {
    async invoke(name, args) {
      const fn = commands[name];
      if (!fn) throw `Bilinmeyen komut: ${name}`;
      await delay(15);
      return await fn(args ?? {});
    },
    async listen(name, cb) {
      let set = listeners.get(name);
      if (!set) listeners.set(name, (set = new Set()));
      set.add(cb);
      return () => void set.delete(cb);
    },
    channel(onmessage) {
      return { onmessage };
    },
  };
}
