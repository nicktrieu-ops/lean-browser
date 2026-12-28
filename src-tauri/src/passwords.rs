//! Saves passwords and fills them in, when the person presses the key in the address bar.
//!
//! The passwords themselves are in the password store of the system: the Keychain on a Mac, the
//! Credential Manager on Windows, and the Secret Service (GNOME Keyring, KWallet) on Linux. The app
//! only keeps a list of the sites and user names, which those stores can't give.
//!
//! Pages have no way to ask for a password. The app reads and fills only the page itself, never
//! frames in it, and only a site with exactly the same address gets one.

use crate::page_view;
use keyring::Entry;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use tauri::{AppHandle, Manager, Url};

const SERVICE: &str = "LeanBrowser";

/// The password field that shows, and the field for the name before it.
const FIND: &str = r#"
const shows = (field) => field.getClientRects().length > 0 && !field.disabled && !field.readOnly;
const fields = [...document.querySelectorAll("input")].filter(shows);
const secrets = fields.filter((field) => field.type === "password");
const secret = secrets.find((field) => field.value) || secrets[0];
const named = fields.filter((field) => /^(text|email|tel)$/.test(field.type));
const before = secret ? fields.slice(0, fields.indexOf(secret)) : fields;
const user = named.find((field) => /username|email/.test(field.autocomplete)) ||
  before.filter((field) => named.includes(field) && field.form === secret?.form).pop();
"#;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Login {
    /// Where it is for, such as `https://example.com`.
    site: String,
    user: String,
}

/// What the page has typed in its fields.
#[derive(Deserialize)]
struct Typed {
    site: String,
    user: String,
    password: String,
    /// Whether there is a field for a password.
    asks: bool,
}

#[derive(Serialize)]
pub struct PageLogins {
    site: String,
    asks: bool,
    /// The user name with a password that could be saved.
    typed: Option<String>,
    saved: Vec<String>,
}

fn file(app: &AppHandle) -> PathBuf {
    app.path().app_data_dir().unwrap_or_default().join("logins.json")
}

fn load(app: &AppHandle) -> Vec<Login> {
    fs::read(file(app)).ok().and_then(|json| serde_json::from_slice(&json).ok()).unwrap_or_default()
}

fn save(app: &AppHandle, logins: &[Login]) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(logins).map_err(|e| e.to_string())?;
    fs::write(file(app), json).map_err(|e| e.to_string())
}

/// The store may ask the person for permission, so this can take a while.
async fn in_store<T: Send + 'static>(
    login: Login,
    action: impl FnOnce(Entry) -> keyring::Result<T> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || {
        action(Entry::new(SERVICE, &format!("{} {}", login.site, login.user))?)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("The password store of your computer did not do it: {e}"))
}

fn site_of(url: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.origin().ascii_serialization())
}

/// Reads the page that is open. `None` if it is another one by the time it answers.
async fn read(app: &AppHandle) -> Option<Typed> {
    let site = site_of(&page_view::url(app).await?)?;
    let script = format!(
        r#"(() => {{ {FIND}
        return {{ site: location.origin, asks: !!secret, user: user?.value || "", password: secret?.value || "" }};
        }})()"#
    );
    let typed: Typed = serde_json::from_str(&page_view::ask(app, &script).await?).ok()?;
    (typed.site == site).then_some(typed)
}

fn fill_script(login: &Login, password: &str) -> Result<String, String> {
    let json = |text: &str| serde_json::to_string(text).map_err(|e| e.to_string());
    let (site, user, password) = (json(&login.site)?, json(&login.user)?, json(password)?);
    // Frameworks such as React only notice a value that is set this way.
    Ok(format!(
        r#"(() => {{ {FIND}
        if (location.origin !== {site} || !secret) return false;
        const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
        for (const [field, value] of [[user, {user}], [secret, {password}]]) {{
          if (!field || !value) continue;
          set.call(field, value);
          for (const name of ["input", "change"]) field.dispatchEvent(new Event(name, {{ bubbles: true }}));
        }}
        secret.focus();
        return true;
        }})()"#
    ))
}

#[tauri::command]
pub async fn page_logins(app: AppHandle) -> Option<PageLogins> {
    let typed = read(&app).await?;
    let saved = load(&app).into_iter().filter(|login| login.site == typed.site).map(|login| login.user);
    Some(PageLogins {
        saved: saved.collect(),
        asks: typed.asks,
        typed: (!typed.password.is_empty()).then_some(typed.user),
        site: typed.site,
    })
}

/// Saves what is typed in the page, in place of an older password for the same name. `site` is the
/// one that the person saw.
#[tauri::command]
pub async fn save_login(app: AppHandle, site: String) -> Result<(), String> {
    let typed = read(&app).await.filter(|typed| typed.site == site && !typed.password.is_empty());
    let typed = typed.ok_or("The page has no password any more. Type it again, and save it before you sign in.")?;
    let login = Login { site, user: typed.user };
    in_store(login.clone(), move |entry| entry.set_password(&typed.password)).await?;
    let mut logins = load(&app);
    if !logins.contains(&login) {
        logins.push(login);
        logins.sort();
        save(&app, &logins)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn fill_login(app: AppHandle, login: Login) -> Result<(), String> {
    let password = in_store(login.clone(), |entry| entry.get_password()).await?;
    let done = page_view::ask(&app, &fill_script(&login, &password)?).await;
    if done.as_deref() == Some("true") {
        Ok(())
    } else {
        Err("The page has no field for the password any more.".into())
    }
}

#[tauri::command(async)]
pub fn list_logins(app: AppHandle) -> Vec<Login> {
    load(&app)
}

#[tauri::command]
pub async fn remove_login(app: AppHandle, login: Login) -> Result<(), String> {
    in_store(login.clone(), |entry| match entry.delete_credential() {
        Err(keyring::Error::NoEntry) => Ok(()), // The person deleted it in the store itself.
        other => other,
    })
    .await?;
    let logins: Vec<_> = load(&app).into_iter().filter(|other| *other != login).collect();
    save(&app, &logins)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_site_is_its_whole_address() {
        assert_eq!(site_of("https://example.com/login?a=b").as_deref(), Some("https://example.com"));
        assert_eq!(site_of("https://example.com:8443/").as_deref(), Some("https://example.com:8443"));
        assert_ne!(site_of("http://example.com/"), site_of("https://example.com/"));
        assert_ne!(site_of("https://example.com.evil.test/"), site_of("https://example.com/"));
        assert_eq!(site_of("about:blank"), None);
        assert_eq!(site_of("file:///tmp/a.html"), None);
    }

    #[test]
    fn a_password_can_not_become_code() {
        let login = Login { site: "https://example.com".into(), user: "me\"); steal(\"".into() };
        let script = fill_script(&login, "\"; alert(1); //\n").unwrap();
        assert!(script.contains(r#""me\"); steal(\"""#));
        assert!(script.contains(r#""\"; alert(1); //\n""#));
    }
}
