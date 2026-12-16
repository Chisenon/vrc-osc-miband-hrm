// main.js - UI logic for VRC OSC HRM; talks to the Rust side through Tauri.
//
// Settings  loadSettings(), save(patch) -> commands get_settings / save_settings;
//           every input saves on change
// Scan      scan button -> command scan; renderDevices(list) (textContent only)
// Session   connect(id) -> command connect; disconnect button -> command disconnect
//           showConnected(on) switches between the setup and the big bpm view;
//           ACTIVE phases (incl. reconnecting) keep the bpm view
// Events    devices, status {phase, message} -> applyStatus, heartrate (bpm, 0 = no reading)
//           sessionPhase = last phase; a scan that ends during a session
//           leaves the status alone
// Startup   loadSettings, then get_status (an auto-connect may already be running)
// chart     canvas line of the last 30 bpm values, push(v)
// Helpers   $ (querySelector), el (elements), setStatus(phase, message)

"use strict";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (sel) => document.querySelector(sel);
const el = {
  authKey: $("#auth-key"),
  toggleKey: $("#toggle-key"),
  legacy: $("#legacy"),
  autoConnect: $("#auto-connect"),
  scan: $("#scan"),
  devices: $("#devices"),
  chatbox: $("#chatbox"),
  chatboxRow: $("#chatbox-row"),
  chatboxTemplate: $("#chatbox-template"),
  oscPort: $("#osc-port"),
  status: $("#status"),
  setup: $("#setup"),
  hrView: $("#hr-view"),
  hr: $("#hr"),
  disconnect: $("#disconnect"),
};

let settings = null;
let sessionPhase = "idle";

function setStatus(phase, message) {
  el.status.className = "status " + phase;
  el.status.textContent = message;
}

async function save(patch) {
  const next = { ...settings, ...patch };
  try {
    await invoke("save_settings", { settings: next });
    settings = next;
    return true;
  } catch (e) {
    setStatus("error", String(e));
    return false;
  }
}

async function loadSettings() {
  settings = await invoke("get_settings");
  el.authKey.value = settings.authKey;
  el.legacy.checked = settings.legacyAuth;
  el.autoConnect.checked = settings.autoConnect;
  el.chatbox.checked = settings.chatboxEnabled;
  el.chatboxTemplate.value = settings.chatboxTemplate;
  el.oscPort.value = settings.oscPort;
  el.chatboxRow.classList.toggle("hidden", !settings.chatboxEnabled);
}

el.authKey.addEventListener("change", async () => {
  if (await save({ authKey: el.authKey.value.trim() })) setStatus("", "Auth key saved.");
});
el.toggleKey.addEventListener("click", () => {
  const show = el.authKey.type === "password";
  el.authKey.type = show ? "text" : "password";
  el.toggleKey.textContent = show ? "Hide" : "Show";
});
el.legacy.addEventListener("change", () => save({ legacyAuth: el.legacy.checked }));
el.autoConnect.addEventListener("change", () => save({ autoConnect: el.autoConnect.checked }));
el.chatbox.addEventListener("change", () => {
  el.chatboxRow.classList.toggle("hidden", !el.chatbox.checked);
  save({ chatboxEnabled: el.chatbox.checked });
});
el.chatboxTemplate.addEventListener("change", async () => {
  if (await save({ chatboxTemplate: el.chatboxTemplate.value })) setStatus("", "Chatbox text saved. {HR} is replaced by your heart rate.");
});
el.oscPort.addEventListener("change", async () => {
  const port = Number(el.oscPort.value);
  if (!(await save({ oscPort: port }))) el.oscPort.value = settings.oscPort;
});

function renderDevices(devices) {
  el.devices.replaceChildren();
  for (const d of devices) {
    const li = document.createElement("li");
    if (d.likely) li.classList.add("likely");
    const name = document.createElement("span");
    name.className = "name";
    name.textContent = d.name;
    const meta = document.createElement("span");
    meta.className = "meta";
    meta.textContent = d.rssi != null ? `${d.rssi} dBm` : "";
    const btn = document.createElement("button");
    btn.className = "small";
    btn.textContent = "Connect";
    btn.addEventListener("click", () => connect(d.id));
    li.append(name, meta, btn);
    el.devices.append(li);
  }
}

el.scan.addEventListener("click", async () => {
  if (el.authKey.value.trim() !== settings.authKey && !(await save({ authKey: el.authKey.value.trim() }))) return;
  el.scan.disabled = true;
  el.devices.replaceChildren();
  setStatus("connecting", "Scanning… (8 s)");
  try {
    const devices = await invoke("scan");
    if (ACTIVE.includes(sessionPhase)) return;
    renderDevices(devices);
    setStatus("", devices.length ? "Pick your band. Bands are outlined in red." : "No devices found. Is the band awake and nearby?");
  } catch (e) {
    if (!ACTIVE.includes(sessionPhase)) setStatus("error", String(e));
  } finally {
    el.scan.disabled = false;
  }
});

async function connect(deviceId) {
  if (!settings.authKey) {
    setStatus("error", "Enter your auth key first.");
    el.authKey.focus();
    return;
  }
  try {
    await invoke("connect", { deviceId });
  } catch (e) {
    setStatus("error", String(e));
  }
}

el.disconnect.addEventListener("click", () => invoke("disconnect"));

const ACTIVE = ["connecting", "authenticating", "measuring", "reconnecting"];

function showConnected(on) {
  el.setup.classList.toggle("hidden", on);
  el.hrView.classList.toggle("hidden", !on);
}

listen("devices", (e) => renderDevices(e.payload));

function applyStatus({ phase, message }) {
  sessionPhase = phase;
  setStatus(phase, message);
  showConnected(ACTIVE.includes(phase));
  if (phase !== "measuring") el.hr.textContent = "-";
}

listen("status", (e) => applyStatus(e.payload));

listen("heartrate", (e) => {
  const bpm = e.payload;
  el.hr.textContent = bpm > 0 ? bpm : "-";
  if (bpm > 0) {
    setStatus("measuring", "Sending heart rate to VRChat.");
    chart.push(bpm);
  }
});

const chart = (() => {
  const POINTS = 30;
  const canvas = $("#chart");
  const ctx = canvas.getContext("2d");
  const data = [];

  function draw() {
    const dpr = window.devicePixelRatio || 1;
    const w = canvas.clientWidth, h = canvas.clientHeight;
    canvas.width = w * dpr;
    canvas.height = h * dpr;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, h);
    if (data.length < 2) return;
    const min = Math.min(...data) - 5, max = Math.max(...data) + 5;
    const x = (i) => (i / (POINTS - 1)) * w;
    const y = (v) => h - ((v - min) / (max - min)) * h * 0.8 - h * 0.1;
    const offset = POINTS - data.length;
    ctx.beginPath();
    data.forEach((v, i) => (i ? ctx.lineTo(x(i + offset), y(v)) : ctx.moveTo(x(i + offset), y(v))));
    ctx.strokeStyle = "#e63946";
    ctx.lineWidth = 3;
    ctx.stroke();
    ctx.lineTo(x(POINTS - 1), h);
    ctx.lineTo(x(offset), h);
    ctx.closePath();
    ctx.fillStyle = "rgba(230, 57, 70, 0.25)";
    ctx.fill();
  }

  window.addEventListener("resize", draw);
  return {
    push(v) {
      data.push(v);
      if (data.length > POINTS) data.shift();
      draw();
    },
  };
})();

loadSettings()
  .then(() => invoke("get_status"))
  .then(applyStatus)
  .catch((e) => setStatus("error", String(e)));
