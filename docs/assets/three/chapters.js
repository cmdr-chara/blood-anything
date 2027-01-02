// The same inputs that feed the accessible DOM drive the instance buffers.
// The renderer projects each instrument into its own measured area of the page.
export function makeChapters(THREE) {
  const TAU=Math.PI*2;
  const object=new THREE.Object3D();
  const color=new THREE.Color();
  const box=new THREE.BoxGeometry(1,1,1);
  const scene=new THREE.Scene();
  const camera=new THREE.OrthographicCamera(-1,1,1,-1,.1,18);
  camera.position.z=6;
  const rim=new THREE.DirectionalLight(0xffe6d3,1.8);
  rim.position.set(1,2,-1);
  const key=new THREE.DirectionalLight(0xfff1de,2.1);
  key.position.set(-2,3,5);
  scene.add(key,rim,new THREE.AmbientLight(0xfff9f4,1.13));

  function blocks(group,count) {
    const mat=new THREE.MeshPhongMaterial({shininess:22,specular:0x393133});
    const mesh=new THREE.InstancedMesh(box,mat,count);
    mesh.frustumCulled=false;
    group.add(mesh);
    return mesh;
  }
  function put(mesh,i,x,y,z,w,h,d,angle,paint,energy=1) {
    object.position.set(x,y,z);
    object.scale.set(w,h,d);
    object.rotation.set(0,0,angle);
    object.updateMatrix();
    mesh.setMatrixAt(i,object.matrix);
    mesh.setColorAt(i,color.setHex(paint).multiplyScalar(energy));
  }
  function commit(mesh) {
    mesh.instanceMatrix.needsUpdate=true;
    mesh.instanceColor.needsUpdate=true;
  }
  const inputs=new THREE.Group(), inventory=new THREE.Group(), remaining=new THREE.Group(), signal=new THREE.Group();
  scene.add(inputs,inventory,remaining,signal);
  const pin=blocks(inputs,256);
  const rails=blocks(inputs,256);
  const cursor=blocks(inputs,1);
  const dial=document.querySelector('[data-view="inputs"]');
  const slider=document.getElementById("bpm");
  const inputCamera=camera.clone();
  const picker=new THREE.Raycaster();
  const rings=new THREE.Plane(new THREE.Vector3(0,0,1),0);
  function pickInput(event) {
    if(slider.disabled)return;
    const rect=dial.getBoundingClientRect();
    picker.setFromCamera({
      x:2*(event.clientX-rect.left)/rect.width-1,
      y:1-2*(event.clientY-rect.top)/rect.height
    },inputCamera);
    // Intersect the tilted dial in local coordinates. Include the small
    // gaps between adjacent lights so a touch is easy to land on mobile.
    const ray=picker.ray.applyMatrix4(inputs.matrixWorld.clone().invert());
    const point=ray.intersectPlane(rings,new THREE.Vector3());
    if(!point || point.length()<.49 || point.length()>.94)return;
    const ring=Math.min(3,Math.max(0,Math.round((point.length()-.555)/.098)));
    const index=Math.round(Math.atan2(point.x,point.y)*64/TAU);
    slider.value=ring*64+(index+64)%64;
    slider.dispatchEvent(new Event("input",{bubbles:true}));
  }
  dial.addEventListener("click",pickInput);
  for(let i=0;i<256;i++) {
    const a=TAU*i/256, major=i%8===0;
    put(rails,i,Math.sin(a)*.952,Math.cos(a)*.952,-.04,.008,major?.061:.027,.04,-a,major?0xf9cca5:0x71605c);
  }
  commit(rails);
  const ringMat=new THREE.MeshPhongMaterial({color:0x62544b,specular:0xeeeeee,shininess:55});
  for(const r of [.49,.51,.605,.704,.803,.904,.997]){
    const torus=new THREE.Mesh(new THREE.TorusGeometry(r,.004,6,144),ringMat);
    torus.position.z=-.06;
    inputs.add(torus);
  }
  let lastInput;
  function showInputs(progress) {
    const matrix=document.getElementById("matrix");
    const selected=slider.valueAsNumber;
    const token=[selected,matrix.childElementCount,document.getElementById("score").textContent].join("/");
    if(token!==lastInput) {
      lastInput=token;
      for(let i=0;i<256;i++) {
        const a=TAU*(i%64)/64, r=.555+.098*Math.floor(i/64);
        const x=Math.sin(a)*r,y=Math.cos(a)*r;
        const failed=matrix.children[i]?.classList.contains("failed");
        const active=selected===i;
        const depth=failed?.37:active?.28:.12;
        put(pin,i,x,y,depth*.5-.056,r*.077,.074,depth,-a,
          failed?0xff281c:active?0xfffafa:0x65efda,failed?2.1:active?1.4:.38+.42*(i%8)/7);
        if(active)put(cursor,0,Math.sin(a)*.477,Math.cos(a)*.477,.065,.037,.037,.06,-a+.785,0xffffff,2);
      }
      commit(pin);
      commit(cursor);
    }
    inputs.rotation.x=-.25+.14*progress;
    inputs.rotation.z=(progress-.5)*.23;
  }

  // One prism per source body. Interleave the library runs across both banks
  // so default-mode omissions are visible even on narrow screens.
  const libraries=Array.from(document.querySelectorAll("tr[data-total]"));
  const extra=libraries.flatMap(row=>Array.from({length:Number(row.dataset.total)},(_,k)=>k>=Number(row.dataset.base)));
  const field=blocks(inventory,extra.length);
  let fieldKey;
  function showInventory(aspect,progress) {
    const fallback=document.querySelector('[data-fallback="true"]').getAttribute("aria-pressed")==="true";
    const tag=aspect+"/"+fallback;
    if(tag!==fieldKey) {
      fieldKey=tag;
      const vertical=aspect<1.38;
      const across=vertical?1:aspect, along=vertical?aspect:1;
      const rows=56,cols=Math.ceil(extra.length/2/rows);
      let i=0;
      for(let side of [-1,1])for(let u=0;u<cols;u++)for(let v=0;v<rows&&i<extra.length;v++,i++) {
        const x=u/cols,y=v/rows;
        const shift=.072*Math.sin(5.8*y+3*x+.68*side)+.041*Math.sin(8*x-6*y);
        const xx=(.495+.66*x+shift+.035*Math.cos(y*7))*across*side;
        const yy=(y-.5)*2.34*along;
        const wave=.5+.5*Math.sin(x*11+y*5)*Math.cos(y*7-4*x);
        const height=.09+.46*wave+x*.32;
        const special=extra[(i*281)%extra.length];
        const shade=special?(fallback?0xfff0ac:0x211c22):(side<0?0xff7020:0xff153e);
        const intensity=special?1.75:(.24+.64*wave)*(1-.73*x)*(.68+.32*Math.sin(i*54));
        const z=height*.5+.22*Math.cos(y*9+x*3);
        put(field,i,vertical?yy:xx,vertical?xx:yy,z,vertical?.029*along:.008*across,
          vertical?.008*across:.029*along,special&&fallback?height+.21:height,0,shade,intensity);
      }
      commit(field);
    }
    inventory.rotation.x=aspect<1.38?.053:.28+(progress-.5)*.38;
    inventory.rotation.y=aspect<1.38?.23+(progress-.5)*.35:.09*Math.sin(progress*3.14);
    inventory.rotation.z=(progress-.5)*.13;
  }

  const batches=Array.from(document.querySelectorAll(".key dd"));
  const additions=batches.flatMap((n,i)=>Array(Number(n.textContent)).fill([0xff334f,0xff983d,0xffdd97,0x63e9dc][i]));
  const bars=blocks(remaining,additions.length);
  for(let i=0;i<additions.length;i++) {
    const x=i%22,row=Math.floor(i/22);
    const depth=.26+.12*Math.sin(.53*x+row*.43)+.11*Math.cos(row*.77-x*.19);
    put(bars,i,(x-10.5)*.151,(3-row)*.18,depth/2,.132,.155,depth,0,additions[i],.8+.19*Math.cos(i));
  }
  commit(bars);

  const traces=blocks(signal,222*9);
  const points=[[0,0],[.22,0],[.28,.21],[.35,0],[.41,0],[.462,.82],[.532,-.86],[.6,.24],[.69,0],[1,0]];
  for(let i=0;i<222;i++) {
    const x=i/221,index=points.findIndex(pair=>pair[0]>=x);
    const [a,m]=points[Math.max(0,index-1)], [b,n]=points[index];
    const y=m+(n-m)*(x-a)/(b-a||1);
    for(let k=0;k<9;k++) {
      const curve=y*(1-.055*k)+.042*Math.sin(12*x+k*.42);
      put(traces,i*9+k,(x-.5)*4,curve,-k*.071,.015,.045+.09*Math.abs(y),.041,0,
        k?0xff243f:0xffd8ad,(1-k*.10)*Math.sin(Math.PI*x));
    }
  }
  commit(traces);
  const groups={inputs,inventory,remaining,signal};
  function draw(renderer,name,aspect,progress) {
    for(const [id,group] of Object.entries(groups)) group.visible=name===id;
    const span=name==="inputs"?1.03:name==="remaining"?Math.max(.92,1.88/aspect):name==="signal"?Math.max(1.18,2.12/aspect):1;
    camera.top=span;
    camera.bottom=-span;
    camera.right=span*aspect;
    camera.left=-camera.right;
    camera.updateProjectionMatrix();
    if(name==="inputs")showInputs(progress);
    if(name==="inventory")showInventory(aspect,progress);
    if(name==="remaining")remaining.rotation.set(-.84,.12,(progress-.5)*.26-.12);
    if(name==="signal")signal.rotation.set(-.27,.64*(progress-.5),-.035);
    renderer.render(scene,camera);
    if(name==="inputs")inputCamera.copy(camera);
  }
  function dispose() {
    dial.removeEventListener("click",pickInput);
    scene.traverse(item=>{item.geometry?.dispose();item.material?.dispose()});
  }
  return {draw,dispose};
}
