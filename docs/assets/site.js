"use strict";

const $ = selector => document.querySelector(selector);
const all = selector => document.querySelectorAll(selector);

function setUpTrailer() {
  const dialog = $("dialog");
  const movie = $("video");
  const trigger = $("#redline");
  const triggers = [trigger, $("#encore")];
  let returnTo = trigger;
  if (!dialog.showModal) return;
  function open(autoplay, from = trigger) {
    if (dialog.open) return;
    returnTo = from;
    dialog.showModal();
    if (autoplay) movie.play().catch(() => {
      if (movie.error) $("#media-failure").hidden = false;
    });
  }
  for (const link of triggers) {
    link.setAttribute("aria-haspopup", "dialog");
    link.onclick = event => {
      if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
      event.preventDefault();
      open(true, link);
    };
  }
  $(".dismiss").onclick = () => dialog.close();
  dialog.onclick = event => {
    if (event.target === dialog) dialog.close();
  };
  movie.onerror = () => { $("#media-failure").hidden = false; };
  movie.querySelector("source").onerror = movie.onerror;
  movie.oncanplay = () => { $("#media-failure").hidden = true; };
  dialog.onclose = () => {
    movie.pause();
    movie.load();
    returnTo.focus({ preventScroll: true });
    if (location.hash === "#redline") history.replaceState(null, "", location.pathname + location.search);
  };
  function syncTrailerLink() {
    if (location.hash === "#redline") open(false);
    else if (dialog.open) dialog.close();
  }
  window.addEventListener("hashchange", syncTrailerLink);
  syncTrailerLink();
}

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
  $("#retry").hidden = true;
  $("#score").textContent = "WebAssembly demo";
  $("#detail").textContent = "Loading the compiled functions…";
  const [rust, blood, changed] = await Promise.all(["rust", "blood", "changed"].map(loadVersion));
  let compare = blood;
  const cells = Array.from({length: 256}, () => document.createElement("span"));
  $("#matrix").replaceChildren(...cells);
  let selected;

  function showInput() {
    const bpm = input.valueAsNumber;
    const original = Boolean(rust(bpm));
    const result = Boolean(compare(bpm));
    $("#reading").value = bpm;
    for (const cell of all(".value")) cell.textContent = bpm;
    $("#rust-out").value = String(original);
    $("#blood-out").value = String(result);
    panel.classList.toggle("different", original !== result);
    selected?.classList.remove("selected");
    selected = cells[bpm];
    selected.classList.add("selected");
    input.setAttribute("aria-valuetext", bpm + ", Rust " + original + ", Blood " + result);
  }

  function runAll() {
    const errors = [];
    cells.forEach((cell, bpm) => {
      const failed = rust(bpm) !== compare(bpm);
      cell.classList.toggle("failed", failed);
      if (failed) errors.push(bpm);
    });
    const edited = compare === changed;
    panel.classList.toggle("changed", edited);
    button.textContent = edited ? "Restore translation" : "Introduce a bug";
    $("#mode").textContent = edited ? "Modified" : "Translated";
    $("#pattern").textContent = edited ? "1" : "0";
    $("#score").textContent = (256 - errors.length) + " / 256 match";
    $("#detail").textContent = errors.length
      ? "Changing 0 to 1 breaks inputs " + errors.join(" and ") + "."
      : "Both functions agree on every possible input.";
    if (errors.length) input.value = errors[0];
    showInput();
  }

  input.oninput = showInput;
  $("#zero").onclick = () => {
    input.value = 0;
    showInput();
  };
  let saved;
  button.onclick = () => {
    if (compare === blood) {
      saved = input.value;
      compare = changed;
    } else {
      input.value = saved;
      compare = blood;
    }
    runAll();
  };
  runAll();
  panel.classList.add("ready");
  $(".samples").hidden = false;
  for (const control of panel.querySelectorAll("[disabled]")) control.disabled = false;
}

function loadDemo() {
  startDemo().catch(() => {
    $("#score").textContent = "Demo unavailable";
    $("#detail").textContent = "Check your connection or try a browser that supports WebAssembly.";
    $("#retry").hidden = false;
    $("#retry").onclick = loadDemo;
  });
}

// The totals for each mode come from the same ten records as the table.
function setUpResults() {
  const rows = [...all("#results tr[data-total]")];
  const format = number => number.toLocaleString("en-US");
  const percent = (n, d) => n === d ? "100%" : (100 * n / d).toFixed(2) + "%";
  function show(fallback) {
    let count = 0, total = 0;
    for (const row of rows) {
      const available = Number(row.dataset.total);
      const n = fallback ? available : Number(row.dataset.base);
      row.cells[1].textContent = format(n) + " / " + format(available);
      row.cells[2].querySelector("span").textContent = percent(n, available);
      row.classList.toggle("partial", n < available);
      count += n;
      total += available;
    }
    $("#ratio").textContent = percent(count, total);
    $("#count").textContent = format(count) + " of " + format(total) + " functions translated";
    for (const btn of all("[data-fallback]")) btn.setAttribute("aria-pressed", String(btn.dataset.fallback === String(fallback)));
  }
  for (const btn of all("[data-fallback]")) btn.onclick = () => show(btn.dataset.fallback === "true");
  for (const dd of all(".key dd")) {
    const segment = document.createElement("div");
    for (let i = 0; i < Number(dd.textContent); i++) segment.append(document.createElement("span"));
    $(".breakdown").append(segment);
  }
  $(".switch").hidden = false;
}

setUpTrailer();
loadDemo();
setUpResults();

function setUpCommands() {
  const commands = $("#commands");
  const info = $("#command-info");
  const copy = $("#copy");
  const demos = {demo: {source: commands.textContent, info: info.innerHTML}};
  for (const id of ["file","crate"]) {
    const example = $("#"+id+"-example").content;
    demos[id] = {source: example.querySelector("code").textContent, info: example.querySelector("p").innerHTML};
  }
  let timer, revision=0;
  for (const button of all("[data-example]")) {
    button.onclick = () => {
      revision++;
      clearTimeout(timer);
      copy.textContent = "Copy commands";
      const example = demos[button.dataset.example];
      commands.textContent = example.source;
      info.innerHTML = example.info;
      for (const b of all("[data-example]")) b.setAttribute("aria-pressed", String(b === button));
    };
  }
  copy.onclick = async () => {
    const current = ++revision;
    clearTimeout(timer);
    try {
      await navigator.clipboard.writeText(commands.textContent);
      if (current !== revision) return;
      copy.textContent = "Copied";
    } catch {
      if (current !== revision) return;
      const range = document.createRange();
      range.selectNodeContents(commands);
      const selection = window.getSelection();
      selection.removeAllRanges();
      selection.addRange(range);
      copy.textContent = "Selected";
    }
    timer = setTimeout(() => { copy.textContent = "Copy commands"; }, 2300);
  };
  copy.hidden = false;
  $(".recipes").hidden = false;
}
setUpCommands();
