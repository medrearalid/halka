import type { MemberView, RelayReason } from "@/ipc";

const tone = (ms: number | null) => (ms === null ? "bg-ink-3" : ms < 80 ? "bg-live" : ms < 180 ? "bg-warn" : "bg-danger");

export function relayReasonText(reason: RelayReason | null | undefined): string | null {
  switch (reason) {
    case "space_policy":
      return "Halka kuralı gereği yalnızca relay";
    case "local_relay_mode":
      return "Senin IP gizleme modun açık";
    case "peer_relay_mode":
      return "Karşı taraf IP adresini gizliyor";
    case "symmetric_nat":
      return "Simetrik NAT / CGNAT tespit edildi (doğrudan port açma zor)";
    case "firewall_or_nat":
      return "Güvenlik duvarı veya yönlendirici UDP delmeyi engelliyor";
    case "probing":
      return "Doğrudan P2P yolu deneniyor…";
    default:
      return null;
  }
}

/** A member's own ping (their link report), or our link to them from clients that don't report one. */
export function linkLabel(m: MemberView, meHidden: boolean): { text: string; tone: string; detail: string[]; reason?: RelayReason | null } | null {
  if (m.conn === "none") return { text: "bağlantı yok", tone: "bg-ink-3", detail: ["Şu an ulaşılamıyor"] };
  const reasonNote = relayReasonText(m.relay_reason);
  const toYou =
    m.conn === "self"
      ? null
      : `Sana: ${m.conn === "direct" ? "doğrudan" : "relay"}${m.rtt_ms !== null ? ` · ${m.rtt_ms} ms` : ""}` +
        (m.conn !== "relay" ? "" : reasonNote ? ` (${reasonNote})` : m.link?.hidden_ip ? " (IP’sini gizliyor)" : meHidden ? " (IP’ni gizliyorsun)" : " (NAT/güvenlik duvarı)");
  const l = m.link;
  if (!l) {
    if (m.conn === "self") return null;
    return { text: `${m.conn === "direct" ? "doğrudan" : "relay"}${m.rtt_ms !== null ? ` · ${m.rtt_ms} ms` : ""}`, tone: tone(m.rtt_ms), detail: [toYou!], reason: m.relay_reason };
  }
  if (l.direct + l.relay === 0) {
    if (m.conn === "self") return null;
    return { text: `${m.conn === "direct" ? "doğrudan" : "relay"}${m.rtt_ms !== null ? ` · ${m.rtt_ms} ms` : ""}`, tone: tone(m.rtt_ms), detail: [toYou!], reason: m.relay_reason };
  }
  const kind = l.hidden_ip ? "IP gizli" : l.relay === 0 ? "doğrudan" : l.direct === 0 ? "relay" : `${l.relay}/${l.direct + l.relay} relay`;
  const own = l.hidden_ip ? "Kendi pingi · tüm bağlantıları relay, IP gizli" : `Kendi pingi · ${l.direct} doğrudan, ${l.relay} relay`;
  return { text: `${l.ms !== null ? `${l.ms} ms · ` : ""}${kind}`, tone: tone(l.ms), detail: toYou ? [own, toYou] : [own], reason: m.relay_reason };
}
