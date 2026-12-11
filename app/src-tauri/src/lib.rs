//! Tauri shell: thin command/event bridge over `halka_core::Node`. No logic lives here.

use std::sync::Arc;
use std::time::Duration;

use halka_core::{Node, PhotoEdit};
use halka_core::api::{AudioDevices, AudioStats, Event, MessageView, NetworkDiagnostics, Settings, Snapshot};
use halka_core::id::Id;
use halka_core::op::{ChannelKind, OpBody};
use halka_core::perm::Perms;
use serde_json::json;
use tauri::ipc::{Channel, InvokeBody, InvokeResponseBody, Request};
use tauri::{AppHandle, Emitter, Manager, State};

mod updater;

#[cfg(windows)]
mod capture;
#[cfg(windows)]
use capture::{capture_preview, capture_sources, capture_start, capture_stop};
#[cfg(windows)]
mod watch_focus;
#[cfg(windows)]
use watch_focus::{WatchFocus, return_watch_focus};

type R<T> = Result<T, String>;

fn e(err: anyhow::Error) -> String {
    format!("{err:#}")
}

#[tauri::command(async)]
fn snapshot(n: State<Node>) -> Snapshot {
    n.snapshot()
}

#[tauri::command(async)]
fn set_name(n: State<Node>, name: String) -> R<()> {
    n.set_name(&name).map_err(e)
}

#[tauri::command(async)]
fn update_profile(n: State<Node>, name: String, orb_color: u32, bio: String, photo: PhotoEdit) -> R<()> {
    n.update_profile(&name, orb_color, &bio, photo).map_err(e)
}

#[tauri::command(async)]
fn profile_photo(n: State<Node>, member: Id, hash: Id) -> R<String> {
    n.profile_photo(member, hash).map_err(e)
}

#[tauri::command(async)]
fn delete_space(n: State<Node>, space: Id) -> R<()> {
    n.delete_space(space).map_err(e)
}

#[tauri::command(async)]
fn require_relay(n: State<Node>, space: Id) -> R<()> {
    n.op(space, OpBody::RequireRelay).map(|_| ()).map_err(e)
}

#[tauri::command(async)]
fn create_space(n: State<Node>, name: String, relay_required: bool) -> R<Id> {
    n.create_space(&name, relay_required).map_err(e)
}

#[tauri::command(async)]
fn create_dm(n: State<Node>, name: String, relay_required: bool) -> R<Id> {
    n.create_dm(&name, relay_required).map_err(e)
}

#[tauri::command]
async fn join_space(n: State<'_, Node>, code: String) -> R<Id> {
    let n = n.inner().clone();
    n.join_space(&code).await.map_err(e)
}

#[tauri::command(async)]
fn leave_space(n: State<Node>, space: Id) -> R<()> {
    n.leave_space(space).map_err(e)
}

#[tauri::command(async)]
fn transfer_owner(n: State<Node>, space: Id, to: Id) -> R<()> {
    n.transfer_owner(space, to).map_err(e)
}

#[tauri::command(async)]
fn send_friend_request(n: State<Node>, target: String) -> R<Id> {
    n.send_friend_request(&target).map_err(e)
}

#[tauri::command(async)]
fn accept_friend(n: State<Node>, member: Id) -> R<()> {
    n.accept_friend(member).map_err(e)
}

#[tauri::command(async)]
fn remove_friend(n: State<Node>, member: Id) -> R<()> {
    n.remove_friend(member).map_err(e)
}

#[tauri::command(async)]
fn block_user(n: State<Node>, member: Id, name_hint: Option<String>) -> R<()> {
    n.block_user(member, name_hint).map_err(e)
}

#[tauri::command(async)]
fn unblock_user(n: State<Node>, member: Id) -> R<()> {
    n.unblock_user(member).map_err(e)
}

#[tauri::command(async)]
fn open_dm_with(n: State<Node>, peer: Id) -> R<Id> {
    n.open_dm_with(peer).map_err(e)
}

#[tauri::command(async)]
fn invite_peer_to_space(n: State<Node>, space: Id, peer: Id) -> R<()> {
    n.invite_peer_to_space(space, peer).map_err(e)
}

#[tauri::command(async)]
fn clear_channel_history(n: State<Node>, space: Id, channel: Id) -> R<()> {
    n.clear_channel_history(space, channel).map_err(e)
}

#[tauri::command(async)]
fn leave_channel(n: State<Node>, space: Id, channel: Id) -> R<()> {
    n.leave_channel(space, channel).map_err(e)
}

#[tauri::command(async)]
fn rejoin_channel(n: State<Node>, space: Id, channel: Id) -> R<()> {
    n.rejoin_channel(space, channel).map_err(e)
}

#[tauri::command(async)]
fn mark_channel_read(n: State<Node>, space: Id, channel: Id) -> R<()> {
    n.mark_channel_read(space, channel).map_err(e)
}

#[tauri::command(async)]
fn mark_space_read(n: State<Node>, space: Id) -> R<()> {
    n.mark_space_read(space).map_err(e)
}

#[tauri::command(async)]
fn rename_space(n: State<Node>, space: Id, name: String) -> R<()> {
    n.op(
        space,
        OpBody::RenameSpace {
            name: name.trim().into(),
        },
    )
    .map(|_| ())
    .map_err(e)
}

#[tauri::command(async)]
fn create_invite(
    n: State<Node>,
    space: Id,
    expires_in_ms: Option<u64>,
    max_uses: Option<u32>,
) -> R<String> {
    n.create_invite(space, expires_in_ms, max_uses).map_err(e)
}

#[tauri::command(async)]
fn revoke_invite(n: State<Node>, space: Id, invite: Id) -> R<()> {
    n.op(space, OpBody::RevokeInvite { key: invite })
        .map(|_| ())
        .map_err(e)
}

#[tauri::command(async)]
fn create_channel(
    n: State<Node>,
    space: Id,
    name: String,
    kind: ChannelKind,
    private_roles: Option<Vec<Id>>,
) -> R<Id> {
    n.op(
        space,
        OpBody::CreateChannel {
            name: name.trim().into(),
            kind,
            private_roles,
        },
    )
    .map_err(e)
}

#[tauri::command(async)]
fn update_channel(
    n: State<Node>,
    space: Id,
    channel: Id,
    name: String,
    private_roles: Option<Vec<Id>>,
) -> R<()> {
    n.op(
        space,
        OpBody::UpdateChannel {
            channel,
            name: name.trim().into(),
            private_roles,
        },
    )
    .map(|_| ())
    .map_err(e)
}

#[tauri::command(async)]
fn delete_channel(n: State<Node>, space: Id, channel: Id) -> R<()> {
    n.op(space, OpBody::DeleteChannel { channel })
        .map(|_| ())
        .map_err(e)
}

#[tauri::command(async)]
fn create_role(
    n: State<Node>,
    space: Id,
    name: String,
    color: u32,
    perms: Vec<String>,
    rank: u32,
) -> R<Id> {
    let perms = Perms::from_names(&perms).map_err(e)?;
    n.op(
        space,
        OpBody::CreateRole {
            name: name.trim().into(),
            color,
            perms,
            rank,
        },
    )
    .map_err(e)
}

#[tauri::command(async)]
fn update_role(
    n: State<Node>,
    space: Id,
    role: Id,
    name: String,
    color: u32,
    perms: Vec<String>,
    rank: u32,
) -> R<()> {
    let perms = Perms::from_names(&perms).map_err(e)?;
    n.op(
        space,
        OpBody::UpdateRole {
            role,
            name: name.trim().into(),
            color,
            perms,
            rank,
        },
    )
    .map(|_| ())
    .map_err(e)
}

#[tauri::command(async)]
fn move_role(n: State<Node>, space: Id, role: Id, target: Id) -> R<()> {
    n.op(space, OpBody::MoveRole { role, target })
        .map(|_| ())
        .map_err(e)
}

#[tauri::command(async)]
fn delete_role(n: State<Node>, space: Id, role: Id) -> R<()> {
    n.op(space, OpBody::DeleteRole { role })
        .map(|_| ())
        .map_err(e)
}

#[tauri::command(async)]
fn assign_role(n: State<Node>, space: Id, member: Id, role: Id, on: bool) -> R<()> {
    n.op(space, OpBody::AssignRole { member, role, on })
        .map(|_| ())
        .map_err(e)
}

#[tauri::command(async)]
fn kick(n: State<Node>, space: Id, member: Id) -> R<()> {
    n.op(space, OpBody::Kick { member }).map(|_| ()).map_err(e)
}

#[tauri::command(async)]
fn ban(n: State<Node>, space: Id, member: Id, on: bool) -> R<()> {
    n.op(space, OpBody::Ban { member, on })
        .map(|_| ())
        .map_err(e)
}

#[tauri::command(async)]
fn messages(
    n: State<Node>,
    space: Id,
    channel: Id,
    before: Option<u64>,
    limit: usize,
) -> R<Vec<MessageView>> {
    n.messages(space, channel, before, limit).map_err(e)
}

#[tauri::command(async)]
fn send_message(
    n: State<Node>,
    space: Id,
    channel: Id,
    text: String,
    reply_to: Option<Id>,
    ttl_ms: Option<u32>,
    files: Option<Vec<Id>>,
) -> R<Id> {
    n.send_post(space, channel, &text, reply_to, ttl_ms, &files.unwrap_or_default())
        .map_err(e)
}

#[tauri::command(async)]
fn set_channel_ttl(n: State<Node>, space: Id, channel: Id, ttl_ms: Option<u32>) -> R<()> {
    n.op(space, OpBody::SetChannelTtl { channel, ttl_ms })
        .map(|_| ())
        .map_err(e)
}

#[tauri::command(async)]
fn attach_begin(n: State<Node>, space: Id, name: String, size: u64) -> R<u32> {
    n.attach_begin(space, &name, size).map_err(e)
}

/// Raw binary body: u32 LE upload handle, then the next piece of the attachment.
#[tauri::command(async)]
fn attach_chunk(n: State<Node>, request: Request<'_>) -> R<()> {
    match request.body() {
        InvokeBody::Raw(b) if b.len() >= 4 => {
            let handle = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            n.attach_chunk(handle, &b[4..]).map_err(e)
        }
        _ => Err("attach_chunk expects a raw ArrayBuffer body".into()),
    }
}

#[tauri::command(async)]
fn attach_end(n: State<Node>, handle: u32) -> R<halka_core::msg::FileRef> {
    n.attach_end(handle).map_err(e)
}

#[tauri::command(async)]
fn attach_cancel(n: State<Node>, handle: u32) {
    n.attach_cancel(handle)
}

#[tauri::command(async)]
fn attach_discard(n: State<Node>, hash: Id) -> R<()> {
    n.attach_discard(hash).map_err(e)
}

/// Raw bytes of a validated inline image, for a Blob URL (never the asset protocol: no disk cache).
#[tauri::command(async)]
fn file_bytes(n: State<Node>, space: Id, msg: Id, hash: Id) -> R<tauri::ipc::Response> {
    n.file_bytes(space, msg, hash)
        .map(tauri::ipc::Response::new)
        .map_err(e)
}

#[tauri::command(async)]
fn file_ready(n: State<Node>, hash: Id) -> bool {
    n.file_ready(hash)
}

#[tauri::command(async)]
fn fetch_file(n: State<Node>, space: Id, msg: Id, hash: Id) -> R<()> {
    n.fetch_file(space, msg, hash).map_err(e)
}

/// Saves into Downloads (Mark of the Web set) and returns the path.
#[tauri::command(async)]
fn save_file(app: AppHandle, n: State<Node>, space: Id, msg: Id, hash: Id) -> R<String> {
    let dir = app.path().download_dir().map_err(|x| x.to_string())?;
    n.save_file(space, msg, hash, &dir)
        .map(|p| p.to_string_lossy().into_owned())
        .map_err(e)
}

/// Show a saved file in Explorer. Only files in Downloads, the one place `save_file` writes.
#[tauri::command(async)]
fn reveal_file(app: AppHandle, path: String) -> R<()> {
    let dir = app.path().download_dir().map_err(|x| x.to_string())?;
    let p = std::path::Path::new(&path);
    if p.parent() != Some(dir.as_path()) || !p.is_file() {
        return Err("bu dosya gösterilemez".into());
    }
    #[cfg(windows)]
    std::process::Command::new("explorer")
        .arg(format!("/select,{}", p.display()))
        .spawn()
        .map_err(|x| x.to_string())?;
    Ok(())
}

#[tauri::command(async)]
fn edit_message(n: State<Node>, space: Id, message: Id, text: String) -> R<()> {
    n.edit_message(space, message, &text).map_err(e)
}

#[tauri::command(async)]
fn delete_message(n: State<Node>, space: Id, message: Id) -> R<()> {
    n.delete_message(space, message).map_err(e)
}

#[tauri::command(async)]
fn voice_join(n: State<Node>, space: Id, channel: Id) -> R<()> {
    n.voice_join(space, channel).map_err(e)
}

#[tauri::command(async)]
fn voice_leave(n: State<Node>) {
    n.voice_leave()
}

#[tauri::command(async)]
fn set_muted(n: State<Node>, muted: bool) -> R<()> {
    n.set_muted(muted).map_err(e)
}

#[tauri::command(async)]
fn set_deafened(n: State<Node>, deafened: bool) -> R<()> {
    n.set_deafened(deafened).map_err(e)
}

#[tauri::command(async)]
fn set_ptt(n: State<Node>, down: bool) {
    n.set_ptt(down)
}

#[tauri::command(async)]
fn set_peer_volume(n: State<Node>, member: Id, volume: f32) {
    n.set_peer_volume(member, volume)
}

#[tauri::command(async)]
fn mic_test(n: State<Node>, on: bool, loopback: Option<bool>) -> R<()> {
    n.mic_test_with(on, loopback.unwrap_or(false)).map_err(e)
}

#[tauri::command(async)]
fn audio_stats(n: State<Node>) -> Option<AudioStats> {
    n.audio_stats()
}

#[tauri::command(async)]
fn network_diagnostics(n: State<Node>) -> NetworkDiagnostics {
    n.network_diagnostics()
}

#[tauri::command]
async fn force_direct_reconnect(n: State<'_, Node>) -> R<NetworkDiagnostics> {
    Ok(n.inner().force_direct_reconnect().await)
}

#[derive(serde::Serialize)]
struct FirewallStatus {
    supported: bool,
    allowed: bool,
    exe: String,
}

#[cfg(windows)]
fn normalize_win_exe() -> String {
    let raw = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    raw.strip_prefix(r"\\?\").unwrap_or(&raw).to_string()
}

#[cfg(windows)]
fn ps_encoded_utf16le(script: &str) -> String {
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut bytes = Vec::with_capacity(script.len() * 2);
    for u in script.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64[((triple >> 18) & 63) as usize] as char);
        out.push(B64[((triple >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { B64[((triple >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { B64[(triple & 63) as usize] as char } else { '=' });
    }
    out
}

#[tauri::command(async)]
fn firewall_status() -> FirewallStatus {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const NO_WIN: u32 = 0x0800_0000;
        let exe = normalize_win_exe();
        let exe_low = exe.to_lowercase();
        let pf_low = std::env::var("ProgramFiles")
            .ok()
            .map(|p| exe_low.replace(&p.to_lowercase(), "%programfiles%"));
        let la_low = std::env::var("LOCALAPPDATA")
            .ok()
            .map(|p| exe_low.replace(&p.to_lowercase(), "%localappdata%"));

        let matches_exe = |txt: &str| {
            !exe_low.is_empty()
                && (txt.contains(&exe_low)
                    || pf_low.as_ref().is_some_and(|p| txt.contains(p))
                    || la_low.as_ref().is_some_and(|p| txt.contains(p)))
        };

        let mut allowed = false;
        for rule_name in ["Halka P2P", "halka.exe", "Halka"] {
            let out = std::process::Command::new("netsh")
                .args(["advfirewall", "firewall", "show", "rule", &format!("name={rule_name}"), "verbose"])
                .creation_flags(NO_WIN)
                .output();
            if let Ok(o) = out
                && o.status.success()
            {
                let txt = String::from_utf8_lossy(&o.stdout).to_lowercase();
                if matches_exe(&txt) && (txt.contains("allow") || txt.contains("izin")) {
                    allowed = true;
                    break;
                }
            }
        }
        return FirewallStatus {
            supported: true,
            allowed,
            exe,
        };
    }
    #[cfg(not(windows))]
    {
        FirewallStatus {
            supported: false,
            allowed: true,
            exe: String::new(),
        }
    }
}

#[tauri::command(async)]
fn fix_firewall() -> R<FirewallStatus> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const NO_WIN: u32 = 0x0800_0000;
        let exe = normalize_win_exe();
        if exe.is_empty() {
            return Err("Uygulama dosya yolu alınamadı".into());
        }
        let exe_ps = exe.replace('\'', "''");
        let script = format!(
            "$ErrorActionPreference = 'Stop'\n\
             $p = '{exe_ps}'\n\
             netsh advfirewall firewall delete rule name=\"Halka P2P\" 2>$null | Out-Null\n\
             netsh advfirewall firewall add rule name=\"Halka P2P\" dir=in action=allow program=\"$p\" protocol=UDP enable=yes profile=any | Out-Null\n\
             if ($LASTEXITCODE -ne 0) {{ exit $LASTEXITCODE }}\n\
             netsh advfirewall firewall add rule name=\"Halka P2P\" dir=out action=allow program=\"$p\" protocol=UDP enable=yes profile=any | Out-Null\n\
             if ($LASTEXITCODE -ne 0) {{ exit $LASTEXITCODE }}\n\
             netsh advfirewall firewall add rule name=\"Halka P2P\" dir=in action=allow program=\"$p\" protocol=TCP enable=yes profile=any | Out-Null\n\
             netsh advfirewall firewall add rule name=\"Halka P2P\" dir=out action=allow program=\"$p\" protocol=TCP enable=yes profile=any | Out-Null\n\
             exit 0"
        );
        let b64 = ps_encoded_utf16le(&script);

        // First try without UAC in case the process already has administrator privileges.
        let direct = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &b64])
            .creation_flags(NO_WIN)
            .output()
            .map_err(|err| err.to_string())?;
        if direct.status.success() {
            let st = firewall_status();
            if st.allowed {
                return Ok(st);
            }
        }

        // Request UAC elevation cleanly using alphanumeric-only argument array (no nested quoting).
        let elevate = format!(
            "$ErrorActionPreference = 'Stop'; \
             $proc = Start-Process -FilePath 'powershell.exe' -Verb RunAs -Wait -PassThru -WindowStyle Hidden \
               -ArgumentList @('-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-EncodedCommand','{b64}'); \
             exit $proc.ExitCode"
        );
        let elev_b64 = ps_encoded_utf16le(&elevate);
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &elev_b64])
            .creation_flags(NO_WIN)
            .output()
            .map_err(|err| err.to_string())?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if stderr.is_empty() {
                "Güvenlik duvarı izni onaylanmadı veya yönetici izni reddedildi".into()
            } else {
                format!("Güvenlik duvarı izni başarısız: {stderr}")
            });
        }
        let st = firewall_status();
        if !st.allowed {
            return Err("Güvenlik duvarı kuralı eklendi ancak doğrulanamadı (üçüncü parti güvenlik duvarı veya ilke engeli olabilir)".into());
        }
        return Ok(st);
    }
    #[cfg(not(windows))]
    {
        Ok(firewall_status())
    }
}

#[tauri::command(async)]
fn audio_devices(n: State<Node>) -> AudioDevices {
    n.audio_devices()
}

#[tauri::command(async)]
fn set_audio_devices(n: State<Node>, input: Option<String>, output: Option<String>) -> R<()> {
    n.set_audio_devices(input, output).map_err(e)
}

#[tauri::command(async)]
fn get_settings(n: State<Node>) -> Settings {
    n.settings()
}

const RESTARTED: &str = "HALKA_RESTARTED";
const RESUME: &str = "HALKA_RESUME";

/// Relay-only is fixed when the endpoint binds, so applying it means a fresh process. The Exit
/// handler shuts the node down before the relaunch. `resume` rides the environment to the child
/// (WebView storage may not flush before we exit).
#[tauri::command(async)]
fn restart_app(app: AppHandle, resume: String) {
    // SAFETY: set right before exit; nothing else touches these variables concurrently
    unsafe {
        std::env::set_var(RESTARTED, "1");
        std::env::set_var(RESUME, resume);
    }
    app.restart();
}

/// One-shot: where the UI was when restart_app ran.
#[tauri::command]
fn take_resume() -> Option<String> {
    let r = std::env::var(RESUME).ok();
    // SAFETY: called from the UI thread once at boot; nothing else reads RESUME
    unsafe { std::env::remove_var(RESUME) };
    r
}

#[tauri::command(async)]
fn set_settings(n: State<Node>, mut settings: Settings) -> R<()> {
    // devices are owned by set_audio_devices; the UI's Settings shape doesn't carry them
    let cur = n.settings();
    (settings.input, settings.output) = (cur.input, cur.output);
    n.set_settings(settings).map_err(e)
}

#[tauri::command(async)]
fn stream_start(n: State<Node>) -> R<()> {
    n.stream_start().map_err(e)
}

/// Raw binary body (no JSON): one stream packet from the encoder.
#[tauri::command(async)]
fn stream_packet(n: State<Node>, request: Request<'_>) -> R<()> {
    match request.body() {
        InvokeBody::Raw(b) => n.stream_packet(b.clone()).map_err(e),
        InvokeBody::Json(_) => Err("stream_packet expects a raw ArrayBuffer body".into()),
    }
}

#[tauri::command(async)]
fn stream_stop(n: State<Node>) {
    n.stream_stop()
}

#[tauri::command(async)]
fn watch(n: State<Node>, member: Id, channel: Channel<InvokeResponseBody>) -> R<()> {
    let sink = Arc::new(move |pkt: Vec<u8>| {
        let _ = channel.send(InvokeResponseBody::Raw(pkt));
    });
    n.watch(member, sink).map_err(e)
}

#[tauri::command(async)]
fn unwatch(n: State<Node>, member: Id) {
    n.unwatch(member)
}

/// Forward core events to the webview. `Changed` bursts collapse into one snapshot per 60 ms.
async fn pump(app: AppHandle, node: Node, mut rx: tokio::sync::mpsc::UnboundedReceiver<Event>) {
    use tokio::time::{timeout_at, Instant};
    const BATCH: Duration = Duration::from_millis(60);
    // fixed deadline from the first change: the 50 ms level stream must not keep pushing it back
    let mut due = Some(Instant::now() + BATCH);
    loop {
        let ev = match due {
            Some(d) => match timeout_at(d, rx.recv()).await {
                Ok(ev) => ev,
                Err(_) => {
                    let _ = app.emit("snapshot", node.snapshot());
                    due = None;
                    continue;
                }
            },
            None => rx.recv().await,
        };
        let Some(ev) = ev else { return };
        let _ = match ev {
            Event::Changed => {
                due.get_or_insert(Instant::now() + BATCH);
                Ok(())
            }
            Event::Message(m) => app.emit("message", m),
            Event::Removed(gone) => app.emit(
                "removed",
                gone.into_iter()
                    .map(|(space, channel, id)| json!({ "space": space, "channel": channel, "id": id }))
                    .collect::<Vec<_>>(),
            ),
            Event::FileProgress { hash, have, size } => {
                app.emit("file_progress", json!({ "hash": hash, "have": have, "size": size }))
            }
            Event::Levels(l) => {
                let map: serde_json::Map<String, serde_json::Value> =
                    l.into_iter().map(|(id, v)| (id.hex(), json!(v))).collect();
                app.emit("levels", map)
            }
            Event::Notice { error, text } => app.emit(
                "notice",
                json!({ "kind": if error { "error" } else { "info" }, "text": text }),
            ),
            Event::StreamEnded(m) => app.emit("stream_ended", json!({ "member": m })),
            Event::StreamKeyframe => {
                #[cfg(windows)]
                app.state::<capture::CaptureState>().feedback(false);
                app.emit("stream_keyframe", json!({}))
            }
            Event::StreamCongested => {
                #[cfg(windows)]
                app.state::<capture::CaptureState>().feedback(true);
                app.emit("stream_congestion", json!({}))
            }
        };
    }
}

/// `--profile <name>` or HALKA_PROFILE gives an isolated identity/data dir (two instances on one PC).
fn profile() -> Option<String> {
    let mut args = std::env::args();
    while let Some(a) = args.next() {
        if a == "--profile" {
            return args.next();
        }
        if let Some(p) = a.strip_prefix("--profile=") {
            return Some(p.to_string());
        }
    }
    // dev builds get their own identity and data, so they never block (or hijack) the installed app
    std::env::var("HALKA_PROFILE")
        .ok()
        .or_else(|| cfg!(debug_assertions).then(|| "dev".into()))
}

/// Keep capture alive in the background and allow the startup cue in the local app.
const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,CalculateNativeWinOcclusion --disable-background-timer-throttling --disable-renderer-backgrounding --disable-backgrounding-occluded-windows --autoplay-policy=no-user-gesture-required";

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            std::env::var("RUST_LOG").unwrap_or_else(|_| "warn,halka_core=info".into()),
        )
        .try_init();
    let mut builder = tauri::Builder::default();
    if profile().is_none() {
        // launching Halka again brings the (possibly tray-hidden) window back
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
            show_main(app)
        }));
    }
    builder
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updater::Updater::default())
        .on_window_event(|w, e| {
            // the close button keeps Halka running in the tray (voice stays connected)
            if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                let _ = w.hide();
            }
        })
        .setup(|app| {
            let mut dir = app.path().app_data_dir()?;
            if let Some(p) = profile().filter(|p| {
                p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                    && !p.is_empty()
            }) {
                dir = dir.join("profiles").join(p);
            }
            // after restart_app the old process may still hold the database for a moment
            let mut tries = if std::env::var_os(RESTARTED).is_some() { 30 } else { 0 };
            let started = loop {
                match tauri::async_runtime::block_on(Node::start(&dir)) {
                    Err(err) if tries > 0 && format!("{err:#}").contains("already open") => {
                        tries -= 1;
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                    r => break r,
                }
            };
            let (node, rx) = match started {
                Ok(v) => v,
                // this profile is already running: the open window stays, the duplicate leaves quietly
                Err(err) if format!("{err:#}").contains("already open") => std::process::exit(0),
                Err(err) => return Err(err.into()),
            };
            // per-profile WebView2 data: two profiles can run side by side and never share storage
            // open comfortably inside the work area (never under the taskbar)
            let (mut w, mut h) = (1240.0, 800.0);
            if let Ok(Some(m)) = app.primary_monitor() {
                let (wa, sf) = (m.work_area().size, m.scale_factor());
                w = f64::min(w, wa.width as f64 / sf * 0.9);
                h = f64::min(h, wa.height as f64 / sf * 0.86);
            }
            tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::default())
                .title("Halka")
                .inner_size(w, h)
                .center()
                // our own title bar (window controls live in the web UI)
                .decorations(false)
                .shadow(true)
                .min_inner_size(860.0, 560.0)
                .theme(Some(tauri::Theme::Dark))
                .background_color(tauri::window::Color(13, 15, 18, 255))
                .data_directory(dir.join("webview"))
                .additional_browser_args(BROWSER_ARGS)
                // HTML5 drops hand the chat File objects (bytes), never local paths
                .disable_drag_drop_handler()
                .build()?;
            let menu = tauri::menu::Menu::with_items(
                app,
                &[
                    &tauri::menu::MenuItem::with_id(
                        app,
                        "show",
                        "Halka'yı aç",
                        true,
                        None::<&str>,
                    )?,
                    &tauri::menu::PredefinedMenuItem::separator(app)?,
                    &tauri::menu::MenuItem::with_id(app, "quit", "Çıkış", true, None::<&str>)?,
                ],
            )?;
            let mut tray = tauri::tray::TrayIconBuilder::with_id("main")
                .tooltip("Halka")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, e| match e.id().as_ref() {
                    "show" => show_main(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|t, e| {
                    if let tauri::tray::TrayIconEvent::Click {
                        button: tauri::tray::MouseButton::Left,
                        button_state: tauri::tray::MouseButtonState::Up,
                        ..
                    } = e
                    {
                        show_main(t.app_handle());
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;
            app.manage(node.clone());
            #[cfg(windows)]
            app.manage(capture::CaptureState::default());
            #[cfg(windows)]
            app.manage(WatchFocus::default());
            // OS-level hotkeys: they fire while a game (or any other app) has focus
            use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, ShortcutState};
            let hk = node.clone();
            app.handle().plugin(
                tauri_plugin_global_shortcut::Builder::new()
                    .with_handler(move |_app, s, ev| {
                        if ev.state != ShortcutState::Pressed {
                            return;
                        }
                        #[cfg(windows)]
                        if s.key == Code::F9 {
                            capture::quick_share(_app, &hk);
                            return;
                        }
                        #[cfg(windows)]
                        if s.key == Code::F10 {
                            let focus = _app.state::<WatchFocus>();
                            if focus.is_watching() {
                                let _ = _app.emit("watch_fullscreen", serde_json::Value::Null);
                                return;
                            }
                            let snapshot = hk.snapshot();
                            let Some(voice) = snapshot.voice else { return };
                            let member = snapshot.spaces.iter()
                                .find(|space| space.id == voice.space)
                                .and_then(|space| space.channels.iter().find(|channel| channel.id == voice.channel))
                                .and_then(|channel| channel.streams.iter().find(|&&member| member != snapshot.me.id));
                            if let Some(member) = member {
                                focus.begin();
                                show_main(_app);
                                let _ = _app.emit("watch_fullscreen", json!({
                                    "space": voice.space, "channel": voice.channel, "member": member,
                                }));
                            }
                            return;
                        }
                        let (n, key) = (hk.clone(), s.key);
                        tauri::async_runtime::spawn_blocking(move || {
                            let Some(v) = n.snapshot().voice else { return };
                            let r = match key {
                                Code::KeyM => n.set_muted(!v.muted),
                                Code::KeyD => n.set_deafened(!v.deafened),
                                _ => return,
                            };
                            if let Err(e) = r {
                                tracing::warn!("hotkey {key:?}: {e:#}");
                            }
                        });
                    })
                    .build(),
            )?;
            for k in ["ctrl+shift+m", "ctrl+shift+d"] {
                // another app may own the combo: the in-window shortcut still works then
                if let Err(e) = app.global_shortcut().register(k) {
                    tracing::warn!("global shortcut {k}: {e}");
                }
            }
            #[cfg(windows)]
            for k in ["ctrl+shift+f9", "ctrl+shift+f10"] {
                if let Err(e) = app.global_shortcut().register(k) {
                    tracing::warn!("global shortcut {k}: {e}");
                }
            }
            // dev builds and side-by-side test profiles never self-update
            if !cfg!(debug_assertions) && profile().is_none() {
                tauri::async_runtime::spawn(updater::run(app.handle().clone(), node.clone()));
            }
            tauri::async_runtime::spawn(pump(app.handle().clone(), node, rx));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            snapshot,
            set_name,
            update_profile,
            profile_photo,
            create_space,
            create_dm,
            join_space,
            leave_space,
            transfer_owner,
            send_friend_request,
            accept_friend,
            remove_friend,
            block_user,
            unblock_user,
            open_dm_with,
            invite_peer_to_space,
            clear_channel_history,
            leave_channel,
            rejoin_channel,
            mark_channel_read,
            mark_space_read,
            rename_space,
            create_invite,
            revoke_invite,
            create_channel,
            update_channel,
            delete_channel,
            create_role,
            update_role,
            move_role,
            delete_role,
            assign_role,
            kick,
            ban,
            messages,
            send_message,
            set_channel_ttl,
            attach_begin,
            attach_chunk,
            attach_end,
            attach_cancel,
            attach_discard,
            file_bytes,
            file_ready,
            fetch_file,
            save_file,
            reveal_file,
            edit_message,
            delete_message,
            voice_join,
            voice_leave,
            set_muted,
            set_deafened,
            set_ptt,
            set_peer_volume,
            mic_test,
            audio_stats,
            network_diagnostics,
            force_direct_reconnect,
            firewall_status,
            fix_firewall,
            audio_devices,
            set_audio_devices,
            get_settings,
            set_settings,
            stream_start,
            stream_packet,
            stream_stop,
            #[cfg(windows)]
            capture_sources,
            #[cfg(windows)]
            capture_start,
            #[cfg(windows)]
            capture_stop,
            #[cfg(windows)]
            capture_preview,
            #[cfg(windows)]
            return_watch_focus,
            watch,
            unwatch,
            updater::update_status,
            updater::update_retry,
            updater::update_restart_now,
            restart_app,
            delete_space,
            require_relay,
            take_resume,
        ])
        .build(tauri::generate_context!())
        .expect("failed to build app")
        .run(|app, ev| {
            if let tauri::RunEvent::Exit = ev {
                #[cfg(windows)]
                app.state::<capture::CaptureState>().cancel();
                let n = app.state::<Node>().inner().clone();
                tauri::async_runtime::block_on(n.shutdown());
            }
        });
}
