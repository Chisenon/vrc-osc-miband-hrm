//! Sends heart rate to VRChat over OSC (UDP, loopback only).

use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Arc;
use std::time::Duration;

use rosc::{encoder, OscMessage, OscPacket, OscType};
use tokio::sync::watch;

/// VRChat listens for OSC on this port by default.
pub const VRCHAT_OSC_PORT: u16 = 9000;

/// VRChat rate limits the chatbox; one message per 1.3 s stays under it.
const CHATBOX_INTERVAL: Duration = Duration::from_millis(1300);

fn message(addr: &str, args: Vec<OscType>) -> Vec<u8> {
    encoder::encode(&OscPacket::Message(OscMessage { addr: addr.to_string(), args }))
        .expect("OSC message encodes")
}

/// The three avatar parameters, in the same scaling as the original app.
pub fn heart_rate_packets(bpm: u8) -> [Vec<u8>; 3] {
    let bpm_f = bpm as f32;
    [
        // -1..1 over 0..255 bpm (for number displays)
        message("/avatar/parameters/Heartrate", vec![OscType::Float((bpm_f / 127.0 - 1.0).clamp(-1.0, 1.0))]),
        // 0..1 over 0..255 bpm (for animation speed)
        message("/avatar/parameters/Heartrate2", vec![OscType::Float(bpm_f / 255.0)]),
        // raw bpm as int
        message("/avatar/parameters/Heartrate3", vec![OscType::Int(bpm as i32)]),
    ]
}

/// Fills `{HR}` in the user's template.
pub fn chatbox_text(template: &str, bpm: u8) -> String {
    // VRChat caps chatbox messages at 144 characters.
    let text: String = template.replace("{HR}", &bpm.to_string()).chars().take(144).collect();
    text
}

pub fn chatbox_packet(text: &str) -> Vec<u8> {
    // `true` sends it straight away instead of opening the keyboard.
    message("/chatbox/input", vec![OscType::String(text.to_string()), OscType::Bool(true)])
}

#[derive(Clone)]
pub struct OscSender {
    socket: Arc<UdpSocket>,
    port: Arc<AtomicU16>,
    chatbox_tx: watch::Sender<Option<String>>,
}

impl OscSender {
    pub fn new(port: u16) -> std::io::Result<OscSender> {
        let socket = Arc::new(UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?);
        let port = Arc::new(AtomicU16::new(port));
        let (chatbox_tx, chatbox_rx) = watch::channel(None);
        tauri::async_runtime::spawn(chatbox_loop(socket.clone(), port.clone(), chatbox_rx));
        Ok(OscSender { socket, port, chatbox_tx })
    }

    pub fn set_port(&self, port: u16) {
        self.port.store(port, Ordering::Relaxed);
    }

    pub fn send_heart_rate(&self, bpm: u8) {
        let target = target(&self.port);
        for packet in heart_rate_packets(bpm) {
            if let Err(e) = self.socket.send_to(&packet, target) {
                eprintln!("OSC send failed: {e}");
            }
        }
    }

    /// Queues a chatbox message. Only the newest one is kept, so a slow
    /// chatbox never falls behind the live heart rate.
    pub fn send_chatbox(&self, text: String) {
        self.chatbox_tx.send_replace(Some(text));
    }
}

/// Always loopback: nothing is ever sent off this computer.
fn target(port: &AtomicU16) -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, port.load(Ordering::Relaxed)))
}

async fn chatbox_loop(socket: Arc<UdpSocket>, port: Arc<AtomicU16>, mut rx: watch::Receiver<Option<String>>) {
    while rx.changed().await.is_ok() {
        let text = rx.borrow_and_update().clone();
        if let Some(text) = text {
            if let Err(e) = socket.send_to(&chatbox_packet(&text), target(&port)) {
                eprintln!("OSC chatbox send failed: {e}");
            }
            tokio::time::sleep(CHATBOX_INTERVAL).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rosc::decoder::decode_udp;

    fn decode(bytes: &[u8]) -> OscMessage {
        match decode_udp(bytes).unwrap().1 {
            OscPacket::Message(m) => m,
            _ => panic!("expected message"),
        }
    }

    #[test]
    fn heart_rate_scaling() {
        let [a, b, c] = heart_rate_packets(127);
        let a = decode(&a);
        assert_eq!(a.addr, "/avatar/parameters/Heartrate");
        assert_eq!(a.args, vec![OscType::Float(0.0)]);
        let b = decode(&b);
        assert_eq!(b.addr, "/avatar/parameters/Heartrate2");
        assert_eq!(b.args, vec![OscType::Float(127.0 / 255.0)]);
        let c = decode(&c);
        assert_eq!(c.addr, "/avatar/parameters/Heartrate3");
        assert_eq!(c.args, vec![OscType::Int(127)]);

        // Heartrate stays within -1..1 at the ends.
        assert_eq!(decode(&heart_rate_packets(0)[0]).args, vec![OscType::Float(-1.0)]);
        assert_eq!(decode(&heart_rate_packets(255)[0]).args, vec![OscType::Float(1.0)]);
    }

    #[test]
    fn chatbox() {
        assert_eq!(chatbox_text("❤{HR} bpm", 72), "❤72 bpm");
        assert_eq!(chatbox_text(&"x".repeat(300), 72).chars().count(), 144);
        let m = decode(&chatbox_packet("❤72 bpm"));
        assert_eq!(m.addr, "/chatbox/input");
        assert_eq!(m.args, vec![OscType::String("❤72 bpm".into()), OscType::Bool(true)]);
    }
}
