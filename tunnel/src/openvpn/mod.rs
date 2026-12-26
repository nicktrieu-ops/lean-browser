//! An OpenVPN client. It keeps a session with one of the profile's servers, and starts a new one
//! when that ends.

mod keys;
mod probe;
mod session;
mod settings;
mod tls;
mod transport;
mod wrap;

use crate::link::Network;
use lean_browser_core::openvpn::{OpenVpnProfile, UnrelatedServers};
use rustls::ClientConfig;
use session::{Failure, Session};
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::task::JoinSet;

const RETRY: Duration = Duration::from_secs(3);
const RETRY_AT_MOST: Duration = Duration::from_secs(30);
/// How long one of several unrelated servers may take before the next one is tried as well.
const HEAD_START: Duration = Duration::from_secs(1);
/// The same for the server that the user chose. Working ones took up to 3 seconds from the other
/// side of the world, and broken ones often take 6 to say so.
const HEAD_START_OF_CHOSEN: Duration = Duration::from_secs(4);
/// After this many without success, the rest follow faster.
const PATIENT_TRIES: usize = 8;
const SHORT_HEAD_START: Duration = Duration::from_millis(500);

type Connecting = Pin<Box<dyn Future<Output = Result<Session, String>> + Send>>;

enum State {
    Connected(Box<Session>),
    Connecting(Connecting),
    /// The server turned this client down after a connection that worked. Trying on could get
    /// the account locked.
    Refused(String),
}

pub struct OpenVpn {
    profile: Arc<OpenVpnProfile>,
    tls: Arc<ClientConfig>,
    state: State,
}

/// Finds mistakes in a profile that show without connecting.
pub fn check(profile: &OpenVpnProfile) -> Result<(), String> {
    tls::client_config(profile)?;
    wrap::Wrap::new(profile)?;
    Ok(())
}

impl OpenVpn {
    pub async fn connect(profile: &OpenVpnProfile) -> Result<(Self, Network), String> {
        if profile.asks_login && profile.login.is_none() {
            return Err("Enter the username and password for this VPN first".into());
        }
        let tls = tls::client_config(profile)?;
        let profile = Arc::new(profile.clone());
        let session = match try_servers(&profile, &tls).await {
            Ok(session) => session,
            Err(Failure::Refused(why) | Failure::Lost(why)) => return Err(why),
        };
        let network = network(&session);
        let link = Self {
            profile,
            tls,
            state: State::Connected(Box::new(session)),
        };
        Ok((link, network))
    }

    fn reconnect(&mut self) {
        let (profile, tls) = (self.profile.clone(), self.tls.clone());
        // Also drops the old session, which tells the server.
        self.state = State::Connecting(Box::pin(async move {
            let mut wait = RETRY;
            loop {
                match try_servers(&profile, &tls).await {
                    Ok(session) => return Ok(session),
                    Err(Failure::Refused(why)) => return Err(why),
                    Err(Failure::Lost(_)) => tokio::time::sleep(wait).await,
                }
                wait = (wait * 2).min(RETRY_AT_MOST);
            }
        }));
    }

    fn check(&mut self, result: Result<(), Failure>) {
        match result {
            Ok(()) => {}
            Err(Failure::Lost(_)) => self.reconnect(),
            // Another one may not.
            Err(Failure::Refused(_)) if self.profile.unrelated_servers.is_some() => {
                self.reconnect()
            }
            Err(Failure::Refused(why)) => self.state = State::Refused(why),
        }
    }

    pub fn poll(
        &mut self,
        cx: &mut Context<'_>,
        received: &mut VecDeque<Vec<u8>>,
    ) -> Option<Network> {
        if let State::Connected(session) = &mut self.state {
            let result = session.poll(cx, received);
            self.check(result);
        }
        if let State::Connecting(connecting) = &mut self.state {
            match connecting.as_mut().poll(cx) {
                Poll::Pending => {}
                Poll::Ready(Err(why)) => self.state = State::Refused(why),
                Poll::Ready(Ok(session)) => {
                    let network = network(&session);
                    self.state = State::Connected(Box::new(session));
                    // The new session has to be polled once to be woken by its socket.
                    cx.waker().wake_by_ref();
                    return Some(network);
                }
            }
        }
        None
    }

    pub fn tick(&mut self) {
        if let State::Connected(session) = &mut self.state {
            let result = session.tick();
            self.check(result);
        }
    }

    pub fn send(&mut self, packet: Vec<u8>) {
        if let State::Connected(session) = &mut self.state {
            session.send(packet);
        }
    }

    pub fn flush(&mut self, cx: &mut Context<'_>) {
        if let State::Connected(session) = &mut self.state {
            session.flush(cx);
        }
    }

    pub fn is_up(&self) -> bool {
        matches!(self.state, State::Connected(_))
    }

    /// Why this has given up, if it has.
    pub fn error(&self) -> Option<&str> {
        match &self.state {
            State::Refused(why) => Some(why),
            _ => None,
        }
    }

    pub fn rebind(&mut self) {
        let done = match &mut self.state {
            State::Connected(session) => session.rebind(),
            State::Refused(_) => true,
            State::Connecting(_) => false,
        };
        if !done {
            self.reconnect();
        }
    }
}

fn network(session: &Session) -> Network {
    let settings = session.settings().expect("connected sessions have them");
    let server = session.server().to_string();
    Network {
        server,
        ..settings.network.clone()
    }
}

/// Tries the servers in turn. One that refuses this client ends the search, since the others
/// belong to the same provider.
async fn try_servers(
    profile: &Arc<OpenVpnProfile>,
    tls: &Arc<ClientConfig>,
) -> Result<Session, Failure> {
    let mut remotes: Vec<_> = profile.remotes.iter().collect();
    if profile.random {
        for i in (1..remotes.len()).rev() {
            remotes.swap(i, rand::random_range(0..=i));
        }
    }
    if let Some(servers) = &profile.unrelated_servers {
        return first_to_work(profile, servers, tls).await;
    }
    let mut failure = Failure::Lost("The profile has no server".into());
    for remote in remotes {
        let login = profile.login.clone();
        match Session::connect(profile.clone(), remote, login, tls.clone()).await {
            Err(Failure::Lost(why)) => failure = Failure::Lost(why),
            result => return result,
        }
    }
    Err(failure)
}

/// Tries unrelated servers, a few at a time, until one accepts this client and leads to the internet.
async fn first_to_work(
    profile: &Arc<OpenVpnProfile>,
    servers: &UnrelatedServers,
    tls: &Arc<ClientConfig>,
) -> Result<Session, Failure> {
    // Dropping this ends the attempts that are still going.
    let mut attempts = JoinSet::new();
    let mut remotes = profile.remotes.iter().cloned();
    for tried in 0.. {
        let next = remotes.next();
        let last = next.is_none();
        if let Some(remote) = next {
            let (profile, tls, site) = (profile.clone(), tls.clone(), servers.site.clone());
            attempts.spawn(async move {
                let login = profile.login.clone();
                let mut session = Session::connect(profile, &remote, login, tls).await?;
                probe::reach(&mut session, &site).await?;
                Ok::<_, Failure>(session)
            });
        }
        let head_start = tokio::time::sleep(match tried {
            0 if servers.prefer_first => HEAD_START_OF_CHOSEN,
            0..PATIENT_TRIES => HEAD_START,
            _ => SHORT_HEAD_START,
        });
        tokio::pin!(head_start);
        loop {
            tokio::select! {
                done = attempts.join_next() => match done {
                    Some(Ok(Ok(session))) => return Ok(session),
                    None if last => return Err(Failure::Lost(servers.none_works.clone())),
                    // This one is out. Have the next one take its place right away.
                    _ if !last => break,
                    _ => {}
                },
                () = &mut head_start, if !last => break,
            }
        }
    }
    unreachable!("the last round returns")
}
