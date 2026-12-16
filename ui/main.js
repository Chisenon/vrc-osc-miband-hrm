// main.js - UI logic for VRC OSC HRM; talks to the Rust side through Tauri.
//
// Settings  loadSettings(), save(patch) -> commands get_settings / save_settings;
//           every input saves on change
// Helpers   $ (querySelector), el (elements), setStatus(phase, message)

"use strict";

const { invoke } = window.__TAURI__.core;

const $ = (sel) => document.querySelector(sel);
const el = {
  authKey: $("#auth-key"),
  toggleKey: $("#toggle-key"),
  legacy: $("#legacy"),
  chatbox: $("#chatbox"),
  chatboxRow: $("#chatbox-row"),
  chatboxTemplate: $("#chatbox-template"),
  oscPort: $("#osc-port"),
  status: $("#status"),
};

let settings = null;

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

loadSettings().catch((e) => setStatus("error", String(e)));
