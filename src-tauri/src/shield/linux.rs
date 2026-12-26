//! WebKitGTK keeps rules as "user content filters".

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_void, CString};
use std::ptr::null_mut;
use tauri::{AppHandle, Manager, Webview};
use tokio::sync::oneshot;
use webkit2gtk::ffi::*;
use webkit2gtk::gio::ffi::GAsyncResult;
use webkit2gtk::glib::ffi::{g_bytes_new, g_bytes_unref, GError};
use webkit2gtk::glib::gobject_ffi::{g_object_unref, GObject};
use webkit2gtk::glib::translate::{from_glib_full, ToGlibPtr};
use webkit2gtk::{Error, UserContentManagerExt, WebViewExt};

struct Filter(*mut WebKitUserContentFilter);

impl Drop for Filter {
    fn drop(&mut self) {
        unsafe { webkit_user_content_filter_unref(self.0) }
    }
}

thread_local! {
    /// Only on the main thread, like all of WebKit.
    static FILTERS: RefCell<HashMap<&'static str, Filter>> = RefCell::default();
}

struct Job {
    name: &'static str,
    save: bool,
    done: oneshot::Sender<Result<(), String>>,
}

unsafe extern "C" fn finish(store: *mut GObject, result: *mut GAsyncResult, job: *mut c_void) {
    let job = Box::from_raw(job as *mut Job);
    let store = store as *mut WebKitUserContentFilterStore;
    let mut error: *mut GError = null_mut();
    let filter = if job.save {
        webkit_user_content_filter_store_save_finish(store, result, &mut error)
    } else {
        webkit_user_content_filter_store_load_finish(store, result, &mut error)
    };
    let answer = if filter.is_null() {
        let error: Error = from_glib_full(error);
        Err(format!("{}: {error}", job.name))
    } else {
        FILTERS.with_borrow_mut(|filters| filters.insert(job.name, Filter(filter)));
        Ok(())
    };
    let _ = job.done.send(answer);
}

/// Loads a filter that is in the store, or puts one there.
async fn run(app: &AppHandle, name: &'static str, json: Option<String>) -> Result<(), String> {
    let folder = app.path().app_data_dir().map_err(|e| e.to_string())?.join("filters/compiled");
    let folder = CString::new(folder.to_string_lossy().as_ref()).map_err(|e| e.to_string())?;
    let id = CString::new(name).map_err(|e| e.to_string())?;
    let (done, answer) = oneshot::channel();
    app.run_on_main_thread(move || unsafe {
        let store = webkit_user_content_filter_store_new(folder.as_ptr());
        let job = Box::new(Job { name, save: json.is_some(), done });
        let job = Box::into_raw(job) as *mut c_void;
        if let Some(json) = json {
            let bytes = g_bytes_new(json.as_ptr() as *const c_void, json.len());
            webkit_user_content_filter_store_save(store, id.as_ptr(), bytes, null_mut(), Some(finish), job);
            g_bytes_unref(bytes);
        } else {
            webkit_user_content_filter_store_load(store, id.as_ptr(), null_mut(), Some(finish), job);
        }
        // The task holds on to the store until it is done.
        g_object_unref(store as *mut GObject);
    })
    .map_err(|e| e.to_string())?;
    answer.await.map_err(|e| e.to_string())?
}

pub async fn load(app: &AppHandle, name: &'static str) -> bool {
    run(app, name, None).await.is_ok()
}

pub async fn compile(app: &AppHandle, name: &'static str, json: String) -> Result<(), String> {
    run(app, name, Some(json)).await
}

pub fn apply(app: &AppHandle, names: Vec<&'static str>) {
    for page in crate::page_view::tabs(app) {
        let _ = protect(&page, names.clone());
    }
}

pub fn protect(page: &Webview, names: Vec<&'static str>) -> tauri::Result<()> {
    page.with_webview(move |view| {
        let Some(manager) = view.inner().user_content_manager() else {
            return;
        };
        manager.remove_all_filters();
        FILTERS.with_borrow(|filters| {
            for filter in names.iter().filter_map(|name| filters.get(name)) {
                unsafe { webkit_user_content_manager_add_filter(manager.to_glib_none().0, filter.0) }
            }
        });
    })
}
