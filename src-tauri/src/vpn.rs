//! Turns the VPN on and off: runs the tunnel, points the page view at it, and remembers both the
//! profiles and whether the VPN was on.
//!
//! While the VPN is on, pages load through it or not at all, also at launch and while switching
//! servers. Only turning it off makes them load directly again.

use crate::{page_view, AppState};
use lean_browser_core::{Login, VpnProfile, VpnState, VpnStatus};
use lean_browser_tunnel::Tunnel;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tauri::{AppHandle, Manager, State};
use tokio::sync::{Mutex as AsyncMutex, Notify};

const RETRY: Duration = Duration::from_secs(5);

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
}

/// What is kept between launches, in `vpn.json` in the app's data folder.
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    active: Option<String>,
    profiles: BTreeMap<String, String>,
    /// Usernames and passwords, for the profiles that need them.
    #[serde(default)]
    logins: BTreeMap<String, (String, String)>,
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

    async fn start(&self, app: &AppHandle, name: &str) -> Result<(), String> {
        let profile = app
            .state::<AppState>()
            .0
            .lock()
            .unwrap()
            .vpn
            .profile(name)
            .cloned()
            .ok_or_else(|| format!("No profile named {name}"))?;
        // The old tunnel, if any, uses the port that the new one needs.
        self.tunnel.lock().unwrap().take();
        let port = self.port.get().copied().unwrap_or(0);
        let tunnel = tokio::select! {
            tunnel = Tunnel::start(&profile, port) => tunnel?,
            _ = self.cancel.notified() => return Err("Cancelled".into()),
        };
        let port = *self.port.get_or_init(|| tunnel.proxy().port());
        page_view::set_proxy(app, Some(port)).await?;
        *self.tunnel.lock().unwrap() = Some(Arc::new(tunnel));
        *self.active.lock().unwrap() = Some(name.to_string());
        Ok(())
    }
}

/// Loads the profiles, and connects again if the VPN was on when the app closed.
pub fn restore(app: &AppHandle) {
    let saved: Saved = match std::fs::read(file(app)) {
        Ok(json) => serde_json::from_slice(&json).unwrap_or_default(),
        Err(_) => return,
    };
    {
        let state = app.state::<AppState>();
        let mut core = state.0.lock().unwrap();
        for (name, config) in &saved.profiles {
            if let Ok(profile) = VpnProfile::parse(name, config) {
                core.vpn.add(profile);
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
    let _busy = vpn.busy.lock().await;
    set_state(&app, VpnState::Connecting);
    match vpn.start(&app, &name).await {
        Ok(()) => save(&app)?,
        // If the VPN was on before, it stays on, so this does not make pages load directly.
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
                endpoint: core
                    .vpn
                    .profile(name)
                    .map(|p| p.endpoint())
                    .unwrap_or_default(),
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

fn save(app: &AppHandle) -> Result<(), String> {
    let active = app.state::<Vpn>().active.lock().unwrap().clone();
    let mut saved = Saved {
        active,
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

/// The file holds private keys, so only this user may read it.
fn write_private(path: &Path, data: &[u8]) -> io::Result<()> {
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
