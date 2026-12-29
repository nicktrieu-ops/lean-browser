//! WebView2 asks about each request before it goes out.

use std::cell::RefCell;
use std::rc::Rc;
use tauri::{AppHandle, Webview};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{NavigationStartingEventHandler, WebResourceRequestedEventHandler};
use windows::core::{w, Interface, HSTRING, PWSTR};

/// Reads a string that WebView2 hands out.
unsafe fn text(get: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>) -> windows::core::Result<String> {
    let mut value = PWSTR::null();
    get(&mut value)?;
    Ok(webview2_com::take_pwstr(value))
}

fn without_fragment(url: &str) -> &str {
    url.split('#').next().unwrap_or_default()
}

fn kind(context: COREWEBVIEW2_WEB_RESOURCE_CONTEXT) -> &'static str {
    match context {
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => "sub_frame",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => "stylesheet",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => "image",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA => "media",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => "font",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => "script",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST
        | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH
        | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_EVENT_SOURCE => "xmlhttprequest",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET => "websocket",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING => "ping",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_CSP_VIOLATION_REPORT => "csp_report",
        _ => "other",
    }
}

pub fn protect(app: &AppHandle, page: &Webview) -> tauri::Result<()> {
    let app = app.clone();
    page.with_webview(move |view| {
        if let Err(error) = unsafe { listen(app, view) } {
            eprintln!("Could not start the ad blocker for a page: {error}");
        }
    })
}

unsafe fn listen(app: AppHandle, view: tauri::webview::PlatformWebview) -> windows::core::Result<()> {
    let environment = view.environment();
    let webview = view.controller().CoreWebView2()?;
    let mut token = 0;

    // The address of the page that is open or on its way, which always loads.
    let page = Rc::new(RefCell::new(text(|value| webview.Source(value))?));
    let next = page.clone();
    let navigation = NavigationStartingEventHandler::create(Box::new(move |_, args| {
        if let Some(args) = args {
            *next.borrow_mut() = text(|value| args.Uri(value))?;
        }
        Ok(())
    }));
    webview.add_NavigationStarting(&navigation, &mut token)?;

    // The newer call also covers frames of other sites, which is what most ads are.
    match webview.cast::<ICoreWebView2_22>() {
        Ok(webview) => webview.AddWebResourceRequestedFilterWithRequestSourceKinds(
            w!("*"),
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
            COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
        )?,
        Err(_) => {
            webview.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?
        }
    }
    let requested = WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let request = args.Request()?;
        let url = text(|value| request.Uri(value))?;
        let mut context = Default::default();
        args.ResourceContext(&mut context)?;
        let page = page.borrow().clone();
        let is_page = context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT
            && without_fragment(&url) == without_fragment(&page);
        if !is_page && super::should_block(&app, &url, &page, kind(context)) {
            let blocked = environment.CreateWebResourceResponse(
                None,
                403,
                &HSTRING::from("Blocked"),
                &HSTRING::from("Access-Control-Allow-Origin: *"),
            )?;
            args.SetResponse(&blocked)?;
        }
        Ok(())
    }));
    webview.add_WebResourceRequested(&requested, &mut token)?;

    // The page starts to load before this runs. One that is already there, such as from this
    // computer or a cache, seems not to ask about its requests, so it loads again.
    if text(|value| webview.Source(value))?.starts_with("http") {
        eprintln!("The page opened before the ad blocker, so it loads again");
        webview.Reload()?;
    }
    Ok(())
}
