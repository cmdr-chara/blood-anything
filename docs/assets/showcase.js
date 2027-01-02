// The poster, the player and the native film link also work without WebGL.
const stage = document.querySelector(".showcase");
const surface = stage.querySelector(".projection");
const canvas = stage.querySelector("#reactor");
const transport = stage.querySelector(".transport");
const seek = stage.querySelector("#seek");
const button = stage.querySelector("#animate");
const cue = stage.querySelector("#cue");
const captions = [
  [0, cue.textContent],
  [.14, "Rust’s matches! checks whether the pulse is zero."],
  [.36, "Rust expands the macro into a match expression."],
  [.57, "Blood keeps both outcomes. Only zero returns true."],
  [.77, "Both versions agree on all 256 possible inputs."],
  [.96, "6,692 of 6,692 functions translated across ten Rust libraries."]
];
const dialog = document.querySelector("dialog");
const reduced = matchMedia("(prefers-reduced-motion: reduce)");
const clamp = x => Math.max(0, Math.min(1,x));

let scene, loading, visible=false, playing=false, handle=0;
const duration = 7.6;
let p=0, last=0, delay=1.2, slow=0, quality=1;
let x=0, y=0, aimX=0, aimY=0, drag;

function render() {
  const splice = Math.min(clamp((p-.13)*9),clamp((.79-p)*9));
  const code = Math.min(clamp((p-.306)*17),clamp((.61-p)*17));
  const mix = (a,b,t) => a.map((v,i)=>Math.round(v+(b[i]-v)*clamp(t)));
  const heat = mix(mix([255,112,23],[158,255,36],(p-.095)*5),[255,33,55],(p-.404)*9);
  stage.style.setProperty("--heat",heat.join(" "));
  stage.style.setProperty("--phase", p*100+"%");
  stage.style.setProperty("--words",1-splice);
  stage.style.setProperty("--gene",code);
  stage.classList.toggle("converted",p>=.465);
  const caption = captions.findLast(([start]) => p >= start)[1];
  if (cue.textContent !== caption) cue.textContent = caption;
  const macro = p<.465 ? "matches!" : "match";
  stage.style.setProperty("--tail",clamp((.495-p)/.06));
  seek.value = Math.round(p*1000);
  seek.setAttribute("aria-valuetext", Math.round(100*p)+"%, "+(p<.28?"Rust":p>.67?"Blood":macro));
  const state = playing?"pause":p===1?"replay":"play";
  button.dataset.state=state;
  button.setAttribute("aria-label",state.charAt(0).toUpperCase()+state.slice(1)+" transformation");
  scene.resolution(playing ? quality : 1);
  scene.draw(p,p*duration,x,y);
}

function active() {
  return scene && visible && !document.hidden && !dialog.open;
}
function requestFrame() {
  if(!handle && active()) handle=requestAnimationFrame(frame);
}
function frame(now) {
  handle=0;
  if(!active())return;
  const dt=last?Math.min(.28,(now-last)/1000):0;
  last=now;
  if(playing) {
    // Slow rasterizers can run the moving scene at a lower resolution.
    slow=dt>.052 ? slow+1 : 0;
    if(slow>=4 && quality>.48) {
      quality=dt>.105 ? .45 : Math.max(.45,quality*.72);
      slow=0;
    }
    if(delay>0) delay-=dt;
    else p=clamp(p+dt/duration);
    if(p===1)playing=false;
  }
  x+=(aimX-x)*.12;
  y+=(aimY-y)*.12;
  render();
  if(playing || Math.abs(aimX-x)+Math.abs(aimY-y)>.004)requestFrame();
}
function pause() {
  delay=0;
  playing=false;
  last=0;
}
function setProgress(next) {
  pause();
  p=clamp(next);
  if(!scene)init();
  requestFrame();
}
function resume() {
  last=0;
  if(!scene && visible && !dialog.open && !document.hidden) {
    if(!reduced.matches)init();
    else if(!loading)transport.hidden=false;
  }
  requestFrame();
}
function fallback() {
  if(handle)cancelAnimationFrame(handle);
  scene?.dispose();
  scene=null;
  surface.removeAttribute("title");
  stage.classList.remove("live","converted");
  stage.removeAttribute("style");
  cue.textContent=captions[0][1];
  transport.hidden=true;
}
async function init() {
  if(loading || scene)return;
  loading=true;
  try {
    const {makeScene}=await import("./three/scene.js");
    scene=await makeScene(canvas);
    playing=playing || (!reduced.matches && p===0);
    render();
    surface.title="Drag left or right to control the 3D transformation";
    stage.classList.add("live");
    transport.hidden=false;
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
    delay=0;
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
  drag={id:e.pointerId,x:e.clientX,from:p};
});
surface.addEventListener("pointermove",e=>{
  if(!scene || !e.isPrimary)return;
  if(drag && drag.id===e.pointerId){
    const dx=e.clientX-drag.x;
    if(Math.abs(dx)>3 || drag.moved){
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
new ResizeObserver(()=>{scene?.size();requestFrame()}).observe(surface);
new IntersectionObserver(entries=>{
  visible=entries[0].isIntersecting;
  resume();
}).observe(stage);
document.addEventListener("visibilitychange",resume);
new MutationObserver(resume).observe(dialog,{attributes:true,attributeFilter:["open"]});
reduced.addEventListener("change",()=>{
  if(reduced.matches)pause();
  resume();
});
