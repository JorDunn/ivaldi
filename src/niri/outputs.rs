//! The monitors that niri reports over its IPC socket.
//!
//! This only ever asks for them. Nothing here, or anywhere else in this program, sends niri
//! an action or a change of an output.
//!
//! niri's event stream has no event for a monitor that comes, goes or changes, so
//! [`follow`] asks again every two seconds. niri answers from a list that it keeps, so that
//! costs it next to nothing.

#[cfg(test)]
mod tests;

use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use iced::futures::channel::mpsc;
use midgard_config::niri::Mode;
use niri_ipc::{Reply, Request, Response};
use socket2::{Domain, SockAddr, Socket, Type};

use super::Places;

/// How often niri is asked.
const LOOK: Duration = Duration::from_secs(2);
/// How soon the asking ends when nothing receives the answers any more.
const END: Duration = Duration::from_millis(100);
/// The longest that one answer may take.
const LIMIT: Duration = Duration::from_secs(2);
/// The longest answer that is read. One mode takes about 80 bytes.
const MOST: usize = 4 * 1024 * 1024;

/// A monitor that is connected.
#[derive(Debug, Clone, PartialEq)]
pub struct Output {
    /// Where it is plugged in, such as `DP-1`.
    pub connector: String,
    /// `Unknown` where the monitor does not say.
    pub make: String,
    /// `Unknown` where the monitor does not say.
    pub model: String,
    pub serial: Option<String>,
    /// The modes that it has, the largest first, each with its refresh rate.
    pub modes: Vec<Mode>,
    /// The mode that it is in. `None` while it is off.
    pub mode: Option<Mode>,
    /// What niri shows on it. `None` while it is off.
    pub shown: Option<Shown>,
}

/// How a monitor that is on is set up.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    /// The place of its top left corner, in logical pixels.
    pub x: i32,
    pub y: i32,
    pub scale: f64,
}

/// The monitors by the names of their connectors, or why niri does not say.
pub type Answer = Result<Vec<Output>, String>;

impl Output {
    /// Whether niri takes `name` in its config, or in Midgard's settings, for this monitor:
    /// its connector, or its make, model and serial, in upper or lower case (niri `v26.04`,
    /// `niri-config/src/output.rs`, `OutputName::matches`).
    pub fn is_named(&self, name: &str) -> bool {
        name.eq_ignore_ascii_case(&self.connector)
            || (!self.is_nameless() && name.eq_ignore_ascii_case(&self.full_name()))
    }

    /// Nothing is known but the connector.
    fn is_nameless(&self) -> bool {
        self.make == UNKNOWN && self.model == UNKNOWN && self.serial.is_none()
    }

    /// Make, model and serial, as niri writes them.
    fn full_name(&self) -> String {
        let serial = self.serial.as_deref().unwrap_or(UNKNOWN);
        format!("{} {} {serial}", self.make, self.model)
    }

    /// The name for new settings of this monitor, which is one of `all`. Make, model and
    /// serial stay right when it is plugged in elsewhere. Without a serial, or with another
    /// monitor of that name, only the connector is sure to mean this one.
    pub fn best_name(&self, all: &[Self]) -> String {
        let name = self.full_name();
        let same = all.iter().filter(|other| other.is_named(&name)).count();
        if self.serial.is_some() && same <= 1 {
            name
        } else {
            self.connector.clone()
        }
    }
}

/// What niri says where a monitor does not tell its make, model or serial.
const UNKNOWN: &str = "Unknown";

impl From<niri_ipc::Output> for Output {
    fn from(output: niri_ipc::Output) -> Self {
        let mode = |mode: &niri_ipc::Mode| Mode {
            width: mode.width,
            height: mode.height,
            refresh_millihertz: Some(mode.refresh_rate),
        };
        let current = output.current_mode.and_then(|at| output.modes.get(at));
        let current = current.map(mode);
        let mut modes: Vec<_> = output.modes.iter().map(mode).collect();
        modes.sort_by_key(|mode| {
            let size = u32::from(mode.width) * u32::from(mode.height);
            std::cmp::Reverse((size, mode.width, mode.refresh_millihertz))
        });
        modes.dedup();
        Self {
            connector: output.name,
            make: output.make,
            model: output.model,
            serial: output.serial,
            modes,
            mode: current,
            shown: output.logical.map(|logical| Shown {
                x: logical.x,
                y: logical.y,
                scale: logical.scale,
            }),
        }
    }
}

/// Asks niri at `places.socket`. It takes up to two seconds, so never call it on the UI
/// thread.
pub fn read(places: &Places) -> Answer {
    let Some(socket) = &places.socket else {
        return Err("NIRI_SOCKET is not set, so this session does not seem to run niri".to_owned());
    };
    ask(socket, LIMIT)
}

fn ask(socket: &Path, limit: Duration) -> Answer {
    let bytes = exchange(socket, limit).map_err(|error| match error.kind() {
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => "it does not answer".to_owned(),
        _ => error.to_string(),
    })?;
    let reply: Reply = serde_json::from_slice(&bytes)
        .map_err(|error| format!("its answer cannot be understood: {error}"))?;
    match reply? {
        Response::Outputs(outputs) => {
            let mut outputs: Vec<_> = outputs.into_values().map(Output::from).collect();
            outputs.sort_by(|a, b| a.connector.cmp(&b.connector));
            Ok(outputs)
        }
        _ => Err("it answers something else than its monitors".to_owned()),
    }
}

/// Sends the question and gives the line that comes back. `niri_ipc::socket` would do the
/// same without a time limit.
fn exchange(socket: &Path, limit: Duration) -> io::Result<Vec<u8>> {
    let end = Instant::now() + limit;
    // The limit comes before the connection: that waits too, while niri accepts none.
    let connection = Socket::new(Domain::UNIX, Type::STREAM, None)?;
    connection.set_write_timeout(Some(limit))?;
    connection.connect(&SockAddr::unix(socket)?)?;
    let mut stream = UnixStream::from(OwnedFd::from(connection));
    // What is left of the limit, which is for the whole exchange.
    let left = || match end.saturating_duration_since(Instant::now()) {
        Duration::ZERO => Err(io::Error::from(io::ErrorKind::TimedOut)),
        left => Ok(Some(left)),
    };
    let mut question = serde_json::to_vec(&Request::Outputs)?;
    question.push(b'\n');
    stream.set_write_timeout(left()?)?;
    stream.write_all(&question)?;
    let mut answer = Vec::new();
    let mut part = [0; 16 * 1024];
    // Also when the answer comes a byte at a time.
    while !answer.ends_with(b"\n") {
        stream.set_read_timeout(left()?)?;
        match stream.read(&mut part) {
            Ok(0) => return Err(io::Error::other("it closed the connection")),
            Ok(count) => answer.extend_from_slice(&part[..count]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
        if answer.len() > MOST {
            return Err(io::Error::other("its answer is too long"));
        }
    }
    Ok(answer)
}

/// The monitors as they are, and again each time that they change. A thread of its own asks,
/// and ends soon after the receiver is dropped.
pub fn follow(places: &Places) -> mpsc::UnboundedReceiver<Arc<Answer>> {
    let (out, answers) = mpsc::unbounded();
    let places = places.clone();
    let failure = out.clone();
    let started = thread::Builder::new()
        .name("niri-outputs".to_owned())
        .spawn(move || watch(&places, &out));
    if let Err(error) = started {
        let _ = failure.unbounded_send(Arc::new(Err(error.to_string())));
    }
    answers
}

fn watch(places: &Places, out: &mpsc::UnboundedSender<Arc<Answer>>) {
    let mut last = None;
    while !out.is_closed() {
        let now = Arc::new(read(places));
        if last.as_ref() != Some(&now) {
            let _ = out.unbounded_send(now.clone());
            last = Some(now);
        }
        let next = Instant::now() + LOOK;
        while !out.is_closed() && Instant::now() < next {
            thread::sleep(END);
        }
    }
}
