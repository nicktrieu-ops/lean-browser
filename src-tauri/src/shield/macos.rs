//! WebKit on macOS keeps rules as "content rule lists".

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_foundation::{NSError, NSString};
use objc2_web_kit::{WKContentRuleList, WKContentRuleListStore, WKUserContentController};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use tauri::{AppHandle, Webview};
use tokio::sync::oneshot;

thread_local! {
    /// Only on the main thread, like all of WebKit.
    static LISTS: RefCell<HashMap<&'static str, Retained<WKContentRuleList>>> = RefCell::default();
}

/// Loads a list that is in the store, or puts one there.
async fn run(app: &AppHandle, name: &'static str, json: Option<String>) -> Result<(), String> {
    let (done, answer) = oneshot::channel();
    app.run_on_main_thread(move || {
        let done = Cell::new(Some(done));
        let finish = RcBlock::new(move |list: *mut WKContentRuleList, error: *mut NSError| {
            let answer = match unsafe { Retained::retain(list) } {
                Some(list) => {
                    LISTS.with_borrow_mut(|lists| lists.insert(name, list));
                    Ok(())
                }
                None => {
                    let error = unsafe { error.as_ref() };
                    let error = error.map(|e| e.localizedDescription().to_string());
                    Err(format!("{name}: {}", error.unwrap_or_default()))
                }
            };
            if let Some(done) = done.take() {
                let _ = done.send(answer);
            }
        });
        let store = MainThreadMarker::new()
            .and_then(|main| unsafe { WKContentRuleListStore::defaultStore(main) });
        // Without a store, dropping `finish` ends the wait.
        let Some(store) = store else { return };
        let id = NSString::from_str(name);
        unsafe {
            if let Some(json) = json {
                store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
                    Some(&id),
                    Some(&NSString::from_str(&json)),
                    Some(&finish),
                );
            } else {
                store.lookUpContentRuleListForIdentifier_completionHandler(Some(&id), Some(&finish));
            }
        }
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
        let controller = view.controller() as *const WKUserContentController;
        let Some(controller) = (unsafe { controller.as_ref() }) else {
            return;
        };
        LISTS.with_borrow(|lists| unsafe {
            controller.removeAllContentRuleLists();
            for list in names.iter().filter_map(|name| lists.get(name)) {
                controller.addContentRuleList(list);
            }
        });
    })
}
