use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tungstenite::{Message, client::client};

use crate::stats::models::StatsEvent;
use crate::stats::parser::parse_message;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WsCommand {
    #[serde(rename = "Command")]
    pub command: String,

    #[serde(rename = "Data", skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl WsCommand {
    pub fn new(command: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            data: None,
        }
    }

    pub fn with_data<T: Serialize>(
        command: impl Into<String>,
        data: T,
    ) -> Result<Self, serde_json::Error> {
        Ok(Self {
            command: command.into(),
            data: Some(serde_json::to_value(data)?),
        })
    }
}

/// The game's JSON parser counts brackets inside strings too, so a lone `]` in a song title
/// cuts the message short and the parser reads past its end until it aborts the process
/// ("Bad Json escaped char"). Escaped, they don't count and still arrive as brackets.
struct EscapeBrackets;

impl serde_json::ser::Formatter for EscapeBrackets {
    fn write_string_fragment<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
        fragment: &str,
    ) -> std::io::Result<()> {
        for part in fragment.split_inclusive(['[', ']', '{', '}']) {
            match part.as_bytes().split_last() {
                Some((&bracket @ (b'[' | b']' | b'{' | b'}'), text)) => {
                    writer.write_all(text)?;
                    write!(writer, "\\u{bracket:04x}")?;
                }
                _ => writer.write_all(part.as_bytes())?,
            }
        }
        Ok(())
    }
}

fn to_game_json(cmd: &WsCommand) -> Result<String, serde_json::Error> {
    let mut out = Vec::new();
    cmd.serialize(&mut serde_json::Serializer::with_formatter(&mut out, EscapeBrackets))?;
    Ok(String::from_utf8(out).expect("serde_json writes UTF-8"))
}

pub struct WsStatsClient {
    host: String,
    port: Arc<AtomicU16>,
    running: Arc<AtomicBool>,
    connected: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
    cmd_tx: Sender<WsCommand>,
    cmd_rx: Receiver<WsCommand>,
}

impl WsStatsClient {
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        let (cmd_tx, cmd_rx) = crossbeam_channel::unbounded();
        Self {
            host: host.into(),
            port: Arc::new(AtomicU16::new(port)),
            running: Arc::new(AtomicBool::new(false)),
            connected: Arc::new(AtomicBool::new(false)),
            thread: Mutex::new(None),
            cmd_tx,
            cmd_rx,
        }
    }

    pub fn connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }

    pub fn running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    pub fn port(&self) -> u16 {
        self.port.load(Ordering::Relaxed)
    }

    pub fn set_port(&self, port: u16) {
        self.port.store(port, Ordering::Relaxed);
    }

    pub fn send_command(
        &self,
        cmd: WsCommand,
    ) -> Result<(), crossbeam_channel::SendError<WsCommand>> {
        self.cmd_tx.send(cmd)
    }

    pub fn start(&self, event_sender: Sender<StatsEvent>) {
        if self.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let host = self.host.clone();
        let port = Arc::clone(&self.port);
        let running = Arc::clone(&self.running);
        let connected = Arc::clone(&self.connected);
        let cmd_rx = self.cmd_rx.clone();

        let handle = std::thread::Builder::new()
            .name("ws-stats-rw".into())
            .spawn(move || {
                reader_writer_loop(&host, &port, &running, &connected, &event_sender, &cmd_rx)
            })
            .expect("failed to spawn websocket rw thread");
        *self.thread.lock().unwrap() = Some(handle);
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        self.connected.store(false, Ordering::SeqCst);
        if let Some(handle) = self.thread.lock().unwrap().take() {
            let _ = handle.join();
        }
    }
}

impl Drop for WsStatsClient {
    fn drop(&mut self) {
        self.stop();
    }
}

fn reader_writer_loop(
    host: &str,
    port: &AtomicU16,
    running: &AtomicBool,
    connected: &AtomicBool,
    event_sender: &Sender<StatsEvent>,
    cmd_rx: &Receiver<WsCommand>,
) {
    while running.load(Ordering::Relaxed) {
        let current_port = port.load(Ordering::Relaxed);
        let addr = format!("{}:{}", host, current_port);

        let stream = match TcpStream::connect(&addr) {
            Ok(s) => s,
            Err(_) => {
                connected.store(false, Ordering::Relaxed);
                // Sleep to prevent tight spinloop when game is closed[cite: 11]
                for _ in 0..20 {
                    if !running.load(Ordering::Relaxed) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                continue;
            }
        };

        let _ = stream.set_read_timeout(Some(Duration::from_millis(10)));
        let url = format!("ws://{}/", addr);

        let mut socket = match client(url, stream) {
            Ok((s, _)) => s,
            Err(_) => {
                connected.store(false, Ordering::Relaxed);
                std::thread::sleep(Duration::from_millis(500));
                continue;
            }
        };

        // Commands belong to one socket session. Replaying a queued pause/seek after
        // reconnecting can override a newer playback request from the UI.
        while cmd_rx.try_recv().is_ok() {}
        connected.store(true, Ordering::Relaxed);

        'connection: while running.load(Ordering::Relaxed) {
            match socket.read() {
                Ok(Message::Text(text)) => {
                    if let Ok(event) = parse_message(text.as_bytes()) {
                        if event_sender.send(event).is_err() {
                            running.store(false, Ordering::Relaxed);
                            break;
                        }
                    }
                }
                Ok(Message::Binary(bin)) => {
                    if let Ok(event) = parse_message(&bin) {
                        if event_sender.send(event).is_err() {
                            running.store(false, Ordering::Relaxed);
                            break;
                        }
                    }
                }
                Ok(Message::Close(_)) => break,
                Err(tungstenite::Error::Io(e))
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(_) => break,
                _ => {}
            }

            while let Ok(cmd) = cmd_rx.try_recv() {
                if let Ok(json) = to_game_json(&cmd) {
                    if socket.send(Message::Text(json.into())).is_err() {
                        break 'connection;
                    }
                }
            }
        }

        connected.store(false, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brackets_in_strings_are_escaped() {
        let data = serde_json::json!({ "List": "é \"Bass\" | Monstercat]  {x[" });
        let json = to_game_json(&WsCommand::with_data("HebnixDraw", &data).unwrap()).unwrap();
        // the game's hooks compare this start byte for byte
        assert!(json.starts_with(r#"{"Command":"HebnixDraw","Data":{"List":"#));
        assert_eq!(json.matches(['[', ']', '{', '}']).collect::<String>(), "{{}}");
        assert_eq!(serde_json::from_str::<WsCommand>(&json).unwrap().data, Some(data));
    }
}
