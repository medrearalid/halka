import type { MemberView, Snapshot } from "@/ipc/contract";

type Status = Pick<Snapshot, "online" | "voice">;
type Partial = readonly [ratio: number, strength: number, damping: number];

const timbres = {
  felt: { attack: 9, decay: 1.15, partials: [[1, 0.82, 0], [2, 0.14, 1.2], [3, 0.04, 4]] },
  wood: { attack: 5, decay: 1.5, partials: [[1, 0.71, 0], [1.63, 0.21, 2.4], [2.76, 0.08, 7]] },
  glass: { attack: 8, decay: 1.05, partials: [[1, 0.69, 0], [2, 0.17, 1.5], [2.78, 0.14, 3.8]] },
  air: { attack: 29, decay: 0.85, partials: [[1, 0.75, 0], [1.47, 0.17, 0.8], [2, 0.08, 2]] },
  /** Halka's signature warm metallic copper resonance with slight detuned overtone shimmer. */
  copper: { attack: 6, decay: 1.1, partials: [[1, 0.64, 0], [1.006, 0.16, 0.4], [2.01, 0.14, 1.8], [3.14, 0.06, 4.2]] },
  /** Crisp harmonic crystal chime for positive links, incoming DMs, and screen share. */
  crystal: { attack: 5, decay: 1.25, partials: [[1, 0.62, 0], [2, 0.22, 1.1], [3.01, 0.11, 2.5], [4.5, 0.05, 4.8]] },
  /** Tight tactile pulse for push-to-talk triggers and crisp micro-feedback. */
  pulse: { attack: 3, decay: 4.2, partials: [[1, 0.78, 0], [1.5, 0.15, 3.2], [2.4, 0.07, 6.0]] },
} satisfies Record<string, { attack: number; decay: number; partials: Partial[] }>;

type Timbre = keyof typeof timbres;
type Note = readonly [delayMs: number, durationMs: number, fromHz: number, toHz: number, strength: number, timbre: Timbre];

// Halka acoustic palette ("Bakır & Cam"): resonant copper chords, crystal intervals, wood clicks, and soft air sweeps.
const cues = {
  online: [[0, 130, 330, 330, 0.72, "copper"], [55, 145, 440, 440, 0.66, "copper"], [115, 165, 659, 659, 0.54, "crystal"]],
  offline: [[0, 220, 349, 196, 0.82, "copper"], [32, 190, 262, 147, 0.48, "felt"]],
  join: [[0, 95, 247, 294, 0.7, "copper"], [85, 165, 440, 440, 0.9, "crystal"]],
  leave: [[0, 82, 392, 330, 0.56, "copper"], [86, 155, 196, 155, 0.92, "wood"]],
  peerJoin: [[0, 80, 523, 523, 0.62, "crystal"], [68, 125, 659, 659, 0.78, "copper"]],
  peerLeave: [[0, 85, 440, 392, 0.64, "felt"], [72, 118, 294, 247, 0.76, "wood"]],
  switchRoom: [[0, 58, 262, 247, 0.48, "wood"], [58, 62, 392, 392, 0.56, "copper"], [118, 115, 523, 523, 0.78, "crystal"]],
  mute: [[0, 158, 220, 147, 1, "wood"]],
  unmute: [[0, 172, 370, 554, 0.82, "crystal"]],
  deafen: [[0, 224, 319, 146, 1, "air"]],
  undeafen: [[0, 224, 165, 330, 0.94, "air"], [88, 120, 494, 494, 0.38, "crystal"]],
  muteBoth: [[0, 82, 257, 225, 0.64, "wood"], [99, 174, 179, 126, 1, "wood"]],
  unmuteBoth: [[0, 83, 348, 348, 0.6, "glass"], [64, 103, 440, 440, 0.59, "copper"], [131, 142, 587, 587, 0.76, "crystal"]],
  shareStart: [[0, 105, 440, 494, 0.75, "copper"], [68, 145, 659, 659, 1, "crystal"]],
  shareEnd: [[0, 100, 587, 523, 0.82, "copper"], [66, 138, 330, 294, 0.95, "felt"]],
  pttOn: [[0, 152, 520, 740, 0.95, "pulse"], [12, 140, 880, 880, 0.35, "crystal"]],
  pttOff: [[0, 152, 460, 260, 0.95, "pulse"], [10, 142, 220, 180, 0.42, "wood"]],
  message: [[0, 155, 698, 698, 0.72, "glass"], [38, 125, 932, 932, 0.36, "crystal"]],
  dmMessage: [[0, 105, 587, 587, 0.74, "copper"], [74, 145, 880, 880, 0.84, "crystal"]],
  directLink: [[0, 90, 523, 523, 0.55, "glass"], [55, 110, 784, 784, 0.68, "crystal"], [112, 135, 1047, 1047, 0.52, "crystal"]],
  error: [[0, 75, 185, 165, 0.86, "wood"], [85, 130, 147, 123, 0.95, "wood"]],
} satisfies Record<string, readonly Note[]>;

export type Cue = keyof typeof cues;

export function statusCue(before: Status | null, after: Status): Cue | undefined {
  const prev = before?.voice;
  const next = after.voice;
  if (prev && !next) return "leave";
  if (before && next) {
    if (!prev) return "join";
    if (prev.space !== next.space || prev.channel !== next.channel) return "switchRoom";
    if (next.muted && next.deafened && !(prev.muted && prev.deafened)) return "muteBoth";
    if (prev.muted && prev.deafened && !(next.muted || next.deafened)) return "unmuteBoth";
    if (prev.deafened !== next.deafened) return next.deafened ? "deafen" : "undeafen";
    if (prev.muted !== next.muted) return next.muted ? "mute" : "unmute";
  }
  if (after.online !== (before?.online ?? false)) return after.online ? "online" : "offline";
}

type Room = Pick<Snapshot, "me" | "voice"> & {
  blocked?: { id: string }[];
  spaces: { id: string; members: Pick<MemberView, "id" | "online" | "voice" | "conn">[] }[];
};

/** Cue for what other people in my voice room did, so the room is audible without looking. */
export function peerCue(before: Room | null, after: Room): Cue | undefined {
  const prev = before?.voice;
  const next = after.voice;
  // only while I stay in the same room: my own join/switch already has its cue
  if (!prev || !next || prev.space !== next.space || prev.channel !== next.channel) return;
  const blocked = new Set((after.blocked ?? []).map((b) => b.id));
  const inRoom = (snap: Room) => new Map(
    snap.spaces.find((space) => space.id === next.space)?.members
      .filter((m) => m.id !== snap.me.id && !blocked.has(m.id) && m.online && m.voice?.channel === next.channel)
      .map((m) => [m.id, m.voice!]),
  );
  const was = inRoom(before), now = inRoom(after);
  const changes: Cue[] = [];
  for (const id of was.keys()) if (!now.has(id)) changes.push("peerLeave");
  for (const [id, v] of now) {
    const p = was.get(id);
    if (!p) changes.push("peerJoin");
    else if (p.streaming !== v.streaming) changes.push(v.streaming ? "shareStart" : "shareEnd");
    else {
      const cue = statusCue({ online: true, voice: { ...next, ...p } }, { online: true, voice: { ...next, ...v } });
      if (cue) changes.push(cue);
    }
  }
  // one cue per snapshot; a newer cue cuts the previous one anyway
  return (["peerLeave", "peerJoin", "shareStart", "shareEnd"] as const).find((c) => changes.includes(c)) ?? changes[0];
}

/** Fires when an active voice-room peer upgrades from Relay to Direct P2P. */
export function linkUpgradeCue(before: Room | null, after: Room): Cue | undefined {
  const prev = before?.voice;
  const next = after.voice;
  if (!prev || !next || prev.space !== next.space || prev.channel !== next.channel) return;
  const spPrev = before.spaces.find((s) => s.id === next.space);
  const spNext = after.spaces.find((s) => s.id === next.space);
  if (!spPrev || !spNext) return;
  for (const m of spNext.members) {
    if (m.id === after.me.id || m.voice?.channel !== next.channel || m.conn !== "direct") continue;
    const old = spPrev.members.find((x) => x.id === m.id);
    if (old && old.voice?.channel === next.channel && old.conn === "relay") return "directLink";
  }
}

export function cueSamples(cue: Cue, sampleRate: number) {
  const notes: readonly Note[] = cues[cue];
  const length = Math.max(...notes.map(([delay, duration]) => delay + duration));
  const samples = new Float32Array(Math.ceil(sampleRate * length / 1000));
  for (const [delay, duration, from, to, strength, timbre] of notes) {
    const { attack, decay, partials } = timbres[timbre];
    const offset = Math.round(sampleRate * delay / 1000);
    const frames = Math.min(samples.length - offset, Math.round(sampleRate * duration / 1000));
    let phase = 0, seed = 17, noise = 0;
    const noiseSmoothing = 1 - Math.exp(-2 * Math.PI * 780 / sampleRate);
    for (let frame = 0; frame < frames; frame++) {
      const t = frame / (frames - 1);
      const onset = Math.sin(Math.PI / 2 * Math.min(1, frame * 1000 / (sampleRate * attack))) ** 2;
      let body = 0;
      for (const [ratio, amplitude, damping] of partials)
        body += amplitude * Math.sin(phase * ratio) * Math.exp(-damping * t);
      if (timbre === "air") {
        seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
        noise += noiseSmoothing * (seed / 0x80000000 - 1 - noise);
        body = 0.65 * body + 0.6 * noise;
      }
      samples[offset + frame] += strength * onset * (1 - t) ** decay * body;
      phase += 2 * Math.PI * (from * (to / from) ** t) / sampleRate;
    }
  }
  // Match peak levels so changing timbre or adding notes can't make a cue unexpectedly loud.
  const peak = samples.reduce((max, sample) => Math.max(max, Math.abs(sample)), 0);
  const gain = peak > 0 ? 0.072 / peak : 1;
  for (let frame = 0; frame < samples.length; frame++) samples[frame] *= gain;
  return samples;
}

let context: AudioContext | undefined;
const buffers = new Map<Cue, AudioBuffer>();
let current: { source: AudioBufferSourceNode; gain: GainNode } | undefined;
let sequence = 0;
let shareCueUntil = 0;
let lastMsgCue = 0;

function releaseCue() {
  if (!context || !current) return;
  const now = context.currentTime;
  current.gain.gain.setValueAtTime(1, now);
  current.gain.gain.linearRampToValueAtTime(0, now + 0.012);
  current.source.stop(now + 0.012);
  current = undefined;
}

export function stopStatusSound() {
  sequence++;
  shareCueUntil = 0;
  releaseCue();
}

export async function playStatusSound(cue: Cue) {
  const start = performance.now();
  if (cue === "message" || cue === "dmMessage") {
    if (start - lastMsgCue < 450) return;
    lastMsgCue = start;
  }
  if (cue === "shareStart" || cue === "shareEnd") {
    shareCueUntil = start + 220;
  } else if (start < shareCueUntil && cue !== "pttOn" && cue !== "pttOff") {
    return;
  }
  const requested = ++sequence;
  try {
    const ctx = context ??= new AudioContext({ latencyHint: "interactive" });
    if (ctx.state !== "running") {
      // A normal browser may defer resume until a user gesture. Drop expired cues.
      await ctx.resume();
    }
    if (requested !== sequence || performance.now() - start > 240) return;
    let buffer = buffers.get(cue);
    if (!buffer) {
      const samples = cueSamples(cue, ctx.sampleRate);
      buffer = ctx.createBuffer(1, samples.length, ctx.sampleRate);
      buffer.copyToChannel(samples, 0);
      buffers.set(cue, buffer);
    }
    releaseCue();
    const source = ctx.createBufferSource();
    const gain = ctx.createGain();
    source.buffer = buffer;
    source.connect(gain).connect(ctx.destination);
    current = { source, gain };
    source.onended = () => {
      source.disconnect();
      gain.disconnect();
      if (current?.source === source) current = undefined;
    };
    source.start();
  } catch {
    // An unavailable audio output shouldn't interfere with voice controls.
  }
}
