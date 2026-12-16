//! osc.rs - sends heart rate to VRChat over OSC (UDP to 127.0.0.1 only).
//!
//! Constants
//!   VRCHAT_OSC_PORT   default VRChat OSC port (9000)
//!   CHATBOX_INTERVAL  min gap between chatbox messages (1.3 s, VRChat rate limit)
//!
//! Functions
//!   heart_rate_packets(bpm)  the three avatar parameters:
//!                              Heartrate  float -1..1 (bpm/127-1, clamped)
//!                              Heartrate2 float  0..1 (bpm/255)
//!                              Heartrate3 int    bpm
//!   chatbox_text(tpl, bpm)   replaces {HR} in the template, cut to 144 chars
//!   chatbox_packet(text)     /chatbox/input message, sent immediately (no keyboard)
//!   message / target         helpers: encode one message / loopback address
//!   chatbox_loop             background task sending the newest chatbox text
//!
//! OscSender (cloneable)
//!   new(port)                binds a UDP socket and starts chatbox_loop
//!   set_port(port)           changes the target port
//!   send_heart_rate(bpm)     sends the three parameters
//!   send_chatbox(text)       queues text; only the newest is kept so it never lags

use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Arc;
use std::time::Duration;

use rosc::{encoder, OscMessage, OscPacket, OscType};
use tokio::sync::watch;

pub const VRCHAT_OSC_PORT: u16 = 9000;

const CHATBOX_INTERVAL: Duration = Duration::from_millis(1300);

fn message(addr: &str, args: Vec<OscType>) -> Vec<u8> {
    encoder::encode(&OscPacket::Message(OscMessage { addr: addr.to_string(), args }))
        .expect("OSC message encodes")
}

pub fn heart_rate_packets(bpm: u8) -> [Vec<u8>; 3] {
    let bpm_f = bpm as f32;
    [
        message("/avatar/parameters/Heartrate", vec![OscType::Float((bpm_f / 127.0 - 1.0).clamp(-1.0, 1.0))]),
        message("/avatar/parameters/Heartrate2", vec![OscType::Float(bpm_f / 255.0)]),
        message("/avatar/parameters/Heartrate3", vec![OscType::Int(bpm as i32)]),
    ]
}

pub fn chatbox_text(template: &str, bpm: u8) -> String {
    template.replace("{HR}", &bpm.to_string()).chars().take(144).collect()
}

pub fn chatbox_packet(text: &str) -> Vec<u8> {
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

    pub fn send_chatbox(&self, text: String) {
        self.chatbox_tx.send_replace(Some(text));
    }
}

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
