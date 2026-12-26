//! Checks that a server leads to the internet. Some accept every client and then pass nothing on.

use super::session::{Failure, Session};
use crate::engine::{self, PacketQueue};
use smoltcp::iface::SocketSet;
use smoltcp::socket::dns::{self, GetQueryResultError};
use smoltcp::socket::tcp::{self, State};
use smoltcp::time::Instant as StackInstant;
use smoltcp::wire::DnsQueryType;
use std::future::poll_fn;
use std::task::Poll;
use std::time::Duration;

/// Enough for a lost packet or two on a slow server.
const TIMEOUT: Duration = Duration::from_secs(8);

/// Looks up the site (`host:port`) and opens a connection to it, both through the server.
pub async fn reach(session: &mut Session, site: &str) -> Result<(), Failure> {
    let leads_nowhere = || {
        let server = session.server();
        Failure::Lost(format!(
            "The server at {server} does not lead to the internet"
        ))
    };
    let failure = leads_nowhere();
    match tokio::time::timeout(TIMEOUT, try_to_reach(session, site)).await {
        Ok(Ok(true)) => Ok(()),
        Ok(Err(why)) => Err(why),
        _ => Err(failure),
    }
}

async fn try_to_reach(session: &mut Session, site: &str) -> Result<bool, Failure> {
    let network = &session
        .settings()
        .expect("connected sessions have them")
        .network;
    let Some((host, Ok(port))) = site.rsplit_once(':').map(|(h, p)| (h, p.parse::<u16>())) else {
        return Ok(false);
    };
    let mut packets = PacketQueue::new(network.mtu);
    let mut interface = engine::interface(&mut packets);
    engine::set_addresses(&mut interface, network);
    let mut sockets = SocketSet::new(Vec::new());
    let lookup = sockets.add(dns::Socket::new(&engine::dns_servers(network), Vec::new()));
    let buffer = || tcp::SocketBuffer::new(vec![0; 1024]);
    let connection = sockets.add(tcp::Socket::new(buffer(), buffer()));
    let Ok(query) = sockets.get_mut::<dns::Socket>(lookup).start_query(
        interface.context(),
        host,
        DnsQueryType::A,
    ) else {
        return Ok(false);
    };
    let mut query = Some(query);

    let mut timer = tokio::time::interval(Duration::from_millis(50));
    poll_fn(|cx| {
        while timer.poll_tick(cx).is_ready() {
            session.tick()?;
        }
        session.poll(cx, &mut packets.received)?;
        interface.poll(StackInstant::now(), &mut packets, &mut sockets);

        if let Some(handle) = query {
            match sockets
                .get_mut::<dns::Socket>(lookup)
                .get_query_result(handle)
            {
                Ok(addresses) => {
                    query = None;
                    let socket = sockets.get_mut::<tcp::Socket>(connection);
                    let from = rand::random_range(engine::FIRST_PORT..=u16::MAX);
                    let opened = addresses.first().is_some_and(|to| {
                        socket
                            .connect(interface.context(), (*to, port), from)
                            .is_ok()
                    });
                    if !opened {
                        return Poll::Ready(Ok(false));
                    }
                }
                Err(GetQueryResultError::Pending) => {}
                Err(GetQueryResultError::Failed) => return Poll::Ready(Ok(false)),
            }
        }
        let socket = sockets.get_mut::<tcp::Socket>(connection);
        let done = match socket.state() {
            _ if query.is_some() => None,
            State::Established => {
                socket.abort();
                Some(true)
            }
            State::Closed => Some(false),
            _ => None,
        };

        interface.poll(StackInstant::now(), &mut packets, &mut sockets);
        for packet in packets.outgoing.drain(..) {
            session.send(packet);
        }
        session.flush(cx);
        done.map_or(Poll::Pending, |worked| Poll::Ready(Ok(worked)))
    })
    .await
}
