// The still and the original film remain available without WebGL.
const track = document.querySelector(".redline-track");
const stage = document.querySelector(".showcase");
const surface = stage.querySelector(".projection");
const canvas = document.getElementById("reactor");
const transport = stage.querySelector(".transport");
const seek = stage.querySelector("#seek");
const button = stage.querySelector("#animate");
const cue = stage.querySelector("#cue");
const intro = cue.textContent;
const captions = [
  [0, "Scroll to see how Blood Anything translates Rust."],
  [.14, "Rust’s matches! checks whether the pulse is zero."],
  [.36, "Rust expands the macro into a match expression."],
  [.57, "Blood keeps both outcomes. Only zero returns true."],
  [.77, "Both versions agree on all 256 possible inputs."],
  [.96, "6,692 of 6,692 functions translated across ten Rust libraries."]
];
const dialog = document.querySelector("dialog");
const encore = document.querySelector("#encore");
const reduced = matchMedia("(prefers-reduced-motion: reduce)");
const clamp = x => Math.max(0, Math.min(1,x));

let scene, loading, unavailable=false, playing=false, handle=0;
const duration = 7.6;
let p=0, last=0, slow=0, quality=1;
let x=0, y=0, aimX=0, aimY=0, drag;
let overEncore=false, playIcon=0;
let start=0, distance=0, playerScroll=null, settling=0, requestedAt=0;

// Leave a short hold at Blood before the next section pushes the stage away.
function measureTrack() {
  const bounds=track.getBoundingClientRect();
  start=bounds.top+window.scrollY;
  distance=Math.max(0,bounds.height-stage.getBoundingClientRect().height)*.91;
}

function enableScroll(enabled) {
  const before=track.getBoundingClientRect();
  track.classList.toggle("scrolling",enabled);
  measureTrack();
  // Keep the content below the scene in place on mode changes or context loss.
  if(before.bottom<=0) {
    const shift=track.getBoundingClientRect().bottom-before.bottom;
    if(shift)window.scrollBy({top:shift,behavior:"instant"});
  } else if(!enabled && before.top<0) {
    window.scrollTo({top:start,behavior:"instant"});
  }
  if(distance) p=clamp((window.scrollY-start)/distance);
}

// Only explicit player actions write to the page. A wheel, touch or keyboard
// scroll takes over from playback immediately, with no competing timer.
function alignPage() {
  if(!distance)return;
  window.scrollTo({top:start+p*distance,behavior:"instant"});
  playerScroll=window.scrollY;
}

function followPage() {
  if(dialog.open || window.scrollY===playerScroll)return;
  if(!distance) {
    requestFrame();
    return;
  }
  playerScroll=null;
  const next=clamp((window.scrollY-start)/distance);
  if(next===p && playing)return;
  p=next;
  playing=false;
  if(!active())return;
  clearTimeout(settling);
  settling=setTimeout(()=>{
    settling=0;
    if(!playing && quality<1)requestFrame();
  },150);
  requestFrame();
}

function updatePlayer() {
  const splice = Math.min(clamp((p-.13)*9),clamp((.79-p)*9));
  const code = Math.min(clamp((p-.306)*17),clamp((.61-p)*17));
  const mix = (a,b,t) => a.map((v,i)=>Math.round(v+(b[i]-v)*clamp(t)));
  const heat = mix(mix([255,112,23],[158,255,36],(p-.095)*5),[255,33,55],(p-.404)*9);
  stage.style.setProperty("--heat",heat.join(" "));
  stage.style.setProperty("--phase", p*100+"%");
  stage.style.setProperty("--words",1-splice);
  stage.style.setProperty("--gene",code);
  stage.classList.toggle("converted",p>=.465);
  const caption = !distance && p===0 ? intro : captions.findLast(([start]) => p >= start)[1];
  if (cue.textContent !== caption) cue.textContent = caption;
  const macro = p<.465 ? "matches!" : "match";
  stage.style.setProperty("--tail",clamp((.495-p)/.06));
  seek.value = Math.round(p*1000);
  seek.setAttribute("aria-valuetext", Math.round(100*p)+"%, "+(p<.28?"Rust":p>.67?"Blood":macro));
  const state = playing?"pause":p===1?"replay":"play";
  button.dataset.state=state;
  button.setAttribute("aria-label",state.charAt(0).toUpperCase()+state.slice(1)+" transformation");
}

let lastProgress, lastPlaying, lastDistance;
function render() {
  // Scrolling through the rest of the site leaves the player at the last
  // frame. Don't write styles and measure layout again for unchanged labels.
  if(p!==lastProgress || playing!==lastPlaying || distance!==lastDistance) {
    updatePlayer();
    lastProgress=p;
    lastPlaying=playing;
    lastDistance=distance;
  }
  scene.resolution(playing || settling ? quality : 1);
  scene.draw(p,p*duration,x,y,playIcon*playIcon*(3-2*playIcon));
}

function active() {
  return scene && !document.hidden && !dialog.open;
}
function requestFrame() {
  if(handle || !active())return;
  requestedAt=performance.now();
  handle=requestAnimationFrame(frame);
}
function frame(now) {
  handle=0;
  if(!active())return;
  const dt=last?Math.min(.28,(now-last)/1000):0;
  last=now;
  if(playing || settling) {
    // Measure frame latency, not the time between separate wheel ticks.
    const latency=playing ? dt : (performance.now()-requestedAt)/1000;
    slow=latency>.052 ? slow+1 : 0;
    if(slow>=4 && quality>.48) {
      quality=latency>.105 ? .45 : Math.max(.45,quality*.72);
      slow=0;
    }
  }
  if(playing) {
    p=clamp(p+dt/duration);
    alignPage();
    if(p===1)playing=false;
  }
  x+=(aimX-x)*.12;
  y+=(aimY-y)*.12;
  const icon=Number(!reduced.matches && (overEncore || encore.matches(":focus-visible")));
  const move=Math.min(.09,dt || .016)/.42;
  playIcon+=Math.max(-move,Math.min(move,icon-playIcon));
  render();
  if(playing || playIcon!==icon || Math.abs(aimX-x)+Math.abs(aimY-y)>.004)requestFrame();
}
function pause() {
  playing=false;
  last=0;
}
function setProgress(next) {
  pause();
  p=clamp(next);
  alignPage();
  if(!scene)init();
  requestFrame();
}
function resume() {
  last=0;
  if(!scene && !unavailable && !dialog.open && !document.hidden) {
    if(!reduced.matches)init();
    else if(!loading)transport.hidden=false;
  }
  requestFrame();
}
function fallback() {
  unavailable=true;
  if(handle)cancelAnimationFrame(handle);
  clearTimeout(settling);
  scene?.dispose();
  scene=null;
  enableScroll(false);
  track.style.removeProperty("--release");
  surface.removeAttribute("title");
  document.documentElement.classList.remove("with-stage","rendering");
  stage.classList.remove("live","converted");
  stage.removeAttribute("style");
  cue.textContent=intro;
  transport.hidden=true;
}
async function init() {
  if(loading || scene)return;
  loading=true;
  try {
    const {makeScene}=await import("./three/scene.js?v=7");
    scene=await makeScene(canvas);
    surface.title="Drag left or right to control the 3D transformation";
    document.documentElement.classList.add("rendering");
    document.documentElement.classList.toggle("with-stage",!reduced.matches);
    stage.classList.add("live");
    transport.hidden=false;
    render();
    requestFrame();
  } catch(error) {
    console.warn("Using the REDLINE still.",error);
    fallback();
  }
}

button.addEventListener("click",()=>{
  if(playing)pause();
  else {
    if(p===1)p=0;
    playing=true;
    last=0;
    if(!scene)init();
  }
  requestFrame();
});
seek.addEventListener("input",()=>setProgress(seek.valueAsNumber/1000));
seek.addEventListener("keydown",event=>{
  const delta={ArrowRight:.02,ArrowLeft:-.02,ArrowUp:.02,ArrowDown:-.02}[event.key];
  if(delta) {event.preventDefault();setProgress(p+delta)}
});
surface.addEventListener("pointerdown",e=>{
  if(!scene || !e.isPrimary || e.button!==0)return;
  surface.setPointerCapture(e.pointerId);
  drag={id:e.pointerId,x:e.clientX,y:e.clientY,from:p};
});
surface.addEventListener("pointermove",e=>{
  if(!scene || !e.isPrimary)return;
  if(drag && drag.id===e.pointerId){
    const dx=e.clientX-drag.x;
    if(!drag.moved && Math.abs(e.clientY-drag.y)>Math.abs(dx))return;
    if(Math.abs(dx)>6 || drag.moved){
      drag.moved=true;
      setProgress(drag.from+dx/(surface.clientWidth*.44));
    }
  } else if(!reduced.matches && e.pointerType==="mouse") {
    const bounds=surface.getBoundingClientRect();
    aimX=(e.clientX-bounds.left)/bounds.width-.5;
    aimY=(e.clientY-bounds.top)/bounds.height-.5;
    requestFrame();
  }
});
surface.addEventListener("lostpointercapture",()=>{drag=null});
surface.addEventListener("pointerleave",()=>{
  aimX=aimY=0;
  requestFrame();
});
canvas.addEventListener("webglcontextlost",fallback);
encore.addEventListener("pointerenter",event=>{
  overEncore=event.pointerType!=="touch";
  requestFrame();
});
encore.addEventListener("pointerleave",()=>{
  overEncore=false;
  requestFrame();
});
encore.addEventListener("focus",requestFrame);
encore.addEventListener("blur",requestFrame);
enableScroll(!reduced.matches);
window.addEventListener("scroll",followPage,{passive:true});
window.addEventListener("pageshow",followPage);
const viewportObserver=new ResizeObserver(()=>{
  const pinned=distance && window.scrollY>start && window.scrollY<=start+distance;
  measureTrack();
  if(pinned)alignPage();
  else followPage();
  scene?.size();
  requestFrame();
});
viewportObserver.observe(surface);
viewportObserver.observe(canvas);
// These native controls also drive the instruments further down the page.
new ResizeObserver(requestFrame).observe(document.querySelector("main"));
document.addEventListener("input",requestFrame);
document.addEventListener("click",requestFrame);
document.addEventListener("toggle",requestFrame,true);
new MutationObserver(requestFrame).observe(document.querySelector("#score"),{childList:true});
resume();
document.addEventListener("visibilitychange",resume);
new MutationObserver(resume).observe(dialog,{attributes:true,attributeFilter:["open"]});
reduced.addEventListener("change",()=>{
  pause();
  document.documentElement.classList.toggle("with-stage",!!scene && !reduced.matches);
  enableScroll(!reduced.matches && !unavailable);
  resume();
});
