//! Turns the VPN on and off: runs the tunnel, points the page view at it, and remembers both the
//! profiles and whether the VPN was on.
//!
//! While the VPN is on, pages load through it or not at all, also at launch and while switching
//! servers. Only turning it off makes them load directly again.

use crate::{page_view, AppState};
use lean_browser_core::{Login, ServerList, VpnProfile, VpnState, VpnStatus, BEST};
use lean_browser_tunnel::{Connected, Tunnel};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tauri::{AppHandle, Manager, State};
use tokio::sync::{Mutex as AsyncMutex, Notify};

const RETRY: Duration = Duration::from_secs(5);

const SERVERS_URL: &str = "https://raw.githubusercontent.com/9xN/auto-ovpn/main/json/data.json";
const UPDATE_SERVERS_EVERY: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const CHECK_AGAIN: Duration = Duration::from_secs(60 * 60);
/// After a failed download. Doubles each time, up to `CHECK_AGAIN`.
const RETRY_DOWNLOAD: Duration = Duration::from_secs(10);
const DOWNLOAD_LIMIT: Duration = Duration::from_secs(120);
/// While someone waits for the VPN to connect.
const SHORT_DOWNLOAD_LIMIT: Duration = Duration::from_secs(20);

/// WireGuard is put aside for now: LeanBrowser uses OpenVPN. The code stays, and this variable
/// brings it back, for example for the tests.
fn has_wireguard() -> bool {
    std::env::var_os("LEANBROWSER_WIREGUARD").is_some()
}

fn check_kind(profile: &VpnProfile) -> Result<(), String> {
    if profile.is_wireguard() && !has_wireguard() {
        return Err(
            "This is a WireGuard file. LeanBrowser uses OpenVPN, so choose an .ovpn file.".into(),
        );
    }
    Ok(())
}

#[derive(Default)]
pub struct Vpn {
    tunnel: Mutex<Option<Arc<Tunnel>>>,
    /// The profile that pages have to go through. Set for as long as the VPN is on.
    active: Mutex<Option<String>>,
    /// Held while connecting or disconnecting.
    busy: AsyncMutex<()>,
    cancel: Notify,
    /// Stays the same while the app runs, so that page views keep pointing at the tunnel.
    port: OnceLock<u16>,
    /// The saved WireGuard profiles while WireGuard is off, so that they do not get lost.
    aside: Mutex<BTreeMap<String, String>>,
}

/// What is kept between launches, in `vpn.json` in the app's data folder.
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    active: Option<String>,
    profiles: BTreeMap<String, String>,
    /// Usernames and passwords, for the profiles that need them.
    #[serde(default)]
    logins: BTreeMap<String, (String, String)>,
    /// Profiles that are kept but not offered, because WireGuard is off.
    #[serde(default)]
    aside: BTreeMap<String, String>,
}

impl Vpn {
    /// The proxy to use, `None` when the VPN is off, or an error while it is on but not connected.
    pub fn route(&self) -> Result<Option<u16>, String> {
        if self.active.lock().unwrap().is_none() {
            return Ok(None);
        }
        match &*self.tunnel.lock().unwrap() {
            Some(tunnel) => Ok(Some(tunnel.proxy().port())),
            None => {
                Err("The VPN is on but not connected. Turn it off to browse without it.".into())
            }
        }
    }

    /// Connects, and only then ends the tunnel that is in use, if any. So when this fails, that one
    /// goes on.
    async fn start(&self, app: &AppHandle, name: &str) -> Result<(), String> {
        let connected = tokio::select! {
            connected = connect(app, name) => connected?,
            _ = self.cancel.notified() => return Err("Cancelled".into()),
        };
        // The new tunnel needs its port.
        self.tunnel.lock().unwrap().take();
        let port = self.port.get().copied().unwrap_or(0);
        let tunnel = Tunnel::serve(connected, port).await?;
        let port = *self.port.get_or_init(|| tunnel.proxy().port());
        page_view::set_proxy(app, Some(port)).await?;
        *self.tunnel.lock().unwrap() = Some(Arc::new(tunnel));
        *self.active.lock().unwrap() = Some(name.to_string());
        Ok(())
    }
}

/// Connects to a server. When no free one works, the list may be out of date, so this gets the
/// current one and tries once more.
async fn connect(app: &AppHandle, name: &str) -> Result<Connected, String> {
    let profile = || {
        let state = app.state::<AppState>();
        let profile = state.0.lock().unwrap().vpn.profile(name);
        let mut profile = profile
            .ok_or_else(|| format!("{name} is no longer available. Choose another server."))?;
        // Asking for the best server while connected means to leave the one in use.
        if let VpnProfile::OpenVpn(openvpn) = &mut profile {
            if let Some(servers) = &mut openvpn.unrelated_servers {
                let tunnel = app.state::<Vpn>().tunnel.lock().unwrap().clone();
                servers.avoid = tunnel.filter(|_| name == BEST).map(|t| t.server());
            }
        }
        Ok::<_, String>(profile)
    };
    let first = profile()?;
    let error = match Connected::to(&first).await {
        Ok(connected) => return Ok(connected),
        Err(error) => error,
    };
    let is_free = matches!(&first, VpnProfile::OpenVpn(p) if p.unrelated_servers.is_some());
    // While the VPN is on but not connected, this fails, because it would have to go around it.
    if !is_free
        || !matches!(
            update_servers(app, SHORT_DOWNLOAD_LIMIT, Some(name)).await,
            Ok(true)
        )
    {
        return Err(error);
    }
    Connected::to(&profile()?).await
}

/// Loads the profiles, and connects again if the VPN was on when the app closed.
pub fn restore(app: &AppHandle) {
    let list = std::fs::read_to_string(servers_file(app)).ok();
    if let Some(list) = list.and_then(|text| ServerList::parse(&text)) {
        app.state::<AppState>().0.lock().unwrap().vpn.servers = list;
    }
    tauri::async_runtime::spawn(keep_servers_updated(app.clone()));

    let saved: Saved = match std::fs::read(file(app)) {
        Ok(json) => serde_json::from_slice(&json).unwrap_or_default(),
        Err(_) => return,
    };
    {
        let state = app.state::<AppState>();
        let mut core = state.0.lock().unwrap();
        for (name, config) in saved.aside.iter().chain(&saved.profiles) {
            let Ok(profile) = VpnProfile::parse(name, config) else {
                continue;
            };
            if check_kind(&profile).is_ok() {
                core.vpn.add(profile);
            } else {
                let vpn = app.state::<Vpn>();
                vpn.aside
                    .lock()
                    .unwrap()
                    .insert(name.clone(), config.clone());
            }
        }
        for (name, (username, password)) in saved.logins {
            core.vpn.set_login(&name, Login { username, password });
        }
    }
    let Some(name) = saved.active else { return };
    *app.state::<Vpn>().active.lock().unwrap() = Some(name.clone());
    set_state(app, VpnState::Connecting);

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let vpn = app.state::<Vpn>();
        loop {
            {
                let _busy = vpn.busy.lock().await;
                // Turned off, or connected by hand, in the meantime.
                let wanted = vpn.active.lock().unwrap().as_ref() == Some(&name);
                if !wanted || vpn.tunnel.lock().unwrap().is_some() {
                    return;
                }
                match vpn.start(&app, &name).await {
                    Ok(()) => return,
                    Err(error) => set_state(&app, VpnState::Error(error)),
                }
            }
            tokio::time::sleep(RETRY).await;
        }
    });
}

/// Gets the current list of free servers once a week, while the app runs.
async fn keep_servers_updated(app: AppHandle) {
    let mut retry = RETRY_DOWNLOAD;
    loop {
        let age = std::fs::metadata(servers_file(&app))
            .and_then(|m| m.modified())
            .map(|time| time.elapsed().unwrap_or_default());
        if !age.is_ok_and(|age| age < UPDATE_SERVERS_EVERY) {
            if let Err(error) = update_servers(&app, DOWNLOAD_LIMIT, None).await {
                eprintln!("Could not update the VPN servers: {error}");
                tokio::time::sleep(retry).await;
                retry = (retry * 2).min(CHECK_AGAIN);
                continue;
            }
        }
        retry = RETRY_DOWNLOAD;
        tokio::time::sleep(CHECK_AGAIN).await;
    }
}

/// For the app's own downloads. With the VPN on, they go through it like everything else, or not at
/// all.
pub fn agent(app: &AppHandle, timeout: Duration) -> Result<ureq::Agent, String> {
    let proxy = match app.state::<Vpn>().route()? {
        Some(port) => {
            Some(ureq::Proxy::new(&format!("http://127.0.0.1:{port}")).map_err(|e| e.to_string())?)
        }
        None => ureq::Proxy::try_from_env(),
    };
    Ok(ureq::Agent::config_builder()
        .proxy(proxy)
        .https_only(true)
        .timeout_global(Some(timeout))
        .build()
        .into())
}

/// Returns whether the list has changed. It keeps the servers that are in use or `wanted`.
async fn update_servers(
    app: &AppHandle,
    limit: Duration,
    wanted: Option<&str>,
) -> Result<bool, String> {
    let agent = agent(app, limit)?;
    let download = move || agent.get(SERVERS_URL).call()?.body_mut().read_to_string();
    let json = tauri::async_runtime::spawn_blocking(download)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let mut list = ServerList::parse_update(&json).ok_or("there are none in the new list")?;
    let active = app.state::<Vpn>().active.lock().unwrap().clone();
    let (before, text) = {
        let state = app.state::<AppState>();
        let mut core = state.0.lock().unwrap();
        for name in active.as_deref().into_iter().chain(wanted) {
            list.keep(&core.vpn.servers, name);
        }
        let text = list.to_text();
        let before = std::mem::replace(&mut core.vpn.servers, list);
        (before.to_text(), text)
    };
    write_private(&servers_file(app), text.as_bytes()).map_err(|e| e.to_string())?;
    Ok(text != before)
}

/// Phones may close an app's sockets while it is in the background.
pub fn wake(app: &AppHandle) {
    let tunnel = app.state::<Vpn>().tunnel.lock().unwrap().clone();
    if let Some(tunnel) = tunnel {
        tauri::async_runtime::spawn(async move { tunnel.wake().await });
    }
}

#[tauri::command]
pub fn import_vpn_profile(
    app: AppHandle,
    name: String,
    config: String,
) -> Result<VpnStatus, String> {
    let profile = VpnProfile::parse(name, &config)?;
    check_kind(&profile)?;
    lean_browser_tunnel::check(&profile)?;
    let state = app.state::<AppState>();
    state.0.lock().unwrap().vpn.add(profile);
    save(&app)?;
    Ok(status(&app))
}

/// Saves the username and password for a profile.
#[tauri::command]
pub fn set_vpn_login(
    app: AppHandle,
    name: String,
    username: String,
    password: String,
) -> Result<VpnStatus, String> {
    let state = app.state::<AppState>();
    let login = Login { username, password };
    state.0.lock().unwrap().vpn.set_login(&name, login);
    save(&app)?;
    Ok(status(&app))
}

#[tauri::command]
pub fn remove_vpn_profile(app: AppHandle, name: String) -> Result<VpnStatus, String> {
    if app.state::<Vpn>().active.lock().unwrap().as_ref() == Some(&name) {
        return Err("Turn the VPN off before removing the profile it uses.".into());
    }
    app.state::<AppState>().0.lock().unwrap().vpn.remove(&name);
    save(&app)?;
    Ok(status(&app))
}

#[tauri::command]
pub async fn connect_vpn(
    app: AppHandle,
    vpn: State<'_, Vpn>,
    name: String,
) -> Result<VpnStatus, String> {
    // Ends an attempt that is still going, for example for the server used before.
    vpn.cancel.notify_waiters();
    let _busy = vpn.busy.lock().await;
    set_state(&app, VpnState::Connecting);
    match vpn.start(&app, &name).await {
        Ok(()) => save(&app)?,
        // If the VPN was on before, it stays on with the server it had.
        Err(error) => {
            set_state(&app, VpnState::Error(error.clone()));
            return Err(error);
        }
    }
    Ok(status(&app))
}

#[tauri::command]
pub async fn disconnect_vpn(app: AppHandle, vpn: State<'_, Vpn>) -> Result<VpnStatus, String> {
    vpn.cancel.notify_waiters();
    let _busy = vpn.busy.lock().await;
    page_view::set_proxy(&app, None).await?;
    vpn.active.lock().unwrap().take();
    vpn.tunnel.lock().unwrap().take();
    set_state(&app, VpnState::Disconnected);
    save(&app)?;
    Ok(status(&app))
}

#[tauri::command]
pub fn get_vpn_status(app: AppHandle) -> VpnStatus {
    status(&app)
}

fn set_state(app: &AppHandle, state: VpnState) {
    let core = app.state::<AppState>();
    core.0.lock().unwrap().vpn.set_state(state);
}

fn status(app: &AppHandle) -> VpnStatus {
    let vpn = app.state::<Vpn>();
    let active = vpn.active.lock().unwrap().clone();
    let tunnel = vpn.tunnel.lock().unwrap().clone();
    let state = app.state::<AppState>();
    let core = state.0.lock().unwrap();
    let mut status = core.vpn.status();
    if let (Some(name), Some(tunnel)) = (&active, tunnel) {
        status.state = if let Some(error) = tunnel.error() {
            VpnState::Error(error.into())
        } else if tunnel.is_up() {
            VpnState::Connected {
                server_name: name.clone(),
                endpoint: tunnel.server(),
            }
        } else {
            VpnState::Reconnecting
        };
    }
    status.active_profile = active;
    status
}

fn file(app: &AppHandle) -> PathBuf {
    app.path()
        .app_data_dir()
        .unwrap_or_default()
        .join("vpn.json")
}

fn servers_file(app: &AppHandle) -> PathBuf {
    file(app).with_file_name("vpn-servers.tsv")
}

fn save(app: &AppHandle) -> Result<(), String> {
    let vpn = app.state::<Vpn>();
    let mut saved = Saved {
        active: vpn.active.lock().unwrap().clone(),
        aside: vpn.aside.lock().unwrap().clone(),
        ..Saved::default()
    };
    for profile in app.state::<AppState>().0.lock().unwrap().vpn.profiles() {
        let name = profile.name().to_string();
        if let Some(login) = profile.login() {
            let login = (login.username.clone(), login.password.clone());
            saved.logins.insert(name.clone(), login);
        }
        saved.profiles.insert(name, profile.raw_config().into());
    }
    let json = serde_json::to_vec_pretty(&saved).map_err(|e| e.to_string())?;
    write_private(&file(app), &json).map_err(|e| format!("Could not save the VPN profiles: {e}"))
}

/// For files with private keys or history, which only this user may read.
pub fn write_private(path: &Path, data: &[u8]) -> io::Result<()> {
    use std::io::Write;
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let new = path.with_extension("json.new");
    let _ = std::fs::remove_file(&new);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&new)?;
    file.write_all(data)?;
    file.sync_all()?;
    std::fs::rename(new, path)
}
