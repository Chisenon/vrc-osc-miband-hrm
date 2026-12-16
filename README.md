# Mi Band/Amazfit OSC heart rate monitor for VRChat
![image](https://i.imgur.com/J6bFJ7u.png)

Sends your heart rate from a Mi Band / Amazfit to your VRChat avatar and chatbox over OSC.

## Avatar parameters
| Parameter | Type | Range | Use for |
|---|---|---|---|
| `Heartrate` | float | -1 to 1 (0–255 bpm) | bpm counters |
| `Heartrate2` | float | 0 to 1 (0–255 bpm) | animation speed, heartbeat sound |
| `Heartrate3` | int | 0 to 255 | events at a given bpm |

## Supported devices
Mi Band 4/5/6, Amazfit Band 5 / Bip S Lite. Other devices that use the Amazfit or Zepp app may work too.

## Usage
Needs Windows 10/11 with Bluetooth.
1. Get your band's auth key ([freemyband.com](https://freemyband.com/), [Gadgetbridge guide](https://codeberg.org/Freeyourgadget/Gadgetbridge/wiki/Huami-Server-Pairing) or [huami-token](https://github.com/argrento/huami-token))
2. Download the app from [Releases](https://github.com/Chisenon/vrc-osc-miband-hrm/releases) and run it
3. Enter the auth key (tick "Mi Band 4/5" for those bands)
4. Turn off Bluetooth on your phone, click **Scan**, then **Connect**
5. Turn on OSC in VRChat's Action menu

After the first connection the app connects to the same band on startup and reconnects by itself if the connection drops.
Minimize the window to keep it running in the tray.

## Build
Install [Rust](https://rustup.rs), then:
```
cd src-tauri
cargo build --release
```
The exe is in `src-tauri/target/release/`. Run `cargo test` for the unit tests.

## Example avatar
[Example_Avatar.unitypackage](Example_Avatar.unitypackage) shows how `Heartrate` works on an avatar (needs RED_SIM's [Simple counter shader](https://patreon.com/posts/simple-counter-62864361)).

## Credits
- Original app by [Vard](https://twitter.com/VardFree)
- Based on Jaapp-'s [miband-5-heart-rate-monitor](https://github.com/Jaapp-/miband-5-heart-rate-monitor) and gzalo's [miband-6-heart-rate-monitor](https://github.com/gzalo/miband-6-heart-rate-monitor)
- Thanks [853](https://github.com/Sonic853), [Runnin4ik](https://github.com/Runnin4ik) and [Fummo](https://github.com/Fummowo) for contributions
