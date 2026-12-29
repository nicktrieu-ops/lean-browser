//! Sends the traffic of all web views through a SOCKS5 proxy, which macOS 14 and later can do.
//!
//! The functions are looked up while running, because linking to them would keep the app from
//! starting on older versions.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{msg_send, sel, MainThreadMarker};
use objc2_foundation::{NSArray, NSObjectProtocol};
use objc2_web_kit::{WKWebViewConfiguration, WKWebsiteDataStore};
use std::cell::RefCell;
use std::ffi::{c_char, c_void, CStr, CString};

type CreateHost = unsafe extern "C" fn(*const c_char, *const c_char) -> *mut AnyObject;
type CreateSocks = unsafe extern "C" fn(*mut AnyObject) -> *mut AnyObject;

thread_local! {
    /// The cookies and files of the private tabs, which are only in memory.
    static PRIVATE: RefCell<Option<Retained<WKWebsiteDataStore>>> = RefCell::default();
}

/// `None` goes back to loading pages directly.
pub fn set(port: Option<u16>) -> Result<(), String> {
    let main_thread = MainThreadMarker::new().ok_or("Not on the main thread")?;
    let store = unsafe { WKWebsiteDataStore::defaultDataStore(main_thread) };
    set_for(&store, port)
}

/// For a new private tab. `first` forgets what the private tabs before it had.
pub fn private_configuration(
    port: Option<u16>,
    first: bool,
) -> Result<Retained<WKWebViewConfiguration>, String> {
    let main_thread = MainThreadMarker::new().ok_or("Not on the main thread")?;
    let kept = PRIVATE.with_borrow_mut(|store| store.take().filter(|_| !first));
    let store = match kept {
        Some(store) => store,
        None => {
            let store = unsafe { WKWebsiteDataStore::nonPersistentDataStore(main_thread) };
            set_for(&store, port)?;
            store
        }
    };
    let configuration = unsafe { WKWebViewConfiguration::new(main_thread) };
    unsafe { configuration.setWebsiteDataStore(&store) };
    PRIVATE.set(Some(store));
    Ok(configuration)
}

/// Lets go of the private tabs' cookies and files.
pub fn end_private() {
    PRIVATE.take();
}

fn set_for(store: &WKWebsiteDataStore, port: Option<u16>) -> Result<(), String> {
    if !store.respondsToSelector(sel!(setProxyConfigurations:)) {
        return match port {
            Some(_) => Err("The VPN needs macOS 14 or later.".into()),
            None => Ok(()),
        };
    }
    let configs: Vec<Retained<AnyObject>> = match port {
        Some(port) => vec![socks_config(port).ok_or("Could not set up the VPN proxy")?],
        None => Vec::new(),
    };
    let configs = NSArray::from_retained_slice(&configs);
    unsafe {
        let _: () = msg_send![store, setProxyConfigurations: &*configs];
    }
    Ok(())
}

fn socks_config(port: u16) -> Option<Retained<AnyObject>> {
    let port = CString::new(port.to_string()).ok()?;
    unsafe {
        let create_host: CreateHost =
            std::mem::transmute(network_function(c"nw_endpoint_create_host")?);
        let create_socks: CreateSocks =
            std::mem::transmute(network_function(c"nw_proxy_config_create_socksv5")?);
        // Both return an object that the caller owns.
        let endpoint = Retained::from_raw(create_host(c"127.0.0.1".as_ptr(), port.as_ptr()))?;
        Retained::from_raw(create_socks(Retained::as_ptr(&endpoint).cast_mut()))
    }
}

unsafe fn network_function(name: &CStr) -> Option<*mut c_void> {
    let library = libc::dlopen(
        c"/System/Library/Frameworks/Network.framework/Network".as_ptr(),
        libc::RTLD_LAZY,
    );
    let function = libc::dlsym(library, name.as_ptr());
    (!library.is_null() && !function.is_null()).then_some(function)
}
