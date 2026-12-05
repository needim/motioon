// Built-in library generators share responsive placement and stable layer IDs.
const comp = project.compositions.find(c => c.id === project.main) || project.compositions[0];
if (!comp) throw new Error("a composition is required");
const id = params.id;
if (!/^[a-zA-Z0-9_-]{1,64}$/.test(id)) throw new Error("id must be 1–64 letters, digits, dashes or underscores");
const seconds = params.duration;
const start = params.start;
if (!(seconds >= 2 && seconds <= 90) || !(start >= 0)) throw new Error("duration must be 2–90 seconds and start nonnegative");
const t = value => value + "s";
const layers = [], edits = [];
const main = project.formats[0];
const brandAccent = (project.brand.colors || []).find(c => c.id === params.color.slice(6))?.value;
const ink = "#eff5ff", panel = "#192a42", accent = params.color.startsWith("brand.") ? (brandAccent || "#58a6ff") : params.color;
const add = (name, layer, place) => {
  const layerId = id + "-" + name;
  const layout = place(main);
  layers.push({id: layerId, name, start: t(start), duration: t(seconds), ...layer, ...layout});
  for (const f of project.formats.slice(1)) {
    for (const [path,value] of Object.entries(place(f))) {
      if (path === "transform") {
        for (const [field,v] of Object.entries(value)) edits.push({op:"set_override",format:f.id,layer:layerId,path:"transform."+field,value:v});
      } else edits.push({op:"set_override",format:f.id,layer:layerId,path,value});
    }
  }
};
const position = (f,x,y) => ({position:[f.width*x,f.height*y]});
const box = (name,x,y,w,h,fill,extra={}) => add(name,{kind:"shape",fill,...extra},f=>({
  transform:position(f,x,y),shape:{type:"rect",size:[f.width*w,f.height*h],radius:Math.min(f.width,f.height)*0.018}
}));
const title = (name,label,x,y,size,extra={}) => add(name,{kind:"text",text:label,align:"center",fill:ink,...extra},f=>({
  transform:position(f,x,y),size:Math.min(f.width,f.height)*size
}));
const enter = (at,fade=.24) => ({keyframes:[{t:"0s",v:0,ease:"hold"},{t:t(at),v:0},{t:t(at+fade),v:1}]});
const content = (params.items || []).slice(0,6);
const line = (name, points, color, delay=0) => add(name,{
  kind:"shape",strokes:[color], stroke:{width:5,start_cap:"round",end_cap:"round",trim_end:{keyframes:[
    {t:"0s",v:0,ease:"hold"},{t:t(delay),v:0,ease:"easeOutCubic"},{t:t(delay+seconds*.35),v:1}
  ]}}
},f=>({shape:{type:"path",points:points.map(([x,y])=>({position:[f.width*x,f.height*y]}))},
  transform:{anchor:[0,0],position:[f.width*Math.min(...points.map(p=>p[0])),f.height*Math.min(...points.map(p=>p[1]))]}}));

switch (recipe) {
case "process-flow": {
  if (!content.length) throw new Error("supply at least one process step");
  title("heading",params.title,.5,.21,.065);
  content.forEach((label,i)=>{
    const y=.36 + .45*i/Math.max(1,content.length-1);
    const opacity=enter(.12+i*seconds*.08);
    if(i) line("link-"+i,[[.5,y-.45/Math.max(1,content.length-1)],[.5,y]],accent,i*.16);
    box("step-"+i,.5,y,.66,.057,panel,{opacity});
    title("label-"+i,String(label),.5,y,.04,{opacity});
  });
  break;
}
case "before-after":
  title("heading",params.title,.5,.21,.065);
  box("before",.28,.53,.38,.29,panel);
  box("after",.72,.53,.38,.29,accent,{opacity:enter(seconds*.25)});
  title("before-caption",String(content[0] ?? "Before"),.28,.53,.043);
  title("after-caption",String(content[1] ?? "After"),.72,.53,.043,{opacity:enter(seconds*.25)});
  break;
case "animated-chart": {
  // A bar is a number, or {label, value}: the label goes under its bar.
  const values = content.map(c => Number(c !== null && typeof c === "object" ? c.value : c));
  const labels = content.map(c => c !== null && typeof c === "object" && c.label != null ? String(c.label) : "");
  if(!values.length || values.some(x=>!Number.isFinite(x)||x<0)) throw new Error("items must be numbers of 0 or more, or {\"label\": \"Jan\", \"value\": 40} with value 0 or more");
  const max=Math.max(1,...values);
  title("heading",params.title,.5,.2,.065);
  values.forEach((v,i)=>{
    const x=.15+.7*(i+.5)/values.length,h=.38*v/max;
    box("bar-"+i,x,.74-h/2,.58/values.length,Math.max(.002,h),accent,{opacity:enter(.15+i*.14)});
    title("value-"+i,String(v),x,.72-h,.04,{opacity:enter(.22+i*.14)});
    if(labels[i]) title("label-"+i,labels[i],x,.78,.035,{opacity:enter(.15+i*.14)});
  });
  break;
}
case "line-illustration":
  title("heading",params.title,.5,.22,.065);
  line("illustration",[[.16,.69],[.31,.50],[.45,.61],[.58,.43],[.72,.51],[.85,.36]],accent);
  break;
case "exploded-diagram":
  title("heading",params.title,.5,.2,.065);
  [[-.03,-.09],[0,0],[.03,.09]].forEach(([dx,dy],i)=>{
    add("part-"+i,{kind:"shape",fill:[accent,panel,"#637894"][i]},f=>({
      shape:{type:"path",closed:true,points:[[0,.05],[.18,0],[.34,.06],[.16,.11]].map(([x,y])=>({position:[f.width*x,f.height*y]}))},
      transform:{position:{keyframes:[{t:"0s",v:[f.width*.5,f.height*.55],ease:"easeOutCubic"},
        {t:t(seconds*.38),v:[f.width*(.5+dx),f.height*(.55+dy)]}]}}
    }));
  });
  break;
default: {
  const labels = content.length ? content : (recipe==="button-result"?["Continue","Loading","Ready"]:
    recipe==="card-navigation"?["First card","Next card","Last card"]:["Overview","Details","Overview"]);
  const states = params.states?.length ? params.states : labels.map(label=>({label}));
  if(states.length<2 || states.length>8) throw new Error("supply 2–8 demo states");
  const shots = params.loop ? [...states,states[0]] : states;
  const weights = shots.map(s=>s.hold ?? 1);
  if (weights.some(n=>!Number.isFinite(n)||n<=0)) throw new Error("state holds must be positive weights");
  const unit=seconds/weights.reduce((total,n)=>total+n,0);
  const spans=weights.map(n=>n*unit);
  const times=[0];
  spans.forEach(n=>times.push(times.at(-1)+n));
  const event = i => times[i];
  const dims = (f,s,i) => {
    const w=s.width ?? (recipe==="card-detail" && i===1 ? .84 : .7);
    const h=s.height ?? (recipe==="card-detail" && i===1 ? .53 : .4);
    if(!(w>0 && w<=1 && h>0 && h<=1)) throw new Error("state width and height must be fractions in (0,1]");
    return [f.width*w,f.height*h];
  };
  const animated = fn => ({keyframes:shots.flatMap((s,i)=>{
    const v=fn(s,i%states.length);
    return i===0 ? [{t:"0s",v},{t:t(spans[0]*.72),v,ease:"easeInOutSine"}] :
      [{t:t(event(i)),v},{t:t(event(i)+spans[i]*.72),v,ease:"easeInOutSine"}];
  })});

  add("container",{kind:"shape",fill:panel},f=>({
    transform:position(f,.5,.51),shape:{type:"rect",size:animated((s,i)=>dims(f,s,i)),radius:Math.min(f.width,f.height)*.026}
  }));
  shots.forEach((s,i)=>{
    const opacity = {keyframes:[{t:"0s",v:i===0?1:0,ease:"hold"},{t:t(event(i)),v:i===0?1:0},
      {t:t(event(i)+spans[i]*.20),v:1},{t:t(event(i)+spans[i]*.72),v:1},{t:t(event(i+1)),v:i===shots.length-1?1:0}]};
    const label = String(s.label ?? "");
    if(label) add("state-"+i,{kind:"text",text:label,align:"center",fill:ink,opacity},f=>({
      transform:{position:[f.width*.5, f.height*.51 + (s.asset ? dims(f,s,i%states.length)[1]*.385 : 0)]},
      size:Math.min(f.width,f.height)*.047
    }));
    if(s.asset) {
      const asset=project.assets.find(a=>a.id===s.asset);
      if(!asset || asset.kind!=="image") throw new Error("state asset must be a supplied image: "+s.asset);
      add("screen-"+i,{kind:"image",asset:s.asset,opacity},f=>{
        const [w,h] = dims(f,s,i%states.length);
        const scale=Math.min(w*.79/asset.width,h*.67/asset.height);
        return {transform:{position:[f.width*.5, f.height*.51-h*.085],scale:[scale,scale]}};
      });
    }
  });
  add("cursor",{kind:"shape",fill:ink},f=>({
    shape:{type:"path",closed:true,points:[[0,0],[0,24],[7,17],[15,21],[17,17],[10,12],[17,11]].map(position=>({position}))},
    transform:{anchor:[0,0],position:animated((s,i)=>[f.width*(s.cursor_x ?? (.57+.05*(i%2))),f.height*(s.cursor_y ?? .59)])}
  }));
  const cues = (comp.motion_cues || []).filter(c => !c.id.startsWith(id + "-click-"));
  for(let i=1;i<shots.length;i++){
    if(shots[i].click===false) continue;
    if(shots[i].sound_asset) {
      const source = project.assets.find(a=>a.id===shots[i].sound_asset && a.kind==="audio");
      if(!source) throw new Error("sound_asset must name supplied audio: "+shots[i].sound_asset);
      const offset = shots[i].sound_offset ?? 0;
      if(!(offset >= 0 && offset <= Math.min(.5,event(i)))) throw new Error("sound_offset must fit before its click");
      const audio = id+"-sound-"+i;
      const length = Math.min(spans[i], (source.duration ? parseFloat(source.duration) : spans[i]));
      layers.push({id:audio,name:"Click sound "+i,kind:"audio",asset:source.id,start:t(start+event(i)-offset),duration:t(length)});
      cues.push({id:id+"-click-"+i,at:t(start+event(i)),audio,offset:t(offset)});
    }
    add("click-"+i,{kind:"shape",fill:accent,opacity:{keyframes:[
      {t:"0s",v:0,ease:"hold"},{t:t(event(i)),v:.85},{t:t(event(i)+Math.min(.22,spans[i]*.6)),v:0}
    ]}},f=>({shape:{type:"ellipse",size:[18,18]},transform:position(f,shots[i].cursor_x ?? (.57+.05*((i%states.length)%2)),shots[i].cursor_y ?? .59)}));
  }
  edits.push({op:"set_comp_value",path:"motion_cues",value:cues});
  if (params.loop && start === 0 && seconds >= comp.duration) edits.push({op:"set_comp_value",path:"seamless_loop",value:true});
}
}
if (start + seconds > comp.duration) edits.push({op:"set_comp_value",path:"duration",value:t(start + seconds)});
return [...layers,...edits];
