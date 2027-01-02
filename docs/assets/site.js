"use strict";

const $ = selector => document.querySelector(selector);
const player = $("video");
const play = $(".play");

// Leave the native player available if JavaScript is disabled.
player.controls = false;
play.hidden = false;
play.onclick = async () => {
  play.hidden = true;
  player.controls = true;
  player.focus();
  try {
    await player.play();
  } catch {
    // Let the browser provide its own playback controls and diagnostics.
    player.controls = true;
  }
};
player.onended = () => {
  player.controls = false;
  player.load();
  play.hidden = false;
};

async function loadVersion(name) {
  const response = await fetch("assets/" + name + ".wasm");
  if (!response.ok) throw new Error(name + " failed to load");
  const { instance } = await WebAssembly.instantiate(await response.arrayBuffer());
  return instance.exports.flatline;
}

async function startDemo() {
  const panel = $(".lab");
  const input = $("#bpm");
  const button = $("#mutate");
  $("#detail").textContent = "Loading the compiled functions…";
  const [rust, blood, changed] = await Promise.all(["rust", "blood", "changed"].map(loadVersion));
  let compare = blood;

  function showInput() {
    const bpm = Number(input.value);
    const original = Boolean(rust(bpm));
    const result = Boolean(compare(bpm));
    $("#reading").value = bpm;
    for (const cell of document.querySelectorAll(".value")) cell.textContent = bpm;
    $("#rust-out").value = String(original);
    $("#blood-out").value = String(result);
    panel.classList.toggle("different", original !== result);
  }

  function runAll() {
    const errors = [];
    for (let bpm = 0; bpm < 256; bpm++) {
      if (rust(bpm) !== compare(bpm)) errors.push(bpm);
    }
    const edited = compare === changed;
    panel.classList.toggle("changed", edited);
    button.textContent = edited ? "Restore translation" : "Introduce a bug";
    $("#mode").textContent = edited ? "Modified" : "Translated";
    $("#pattern").textContent = edited ? "1" : "0";
    $("#score").textContent = (256 - errors.length) + " / 256 match";
    $("#detail").textContent = errors.length
      ? "Different results for inputs " + errors.join(", ") + "."
      : "Both functions agree on every possible input.";
    if (errors.length) input.value = errors[0];
    showInput();
  }

  input.oninput = showInput;
  $("#zero").onclick = () => {
    input.value = 0;
    showInput();
  };
  button.onclick = () => {
    compare = compare === blood ? changed : blood;
    runAll();
  };
  runAll();
  panel.classList.add("ready");
  for (const control of panel.querySelectorAll("[disabled]")) control.disabled = false;
}

startDemo().catch(() => {
  $("#score").textContent = "Demo unavailable";
  $("#detail").textContent = "Reload in a WebAssembly-enabled browser or use the local example below.";
});

const copy = $("#copy");
copy.hidden = false;
let timer;
copy.onclick = async () => {
  const code = $("#commands");
  clearTimeout(timer);
  try {
    await navigator.clipboard.writeText(code.textContent);
    copy.textContent = "Copied";
  } catch {
    const range = document.createRange();
    range.selectNodeContents(code);
    const selection = window.getSelection();
    selection.removeAllRanges();
    selection.addRange(range);
    copy.textContent = "Selected";
  }
  timer = setTimeout(() => { copy.textContent = "Copy"; }, 2300);
};
