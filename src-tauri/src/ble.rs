//! ble.rs - Bluetooth LE I/O with btleplug (WinRT on Windows).
//!
//! Constants
//!   CONNECT_TIMEOUT 20 s, AUTH_TIMEOUT 30 s, PING_INTERVAL 12 s
//!   HR_TIMEOUT 45 s   no heart rate for this long = connection stalled
//!
//! Functions
//!   first_adapter()          first Bluetooth adapter
//!   ensure_powered_on(a)     clear error when Bluetooth is off
//!   seen_devices(a)          devices found so far, likely bands first;
//!                            unnamed devices that are not bands are skipped
//!   scan(a, duration, cb)    scans, calling cb whenever the list changes
//!   known_device(a, id)      a device already seen, by id (no scan)
//!   find_device(a, id, t)    known_device, or scan up to t for it
//!   run_session(...)         connect, authenticate, stream heart rate;
//!                            always disconnects the band at the end
//!   session(...)             the body of run_session
//!   write(p, char, data)     with response if the characteristic supports it
//!   is_disconnect(event, p)  true when this band disconnected
//!   is_fatal(err)            true for errors retrying cannot fix
//!
//! Types
//!   DeviceInfo    id (address), name, rssi, likely (advertises 0xFEE0 or band-like name)
//!   SessionEvent  Status(phase, message) | HeartRate(bpm)
//!   Fatal         error for a rejected auth key or an unsupported device
//!   Auth          LegacyAuth or ChunkedAuth
//!   Chars         the band's characteristics, looked up by UUID
//!
//! The ignored test scan_real_adapter needs real hardware:
//!   cargo test -- --ignored --nocapture

use std::collections::BTreeSet;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use btleplug::api::{
    Central, CentralEvent, CentralState, CharPropFlags, Characteristic, Manager as _, Peripheral as _, ScanFilter, WriteType,
};
use btleplug::platform::{Adapter, Manager, Peripheral};
use futures::StreamExt;
use serde::Serialize;
use uuid::Uuid;

use crate::miband::{self, AuthStep, ChunkedAuth, LegacyAuth};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const AUTH_TIMEOUT: Duration = Duration::from_secs(30);
const PING_INTERVAL: Duration = Duration::from_secs(12);
const HR_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Debug)]
pub struct Fatal(pub String);

impl std::fmt::Display for Fatal {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Fatal {}

pub fn is_fatal(err: &anyhow::Error) -> bool {
    err.downcast_ref::<Fatal>().is_some()
}

pub async fn first_adapter() -> Result<Adapter> {
    let manager = Manager::new().await.context("Bluetooth is not available")?;
    manager
        .adapters()
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("No Bluetooth adapter found. Is Bluetooth turned on?"))
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub rssi: Option<i16>,
    pub likely: bool,
}

async fn ensure_powered_on(adapter: &Adapter) -> Result<()> {
    if let Ok(CentralState::PoweredOff) = adapter.adapter_state().await {
        bail!("Bluetooth is turned off. Turn it on in Windows settings and try again.");
    }
    Ok(())
}

pub async fn seen_devices(adapter: &Adapter) -> Result<Vec<DeviceInfo>> {
    let mut out = Vec::new();
    for p in adapter.peripherals().await? {
        let Some(props) = p.properties().await? else { continue };
        let name = props.local_name.clone().or(props.advertisement_name.clone()).unwrap_or_default();
        let lname = name.to_lowercase();
        let likely = props.services.iter().any(|s| *s == miband::SERVICE_MIBAND1 || *s == miband::SERVICE_MIBAND2)
            || ["mi band", "mi smart band", "amazfit", "zepp", "xiaomi"].iter().any(|n| lname.contains(n));
        if name.is_empty() && !likely {
            continue;
        }
        let info = DeviceInfo {
            id: props.address.to_string(),
            name: if name.is_empty() { "(no name)".into() } else { name },
            rssi: props.rssi,
            likely,
        };
        out.push(info);
    }
    out.sort_by(|a, b| b.likely.cmp(&a.likely).then(b.rssi.cmp(&a.rssi)));
    Ok(out)
}

pub async fn scan(
    adapter: &Adapter,
    duration: Duration,
    on_update: impl Fn(&[DeviceInfo]),
) -> Result<Vec<DeviceInfo>> {
    ensure_powered_on(adapter).await?;
    adapter.start_scan(ScanFilter::default()).await.context("Could not start scanning")?;
    let start = tokio::time::Instant::now();
    let mut last_ids = BTreeSet::new();
    while start.elapsed() < duration {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let found = seen_devices(adapter).await?;
        let ids: BTreeSet<_> = found.iter().map(|d| d.id.clone()).collect();
        if ids != last_ids {
            last_ids = ids;
            on_update(&found);
        }
    }
    adapter.stop_scan().await.ok();
    seen_devices(adapter).await
}

pub async fn known_device(adapter: &Adapter, id: &str) -> Result<Option<Peripheral>> {
    Ok(adapter.peripherals().await?.into_iter().find(|p| p.address().to_string() == id))
}

pub async fn find_device(adapter: &Adapter, id: &str, timeout: Duration) -> Result<Option<Peripheral>> {
    ensure_powered_on(adapter).await?;
    if let Some(p) = known_device(adapter, id).await? {
        return Ok(Some(p));
    }
    adapter.start_scan(ScanFilter::default()).await.context("Could not start scanning")?;
    let start = tokio::time::Instant::now();
    let mut found = None;
    while found.is_none() && start.elapsed() < timeout {
        tokio::time::sleep(Duration::from_millis(500)).await;
        found = known_device(adapter, id).await?;
    }
    adapter.stop_scan().await.ok();
    Ok(found)
}

pub enum SessionEvent {
    Status(&'static str, String),
    HeartRate(u16),
}

enum Auth {
    Legacy(LegacyAuth),
    Chunked(ChunkedAuth),
}

impl Auth {
    fn on_notify(&mut self, uuid: Uuid, value: &[u8]) -> AuthStep {
        match self {
            Auth::Legacy(a) => a.on_notify(uuid, value),
            Auth::Chunked(a) => a.on_notify(uuid, value),
        }
    }
}

struct Chars(BTreeSet<Characteristic>);

impl Chars {
    fn get(&self, uuid: Uuid) -> Result<&Characteristic> {
        self.0
            .iter()
            .find(|c| c.uuid == uuid)
            .ok_or_else(|| anyhow!(Fatal(format!("This device has no characteristic {uuid}. Is it a supported band?"))))
    }
}

async fn write(p: &Peripheral, c: &Characteristic, data: &[u8]) -> Result<()> {
    let kind = if c.properties.contains(CharPropFlags::WRITE) {
        WriteType::WithResponse
    } else {
        WriteType::WithoutResponse
    };
    p.write(c, data, kind).await.with_context(|| format!("Write to {} failed", c.uuid))
}

fn is_disconnect(event: Option<CentralEvent>, p: &Peripheral) -> bool {
    match event {
        Some(CentralEvent::DeviceDisconnected(id)) => id == p.id(),
        None => true,
        _ => false,
    }
}

pub async fn run_session(
    adapter: Adapter,
    p: Peripheral,
    key: [u8; 16],
    legacy: bool,
    emit: impl Fn(SessionEvent),
) -> Result<()> {
    let result = session(&adapter, &p, key, legacy, &emit).await;
    p.disconnect().await.ok();
    result
}

async fn session(
    adapter: &Adapter,
    p: &Peripheral,
    key: [u8; 16],
    legacy: bool,
    emit: &impl Fn(SessionEvent),
) -> Result<()> {
    emit(SessionEvent::Status("connecting", "Connecting to the band…".into()));
    adapter.stop_scan().await.ok();
    ensure_powered_on(adapter).await?;
    let mut central_events = adapter.events().await?;
    if !p.is_connected().await.unwrap_or(false) {
        tokio::time::timeout(CONNECT_TIMEOUT, p.connect())
            .await
            .map_err(|_| anyhow!("Connecting timed out. Is the band nearby and not connected to your phone?"))?
            .context("Could not connect")?;
    }
    p.discover_services().await.context("Could not read the band's services")?;
    let chars = Chars(p.characteristics());
    let mut notes = p.notifications().await?;

    emit(SessionEvent::Status("authenticating", "Authenticating…".into()));
    let mut auth;
    let (subscribe_to, first_target, first_writes) = if legacy {
        let a = LegacyAuth::new(key);
        let (sub, w) = a.start();
        auth = Auth::Legacy(a);
        (sub, sub, vec![w])
    } else {
        let mut a = ChunkedAuth::new(key)?;
        let (sub, w) = a.start();
        auth = Auth::Chunked(a);
        (sub, miband::CHAR_CHUNKED_WRITE, w)
    };
    p.subscribe(chars.get(subscribe_to)?).await.context("Could not subscribe for authentication")?;
    for w in &first_writes {
        write(p, chars.get(first_target)?, w).await?;
    }

    let deadline = tokio::time::sleep(AUTH_TIMEOUT);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            n = notes.next() => {
                let n = n.ok_or_else(|| anyhow!("The connection was lost during authentication."))?;
                match auth.on_notify(n.uuid, &n.value) {
                    AuthStep::Wait => {}
                    AuthStep::Write(target, values) => {
                        for v in &values {
                            write(p, chars.get(target)?, v).await?;
                        }
                    }
                    AuthStep::Authenticated => break,
                    AuthStep::Failed(msg) => bail!(Fatal(msg)),
                }
            }
            e = central_events.next() => {
                if is_disconnect(e, p) {
                    bail!("The band disconnected during authentication.");
                }
            }
            _ = &mut deadline => {
                bail!(if legacy {
                    "Authentication timed out. Check the auth key, or try without \"Older device\"."
                } else {
                    "Authentication timed out. Check the auth key, or try \"Older device\" for Mi Band 4/5."
                });
            }
        }
    }

    emit(SessionEvent::Status("measuring", "Connected. Waiting for heart rate (about 15 s)…".into()));
    let control = chars.get(miband::CHAR_HR_CONTROL)?;
    let measure = chars.get(miband::CHAR_HR_MEASURE)?;
    write(p, control, &miband::HR_STOP_MANUAL).await?;
    write(p, control, &miband::HR_STOP_CONTINUOUS).await?;
    p.subscribe(measure).await.context("Could not subscribe to heart rate")?;
    write(p, control, &miband::HR_START_CONTINUOUS).await?;

    let mut ping = tokio::time::interval(PING_INTERVAL);
    ping.tick().await;
    let watchdog = tokio::time::sleep(HR_TIMEOUT);
    tokio::pin!(watchdog);
    loop {
        tokio::select! {
            n = notes.next() => {
                let n = n.ok_or_else(|| anyhow!("The connection to the band was lost."))?;
                if n.uuid == miband::CHAR_HR_MEASURE {
                    watchdog.as_mut().reset(tokio::time::Instant::now() + HR_TIMEOUT);
                    if let Some(bpm) = miband::parse_heart_rate(&n.value) {
                        emit(SessionEvent::HeartRate(bpm));
                    }
                }
            }
            _ = &mut watchdog => {
                bail!("No heart rate from the band for {} s.", HR_TIMEOUT.as_secs());
            }
            _ = ping.tick() => {
                write(p, control, &miband::HR_PING).await.context("The connection to the band was lost")?;
            }
            e = central_events.next() => {
                if is_disconnect(e, p) {
                    bail!("The band disconnected.");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn fatal_survives_context() {
        use anyhow::Context;
        let err: anyhow::Result<()> = Err(anyhow::anyhow!(super::Fatal("rejected".into())));
        let err = err.context("while authenticating").unwrap_err();
        assert!(super::is_fatal(&err));
        assert!(!super::is_fatal(&anyhow::anyhow!("timed out")));
    }

    #[tokio::test]
    #[ignore]
    async fn scan_real_adapter() {
        let adapter = super::first_adapter().await.unwrap();
        let found = super::scan(&adapter, std::time::Duration::from_secs(6), |_| {}).await.unwrap();
        for d in &found {
            println!("{d:?}");
        }
    }
}
