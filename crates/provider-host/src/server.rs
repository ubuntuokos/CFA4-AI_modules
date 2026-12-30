//! The host's side of the socket.

use std::collections::BTreeMap;
use std::io::{ErrorKind, Read};
use std::os::unix::net::{UnixListener, UnixStream};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use cfa4_ai_runtime_api::RuntimeError;
use cfa4_provider::{EndpointSet, KNOWN_SERVERS, LocalAddress, Loopback};
use cfa4_sandbox::{Context, ProcessKind, Profile};
use serde::{Deserialize, Serialize};

use crate::upstream::{self, PROBE_TIMEOUT, Watch};
use crate::wire::{DiscoveredServer, EndpointInfo, Event, Lines, MAX_REQUEST, Request, write_line};

/// Most requests served at once.
const MAX_CONNECTIONS: usize = 32;
/// Time the engine has to send its request line.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

fn default_parallel() -> usize {
    2
}

/// What the engine starts the host with. It holds no secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostConfig {
    #[serde(default)]
    pub endpoints: EndpointSet,
    /// Chat requests at once per endpoint (1..=8).
    #[serde(default = "default_parallel")]
    pub parallel_per_endpoint: usize,
}

impl Default for HostConfig {
    fn default() -> Self {
        Self { endpoints: EndpointSet::default(), parallel_per_endpoint: default_parallel() }
    }
}

impl HostConfig {
    /// The TCP ports the host needs: its endpoints and the discovery ports.
    #[must_use]
    pub fn ports(&self) -> Vec<u16> {
        let mut ports: Vec<u16> = self.endpoints.all().iter().map(|e| e.address.port).chain(KNOWN_SERVERS.iter().map(|s| s.port)).collect();
        ports.sort_unstable();
        ports.dedup();
        ports
    }
}

/// The sandbox profile of the host: its socket directory and its ports, nothing of the user's.
#[must_use]
pub fn host_profile(config: &HostConfig, socket_dir: PathBuf, program_dir: Option<PathBuf>) -> Profile {
    let context = Context { app_dirs: program_dir.into_iter().collect(), runtime_dir: Some(socket_dir), loopback_ports: config.ports(), ..Context::default() };
    Profile::for_process(ProcessKind::ProviderHost, &context)
}

struct State {
    config: HostConfig,
    busy: Mutex<BTreeMap<String, usize>>,
    connections: AtomicUsize,
}

/// One running chat request of an endpoint; released on drop.
struct Slot<'a> {
    state: &'a State,
    id: String,
}

impl<'a> Slot<'a> {
    fn take(state: &'a State, id: &str) -> Result<Self, RuntimeError> {
        let mut busy = state.busy.lock().unwrap_or_else(PoisonError::into_inner);
        let n = busy.entry(id.to_owned()).or_insert(0);
        if *n >= state.config.parallel_per_endpoint.clamp(1, 8) {
            return Err(RuntimeError::ResourceRejected(format!("too many requests at once for `{id}`")));
        }
        *n += 1;
        Ok(Self { state, id: id.to_owned() })
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        let mut busy = self.state.busy.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(n) = busy.get_mut(&self.id) {
            *n = n.saturating_sub(1);
        }
    }
}

/// True when the engine closed its end. It sends nothing after the request line.
fn closed(stream: &UnixStream) -> bool {
    let mut byte = [0u8; 1];
    let mut reader = stream;
    match reader.read(&mut byte) {
        Ok(0) => true,
        Ok(_) => true,
        Err(e) => !matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted),
    }
}

fn discover() -> Vec<DiscoveredServer> {
    let found = thread::scope(|scope| {
        let probes: Vec<_> = KNOWN_SERVERS
            .iter()
            .map(|known| {
                scope.spawn(move || {
                    let address = LocalAddress { host: Loopback::V4, port: known.port };
                    let watch = Watch { deadline: Instant::now() + PROBE_TIMEOUT, cancelled: &|| false };
                    let (health, models) = upstream::probe(address, &watch);
                    DiscoveredServer { address, usual_name: known.name.to_owned(), health, models }
                })
            })
            .collect();
        probes.into_iter().filter_map(|p| p.join().ok()).collect::<Vec<_>>()
    });
    found.into_iter().filter(|s| s.health != crate::wire::Health::Unreachable).collect()
}

fn answer(state: &State, request: Request, stream: &UnixStream) -> Result<Event, RuntimeError> {
    let gone = || closed(stream);
    let watch = |timeout| Watch { deadline: Instant::now() + timeout, cancelled: &gone };
    let endpoints = &state.config.endpoints;
    Ok(match request {
        Request::Endpoints => Event::Endpoints {
            endpoints: endpoints
                .all()
                .iter()
                .map(|e| EndpointInfo { id: e.id.clone(), display_name: e.display_name.clone(), address: e.address, declaration: e.declaration })
                .collect(),
        },
        Request::Health { endpoint } => {
            let e = endpoints.get(&endpoint).map_err(upstream::refused)?;
            Event::Health { health: upstream::probe(e.address, &watch(PROBE_TIMEOUT)).0 }
        }
        Request::Models { endpoint } => {
            let e = endpoints.get(&endpoint).map_err(upstream::refused)?;
            Event::Models { models: upstream::models(e, &watch(PROBE_TIMEOUT))? }
        }
        Request::Discover => Event::Discovered { servers: discover() },
        Request::Chat(chat) => {
            let e = endpoints.get(&chat.endpoint).map_err(upstream::refused)?;
            let _slot = Slot::take(state, &e.id)?;
            let mut writer = stream;
            upstream::chat(e, &chat, &watch(upstream::timeout_of(&chat)), &mut |text| {
                write_line(&mut writer, &Event::Delta { text }).map_err(|_| RuntimeError::Cancelled)
            })?
        }
    })
}

fn handle(state: &State, stream: UnixStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_millis(1)))?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    let deadline = Instant::now() + REQUEST_TIMEOUT;
    let line = Lines::new(&stream, MAX_REQUEST).next(&mut || Instant::now() < deadline)?;
    let event = match serde_json::from_slice::<Request>(&line) {
        Ok(request) => answer(state, request, &stream).unwrap_or_else(|error| Event::Error { error }),
        Err(e) => Event::Error { error: RuntimeError::InvalidRequest(format!("bad request: {e}")) },
    };
    let mut writer = &stream;
    match write_line(&mut writer, &event) {
        Err(e) if !upstream::peer_gone(&e) => Err(e),
        _ => Ok(()),
    }
}

/// Serves the socket until accepting fails. A failing request never stops the host.
///
/// # Errors
/// The listener broke.
pub fn serve(listener: &UnixListener, config: HostConfig) -> std::io::Result<()> {
    let state = Arc::new(State { config, busy: Mutex::default(), connections: AtomicUsize::new(0) });
    for stream in listener.incoming() {
        let stream = stream?;
        if state.connections.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            state.connections.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let state = Arc::clone(&state);
        let spawned = thread::Builder::new().name("provider-request".into()).spawn({
            let state = Arc::clone(&state);
            move || {
                let _ = catch_unwind(AssertUnwindSafe(|| handle(&state, stream)));
                state.connections.fetch_sub(1, Ordering::SeqCst);
            }
        });
        if spawned.is_err() {
            state.connections.fetch_sub(1, Ordering::SeqCst);
        }
    }
    Ok(())
}
