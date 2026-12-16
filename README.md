# Mi Band/Amazfit OSC heart rate monitor for VRChat
![image](https://i.imgur.com/J6bFJ7u.png)  
By [Vard](https://twitter.com/VardFree)
- Based on Jaapp-'s [miband-5-heart-rate-monitor](https://github.com/Jaapp-/miband-5-heart-rate-monitor) and gzalo's [miband-6-heart-rate-monitor](https://github.com/gzalo/miband-6-heart-rate-monitor)
- Thanks [853](https://github.com/Sonic853), [Runnin4ik](https://github.com/Runnin4ik) and [Fummo](https://github.com/Fummowo) for contribution

## What is this?
This app allows you to send OSC messages of your heart rate using your smartwatch/fitness tracker to your VRChat Avatar/Chatbox.  
Basically you have 3 parameters to play with:
- `Heartrate` sends float value `from -1 to 1` (0-255bpm) (Use this when you need to display bpm counter)
- `Heartrate2` sends float value `from 0 to 1` (0-255bpm) (Easier to control your animations but not enough precise over network. Do not use this to display bpm counter. Use cases: making actual sound of heartbeat, making animations which speed is equal to your bpm)
- `Heartrate3` sends int value `from 0 to 255` (0-255bpm) (Useful for those who wanna bind specific event to specific heart rate. Use case: changing your outfit on avatar to sport one when your bpm goes higher than 130)

## Supported devices
It was recently discovered that the app can support not only Mi band 4/5, but many more devices! If your smartwatch/fitness tracker supports Amazfit or Zepp apps, give it a try.
### Confirmed devices list:
- Xiaomi Mi Band 4/5/6
- Amazfit Band 5/Bip S Lite

## Requirements
1. Windows 10/11 PC with Bluetooth 4.0 or higher
2. [WebView2 runtime](https://developer.microsoft.com/microsoft-edge/webview2/) (already installed on Windows 11 and most Windows 10 PCs)

## Usage
1. Get the auth key of your device. (See https://freemyband.com/, [Gadgetbridge's guide](https://codeberg.org/Freeyourgadget/Gadgetbridge/wiki/Huami-Server-Pairing), or https://github.com/argrento/huami-token if you are comfortable with Python)
2. Download and launch the app from [Releases](https://github.com/vard88508/vrc-osc-miband-hrm/releases), or build it yourself (see below)
3. Enter your auth key. Tick "Older device" for Mi Band 4/5 and similar
4. Turn off Bluetooth on your phone, click **Scan for bands** and **Connect** next to your band (bands are outlined in red)
5. Wait about 15 s and you're done! Your heart rate is now sent to VRChat (don't forget to turn on OSC in the Action menu)

From then on the app connects to the same band by itself when it starts (untick "Connect to the last band on startup" to turn this off), and reconnects automatically if the connection drops or the heart rate stops for 45 s.

Settings are stored in `%APPDATA%\com.vrc-osc-miband-hrm.app\settings.json`. The auth key is stored there in plain text, so don't share that file.

## How it works
Version 2 is a native [Tauri](https://tauri.app) app written in Rust. It replaces the old Node.js server + browser page:
- Bluetooth LE is handled in Rust with [btleplug](https://github.com/deviceplug/btleplug), so no browser or Web Bluetooth is needed
- OSC is sent over UDP to `127.0.0.1:9000` only. The app opens no network ports (the old version ran a WebSocket server that anything on your network or any website could send chatbox messages through)
- The page is bundled into the app with a strict Content Security Policy; nothing is loaded from the internet

## Building from source
Install [Rust](https://rustup.rs) (MSVC toolchain on Windows), then:
```
cd src-tauri
cargo test             # unit tests (crypto, protocol, OSC)
cargo build --release  # -> src-tauri/target/release/vrc-osc-miband-hrm.exe
```
The Tauri CLI is only needed to make an installer: `cargo install tauri-cli` then `cargo tauri build`.

## Example Avatar
As some of you asked - I made [Example_Avatar.unitypackage](https://github.com/vard88508/vrc-osc-miband-hrm/raw/main/Example_Avatar.unitypackage) (which is also requires RED_SIM's [Simple counter shader](https://patreon.com/posts/simple-counter-62864361)) to show how `Heartrate` parameter works on avatar side.

If you have any questions: ask them [here](https://github.com/vrchat-community/osc/discussions/97), or in #avatars-osc channel in VRChat discord.
