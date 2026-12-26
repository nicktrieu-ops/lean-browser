//! Connects to the first ten free servers, one at a time and once each, as the app's Connect
//! button does, and says which ones lead to the internet.

use lean_browser_core::{ServerList, VpnProfile};
use lean_browser_tunnel::Tunnel;
use std::time::Instant;

#[tokio::main]
async fn main() {
    let list = ServerList::default();
    let mut working = 0;
    for server in list.servers().iter().take(10) {
        let mut profile = list.profile(&server.name).unwrap();
        profile.remotes.truncate(1);
        let start = Instant::now();
        let result = Tunnel::start(&VpnProfile::OpenVpn(Box::new(profile)), 0).await;
        working += usize::from(result.is_ok());
        let result = result.map_or("does not work", |_| "works");
        println!("{} {result} after {:.1?}", server.country, start.elapsed());
    }
    println!("{working} of 10 work");
}
