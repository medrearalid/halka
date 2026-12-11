import { call, errText, type ConnectionMode, type Id } from "@/ipc";
import { useApp } from "@/state/store";

type Resume = {
  space: Id | null;
  channel: Id | null;
  welcome: boolean;
  voice: { space: Id; channel: Id; muted: boolean; deafened: boolean } | null;
  join?: string;
};

async function ensureFirewallAllowed() {
  const fw = await call("firewall_status");
  if (fw.supported && !fw.allowed) {
    await call("fix_firewall");
  }
}

/** Apply connection mode (`auto` | `direct_only` | `relay_only`). Relaunches when binding mode changes. */
export async function setConnectionMode(mode: ConnectionMode, auto = false) {
  const s = useApp.getState();
  const snap = s.snap!;
  const wantRelayOnly = mode === "relay_only";
  await call("set_settings", {
    settings: {
      ...snap.settings,
      connection_mode: mode,
      relay_only: wantRelayOnly,
      relay_auto: wantRelayOnly ? auto : false,
    },
  });
  let fwErr: unknown = null;
  if (mode === "direct_only") {
    try {
      await ensureFirewallAllowed();
    } catch (e) {
      fwErr = e;
    }
  }
  if (wantRelayOnly !== snap.active_relay_only) {
    const r: Resume = { space: s.space, channel: s.channel, welcome: s.welcome, voice: snap.voice };
    await call("restart_app", { resume: JSON.stringify(r) });
    return null;
  }
  const diag = !wantRelayOnly ? await call("force_direct_reconnect") : null;
  if (fwErr) {
    throw fwErr;
  }
  return diag;
}

/** Relay-only binds at startup: save it, remember where we are, relaunch.
 *  `auto`: a relay-required space asked for it, so it ends once no such space is left. */
export async function enableRelay(join?: string, auto = true) {
  const s = useApp.getState();
  const snap = s.snap!;
  await call("set_settings", {
    settings: { ...snap.settings, connection_mode: "relay_only", relay_only: true, relay_auto: auto },
  });
  const r: Resume = { space: s.space, channel: s.channel, welcome: s.welcome, voice: snap.voice, join };
  await call("restart_app", { resume: JSON.stringify(r) });
}

/** Add firewall rules (prompting UAC once if needed) and immediately re-probe direct paths. */
export async function fixFirewallAndReconnect() {
  await call("fix_firewall");
  const snap = useApp.getState().snap!;
  if (snap.active_relay_only) {
    await setConnectionMode("direct_only", false);
    return null;
  }
  return await call("force_direct_reconnect");
}

/** One-click direct connection helper: ensures firewall rule + switches away from relay-only + re-probes. */
export async function enableDirectConnection(targetMode?: "auto" | "direct_only") {
  const snap = useApp.getState().snap!;
  await ensureFirewallAllowed();
  const nextMode =
    targetMode ?? (snap.settings.connection_mode === "direct_only" ? "direct_only" : "auto");
  if (snap.active_relay_only || snap.settings.connection_mode !== nextMode) {
    return await setConnectionMode(nextMode, false);
  }
  return await call("force_direct_reconnect");
}

/** Put the user back where enableRelay/setConnectionMode found them. */
export async function resumeAfterRestart() {
  const app = useApp.getState();
  try {
    const raw = await call("take_resume");
    if (!raw) return;
    const r = JSON.parse(raw) as Resume;
    if (r.join) return app.select(await call("join_space", { code: r.join }));
    if (!r.welcome && r.space) app.select(r.space, r.channel);
    if (r.voice) {
      await call("voice_join", { space: r.voice.space, channel: r.voice.channel });
      if (r.voice.muted) await call("set_muted", { muted: true });
      if (r.voice.deafened) await call("set_deafened", { deafened: true });
    }
  } catch (e) {
    app.toast("error", errText(e));
  }
}
