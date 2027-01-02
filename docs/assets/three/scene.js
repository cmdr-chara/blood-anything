// REDLINE / Shift. The film pairs the 18 corners of each of 578 plates.
// redline.bin stores its (center + outline) for Rust then Blood, little-endian i16 / 30000.
import { makeInstruments, makePath } from "./chapters.js?v=7";
import * as THREE from "./three.module.min.js";

const TAU = Math.PI * 2;
const count = 578, sides = 18, stride = (sides + 1) * 2;
const smooth = (a,b,t) => THREE.MathUtils.smoothstep(t,a,b);
const bump = x => Math.exp(-x*x);
const hash = n => (Math.sin(n * 38.627 + 7.18) * 8321.095) % 1 * .5 + .5;
const rgb = n => new THREE.Color().setRGB(...n);

function geometry(arrays, indices) {
  const shape = new THREE.BufferGeometry();
  for (const [name, [values, size]] of Object.entries(arrays)) {
    shape.setAttribute(name, new THREE.Float32BufferAttribute(values, size));
  }
  if (indices) shape.setIndex(indices);
  return shape;
}

function facets(data) {
  const position = [], blood = [], centers = [], detail = [], serial = [], indices = [];
  if (data.byteLength !== count*stride*4) throw Error("Incomplete REDLINE mesh");
  const file = new DataView(data);
  const read = index => file.getInt16(index*2,true) / 30000;
  for (let i=0; i<count; i++) {
    const k=i*stride*2;
    const ax=read(k), ay=-read(k+1), bx=read(k+stride), by=-read(k+stride+1);
    const seed=hash(i), other=hash(i+516);
    const base=position.length/3;
    function put(j,scale,z,edge) {
      const m=k+2*j;
      const x=(read(m)-ax)*scale, y=(-read(m+1)-ay)*scale;
      const u=(read(m+stride)-bx)*scale, v=(-read(m+stride+1)-by)*scale;
      position.push(x,y,z);
      blood.push(u,v,z-u*bx*.64-v*(by+.1)*.41);
      centers.push(ax,ay,bx,by);
      detail.push(seed,other,edge,i%2);
      serial.push((i+.5)/count);
    }
    put(0,0,.002+seed*.003,1);
    for(let n=0; n<sides; n++) {
      put(n+1,.88,0,.93);
      put(n+1,.994,-.012,.72);
      put(n+1,.92,-.17,.23);
      const a=base+1+3*n, b=base+1+3*((n+1)%sides);
      indices.push(base,b,a, a,b,b+1, a,b+1,a+1, a+1,b+1,b+2, a+1,b+2,a+2);
    }
  }
  const shape=geometry({position:[position,3],blood:[blood,3],centers:[centers,4],detail:[detail,4],serial:[serial,1]},indices);
  shape.userData.verticesPerPlate=1+sides*3;
  return shape;
}

// Sweep bevelled steel, copper, recessed vanes and lamps around a common axis.
// Store the material for each face so the entire machine needs only two draws.
function housing(layer) {
  const position=[], normal=[], finish=[], indices=[];
  function wall(r,z,s,w,metal,light=0,a=0,len=TAU,steps=168) {
    const length=Math.hypot(w-z,s-r), nz=(s-r)/length, nr=(z-w)/length;
    const start=position.length/3;
    for(let i=0;i<=steps;i++) {
      const at=a+len*i/steps, c=Math.cos(at), d=Math.sin(at);
      position.push(c*r,d*r,z,c*s,d*s,w);
      for(let j=0;j<2;j++) {
        normal.push(nr*c,nr*d,nz);
        finish.push(metal,light);
      }
      const k=start+i*2;
      if(i)indices.push(k-2,k-1,k,k,k-1,k+1);
    }
  }
  function lathe(profile) {
    for(let i=1;i<profile.length;i++) {
      const [r,z]=profile[i-1],[s,w,metal,light]=profile[i];
      wall(r,z,s,w,metal,light);
    }
  }
  function band(n,r,s,z,len,metal,light=0,offset=0) {
    for(let i=0;i<n;i++) {
      const angle=TAU*(i+offset)/n, arc=len*TAU/n;
      const steps=Math.max(1,Math.ceil(arc*33));
      const b=Math.min(.012,(s-r)*.18);
      wall(r,z-b,r+b,z,metal,0,angle,arc,steps);
      wall(r+b,z,s-b,z,metal,light,angle,arc,steps);
      wall(s-b,z,s,z-b,metal,0,angle,arc,steps);
    }
  }
  if(layer===0) {
    lathe([[0,-.32],[.98,-.32,.08],[1.046,-.29,.34],[1.06,-.245,.64],
      [1.075,-.24,.72],[1.087,-.245,.28],[1.094,-.25,.25,1.35],
      [1.115,-.24,.19],[1.145,-.113,.49],[1.178,-.098,.81],
      [1.207,-.098,.34],[1.224,-.15,.28],[1.324,-.19,.12],
      [1.34,-.16,.52],[1.382,-.13,.53],[1.413,-.07,.24],
      [1.485,-.07,.61],[1.52,-.12,.24],[1.64,-.32,.18],[2.5,-.4,.09]]);
    band(156,1.118,1.144,-.106,.48,.21,.24);
    band(48,1.205,1.247,-.087,.66,.68);
    band(12,1.438,1.45,-.05,.82,.22,1.17);
    band(12,1.452,1.464,-.05,.82,.22,.46);
    band(36,1.55,1.78,-.19,.86,.27);
    band(108,1.615,1.707,-.16,.68,.39);
    band(12,1.755,1.762,-.14,.86,.21,.37);
    band(18,1.84,2.24,-.26,.91,.2);
  } else {
    band(72,1.254,1.332,-.094,.78,.48);
    band(12,1.264,1.312,-.084,.41,.5,.75);
    band(12,1.269,1.302,-.081,.51,.28,0,.46);
    band(12,1.281,1.29,-.075,.26,.24,1.15,.59);
    band(192,1.349,1.38,-.095,.38,.77);
    band(24,1.49,1.53,-.075,.88,.57);
  }
  return geometry({position:[position,3],normal:[normal,3],finish:[finish,2]},indices);
}

const shared = `
uniform float t, time, pulse, phase, journey, viewport, portrait;
uniform vec3 tint;
uniform float flow, bend, aspect, bankSize, extra, fallback, playIcon;
float sat(float s){return clamp(s,0.,1.);}
float peak(float s){return exp(-s*s);}
float rand(vec2 p){return fract(sin(dot(p,vec2(12.9898,78.233)))*43758.5453);}
vec3 thread(float x, float arm){
  float a=3.141593*arm+x*(.22+1.88*smoothstep(1.05,2.83,abs(x)))+.08*sin(2.*x+time*3.)+
          3.6*(phase-.5)*smoothstep(1.15,2.25,abs(x));
  float r=.67+.11*portrait+.064*cos(x*2.+time*3.);
  float stage=smoothstep(.04,.75,flow);
  float shrink=mix(1.,.452,stage);
  r*=mix(1.,1.-.84*smoothstep(3.55,5.,abs(x)),stage);
  return vec3(x*shrink,sin(1.7*x)*.075+cos(a)*r,-.22+sin(a)*r);
}
mat2 turn(float a){float c=cos(a),s=sin(a);return mat2(c,s,-s,c);}
`;

// Beyond the film each plate retains its own outline, seed and two
// centroids. Moving the playhead backwards retraces the same 3D curves.
const passage = `
float sweepTo(float start, float seed, float at) {
  return smoothstep(.01,.84,at-start-seed*.15);
}
vec3 heartbeat(float t,float seed) {
  // Distribute facets along the steep slopes as well as the flat segments.
  vec2 path[10]=vec2[10](
    vec2(-2.,0.),vec2(-1.22,0.),vec2(-.99,.18),vec2(-.71,0.),
    vec2(-.37,0.),vec2(-.12,.84),vec2(.15,-.83),vec2(.42,.27),
    vec2(.72,0.),vec2(2.,0.)
  );
  int j=min(int(t*9.),8);
  vec2 p=mix(path[j],path[j+1],fract(t*9.));
  return vec3(p.x,p.y+(seed-.5)*.045,-seed*.51);
}
void transformPlate(inout vec3 c,inout vec3 local,inout vec3 pigment,inout vec4 polish,float at) {
  vec2 a=centers.xy,b=centers.zw;
  float r=detail.x,k=detail.y;
  float n=serial;
  float u=sweepTo(0.,r,at), wheel=sweepTo(1.,k,at), rust=sweepTo(2.,r,at);
  float open=sweepTo(3.,k,at), returnToDrop=sweepTo(5.,r,at);
  float iris=sweepTo(6.,k,at), signal=sweepTo(7.,r,at);
  float turnIndex=u+wheel+rust+open+returnToDrop+iris+signal;
  float swing=sin(turnIndex*3.14159265);
  float angle=6.2831853*n;
  vec2 spoke=vec2(sin(angle),cos(angle));
  vec3 helix=thread((k-.5)*9.25,detail.w);
  helix+=vec3(cos(r*60.),sin(r*60.),sin(k*27.))*(.03+r*.09);
  vec3 bezel=vec3(spoke*(.955+.018*(r-.5)),-.02);
  vec3 gear=vec3(a,.255-.032*length(a)+.012*r);
  vec3 hatch=vec3(spoke*(1.09+.025*cos(12.*angle)),.1+.19*sin(6.*angle));
  vec3 trace=heartbeat(n,r);
  // The signal folds into the play glyph. Area sampling keeps the tip and
  // the base equally dense, with a bevel on the three sides.
  float play=smoothstep(.0,.82,playIcon-.18*k);
  float s=sqrt(n),v=fract(n*357.);
  float edge=min(1.-s,s*min(v,1.-v));
  vec3 glyph=vec3(1.11-s*1.89,(v-.5)*s*2.12,.21*smoothstep(.0,.09,edge));
  trace=mix(trace,glyph,play);
  trace.z+=sin(play*3.141593)*r*.85;
  vec3 pos=mix(c,helix,u);
  pos=mix(pos,bezel,wheel);
  pos=mix(pos,gear,rust);
  vec3 bank=vec3(a*1.52,-.65);
  vec3 grid=vec3((mod(n*154.,22.)-10.5)*.151,(3.-floor(n*154./22.))*.18,.19);
  pos=mix(pos,mix(bank,grid,sweepTo(4.,k,at)),open);
  pos=mix(pos,c,returnToDrop);
  pos=mix(pos,hatch,iris);
  pos=mix(pos,trace,signal);
  pos.xy=turn(swing*(.4+k*.95))*pos.xy;
  pos.xy+=swing*spoke*(.14+.27*r);
  pos.z+=swing*(r-.38)*1.69;
  c=pos;
  vec3 tube=position*vec3(.69,.69,.46);
  vec3 tick=position*vec3(.135,r>.8?.55:.24,.23);
  tick.xy=turn(-angle)*tick.xy;
  vec3 fragment=mix(local,tube,u);
  fragment=mix(fragment,tick,wheel);
  fragment=mix(fragment,position,rust);
  fragment=mix(fragment,vec3(0.),open);
  fragment=mix(fragment,local,returnToDrop);
  fragment=mix(fragment,position*vec3(.28,.65,.51),iris);
  fragment=mix(fragment,position*vec3(.65,.61,.8),signal);
  fragment.xz=turn(swing*(r-.5)*6.2)*fragment.xz;
  fragment.xy=turn(swing*k*4.2)*fragment.xy;
  local=fragment;
  vec3 original=pigment;
  vec3 strand=mix(vec3(1.,.013,.071),vec3(.17,1.,.51),smoothstep(.41,.6,k));
  pigment=mix(pigment,strand,u);
  pigment=mix(pigment,vec3(1.,.7,.45),wheel);
  pigment=mix(pigment,mix(vec3(.96,.218,.001),vec3(1.09,.575,.035),r*.78+.11-.1*a.y),rust);
  pigment=mix(pigment,original,returnToDrop);
  pigment=mix(pigment,tint*(.48+.38*k),iris);
  vec3 light=mix(vec3(1.,.023,.07),vec3(1.,.89,.59),pow(1.-r,4.));
  pigment=mix(pigment,mix(light,vec3(1.,.16+.42*r,.006),play),signal);
  polish.z+=abs(swing)*(.35+peak((r-.7)*7.)*.6);
  polish.w=mix(polish.w,.75*(1.-wheel)+.24*signal,u);
}
`;

// Sample the same path as the leading facets, at slightly earlier scroll
// positions. These thin ribbons have no history buffer or wall-clock lag.
function trails(plates) {
  const shape=new THREE.InstancedBufferGeometry();
  const pos=[],indices=[];
  for(let j=0;j<=16;j++) {
    pos.push(j/16,-1,0,j/16,1,0);
    const k=j*2;
    if(j)indices.push(k-2,k-1,k,k,k-1,k+1);
  }
  shape.setAttribute("position",new THREE.Float32BufferAttribute(pos,3));
  shape.setIndex(indices);
  const every=6;
  shape.instanceCount=Math.floor(count/every);
  for(const name of ["serial","centers","detail"]) {
    const attr=plates.getAttribute(name);
    const data=new Float32Array(shape.instanceCount*attr.itemSize);
    for(let i=0;i<shape.instanceCount;i++) {
      const first=plates.userData.verticesPerPlate*i*every*attr.itemSize;
      data.set(attr.array.subarray(first,first+attr.itemSize),i*attr.itemSize);
    }
    shape.setAttribute(name,new THREE.InstancedBufferAttribute(data,attr.itemSize));
  }
  return shape;
}
const trailVertex=`
attribute vec4 centers,detail;
attribute float serial;
varying vec3 shade;
varying float intensity;
${passage}
vec3 pathAt(float step) {
  vec2 b=centers.zw;
  float dome=.37*sqrt(max(0.,1.-pow(abs(b.x/(.636-.158*b.y)),2.)-pow(abs((b.y+.047)*1.038),2.)));
  vec3 c=vec3(b,dome+.012*detail.x+.2);
  vec3 local=vec3(0.),pigment=vec3(1.);
  vec4 polish=vec4(0.);
  transformPlate(c,local,pigment,polish,step);
  return (modelViewMatrix*vec4(c,1.)).xyz;
}
void main() {
  float tail=position.x;
  float step=flow-tail*(.13+.14*detail.x);
  vec3 v=pathAt(step);
  vec3 d=pathAt(step+.007)-v;
  float width=(.0015+.007*detail.y)*(1.-tail);
  v.xy+=vec2(-d.y,d.x)*width*position.y/max(.0001,length(d.xy));
  shade=tint+vec3(.69,.66,.54)*pow(1.-tail,6.);
  intensity=bend*(1.-tail)*min(.86,length(d)*14.);
  gl_Position=projectionMatrix*vec4(v,1.);
}`;
const trailFragment=`
varying vec3 shade;
varying float intensity;
void main(){
  gl_FragColor=vec4(shade,intensity);
}`;

const plateVertex = `
attribute vec3 blood;
attribute vec4 centers,detail;
attribute float serial;
${passage}
varying vec3 world, pigment;
varying vec4 polish;
void main(){
  vec2 a=centers.xy,b=centers.zw;
  float r=detail.x,k=detail.y;
  float u=.5+.387*a.x-.164*a.y+.073*sin(5.*a.x-9.*a.y)+.051*sin(19.*a.x+8.*a.y);
  float wave=t-(3.43+u*.635+.044*r);
  float charge=smoothstep(.0,.13,wave), flare=peak((wave-.044)*15.);
  float f=t-(5.44+.695*u+.044*r);
  float set=smoothstep(-.014,.289,f),heat=peak((f-.225)*15.);
  float enter=smoothstep(3.83+r*.095,4.32,wave*.18+t-.105);
  float leave=smoothstep(5.14,5.63+k*.15,t);
  float drift=enter*(1.-leave);
  float lift=sin(3.14159*set);
  float rise=charge*(1.-set);
  float dome=.37*sqrt(max(0.,1.-pow(abs(b.x/(.636-.158*b.y)),2.)-pow(abs((b.y+.047)*1.038),2.)));
  vec2 center=mix(a,b,set);
  center*=1.+.18*rise+.175*flare+.19*lift;
  center=turn(lift*(.2+.22*r))*center;
  float depth=mix(.055-.032*length(a),dome,set)+.012*r;
  depth+=rise*(.058+.37*r*r)+(.26+.28*r)*flare+lift*(r-.40)*1.5;
  vec3 C=vec3(center,depth+.2);
  float x=(k-.5)*9.25;
  vec3 helix=thread(x,detail.w);
  helix+=vec3(cos(r*60.),sin(r*60.),sin(k*27.))*(.04+r*.12);
  float fold=sin(drift*3.14159);
  C=mix(C,helix,drift);
  C.xy=turn(fold*(k-.5)*2.8)*C.xy;
  C.z+=fold*(r-.3)*2.1;
  vec3 local=mix(position,blood,set);
  local*=mix(1.,.72,rise)*mix(1.,.68,flare)*mix(1.,.72,drift);
  float spin=flare*1.1+rise*.52+lift*3.63+drift*4.3;
  local.xy=turn((k-.5)*spin)*local.xy;
  local.xz=turn((r-.56)*spin)*local.xz;
  local.yz=turn((k-.46)*spin)*local.yz;
  float fire=smoothstep(4.64,4.98,t-x*.11);
  vec3 copper=mix(vec3(.96,.218,.001),vec3(1.09,.575,.035),r*.78+.11-.1*a.y);
  vec3 ruby=mix(vec3(.52,.001,.038),vec3(1.18,.022,.092),r*.43+.33*length(b)+.26*sat(.28-b.x+b.y*.6));
  vec3 fuel=mix(vec3(.33,1.,.043),ruby,fire);
  pigment=mix(copper,fuel,charge);
  float sweep=peak((a.x+.53*a.y+1.48-5.3*(t-3.1))*6.)+peak((b.y-.48*b.x+3.05*(t-6.28)-.92)*10.);
  polish=vec4(detail.z,r,.85*flare+.55*heat+.32*sweep+.15*lift,drift);
  if(flow>0.)transformPlate(C,local,pigment,polish,flow);
  vec4 v=modelViewMatrix*vec4(C+local,1.);
  world=v.xyz;
  gl_Position=projectionMatrix*v;
  float flareSize=1.-.8*smoothstep(1.2,2.,flow)*(1.-smoothstep(2.,2.8,flow));
  flareSize*=1.-smoothstep(3.25,3.98,flow)*(1.-smoothstep(5.,5.73,flow));
  gl_PointSize=clamp(viewport*(.125+.10*r+.16*polish.z)*flareSize,1.,155.);
}`;
const plateFragment = `
varying vec3 world, pigment;
varying vec4 polish;
void main(){
  vec3 n=normalize(cross(dFdx(world),dFdy(world)));
  vec3 eye=normalize(-world);
  vec3 m=reflect(-eye,n);
  float sun=sat(dot(n,normalize(vec3(-.57,.82,.59))));
  float reflection=peak((m.x-.52*m.y+.34)*13.)*.42+peak((m.y-.19*m.x-.68)*8.)*.68;
  float fres=pow(1.-sat(dot(n,eye)),3.);
  float hot=pow(sat(dot(m,normalize(vec3(-.35,.51,.88)))),38.);
  vec3 c=pigment*(.47+.39*sun+.24*polish.y+.16*reflection);
  c+=mix(pigment,vec3(1.),.36)*(.35*fres+.68*hot+polish.z);
  c+=vec3(.99,.88,.75)*(.37*reflection+.16*hot);
  c*=mix(.37,1.07,polish.x)*mix(1.,.61,polish.w);
  c+=.07*rand(gl_FragCoord.xy)*pigment;
  gl_FragColor=vec4(c,1.);
}`;

const casingVertex = `
attribute vec2 finish;
varying vec3 norm,world,local;
varying vec2 material;
void main(){
  vec4 v=modelViewMatrix*vec4(position,1.);
  world=v.xyz;local=position;
  norm=normalMatrix*normal;
  material=finish;
  gl_Position=projectionMatrix*v;
}`;
const casingFragment = `
varying vec3 norm,world,local;
varying vec2 material;
void main(){
  float d=length(local.xy),a=atan(local.y,local.x);
  float tooth=sin(a*83.+time*.13);
  float grain=rand(floor(local.xy*305.));
  float brush=rand(vec2(floor(d*715.),.4));
  vec3 n=normalize(norm);
  vec3 r=reflect(normalize(world),n);
  float spec=peak((r.x-.46*r.y+.28)*9.)+.52*peak((r.y-.03)*14.);
  float lamp=peak((sin(a+.72+time*.075)) *3.3)+.49*peak(sin(a-1.08)*5.);
  float gloss=.15+.72*lamp+.56*spec+.13*grain+.11*brush;
  vec3 c=vec3(.69,.71,.75)*gloss*material.x*(.52+.48*abs(n.z));
  c*=.81+.12*brush+.08*grain;
  c+=mix(vec3(.8,.32,.138),tint,.56)*material.x*(.24+.32*lamp-.15*n.z);
  c+=tint*(.17*peak((d-1.094)*57.)+.10*peak((d-1.446)*38.)+.08*peak((d-1.277)*49.));
  c+=mix(tint,vec3(1.,.85,.57),.22)*material.y*(.99+.27*lamp+.18*pulse);
  c+=tint*(.11+.045*tooth)*peak((d-.925)*12.)*.75;
  c*=1.-.94*smoothstep(1.43,2.13,d);
  c*=.56+.44*smoothstep(.86,1.08,d);
  float haze=mix(.094,.0,smoothstep(1.8,2.5,d));
  c+=tint*haze*(.45+.49*lamp+.12*pulse)*smoothstep(1.05,1.72,d);
  c=mix(c,vec3(.032,.026,.023)+tint*.032,max(smoothstep(1.7,2.42,d),smoothstep(.28,.92,journey)));
  gl_FragColor=vec4(c,1.);
}`;

// A pair of continuous spines follows the same locus as the flying plates.
function strands() {
  const pos=[],index=[];
  for(let arm=0;arm<2;arm++){
    for(let i=0;i<=200;i++){
      const x=i*.05-5;
      for(let j=0;j<10;j++) {
        const a=pos.length/3, b=a+1-(j===9?10:0);
        pos.push(x,arm,TAU*j/10);
        if(i)index.push(a-10,a,b,b,b-10,a-10);
      }
    }
  }
  return geometry({position:[pos,3]},index);
}
const spineVertex=`
varying vec3 world,paint;
void main(){
  float x=position.x,arm=position.y;
  vec3 c=thread(x,arm);
  vec3 e=normalize(thread(x+.005,arm)-c);
  vec3 u=normalize(cross(e,vec3(.1,.275,1.))),v=cross(e,u);
  vec3 n=u*cos(position.z)+v*sin(position.z);
  float q=mix(t-4.81,.06,smoothstep(.04,.65,flow))-.11*x;
  float power=flow>0.?smoothstep(.08,.84,1.-abs(flow-1.)):1.;
  vec4 point=modelViewMatrix*vec4(c+n*(.067+.04*peak(q*16.))*power,1.);
  world=point.xyz;
  vec3 endColor=mix(vec3(.37,1.,.04),vec3(.12,.95,.6),smoothstep(.04,.77,flow));
  paint=mix(endColor,vec3(1.,.02,.08),smoothstep(-.17,.17,q));
  paint+=.6*vec3(1.,.8,.6)*peak(q*18.);
  gl_Position=projectionMatrix*point;
}`;
const spineFragment=`
varying vec3 world,paint;
void main(){
  vec3 n=normalize(cross(dFdx(world),dFdy(world)));
  float rim=1.-abs(n.z);
  vec3 ref=reflect(normalize(world),n);
  gl_FragColor=vec4(paint*(.43+.75*rim+.26*n.y)+vec3(.66)*peak((ref.y-.44)*4.),1.);
}`;

// The central gap is where the macro is rewritten in selectable HTML.
function rungs() {
  const pos=[],index=[];
  for(let i=-26;i<=26;i++) {
    if(Math.abs(i)<7)continue;
    for(const v of [0,.025,.06,.94,.975,1]) {
      for(let j=0;j<7;j++){
        const a=pos.length/3, b=a+1-(j===6?7:0);
        pos.push(i*.18,v,TAU*j/7);
        if(v)index.push(a-7,a,b,b,b-7,a-7);
      }
    }
  }
  return geometry({position:[pos,3]},index);
}
const rungVertex=`
varying vec3 world,paint;
void main(){
  float x=position.x, s=position.y;
  vec3 start=thread(x,0.),end=thread(x,1.);
  vec3 axis=normalize(end-start);
  vec3 n=vec3(1.,0.,0.)*cos(position.z)+cross(vec3(1.,0.,0.),axis)*sin(position.z);
  float q=mix(t-4.81,.06,smoothstep(.04,.65,flow))-.11*x;
  float power=flow>0.?smoothstep(.08,.84,1.-abs(flow-1.)):1.;
  float radius=(.019+.044*peak((min(s,1.-s)-.025)*50.))*power;
  vec4 point=modelViewMatrix*vec4(mix(start,end,s)+n*radius,1.);
  world=point.xyz;
  vec3 endColor=mix(vec3(.30,.74,.1),vec3(.08,.81,.56),smoothstep(.04,.77,flow));
  paint=mix(endColor,vec3(.88,.02,.08),smoothstep(-.17,.17,q));
  paint+=.5*vec3(1.,.8,.6)*peak(q*16.);
  gl_Position=projectionMatrix*point;
}`;

const glowFragment=`
varying vec3 pigment;
varying vec4 polish;
void main(){
  float d=dot(gl_PointCoord-.5,gl_PointCoord-.5);
  float bloom=exp(-19.*d)*(.05+.16*polish.w+.20*polish.z);
  float spark=exp(-190.*d)*smoothstep(.88,.99,polish.y)*.65;
  gl_FragColor=vec4(pigment+.13,bloom+spark);
}`;


function motes() {
  const pos=[];
  for(let i=0;i<1960;i++)pos.push(hash(i+973),hash(i+1452),hash(i+31));
  return geometry({position:[pos,3]});
}
const dustVertex=`
varying vec3 light;
void main(){
  float p=position.x, a=position.y*6.28318+time*(.008+.017*position.z);
  float m=position.z;
  float life=fract(p+phase*1.25+.012*time);
  float radius=1.04+3.07*life;
  a+=bend*(life-.5)*5.8;
  float depth=.2+m*1.7;
  vec3 v=vec3(cos(a)*radius,sin(a)*radius,depth);
  v.z+=pulse*p*.91;
  vec4 view=modelViewMatrix*vec4(v,1.);
  gl_Position=projectionMatrix*view;
  gl_PointSize=1.65+pow(m,8.)*7.5+pulse*2.+bend*1.35;
  light=(tint+.18)*(.54+1.09*pulse+.52*p)*sin(life*3.14159);
  light*=1.-.77*smoothstep(7.5,8.,flow);
}`;
const dustFragment=`
varying vec3 light;
void main(){
  vec2 p=gl_PointCoord-.5;
  float fade=max(0.,1.-length(p)*2.);
  gl_FragColor=vec4(light,fade*fade);
}`;

function discharge() {
  const pos=[];
  for(let i=0;i<13;i++) {
    let a=TAU*hash(i+22);
    let last;
    for(let j=0;j<=54;j++){
      const r=1+j*.047, dir=a+Math.sin(j*.33)*.03+.067*hash(j+i*46);
      const next=[r*Math.cos(dir),r*Math.sin(dir),.48+.38*hash(j*17+i)];
      if(j)pos.push(...last,...next);
      last=next;
    }
  }
  return geometry({position:[pos,3]});
}

// All positions are absolute functions of the film clock. Dragging, playing and
// reversing therefore agree, even when frames are dropped on a slow GPU.
export async function makeScene(canvas) {
  const response=await fetch(new URL("redline.bin",import.meta.url));
  if(!response.ok)throw Error("REDLINE geometry unavailable");
  const source=await response.arrayBuffer();
  const context=canvas.getContext("webgl2",{alpha:true,antialias:true,powerPreference:"low-power"});
  if(!context)throw Error("WebGL 2 unavailable");
  const renderer=new THREE.WebGLRenderer({canvas,context,alpha:true,antialias:true});
  const scene=new THREE.Scene(), camera=new THREE.PerspectiveCamera(40,1,.1,35);
  const white=rgb([1,1,.85]);
  const orange=rgb([1,.325,.025]), green=rgb([.42,1,.08]), red=rgb([1,.015,.068]);
  const uniforms={flow:{value:0},bend:{value:0},aspect:{value:1},playIcon:{value:0},t:{value:0},time:{value:0},journey:{value:0},portrait:{value:0},viewport:{value:0},phase:{value:0},pulse:{value:0},tint:{value:orange.clone()}};
  const device=new THREE.Group(),shell=new THREE.Group();
  scene.add(device); device.add(shell);
  function mesh(parent,shape,vert,frag,kind=THREE.Mesh,extras={}) {
    const shader=new THREE.ShaderMaterial({uniforms,vertexShader:shared+vert,fragmentShader:shared+frag,side:THREE.DoubleSide,...extras});
    const item=new kind(shape,shader);
    item.frustumCulled=false;
    parent.add(item);
    return item;
  }
  const rotor=mesh(shell,housing(0),casingVertex,casingFragment);
  const rim=mesh(shell,housing(1),casingVertex,casingFragment);
  const logo=mesh(device,facets(source),plateVertex,plateFragment);
  // Share the vertex buffers with a single additive light sample per facet.
  const halos=new THREE.BufferGeometry();
  for(const [name,attribute] of Object.entries(logo.geometry.attributes))halos.setAttribute(name,attribute);
  halos.setIndex(Array.from({length:count},(_,i)=>i*(1+sides*3)));
  const glow=mesh(device,halos,plateVertex,glowFragment,THREE.Points,
    {depthWrite:false,depthTest:false,transparent:true,blending:THREE.AdditiveBlending});
  const ribbons=mesh(device,trails(logo.geometry),trailVertex,trailFragment,THREE.Mesh,
    {depthWrite:false,transparent:true,blending:THREE.AdditiveBlending,forceSinglePass:true});
  const bonds=mesh(device,rungs(),rungVertex,spineFragment);
  const helix=mesh(device,strands(),spineVertex,spineFragment);
  const dust=mesh(scene,motes(),dustVertex,dustFragment,THREE.Points,
    {depthWrite:false,transparent:true,blending:THREE.AdditiveBlending});
  const arc=new THREE.LineSegments(discharge(),new THREE.LineBasicMaterial({
    transparent:true,blending:THREE.AdditiveBlending,depthWrite:false
  }));
  scene.add(arc);
  let base=6, narrow=false, quality=1;
  const answers=Array.from(document.querySelectorAll(".answers details"));
  let answer=answers.find(n=>n.open);
  function chooseAnswer({target}) {
    if(target.open)answer=target;
    else if(target===answer)answer=answers.find(n=>n.open);
  }
  for(const item of answers)item.addEventListener("toggle",chooseAnswer);
  function size() {
    const w=canvas.clientWidth,h=canvas.clientHeight;
    if(!w||!h)return;
    renderer.setPixelRatio(quality*Math.min(1.5,devicePixelRatio,Math.sqrt(2350000/(w*h))));
    renderer.setSize(w,h,false);
  }
  function resolution(fraction) {
    if (fraction===quality) return;
    quality=fraction;
    size();
  }
  function film(p,elapsed,x,y) {
    device.position.y=0;
    rim.position.z=logo.position.z=glow.position.z=0;
    logo.visible=glow.visible=true;
    const t=3.19+3.48*p;
    const lift=smooth(3.43,4.23,t), land=smooth(5.36,6.42,t);
    const flight=lift-land;
    const flash=.87*bump((t-3.8)/.17)+bump((t-4.86)/.13)+bump((t-6.39)/.14);
    const beat=.088*bump((t-6.42)/.09)-.025*bump((t-6.55)/.09)+.041*bump((t-6.70)/.066);
    const spin=p+.12*elapsed;
    uniforms.tint.value.copy(orange).lerp(green,smooth(3.46,4.11,t)).lerp(red,smooth(4.63,5.08,t));
    uniforms.journey.value=flight;
    uniforms.t.value=t; uniforms.phase.value=p; uniforms.time.value=elapsed; uniforms.pulse.value=flash;
    const zoom=bump((t-4.06)/.32)+.86*bump((t-5.62)/.37);
    camera.position.z=base/(1+.43*zoom+.09*flight);
    // Keep the resting silhouettes face-on. Tilt the device during the flight.
    const action=smooth(.03,.24,p)*(1-smooth(.79,.97,p));
    device.rotation.set((.078+Math.sin(spin)*.04)*action+y*.12+.21*zoom,
      (-.13+.22*land+.045*Math.sin(spin*1.26))*action+x*.16-.38*zoom,
      (-.024+Math.sin(spin)*.023)*action+.2*flight*Math.sin(t*3.5));
    if(narrow)device.rotation.z-=1.4*flight;
    logo.scale.setScalar(1+beat);
    glow.scale.copy(logo.scale);
    shell.position.z=-2.7*flight;
    shell.rotation.z=lift*1.7+land*1.56;
    rotor.rotation.z=.19+elapsed*.034;
    rim.rotation.z=-elapsed*.071;
    shell.visible=flight<.94;
    helix.visible=t>3.97&&t<5.68;
    helix.scale.setScalar(smooth(3.97,4.31,t)*(1-smooth(5.29,5.68,t)));
    bonds.scale.copy(helix.scale);
    bonds.visible=helix.visible;
    arc.rotation.z=.1*elapsed+Math.floor(p*48)*1.743;
    arc.material.color.copy(uniforms.tint.value).lerp(white,.39);
    arc.material.opacity=flash*.74;
    arc.visible=flash>.07;
    dust.rotation.z=-elapsed*.012;
  }
  const track=makePath();
  const instruments=makeInstruments(THREE,device,camera,canvas,logo.geometry,mesh,uniforms);
  const reduced=matchMedia("(prefers-reduced-motion: reduce)");
  const trackElement=document.querySelector(".redline-track");
  const macroLabel=document.querySelector(".strip code");
  const button=document.querySelector('[data-example="file"]').parentElement;
  const ice=rgb([.14,.91,.74]);
  const copper=rgb([1,.39,.066]);
  const heat=[red,red,ice,orange,copper,red,red,red,red];
  const tilt=[
    [0,0,0],[-.2,.06,-.13],[-.14,0,0],[-1.01,.12,-.12],
    [.24,.10,0],[-.8,.12,-.12],[-.19,.06,-.055],[.21,.49,.7],[-.3,0,-.015]
  ];
  const casing=[1,0,0,1,0,0,0,1,0];
  const mix=THREE.MathUtils.lerp;
  // The lens is shifted toward the live DOM anchor. A single projection
  // covers the full window, including the space between neighbouring anchors.
  function draw(p,elapsed,x=0,y=0,playIcon=0) {
    const w=canvas.clientWidth,h=canvas.clientHeight;
    if(!w||!h)return;
    const still=reduced.matches;
    const path=track(w,h,still);
    const {step,bend,focus,radius,depth,aspect,turn}=path;
    const i=Math.min(7,Math.floor(step)),f=step-i;
    const between=seq=>mix(seq[i],seq[i+1],f);
    const hero=step===0;
    const broad=w>=701;
    const depart=smooth(0,.66,step);
    const flightTime=elapsed+step*2.35+focus*depart;
    const pulse=Math.abs(step-6);
    const lens=depth*radius;
    const screenX=path.x,screenY=path.y-(still?canvas.getBoundingClientRect().top:0);
    camera.fov=360/Math.PI*Math.atan(h/(2*lens));
    camera.setViewOffset(w,h,w/2-screenX,h/2-screenY,w,h);
    narrow=hero && w<790;
    uniforms.portrait.value=Number(narrow);
    base=depth+.22;
    uniforms.viewport.value=2*radius*renderer.getPixelRatio();
    uniforms.flow.value=step;
    uniforms.playIcon.value=playIcon*smooth(7.7,8,step);
    uniforms.aspect.value=aspect;
    uniforms.bend.value=bend;
    film(p,elapsed,x*(1-depart),y*(1-depart));
    if(!hero) {
      const current=Math.max(0,answers.indexOf(answer));
      const recipe=button.querySelector('[aria-pressed=true]')?.dataset.example;
      heat[3]=[orange,green,red,white][current];
      heat[7]=recipe==="file"?orange:recipe==="crate"?ice:red;
      uniforms.tint.value.copy(heat[i]).lerp(heat[i+1],f);
      uniforms.time.value=flightTime;
      uniforms.phase.value=1-.5*depart;
      uniforms.journey.value=bend*.42;
      uniforms.pulse.value=bend*.24;
      const rotorWeight=between(casing);
      const parts=Math.max(0,1-Math.abs(step-3));
      const tunnel=Math.max(0,1-Math.abs(step-7));
      const crown=parts+tunnel;
      const heart=Math.max(0,1-pulse);
      const field=Math.max(0,1-Math.abs(step-4));
      const helixPose=Math.max(0,1-Math.abs(step-1));
      const axis=k=>mix(tilt[i][k],tilt[i+1][k],f);
      const pitch=axis(0)-.16*field*Number(aspect<1.38);
      device.rotation.set(
        pitch+turn*.35+focus*(.32*tunnel+.09*field),
        axis(1)+turn*.56+focus*(.54*parts+.46*heart+.28*tunnel+.61*helixPose),
        axis(2)+bend*(i%2?.56:-.56)+focus*(parts*.62+heart*.56+field*.18)
      );
      device.position.y=.12*parts-.085*Math.max(0,1-Math.abs(step-5));
      // Compensate for the depth of the tilted trace on the wordmark's cap line.
      device.position.y+=Math.max(0,step-7)*mix(broad?.105:.066,.04,uniforms.playIcon.value);
      const speed=step*2.4+focus*.85*depart;
      shell.visible=rotorWeight>.001;
      shell.scale.setScalar(Math.max(.001,rotorWeight));
      shell.rotation.z=3.26+speed*.28;
      shell.position.z=-.42*parts+.22*tunnel-(1-rotorWeight)*1.12;
      rim.position.z=(.47+.13*current)*parts+.64*tunnel;
      rotor.rotation.z=.19+elapsed*.034+speed;
      rim.rotation.z=-elapsed*.071-speed*1.56;
      logo.position.z=(.24+focus*.22)*parts;
      glow.position.copy(logo.position);
      logo.visible=glow.visible=step<4 || step>5;
      const beat=1+.026*heart*Math.sin(focus*16);
      logo.scale.setScalar(mix(logo.scale.x,beat,depart));
      glow.scale.copy(logo.scale);
      helix.visible=bonds.visible=helixPose>.08;
      helix.scale.setScalar(1);
      bonds.scale.setScalar(1);
      arc.rotation.z=elapsed*.1+step*1.4;
      arc.material.opacity=.22*bend+.18*heart;
      arc.material.color.copy(uniforms.tint.value).lerp(white,.38);
      arc.visible=arc.material.opacity>.001;
      dust.rotation.z=-elapsed*.012-step*.48;
      camera.position.z=depth+.22*mix(1,0,depart)+.22*parts+.18*heart;
    } else {
      shell.scale.setScalar(1);
    }
    ribbons.visible=bend>.025;
    instruments.pose(step);
    const travel=1-Math.abs(step-7);
    const dusk=1-bend*(broad?.24:.42);
    const opacity=dusk*(1-.58*Math.max(0,travel));
    canvas.style.opacity=opacity;
    trackElement.style.setProperty("--release",1-smooth(0,.20,step));
    macroLabel.style.opacity=1-smooth(.015,.21,Math.abs(step-1));
    macroLabel.style.transform=Math.abs(step-1)<.21 ? `translate(${path.wordX}px,${path.wordY}px)` : "none";
    renderer.render(scene,camera);
  }
  function dispose() {
    for(const item of answers)item.removeEventListener("toggle",chooseAnswer);
    instruments.dispose();
    scene.traverse(obj=>{obj.geometry?.dispose();obj.material?.dispose()});
    renderer.dispose();
  }
  size();
  return {draw,size,resolution,dispose};
}
