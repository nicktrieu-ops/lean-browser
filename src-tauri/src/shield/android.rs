//! Android's web view asks the plugin about each request, on threads of its own, and the plugin asks
//! this.

use jni::objects::{JClass, JString};
use jni::sys::jboolean;
use jni::JNIEnv;
use lean_browser_core::adblock::guess_kind;
use std::sync::OnceLock;
use tauri::AppHandle;

static APP: OnceLock<AppHandle> = OnceLock::new();

pub fn start(app: &AppHandle) {
    let _ = APP.set(app.clone());
}

/// `Shield.blocks` in `browser-view/android`.
#[no_mangle]
pub extern "system" fn Java_dev_leanbrowser_browserview_Shield_blocks(
    mut env: JNIEnv,
    _: JClass,
    url: JString,
    page: JString,
    accept: JString,
) -> jboolean {
    let mut text = |value: JString| env.get_string(&value).map(String::from);
    let (Some(app), Ok(url), Ok(page), Ok(accept)) = (APP.get(), text(url), text(page), text(accept))
    else {
        return 0;
    };
    super::should_block(app, &url, &page, guess_kind(&accept, &url)).into()
}
