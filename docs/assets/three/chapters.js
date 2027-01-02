// The rectangles are destinations in a single camera move. They never clip
// the canvas. Use live document positions so anchors, web fonts and open
// details move the camera and its subject together.
const clamp = t => Math.max(0,Math.min(1,t));
const ease = t => t*t*(3-2*t);
const mix = (a,b,t) => a+(b-a)*t;

export function makePath() {
  const anchors = [...document.querySelectorAll("[data-view]")];
  const track = document.querySelector(".redline-track");
  const macro = anchors.find(n=>n.dataset.view==="macro");
  const dial = anchors.find(n=>n.dataset.view==="inputs");
  const holds = {hero:0,macro:.22,inputs:.30,parts:.19,inventory:.18,remaining:.19,pulse:.21,tunnel:.12,signal:.10};

  function measure(element,height) {
    const {width:w,height:h,left,top}=element.getBoundingClientRect();
    const name=element.dataset.view;
    const narrow=w<790;
    // Radius of one model unit on the focal plane, in CSS pixels.
    let radius, depth;
    switch(name) {
      case "hero": radius=Math.min(w*(narrow?.34:.148),h*(narrow?.157:.25)); break;
      case "macro": radius=Math.min(w*.197,h*.36); break;
      case "inputs": radius=w/2.09; depth=16; break;
      case "parts": radius=Math.min(w*.216,h*.329); break;
      case "inventory": radius=h*.5; depth=12; break;
      case "remaining": radius=Math.min(h*.46,w*.25); depth=11; break;
      case "pulse": radius=Math.min(w*.435,h*.405); break;
      case "tunnel": radius=Math.max(w*.251,h*.42); break;
      case "signal": radius=Math.min(w*.219,h*.44); depth=8; break;
    }
    const y=top+h/2;
    const distance=name==="hero" ? track.getBoundingClientRect().bottom-h : y-height/2;
    return {name,x:left+w/2,y,distance,w,h,radius,depth:depth||Math.max(3.55,h/(2*radius*Math.tan(Math.PI/9)))};
  }
  return (width,height,still)=>{
    const hero=measure(anchors[0],height);
    const first={...hero,step:0,bend:0,turn:0,focus:0,aspect:1,wordX:0,wordY:0};
    if(still || hero.distance>=0) return first;

    const points=anchors.map(el=>el===anchors[0]?hero:measure(el,height));
    const input=points.find(p=>p.name==="inputs");
    // A failed WASM download leaves a DOM error and retry control in its place.
    if(!input.w) {
      const area=dial.parentElement.getBoundingClientRect();
      input.x=area.left+area.width/2;
      input.y=area.top+area.height/2;
      input.distance=input.y-height/2;
      input.radius=Math.min(width*.21,130);
    }
    const last=points.at(-1);
    last.distance=Math.min(last.distance,document.documentElement.scrollHeight-scrollY-height);
    let i=0;
    while(i<points.length-2 && points[i+1].distance<=0)i++;
    const a=points[i], b=points[i+1];
    const gap=Math.max(1,b.distance-a.distance);
    // Let a small diagram stay attached to the text while it is fully on
    // screen. Reserve at least a third of each interval for the hand-off.
    const compact=width<701;
    const hold=p=>{
      const visible=compact?(height-p.h)*.5:0;
      const dwell=compact && p.name==="inventory"?.355:holds[p.name];
      return Math.min(gap*.335,Math.max(height*dwell,visible));
    };
    const exit=hold(a),enter=hold(b);
    const t=ease(clamp((-a.distance-exit)/(gap-exit-enter)));
    const step=i+t;
    const bend=Math.sin(t*Math.PI);
    // Cross behind the copy in an arc instead of taking a straight diagonal.
    const sway=[.045,.047,.09,-.08,.04,.055,-.05,-.055][i];
    const x=mix(a.x,b.x,t)+bend*width*(compact?(i%2?.235:-.235):sway);
    const drift=mix(a.y,b.y,t)-height*.5;
    const y=height*.5+mix(drift,height*.18*Math.tanh(drift/(height*.18)),bend);
    const radius=mix(a.radius,b.radius,t)*(1-bend*(compact?.22:.07));
    const focus=clamp(.5-mix(a.distance,b.distance,t)/height)-.5;
    const inventory=points.find(p=>p.name==="inventory");
    const word=points[1].distance;
    macro.classList.toggle("expanded",word<height*.045);
    return {x,y,radius,depth:mix(a.depth,b.depth,t),step,bend,focus,
      turn:Math.sin(t*Math.PI*2),aspect:inventory.w/inventory.h,
      wordX:x-points[1].x,wordY:y-points[1].y};
  };
}

// The first 256 instances are the selectable lamps. The same buffer unfolds
// into the library inventory. Keep the MIR instances first so those same
// blocks can converge on the four-colour chart without a second draw.
const blockVertex=`
attribute vec4 source,cell;
attribute vec3 groupColor;
attribute float status;
varying vec3 paint,world;
void main(){
  float i=cell.x, seed=cell.y, k=cell.z;
  vec3 c,dim;
  float angle=0.;
  if(flow<3.){
    float a=6.2831853*mod(i,64.)/64.;
    float r=.555+.098*floor(i/64.);
    float arrive=smoothstep(1.16,1.90,flow-.084*seed);
    float depart=smoothstep(2.04,2.88,flow-.08*k);
    float power=arrive*(1.-depart);
    bool activeLamp=status>0.;
    bool failed=status==2. || status==3.;
    float d=failed?.25:activeLamp?.17:.092;
    vec3 lamp=vec3(sin(a)*r,cos(a)*r,d*.5-.056);
    c=mix(thread((k-.5)*8.,mod(i,2.)),lamp,arrive);
    c=mix(c,vec3(source.xy,.25),depart);
    c.xy=turn((1.-power)*(2.+seed))*c.xy;
    c.z+=sin(power*3.141593)*(.3+k);
    angle=-a+(1.-power)*4.;
    dim=vec3(r*.078,.075,d)*power;
    vec3 teal=vec3(.31,.91,.816)*(.64+.36*mod(i,8.)/7.);
    paint=failed?vec3(1.25,.114,.05):activeLamp?vec3(1.3):teal;
  } else {
    bool vertical=aspect<1.38;
    float across=vertical?1.:aspect, along=vertical?aspect:1.;
    float side=cell.w<bankSize?-1.:1.;
    float index=mod(cell.w,bankSize);
    float x=floor(index/56.)/ceil(bankSize/56.);
    float y=mod(index,56.)/56.;
    float wave=.5+.5*sin(x*11.+y*5.)*cos(y*7.-4.*x);
    float shift=.072*sin(5.8*y+3.*x+.68*side)+.041*sin(8.*x-6.*y);
    float xx=(.495+.66*x+shift+.035*cos(y*7.))*across*side;
    float yy=(y-.5)*(vertical?2.16:1.88)*along;
    float h=.09+.46*wave+x*.32;
    bool tracked=i<extra;
    float d=h+(tracked?.21*fallback:0.);
    vec3 wall=vec3(vertical?yy:xx,vertical?xx:yy,h*.5+.22*cos(y*9.+x*3.));
    vec3 size=vec3(vertical?.029*along:.008*across,vertical?.008*across:.029*along,d);
    vec3 base=side<0.?vec3(1.,.377,.075):vec3(1.,.057,.195);
    paint=base*(.55+.47*wave)*(1.-.49*x)*(.76+.24*sin(i*54.));
    if(tracked)paint=mix(vec3(.085,.062,.07),vec3(1.6,1.3,.75),fallback);
    float outwards=smoothstep(3.025,3.83,flow-seed*.16);
    float collect=smoothstep(4.015,4.76,flow-k*.21);
    float release=smoothstep(5.05,5.84,flow-seed*.12);
    float col=mod(i,22.),row=floor(i/22.);
    float relief=.26+.12*sin(.53*col+row*.43)+.11*cos(row*.77-col*.19);
    vec3 target=vec3((col-10.5)*.151,(3.-row)*.18,relief/2.);
    if(!tracked)target=vec3(source.zw*.1,-3.-seed*3.);
    c=mix(vec3(source.xy,.24),wall,outwards);
    c=mix(c,target,collect);
    c=mix(c,vec3(source.zw,.4),release);
    float arc=sin(3.141593*(outwards+collect+release));
    c.xy=turn(arc*(k-.5)*1.95)*c.xy;
    c.z+=arc*(seed-.5)*1.45;
    angle=arc*(seed-.5)*4.;
    dim=mix(size,tracked?vec3(.132,.155,relief):vec3(0.),collect);
    dim*=outwards*(1.-release);
    paint=mix(vec3(1.,.38,.043),paint,outwards);
    if(tracked)paint=mix(paint,groupColor*(.91+.1*cos(i)),collect);
    paint=mix(paint,vec3(1.,.047,.18),release);
    float edge=vertical?smoothstep(.86,1.08,abs(xx)):smoothstep(.325,.505,abs(y-.5));
    paint*=1.-edge*outwards*(1.-collect);
  }
  vec3 local=position*dim;
  local.xy=turn(angle)*local.xy;
  vec4 v=modelViewMatrix*vec4(c+local,1.);
  world=v.xyz;
  gl_Position=projectionMatrix*v;
}`;
const blockFragment=`
varying vec3 paint,world;
void main(){
  vec3 n=normalize(cross(dFdx(world),dFdy(world)));
  vec3 eye=normalize(-world);
  float reflection=pow(max(0.,dot(reflect(-eye,n),normalize(vec3(.3,.48,1.)))),26.);
  float key=.33+.79*max(0.,dot(n,normalize(vec3(-.26,.56,1.))));
  gl_FragColor=vec4(paint*key+reflection*.31,1.);
}`;

export function makeInstruments(THREE,device,camera,canvas,plates,mesh,uniforms) {
  const dial=document.querySelector('[data-view="inputs"]');
  const slider=document.getElementById("bpm");
  const matrix=document.getElementById("matrix");
  const score=document.getElementById("score");
  const toggle=document.querySelector('[data-fallback="true"]');
  const rows=Array.from(document.querySelectorAll("tr[data-total]"));
  const total=rows.reduce((n,row)=>n+Number(row.dataset.total),0);
  const colors=Array.from(document.querySelectorAll(".key dd")).flatMap((node,i)=>
    Array(Number(node.textContent)).fill([[1,.18,.27],[1,.59,.22],[1,.88,.6],[.39,.92,.87]][i]));
  const slots=Math.max(256,total);
  const cube=new THREE.BoxGeometry(1,1,1);
  const shape=new THREE.InstancedBufferGeometry();
  shape.index=cube.index;
  shape.setAttribute("position",cube.getAttribute("position"));
  const cell=[],origin=[],paint=[];
  const centers=plates.getAttribute("centers");
  const vertices=plates.userData.verticesPerPlate;
  const cells=centers.count/vertices;
  const values=new THREE.InstancedBufferAttribute(new Float32Array(slots),1);
  // Shuffle once so the highlighted cells are distributed across both banks.
  const order=Array.from({length:total},(_,i)=>i);
  let seed=3419;
  const random=()=>((seed=Math.imul(seed,1664525)+1013904223>>>0)/4294967296);
  for(let i=total-1;i>0;i--) {
    const j=Math.floor(random()*(i+1));
    [order[i],order[j]]=[order[j],order[i]];
  }
  for(let i=0;i<slots;i++){
    const n=(i%cells)*vertices;
    origin.push(centers.getX(n),centers.getY(n),centers.getZ(n),centers.getW(n));
    cell.push(i,random(),random(),order[i]||0);
    paint.push(...(colors[i]||[0,0,0]));
  }
  shape.setAttribute("source",new THREE.InstancedBufferAttribute(new Float32Array(origin),4));
  shape.setAttribute("cell",new THREE.InstancedBufferAttribute(new Float32Array(cell),4));
  shape.setAttribute("groupColor",new THREE.InstancedBufferAttribute(new Float32Array(paint),3));
  shape.setAttribute("status",values);
  uniforms.bankSize={value:Math.ceil(total/112)*56};
  uniforms.extra={value:colors.length};
  uniforms.fallback={value:1};
  const blocks=mesh(device,shape,blockVertex,blockFragment);

  const dialFace=new THREE.Group();
  device.add(dialFace);
  const rim=new THREE.MeshBasicMaterial({color:0x907c6c});
  for(const r of [.49,.51,.605,.704,.803,.904,.997]){
    const torus=new THREE.Mesh(new THREE.TorusGeometry(r,.0035,6,144),rim);
    torus.position.z=-.064;
    dialFace.add(torus);
  }
  const cursor=new THREE.Mesh(new THREE.BoxGeometry(.035,.035,.05),new THREE.MeshBasicMaterial({color:0xffffff}));
  dialFace.add(cursor);
  const picker=new THREE.Raycaster();
  const rings=new THREE.Plane(new THREE.Vector3(0,0,1),0);
  function pickInput(event) {
    if(slider.disabled || Math.abs(uniforms.flow.value-2)>.045)return;
    const rect=canvas.getBoundingClientRect();
    picker.setFromCamera({
      x:2*(event.clientX-rect.left)/rect.width-1,
      y:1-2*(event.clientY-rect.top)/rect.height
    },camera);
    const ray=picker.ray.applyMatrix4(device.matrixWorld.clone().invert());
    const point=ray.intersectPlane(rings,new THREE.Vector3());
    if(!point || point.length()<.49 || point.length()>.94)return;
    const ring=Math.min(3,Math.max(0,Math.round((point.length()-.555)/.098)));
    const index=Math.round(Math.atan2(point.x,point.y)*64/(2*Math.PI));
    slider.value=ring*64+(index+64)%64;
    slider.dispatchEvent(new Event("input",{bubbles:true}));
  }
  dial.addEventListener("click",pickInput);
  let lastInput;
  function pose(step) {
    const distance=Math.abs(step-2);
    const testing=distance<.92 && !slider.disabled;
    blocks.visible=testing || (step>3.025 && step<5.96);
    shape.instanceCount=testing?256:step>=5?colors.length:total;
    uniforms.fallback.value=Number(toggle.getAttribute("aria-pressed")==="true");
    const scale=1-THREE.MathUtils.smoothstep(distance,.025,.66);
    dialFace.visible=testing && scale>0;
    dialFace.scale.setScalar(scale);
    if(!testing)return;
    const selected=slider.valueAsNumber;
    const token=[selected,matrix.childElementCount,score.textContent].join("/");
    if(token===lastInput)return;
    lastInput=token;
    for(let i=0;i<256;i++){
      const failed=matrix.children[i]?.classList.contains("failed");
      values.setX(i,Number(i===selected)+(failed?2:0));
    }
    values.needsUpdate=true;
    const a=2*Math.PI*(selected%64)/64;
    cursor.position.set(Math.sin(a)*.475,Math.cos(a)*.475,.045);
    cursor.rotation.z=Math.PI/4-a;
  }
  return {pose,dispose:()=>dial.removeEventListener("click",pickInput)};
}
