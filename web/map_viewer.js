(() => {
  const W=1885.618,H=1060.66;
  const $=id=>document.getElementById(id),SH=window.shots,S=SH.S;
  const canvas=$('map'),ctx=canvas.getContext('2d');
  let snapshotBusy=false;
  let captureId=null, decisions=[], decisionIndex=new Map(), snapshot=null, simulations=[],timeline=[],sel=null,selScope=null,snapshotRequest=0;
  let position='none',layer='gravity',botNames=new Map();
  const LAYER_NAMES={gravity:'Gravity belief',uncertainty:'Fit uncertainty',fog:'Unseen planets',error:'Belief error'};
  // Perceptual sequential colour maps (matplotlib viridis and magma, 9 stops each) as 256-entry RGB tables.
  const RAMPS={viridis:['#440154','#482878','#3e4989','#31688e','#26828e','#1f9e89','#35b779','#6ece58','#fde725'],magma:['#000004','#1c1044','#4f127b','#812581','#b5367a','#e55964','#fb8761','#fec287','#fcfdbf']};
  const LUTS=Object.fromEntries(Object.entries(RAMPS).map(([name,stops])=>{const rgb=stops.map(h=>[1,3,5].map(i=>parseInt(h.slice(i,i+2),16))),lut=new Uint8Array(256*3);for(let i=0;i<256;i++){const f=i/255*(rgb.length-1),k=Math.min(rgb.length-2,Math.floor(f)),u=f-k;for(let c=0;c<3;c++)lut[i*3+c]=Math.round(rgb[k][c]*(1-u)+rgb[k+1][c]*u);}return [name,lut];}));
  const LAYER_RAMP={gravity:'viridis',uncertainty:'viridis',fog:'viridis',error:'magma'};
  // Fog of war (P26): haze = chance of an unseen planet's centre within 100 units, on an absolute scale (FOG_FULL and above is full haze)
  // so scrubbing shows it thin out; the footprint of a selected path is the drop of that chance, in orange.
  const FOG_FULL=.5,FOG_RGB=[214,222,236],FOOT_RGB=[255,138,61],FOOT_FULL=.15,INFO_COLORS={found:'#2fbf8f',ruled_out:'#4f8fe8'};
  let fogCache=null,pathInfo=null,pathInfoLoading=null,fogTimeline=new Map(),fogEpochs=[];
  // Decision post-mortems (P26): one cause per decision for the timeline glyphs, plus a detailed card for the selected one.
  let pmLoaded=false,postmortems=new Map(),pmByFin=new Map(),pmByBegin=new Map(),pmDetail=null,pmDetailLoading=null;
  const CAUSES={
    hit:{label:'hit (intended target)',color:'#4f9bff',shape:'dot'},hit_other:{label:'hit another player',color:'#4f9bff',shape:'ring'},
    map_error:{label:'map error',color:'#ff7a2f',shape:'tri'},early_blind:{label:'early-map blind (< 8 paths)',color:'#c58cff',shape:'tri'},
    target_gone:{label:'target already gone',color:'#2fbf8f',shape:'diamond'},we_died:{label:'we died, our shot vanished',color:'#cfd8e6',shape:'cross'},
    not_fired:{label:'not fired',color:'#7a8ea8',shape:'square'},no_fin:{label:'no end recorded',color:'#7a8ea8',shape:'square'},launch_moved:{label:'launch moved',color:'#7a8ea8',shape:'square'},timing_mismatch:{label:'timing / simulation mismatch',color:'#e8d96d',shape:'square'},
    miss_no_truth:{label:'missed, no truth map',color:'#7a8ea8',shape:'trihollow'},no_predicted_hit:{label:'no predicted hit (approach / information)',color:'#9fb0c5',shape:'ring'},wait:{label:'waited',color:'#3a4a60',shape:'tick'},unknown:{label:'not analysable',color:'#3a4a60',shape:'tick'}};
  const MAP_ERROR_KINDS={missing_planet:'a planet missing from the map',planet_off:'a planet placed off',small_errors_amplified:'small map errors amplified over the flight'};
  const WAIT_REASONS={low_energy:'too little energy',all_hits_doomed:'every predicted hit was doomed (target about to die)',no_target:'no target',no_candidate:'no candidate shot',cancelled:'cancelled',no_hit_low_energy:'no predicted hit and under 15 energy',no_target_or_all_doomed:'no predicted hit worth firing, or every hit doomed'};
  const causeShape=r=>r.class==='map_error'&&r.cause?.kind==='small_errors_amplified'?'trihollow':r.class==='map_error'&&r.cause?.kind==='planet_off'?'diamond':(CAUSES[r.class]||CAUSES.unknown).shape;
  // One glyph on a 2D context centred at (x, y) with half-size r.
  function causeGlyph(c,shape,color,x,y,r){c.fillStyle=c.strokeStyle=color;c.lineWidth=1.3;c.beginPath();
    if(shape==='dot'){c.arc(x,y,r,0,7);c.fill();}else if(shape==='ring'){c.arc(x,y,r,0,7);c.stroke();}
    else if(shape==='tri'||shape==='trihollow'){c.moveTo(x,y-r);c.lineTo(x+r,y+r*.8);c.lineTo(x-r,y+r*.8);c.closePath();shape==='tri'?c.fill():c.stroke();}
    else if(shape==='diamond'){c.moveTo(x,y-r);c.lineTo(x+r,y);c.lineTo(x,y+r);c.lineTo(x-r,y);c.closePath();c.fill();}
    else if(shape==='cross'){c.moveTo(x-r,y-r);c.lineTo(x+r,y+r);c.moveTo(x+r,y-r);c.lineTo(x-r,y+r);c.stroke();}
    else if(shape==='square'){c.fillRect(x-r*.7,y-r*.7,r*1.4,r*1.4);}
    else{c.fillRect(x-.5,y+r*.2,1.5,r*.9);}}
  function glyphSvg(shape,color){const cv=document.createElement('canvas');cv.width=cv.height=22;const c=cv.getContext('2d');causeGlyph(c,shape,color,11,11,7);const img=document.createElement('img');img.src=cv.toDataURL();img.width=img.height=14;return img;}
  function setPostmortems(data){postmortems=new Map();pmByFin=new Map();pmByBegin=new Map();for(const d of data.decisions){postmortems.set(d.sequence,d);if(d.fin_sequence!=null)pmByFin.set(d.fin_sequence,d.sequence);if(d.begin_sequence!=null)pmByBegin.set(d.begin_sequence,d);}pmLoaded=true;}
  async function loadPostmortems(){setPostmortems({decisions:[]});pmLoaded=false;try{const id=captureId,data=await api(`/api/postmortem?id=${id}`);if(id!==captureId)return;setPostmortems(data);renderCauseLegend();linkShot();updateJumpCount();renderSeek();renderWatch();if(snapshot)render();}catch(e){/* the glyph row stays empty */}}
  // Inferred kills of the whole game (the Game stats endpoint): [ms, killer, victim, debris, fin sequence].
  let gameKills=[],killsByFin=new Map();
  function setStats(data){gameStats=data;gameKills=data.kills||[];killsByFin=new Map(gameKills.map(k=>[k[4],k]));shotByBegin=new Map(data.shots.map(x=>[x[S.begin],x]));shotByFin=new Map(data.shots.filter(x=>x[S.fin]!=null).map(x=>[x[S.fin],x]));}
  async function loadKills(){gameKills=[];killsByFin=new Map();killsLoaded=false;gameStats=null;shotByBegin=new Map();shotByFin=new Map();shotSel=null;try{const id=captureId,data=await api(`/api/game-stats?id=${id}`);if(id!==captureId)return;setStats(data);linkShot();}catch(e){/* the kill row stays empty */}killsLoaded=true;updateJumpCount();renderSeek();renderShotPane();renderWatch();if(snapshot)drawMap();}
  async function loadPmDetail(sequence){if(pmDetailLoading===sequence)return;pmDetailLoading=sequence;const id=captureId;try{const data=await api(`/api/postmortem?id=${id}&seq=${sequence}`);if(id!==captureId)return;pmDetail=data;}catch(e){pmDetail={sequence,error:e.message};}pmDetailLoading=null;render();}
  function causeText(r){
    if(!r)return 'Not analysed yet.';
    const v=r.victim!=null?`player ${pname(r.victim)}`:'the target',kind=MAP_ERROR_KINDS[r.cause?.kind]||'a map error',where=r.cause?` near truth planet #${r.cause.truth_planet} (${fmt(r.cause.gap,0)} from its surface${r.cause.estimate_offset!=null&&r.cause.kind!=='missing_planet'?`, estimate ${fmt(r.cause.estimate_offset,1)} off`:''})`:'';
    switch(r.class){
      case 'hit':return `Hit ${v} as predicted.`;
      case 'hit_other':return `Hit player ${pname(r.observed_victim)} instead of the predicted ${v}.`;
      case 'map_error':return `Map error: ${kind}. Prediction and truth part${where}.`;
      case 'early_blind':return `Early-map blind: only ${r.paths_fitted} paths fitted, so ${kind}${where} was to be expected.`;
      case 'target_gone':return `Target already gone: the aim was right, but ${v} was killed and respawned before impact${r.victim_doom!=null?` (predicted doom ${fmt(r.victim_doom,2)})`:''}.`;
      case 'we_died':return 'We died while the shot flew; the server removed our shot.';
      case 'not_fired':return 'Not fired: no matching shot began after this decision.';
      case 'no_fin':return 'The shot began but its end was not recorded.';
      case 'launch_moved':return 'Our launch point moved before the shot began (we respawned).';
      case 'timing_mismatch':return `On the true map the shot reaches ${v}, yet the observed one missed with nobody respawned: timing or simulation mismatch.`;
      case 'miss_no_truth':return `The shot did not reach where ${v} stood; this capture has no truth map to say why.`;
      case 'no_predicted_hit':return `No predicted hit: ${String(r.reason||'').toLowerCase()} shot.`;
      case 'wait':return `Waited: ${WAIT_REASONS[r.wait_reason]||r.wait_reason}${r.wait_reason_source==='inferred'?' (inferred from energy; reason not recorded)':''}.`;
      default:return r.error?`Not analysable: ${r.error}`:'Not analysable.';
    }
  }
  function drawCauses(c,w,points,mid,u){
    u.axisLabel('cause',mid);
    if(!postmortems.size){c.fillStyle='#6e7d91';c.fillText('causes: loading…',PAD_L+4,mid+4);return;}
    for(const p of points){const r=postmortems.get(p.d.sequence);if(!r||r.class==='wait')continue;const k=CAUSES[r.class]||CAUSES.unknown;causeGlyph(c,causeShape(r),k.color,scrubX(p.i,w),mid,3.5);}
  }
  // Legend with counts for the visible bots; clicking an entry sets the jump filter to that cause.
  function renderCauseLegend(){
    const el=$('causeLegend');el.replaceChildren();if(!rowOn.causes)return;const counts=new Map();
    for(const r of postmortems.values()){if(!botVisible(decisionAt(r.sequence)))continue;const key=r.class==='map_error'?`map_error:${r.cause?.kind||'?'}`:r.class;counts.set(key,(counts.get(key)||0)+1);}
    for(const [key,n] of [...counts].sort((a,b)=>(a[0]==='wait')-(b[0]==='wait')||b[1]-a[1])){const [cls,kind]=key.split(':'),k=CAUSES[cls]||CAUSES.unknown,shape=causeShape({class:cls,cause:{kind}}),span=document.createElement('span');span.append(glyphSvg(shape,k.color),`${kind?`map error: ${(MAP_ERROR_KINDS[kind]||kind).replace('a planet ','planet ')}`:k.label} ${n}`);span.title='Click to step through these decisions with ⏮/⏭ (Shift+←/→).';span.addEventListener('click',()=>{setJump(`class:${key}`);stepDecision(1);writeUrl(false);});el.append(span);}
  }
  // The card: cause glyph and sentence, then the alternatives the bot ranked (recorded since P24).
  function renderPostmortem(){
    const el=$('postmortem'),notes=$('pmNotes');el.replaceChildren();notes.replaceChildren();const seq=selected(),r=postmortems.get(seq),dt=pmDetail?.sequence===seq?pmDetail:null;
    if(!r){el.textContent=postmortems.size?'Not analysed.':'Loading…';return;}
    const note=text=>{const n=document.createElement('div');n.className='note';n.textContent=text;notes.append(n);};
    // The shot's story above already says what happened; a decision without a shot has only this line.
    if(!shotSel){const head=document.createElement('div');head.className='head';const k=CAUSES[r.class]||CAUSES.unknown;head.append(glyphSvg(causeShape(r),k.color),causeText(r));el.append(head);}
    else note(causeText(r));
    if(r.fin_sequence!=null&&pathInfo?.sequence===r.fin_sequence&&pathInfo.information){note('What this shot taught the map (orange on the map: where the fog thinned):');notes.append(infoBar(pathInfo.information));}
    if(r.class==='map_error'||r.class==='early_blind')note('The kind is read off the true planet nearest the point where predicted and true paths part (estimate 10+ units off: missing; 2-10: off; else small errors amplified). Nearest is not proof of cause: a farther planet can bend a path.');
    if(dt?.fog_risk_at_part!=null)note(`Fog where the paths part: ${fmt(100*dt.fog_risk_at_part,0)}% chance of an unseen planet within 100. ${dt.predicted?.with_correction?'Prediction includes the residual correction the bot applied.':'No residual correction was applied.'}`);
    const alts=Array.isArray(r.alternatives)?r.alternatives:null;
    if(alts?.length){const box=document.createElement('div');box.className='alt';const max=Math.max(...alts.map(a=>a.score||0),1e-9),chosen=currentDecision().choice||{};
      for(const a of alts){const row=document.createElement('div');row.className='row';const isChosen=a.velocity===chosen.velocity&&a.angle_degrees===chosen.angle_degrees,doomed=(a.doomed_by||[]).length>0;const bar=document.createElement('div');bar.className=`bar${doomed?' doomed':''}`;bar.style.width=`${Math.max(3,100*(a.score||0)/max)}%`;bar.title=`score ${fmt(a.score,1)} (lower is better) · flight ${a.flight_ticks??'?'} ticks · miss ${fmt(a.miss_distance,1)}${a.victim_doom!=null?` · doom ${fmt(a.victim_doom,2)}`:''}`;const label=document.createElement('div');if(isChosen)label.className='chosen';label.textContent=`v${a.velocity} ${fmt(a.angle_degrees,0)}° → player ${pname(a.victim)}${isChosen?' ★ chosen':''}${doomed?` · doom ${fmt(a.victim_doom,2)} · skipped`:''}`;row.append(bar,label);box.append(row);}
      const h=document.createElement('div');h.className='note';h.textContent='The best shots the bot found. Shorter bar = better; dashed = the target was expected to die first.';el.append(h,box);}
    el.hidden=!el.childNodes.length;
  }
  // On the map: where prediction and truth part, ringed and labelled with the cause.
  function drawPostmortem(px){
    const r=pmDetail;if(!r||r.sequence!==selected()||!r.part_at||snapshot?.selection_kind!=='decision')return;
    const [x,y]=r.part_at,k=CAUSES[r.class]||CAUSES.unknown;
    if(r.truth?.points?.length&&!review?.variants?.some(v=>v.key==='actual'&&v.available&&reviewVisible.has('actual'))){ctx.beginPath();ctx.moveTo(r.truth.points[0][0],r.truth.points[0][1]);for(const p of r.truth.points)ctx.lineTo(p[0],p[1]);ctx.strokeStyle='#35d0a8';ctx.lineWidth=2*px;ctx.stroke();}
    ctx.beginPath();ctx.arc(x,y,12*px,0,Math.PI*2);ctx.strokeStyle=k.color;ctx.lineWidth=2.5*px;ctx.stroke();
    ctx.font=`${12*px}px system-ui`;ctx.fillStyle=k.color;const label=r.class==='map_error'||r.class==='early_blind'?`paths part: ${MAP_ERROR_KINDS[r.cause?.kind]||k.label}`:`paths part · ${k.label}`;const right=x>view.x+view.width*.6;ctx.textAlign=right?'right':'left';ctx.fillText(label,x+(right?-15:15)*px,y-10*px);ctx.textAlign='left';
  }
  // Path colours by the outcome inferred from each observed endpoint.
  const OUTCOME_COLORS={player:'#ff4d6a',planet:'#ffb347',left_field:'#dfe6f0',unknown:'#b98cff'},OUTCOME_LABELS={player:'hit a player',planet:'planet surface',left_field:'left the field',unknown:'unknown'};
  const STATUS_LABEL={unknown:'no comparable belief',ok:'close match',location:'center off',size:'size off',both:'center and size off',missing:'missing'},LOCATION_TOL=10,SIZE_TOL=5,STATUS_COLORS={unknown:'#60dcff',ok:'#60dcff',location:'#ff9d4d',size:'#e8d96d',both:'#ff7a5c',missing:'#ff4d6a'};
  let view={x:0,y:0,width:W,height:H}, viewDrag=null, panned=false, heatCache=null, pathCache=null;
  const stableRanges=new Map();
  const colors=['#54c8ff','#ffb45c','#b791ff','#7de3a1','#ff7899','#e8d96d','#88a7ff','#ffa1dc'];
  function setStatus(s){ $('status').textContent=s||''; }
  function fmt(v,n=2){ return v===null||v===undefined||v===''?'—':Number.isFinite(Number(v))?Number(v).toFixed(n):'—'; }
  // The protocol identifies players by id only; our bots' names come from the decisions they recorded.
  const pname=id=>botNames.has(String(id))?`${id} ${botNames.get(String(id))}`:String(id);
  function selected(){ return Number(position); }
  function q(v){return encodeURIComponent(v);}
  async function api(path){const r=await fetch(path,{cache:'no-store'});const data=await r.json();if(!r.ok||data.error)throw new Error(data.error||r.statusText);return data;}
  // Fills the capture select; returns false when the database has no captures.
  async function fillCaptureSelect(){
    setStatus('Loading captures…');
    const data=await api('/api/captures'); const select=$('capture'); select.replaceChildren();
    for(const c of data.captures){const option=document.createElement('option');option.value=c.id;const date=new Date(c.started_at_unix_ms).toLocaleString();const kind=c.metadata?.host==='synthetic-scenario'?'scenario':'live',revision=c.metadata?.build?.git_revision,older=kind==='scenario'&&data.captures.some(o=>o.metadata?.host==='synthetic-scenario'&&o.metadata?.client_name===c.metadata?.client_name&&o.id>c.id),session=c.metadata?.session;option.textContent=`#${c.id} · ${kind}${older?' (older revision)':''} · ${c.metadata?.client_name||'capture'}${session?` · map ${session.map_index}`:''}${revision?` · ${revision.slice(0,8)}`:''} · ${date}`;select.append(option);}
    if(!data.captures.length){setStatus('No captures in this database');return false;}
    setStatus('');return true;
  }
  async function loadDecisions(preferredBot=null){
    captureId=Number($('capture').value);timeline=[];timelineIndex=new Map();pointCache=null;drawScrub(); const id=captureId,data=await api(`/api/decisions?id=${id}`); if(id!==captureId)return; decisions=data.decisions;decisionIndex=new Map(decisions.map(d=>[d.sequence,d]));botNames=new Map(decisions.filter(d=>d.own_id!=null&&d.bot_name!=='scenario').map(d=>[String(d.own_id),d.bot_name]));
    const bots=[...new Set(decisions.map(d=>d.bot_name))]; const bot=$('bot');const old=preferredBot||bot.value;bot.replaceChildren();
    for(const name of ['all',...bots]){const op=document.createElement('option');op.value=name;op.textContent=name==='all'?'All bots':name;bot.append(op);}
    bot.value=bots.includes(old)?old:'all'; fillDecisionList();
  }
  function fillDecisionList(){position='none';selScope=null;review=null;degrade=null;pmDetail=null;predictive=new Map();postmortems=new Map();pmByFin=new Map();fogTimeline=new Map();fogEpochs=[];const opts=pendingOpen;pendingOpen=null;if(!opts?.seq&&opts?.t==null)loadSnapshot();loadTimeline(opts);loadPredictive();loadPostmortems();loadKills();loadReplay();renderCauseLegend();}
  // Field channels arrive as base64 little-endian f32 (NaN = unavailable; null = no value anywhere).
  function f32(b64){if(!b64)return null;const bin=atob(b64),bytes=new Uint8Array(bin.length);for(let i=0;i<bin.length;i++)bytes[i]=bin.charCodeAt(i);return new Float32Array(bytes.buffer);}
  async function loadSnapshot(){
    const request=++snapshotRequest,requestCapture=captureId,requestDecision=position,requestView={...view},live=Boolean(playing);
    if(!playing)setStatus('Loading captured state…');simulations=[];snapshotBusy=true;
    try{const step=gridStepForView(),params=`id=${requestCapture}&seq=${requestDecision}&step=${step}&x=${requestView.x}&y=${requestView.y}&width=${requestView.width}&height=${requestView.height}${$('pathResiduals').checked?'&residuals=1':''}${$('paths').value==='all'?'':`&paths=${$('paths').value==='none'?0:$('paths').value}`}`;const result=await api(`/api/snapshot?${params}`);if(request===snapshotRequest)snapshotBusy=false;
      // The head moves on while a playback snapshot loads; it still shows the newest belief we have.
      if(request!==snapshotRequest||requestCapture!==captureId||(!live&&requestDecision!==position)||requestView.x!==view.x||requestView.y!==view.y||requestView.width!==view.width||requestView.height!==view.height)return;
      // Decode before anything can render: loadReview below draws synchronously, and the heat layer is cached.
      const g=result.field_grid;for(const k of ['gravity_x','gravity_y','truth_x','truth_y','sigma'])g[k]=f32(g[k]);g.carried={};const fg=result.fog_grid;if(fg){fg.risk=f32(fg.risk);fg.pull=f32(fg.pull);}fogCache=null;snapshot=result;heatCache=null;pathCache=null;const scope=`${captureId}|${requestDecision}`;if(!live&&scope!==selScope){selScope=scope;sel=snapshot.selected_shot?{kind:'shot',sequence:snapshot.selected_shot.sequence}:null;degrade=null;loadReview();}const c=currentDecision().choice||{};$('velocity').value=c.velocity||8;$('angle').value=c.angle_degrees||0;setStatus('');render();renderSeek();if(!live)carryForward(request,requestCapture,requestDecision,params);}
    catch(e){snapshotBusy=false;setStatus(e.message);}
  }
  async function loadTimeline(opts){try{const id=captureId,data=await api(`/api/timeline?id=${id}`);if(id!==captureId)return;timeline=data.timeline;timelineIndex=new Map(timeline.map((item,i)=>[item.sequence,i]));pointCache=null;tView=null;tl0=timeline[0]?.timestamp_unix_ms??0;tl1=Math.max(tl0+1,timeline.at(-1)?.timestamp_unix_ms??1);renderSeek();if(!opts?.jump)$('jump').value='shots';updateJumpCount();applyOpen(opts);}catch(e){setStatus(e.message);}loadFogTimeline();}
  // What each path taught (bits; planet found vs space ruled out) and the entropy left, per map epoch.
  async function loadFogTimeline(){fogTimeline=new Map();fogEpochs=[];try{const id=captureId,data=await api(`/api/fog-timeline?id=${id}`);if(id!==captureId)return;fogEpochs=data.epochs;for(const e of data.epochs)for(const p of e.paths)fogTimeline.set(p.sequence,{...p,epoch:e});drawScrub();if(snapshot)render();}catch(e){/* the strip simply stays empty */}}
  async function loadPathInfo(sequence){
    if(pathInfoLoading===sequence)return;pathInfoLoading=sequence;const id=captureId;
    try{const data=await api(`/api/fog-path?id=${id}&seq=${sequence}`);if(id!==captureId)return;const f=data.footprint;f.risk_drop=f32(f.risk_drop);pathInfo=data;}catch(e){pathInfo={sequence,error:e.message};}
    pathInfoLoading=null;render();
  }
  // The fog value nearest (x, y): risk and pull of the unseen planets; null without a fog.
  function fogAt(x,y){const f=snapshot?.fog_grid;if(!f?.risk)return null;const i=Math.max(0,Math.min(f.columns-1,Math.floor(x/f.step))),j=Math.max(0,Math.min(f.rows-1,Math.floor(y/f.step))),k=j*f.columns+i;return {risk:f.risk[k],pull:f.pull[k]};}
  function gridCanvas(columns,rows,values,rgb,full,maxAlpha){const off=document.createElement('canvas');off.width=columns;off.height=rows;const o=off.getContext('2d'),img=o.createImageData(columns,rows),d=img.data;for(let i=0;i<values.length;i++){const v=values[i];if(!(v>0))continue;d[i*4]=rgb[0];d[i*4+1]=rgb[1];d[i*4+2]=rgb[2];d[i*4+3]=Math.round(255*maxAlpha*Math.min(1,v/full));}o.putImageData(img,0,0);return off;}
  function drawFog(){const f=snapshot?.fog_grid;if(!f?.risk)return;if(!fogCache)fogCache=gridCanvas(f.columns,f.rows,f.risk,FOG_RGB,FOG_FULL,.88);ctx.save();ctx.imageSmoothingEnabled=true;ctx.drawImage(fogCache,0,0,f.columns*f.step,f.rows*f.step);ctx.restore();}
  // The path whose information and footprint are shown: the selected path, else the selected decision's own shot.
  function footprintPath(){if(sel?.kind==='shot')return sel.sequence;if(snapshot?.selection_kind==='decision')return postmortems.get(selected())?.fin_sequence??null;return null;}
  function drawFootprint(){const f=pathInfo?.footprint,want=footprintPath();if(!f?.risk_drop||want==null||pathInfo.sequence!==want)return;if(!pathInfo.canvas)pathInfo.canvas=gridCanvas(f.columns,f.rows,f.risk_drop,FOOT_RGB,FOOT_FULL,.85);ctx.save();ctx.imageSmoothingEnabled=true;ctx.drawImage(pathInfo.canvas,0,0,f.columns*f.step,f.rows*f.step);ctx.restore();}
  // A path's information as one bar: green = a planet found, blue = space ruled out (width ∝ bits, 40 bits full).
  function infoBar(info,full=40){const wrap=document.createElement('div'),bar=document.createElement('div');bar.className='infobar';for(const [key,bits] of [['found',info.found_bits],['ruled_out',info.ruled_out_bits]]){if(!(bits>0))continue;const seg=document.createElement('div');seg.style.width=`${Math.min(100,100*bits/full)}%`;seg.style.background=INFO_COLORS[key];seg.title=`${key==='found'?'planet found':'space ruled out'}: ${fmt(bits,1)} bits`;bar.append(seg);}
    const legend=document.createElement('div');legend.className='infolegend';legend.textContent=`+${fmt(info.bits,1)} bits · planet found ${fmt(info.found_bits,1)} · space ruled out ${fmt(info.ruled_out_bits,1)} · ${fmt(info.entropy_bits,0)} bits left (≈${fmt(info.expected_unseen,1)} unseen)`;wrap.append(bar,legend);return wrap;}
  function currentDecision(){return decisionIndex.get(selected())||{};}
  // About one field sample per three screen pixels: coarse at full view, finer when zoomed in.
  function gridStepForView(){const px=canvas.getBoundingClientRect().width||1200;return Math.max(1,Math.min(25,Math.ceil(view.width/(px/3))));}
  // The field at the grid sample nearest (x, y): belief pull, truth pull, their difference and σ.
  function gridAt(x,y){
    const g=snapshot?.field_grid;if(!g?.columns)return null;
    const col=Math.max(0,Math.min(g.columns-1,Math.round((x-g.origin_x)/g.step))),row=Math.max(0,Math.min(g.rows-1,Math.round((y-g.origin_y)/g.step))),i=row*g.columns+col;
    const pair=(a,b)=>a&&Number.isFinite(a[i])&&Number.isFinite(b[i])?{x:a[i],y:b[i]}:null,total=pair(g.gravity_x,g.gravity_y),oracle=pair(g.truth_x,g.truth_y);
    return {total,oracle,delta:total&&oracle?{x:total.x-oracle.x,y:total.y-oracle.y}:null,sigma:g.sigma&&Number.isFinite(g.sigma[i])?g.sigma[i]:null};
  }
  // The Error layer needs a truth map; without one the Gravity layer is shown instead.
  function shownLayer(){return layer==='error'&&!snapshot?.actual_planets?'gravity':layer;}
  // A decision whose belief has no covariance borrows the latest earlier one from the same map epoch (same planets message), clearly marked.
  // This is common: the belief published right after a path has none yet (not_computed); the refit with covariance follows.
  async function carryForward(request,requestCapture,requestDecision,params){
    const g=snapshot?.field_grid,now=decisions.find(d=>d.sequence===snapshot.diagnostic_sequence);if(!g||!now)return;
    if(g.sigma)return;
    const source=decisions.filter(d=>d.map_epoch===now.map_epoch&&d.sequence<now.sequence&&d.covariance).at(-1);if(!source)return;
    try{
      const old=await api(`/api/snapshot?${params.replace(/seq=[^&]*/,`seq=${source.sequence}`)}`);
      if(request!==snapshotRequest||requestCapture!==captureId||requestDecision!==position)return;
      const og=old.field_grid;if(!og||og.columns!==g.columns||og.rows!==g.rows)return;
      const sigma=f32(og.sigma);if(!sigma)return;
      g.sigma=sigma;g.carried.uncertainty=source.sequence;heatCache=null;render();
    }catch(e){setStatus(e.message);}
  }
  function carriedBanner(l){
    const sequence=snapshot?.field_grid?.carried?.[l],now=decisions.find(d=>d.sequence===snapshot.diagnostic_sequence);if(!sequence||!now)return null;
    const age=decisions.filter(d=>d.map_epoch===now.map_epoch&&d.sequence>sequence&&d.sequence<=now.sequence).length;
    return `Carried forward from decision #${sequence}, ${age} decision${age===1?'':'s'} earlier on this map. The current decision has none: ${covarianceNote()}.`;
  }
  const COVARIANCE_REASONS={not_computed:'not computed yet: this belief was published right after a new path, and the refit that supplies the covariance follows',no_planets:'the map has no planets, so there is no planet covariance (planets not yet found are not modelled)',under_identified:'the paths leave some planet parameters (nearly) undetermined, or a planet sits at a bound',no_planet_parameters:'the map has no fitted planet parameters',fit_failed:'the planet fit failed',topology_changed:'the planet set changed after the fit, so its covariance no longer applies',fit_did_not_converge:'the fit has not converged',parameter_transform_unavailable:'the fit parameter transform is unavailable',rank_deficient:'the fit is rank deficient: some planet parameters are not identified by the recorded paths',insufficient_residual_degrees_of_freedom:'too few residuals for the number of fitted parameters',insufficient_independent_paths:'too few independent paths'};
  // Why the fit covariance is missing; null when a covariance exists.
  function covarianceNote(){
    const b=snapshot?.diagnostic?.map_belief;if(!b||b.covariance)return null;
    return b.covariance_unavailable_reason?(COVARIANCE_REASONS[b.covariance_unavailable_reason]||b.covariance_unavailable_reason):'not recorded in this capture (it predates the covariance diagnostics)';
  }
  const SEARCH_STATES={settled:'settled: no birth or death proposal left',planet_cap:'stopped at the planet cap (a further planet may exist)',work_budget:'work left: a search slice reached its evaluation limit, or slices owed after the latest path have not run yet',time_budget:'cut: a search slice hit its wall-clock ceiling'};
  const searchText=state=>state==null?'not recorded (capture predates it)':SEARCH_STATES[state]||String(state);
  // How far the decision's belief trailed the observations: paths queued for (or in) the estimator when the decision read it.
  // Captures before map_pending_paths infer it from the recorded estimator inputs (marked ≈, may be one low with several bots).
  function lagText(d){const l=d?.lag;if(!l)return null;const approx=l.inferred?'≈':'';return l.paths?`lagged ${approx}${l.paths} path${l.paths===1?'':'s'} (${l.events} input${l.events===1?'':'s'} queued)`:l.events?`no path pending (${l.events} other input${l.events===1?'':'s'} queued)`:'up to date';}
  const PART_LABELS={noise:'noise model',warm_refit:'local refit',seeding:'birth seeds',birth_alone:'birth alone fits',birth_joint:'birth joint refits',deaths:'death trials',polish:'full-row refit',diagnostics:'diagnostics',window_build:'window build',contacts:'contacts',residual_eval:'residual eval',jacobian_eval:'Jacobian eval',lm_solve:'LM solve',evidence:'evidence',covariance:'covariance'};
  const PART_COLORS={noise:'#8e7cc3',warm_refit:'#4fa3e0',seeding:'#7de3a1',birth_alone:'#2aaa8c',birth_joint:'#1f7a68',deaths:'#e8d96d',polish:'#ffb347',diagnostics:'#8799af',window_build:'#4fa3e0',contacts:'#6ef0d0',residual_eval:'#b98cff',jacobian_eval:'#ff8fb1',lm_solve:'#ff9d4d',evidence:'#e8d96d',covariance:'#e8b84a'};
  // The estimator update that published the belief as two bars on one millisecond scale: phases (wall time, sequential) and leaf parts (CPU summed over threads, nested inside the phases).
  // Red outline: the part exceeded its ceiling; hatched end: a search slice hit its wall ceiling. Numbers are on hover.
  function renderUpdate(source){
    const el=$('updateReport');el.replaceChildren();const u=source?.update;
    if(!u){if(snapshot?.diagnostic){const n=document.createElement('div');n.className='note';n.textContent='Not recorded for this belief (captures before 2026-11-27, or an oracle-map decision).';el.append(n);}return;}
    const hit=new Map((u.violations||[]).map(v=>[v.part,v])),cut=source.search_state==='time_budget';
    const phases=u.parts.filter(p=>p.phase),leaves=u.parts.filter(p=>!p.phase),leafMs=leaves.reduce((t,p)=>t+(p.total_ms||0),0),scale=Math.max(u.phase_ms||0,leafMs,1e-9);
    const bar=(label,parts,total,hatched)=>{
      const row=document.createElement('div');row.className='ubar-row';const name=document.createElement('span');name.textContent=label;const track=document.createElement('div');track.className='ubar';
      for(const p of parts){if(!(p.total_ms>0))continue;const seg=document.createElement('div'),v=hit.get(p.part);seg.style.width=`${100*p.total_ms/scale}%`;seg.style.background=PART_COLORS[p.part]||'#8799af';if(v)seg.className='hit';seg.title=`${PART_LABELS[p.part]||p.part}: ${fmt(p.total_ms,1)} ms in ${p.calls} call${p.calls===1?'':'s'} (longest ${fmt(p.longest_ms,1)} ms)${v?` · exceeded its ceiling: ${fmt(v.observed_ms,0)} of ${fmt(v.ceiling_ms,0)} ms`:''}`;track.append(seg);}
      if(hatched){const seg=document.createElement('div');seg.className='cut';seg.title='A search slice hit its wall-clock ceiling (time cut): the search stopped early.';track.append(seg);}
      const ms=document.createElement('span');ms.textContent=`${fmt(total,0)} ms`;row.append(name,track,ms);return row;
    };
    const legend=document.createElement('div');legend.className='ulegend';
    for(const p of [...phases,...leaves]){if(!(p.total_ms>0))continue;const item=document.createElement('span'),sw=document.createElement('i');sw.style.background=PART_COLORS[p.part]||'#8799af';if(hit.has(p.part))sw.className='hit';item.append(sw,PART_LABELS[p.part]||p.part);item.title=`${fmt(p.total_ms,1)} ms · ${p.calls} calls`;legend.append(item);}
    el.title=`${u.evaluations} evaluations. Covers the latest path's local refit and the slices and refit after it, up to this belief.`;
    el.append(bar('wall',phases,u.phase_ms,cut),bar('CPU',leaves,leafMs,false),legend);
  }
  // The shown layer's scalar at grid index i: |gravity|, field σ, or |belief − truth|.
  function heatValue(g,l,i){
    if(l==='uncertainty')return g.sigma?g.sigma[i]:NaN;
    if(!g.gravity_x)return NaN;const x=g.gravity_x[i],y=g.gravity_y[i];
    if(l==='error')return g.truth_x?Math.hypot(x-g.truth_x[i],y-g.truth_y[i]):NaN;
    return Math.hypot(x,y);
  }
  // The heat layer as an image with one pixel per grid sample, rebuilt only when the snapshot, layer or carried σ changes.
  // Every layer spans orders of magnitude (1/r² near planets), so colours are log-scaled between the 2nd and 99.5th percentile
  // of the samples seen so far in this capture.
  function heatLayer(){
    const g=snapshot?.field_grid,l=shownLayer()==='fog'?'gravity':shownLayer(),key=`${l}|${g?.carried?.uncertainty||''}`;
    if(heatCache?.key===key)return heatCache;
    const n=(g?.columns||0)*(g?.rows||0),values=new Float32Array(n);let finite=[];
    for(let i=0;i<n;i++){const v=heatValue(g,l,i);values[i]=v;if(v>0&&Number.isFinite(v))finite.push(v);}
    finite.sort((a,b)=>a-b);const q=p=>finite[Math.min(finite.length-1,Math.floor((finite.length-1)*p))];
    // The range only widens within a capture and layer, so colours stay comparable while scrubbing: a later,
    // smaller error is darker instead of being stretched to the same brightness.
    const rangeKey=`${captureId}|${l}`,seen=stableRanges.get(rangeKey);
    let rangeLo=finite.length?q(.02):null,rangeHi=finite.length?q(.995):null;
    if(seen&&finite.length){rangeLo=Math.min(rangeLo,seen.lo);rangeHi=Math.max(rangeHi,seen.hi);}
    if(finite.length)stableRanges.set(rangeKey,{lo:rangeLo,hi:rangeHi});
    heatCache={key,count:finite.length,lo:rangeLo,hi:rangeHi,canvas:null};
    if(!finite.length)return heatCache;
    const lo=Math.log10(heatCache.lo),span=(Math.log10(heatCache.hi)-lo)||1,lut=LUTS[LAYER_RAMP[l]];
    const off=document.createElement('canvas');off.width=g.columns;off.height=g.rows;const octx=off.getContext('2d'),img=octx.createImageData(g.columns,g.rows),d=img.data;
    for(let i=0;i<n;i++){const v=values[i];if(!(v>0&&Number.isFinite(v)))continue;const k=Math.round(255*Math.max(0,Math.min(1,(Math.log10(v)-lo)/span)))*3;d[i*4]=lut[k];d[i*4+1]=lut[k+1];d[i*4+2]=lut[k+2];d[i*4+3]=255;}
    octx.putImageData(img,0,0);heatCache.canvas=off;return heatCache;
  }
  // Each path of the epoch as a Path2D in world coordinates, built once per snapshot.
  function paths(){
    if(pathCache)return pathCache;
    pathCache=(snapshot?.paths||[]).map(p=>{const path=new Path2D(),pts=p.points;if(pts.length>=2){path.moveTo(pts[0],pts[1]);for(let i=2;i<pts.length;i+=2)path.lineTo(pts[i],pts[i+1]);}return {...p,path2d:path};});
    return pathCache;
  }
  const pathEnd=p=>({x:p.points.at(-2),y:p.points.at(-1)}),pathStart=p=>({x:p.points[0],y:p.points[1]});
  // Truth → estimate error vectors are drawn only for centre errors above VECTOR_MIN units (smaller ones are rounding-level),
  // exaggerated by a 1-2-5 factor (at most ×50) that draws their median about 25 units long.
  const VECTOR_MIN=.5;
  function errorExaggeration(){const m=middle(planetMatches().map(x=>x.distance).filter(d=>d>VECTOR_MIN));if(!Number.isFinite(m))return null;const raw=Math.max(1,Math.min(50,25/m));const p=10**Math.floor(Math.log10(raw)),f=raw/p;return (f>=5?5:f>=2?2:1)*p;}
  function drawMap(){
    const dpr=window.devicePixelRatio||1,rect=canvas.getBoundingClientRect();if(rect.width){canvas.width=Math.round(rect.width*dpr);canvas.height=Math.round(rect.width*H/W*dpr);}const sx=canvas.width/view.width,sy=canvas.height/view.height,px=dpr/sx;ctx.setTransform(sx,0,0,sy,-view.x*sx,-view.y*sy);ctx.fillStyle='#080d13';ctx.fillRect(view.x,view.y,view.width,view.height);
    if(!snapshot){return;}
    const hasDecision=snapshot.selection_kind==='decision';
    const g=snapshot.field_grid||{},l=shownLayer(),heat=heatLayer();
    const carried=carriedBanner(l),banner=carried;
    if(heat.canvas){ctx.save();ctx.globalAlpha=carried?.5:l==='fog'?.7:.85;ctx.imageSmoothingEnabled=true;ctx.drawImage(heat.canvas,g.origin_x-g.step/2,g.origin_y-g.step/2,g.columns*g.step,g.rows*g.step);ctx.restore();}
    if(l==='fog')drawFog();
    drawFootprint();
    const unit=l==='uncertainty'?'field σ from the fit covariance':l==='error'?'|belief − truth gravity|':'|gravity| of the fitted planets';
    if(l==='fog'){const info=snapshot.fog_grid?.info;$('scaleMin').textContent='0';$('scaleMax').textContent=`≥${FOG_FULL}`;$('scaleUnit').textContent=info?`haze: chance of an unseen planet within 100 · ≈${fmt(info.expected_unseen,1)} unseen · ${fmt(info.entropy_bits,0)} bits left`:'fog unavailable';$('scaleBar').style.background=`linear-gradient(90deg,#080d13,rgb(${FOG_RGB.join(',')}))`;$('scaleBar').title='Haze opacity: the chance that a planet the map does not hold yet has its centre within 100 units (absolute scale, so it thins as paths arrive). The gravity belief shows through underneath.';}
    else{$('scaleMin').textContent=heat.count?fmtSig(heat.lo):'no data';$('scaleMax').textContent=heat.count?fmtSig(heat.hi):'no data';$('scaleUnit').textContent=`${unit} · log scale`;
    $('scaleBar').style.background=`linear-gradient(90deg,${RAMPS[LAYER_RAMP[l]].join(',')})`;
    $('scaleBar').title=`Colours span the 2nd–99.5th percentile of everything seen in this capture so far, on a log scale · ${fmtSig(heat.lo)} to ${fmtSig(heat.hi)} · ${unit}`;}
    const overlay=(fn)=>{ctx.save();ctx.setTransform(1,0,0,1,0,0);fn();ctx.restore();};
    if(banner)overlay(()=>{ctx.font=`${13*dpr}px system-ui`;const width=Math.min(canvas.width-16,ctx.measureText(banner).width+20*dpr);ctx.fillStyle='rgba(8,13,19,.82)';ctx.fillRect(8,8,width,26*dpr);ctx.fillStyle='#ffc66d';ctx.fillText(banner,18,26*dpr,width-12);});
    if(!heat.count)overlay(()=>{ctx.fillStyle='#ffc66d';ctx.font=`${14*dpr}px system-ui`;ctx.fillText(l==='uncertainty'?`Fit uncertainty unavailable: ${covarianceNote()||'no covariance in this snapshot'}.`:snapshot.diagnostic?.map_belief?.planets?.length===0?'The bot had not found any planet yet.':'No field values for this layer in this snapshot.',16*dpr,28*dpr);});
    if(l==='fog'&&!snapshot.fog_grid)overlay(()=>{ctx.fillStyle='#ffc66d';ctx.font=`${14*dpr}px system-ui`;ctx.fillText('Fog unavailable: no belief recorded at this point.',16*dpr,48*dpr);});
    if($('pathResiduals').checked){const residuals=(snapshot.paths||[]).flatMap(e=>e.residual_samples||[]),mags=residuals.map(r=>Math.hypot(r[2],r[3])).sort((a,b)=>a-b),cap=mags.length?mags[Math.floor((mags.length-1)*.95)]:null;$('pathScale').style.display=residuals.length?'grid':'none';$('pathMax').textContent=Number.isFinite(cap)?fmt(cap,4):'no data';$('pathScaleBar').title=`Path residual magnitude, colours clip at the 95th percentile (${fmt(cap,6)})`;const lut=LUTS.magma;for(const r of residuals){const k=Math.round(255*Math.max(0,Math.min(1,Math.hypot(r[2],r[3])/(cap||1))))*3;ctx.beginPath();ctx.arc(r[0],r[1],1.7*px,0,Math.PI*2);ctx.fillStyle=`rgb(${lut[k]},${lut[k+1]},${lut[k+2]})`;ctx.fill();}}else $('pathScale').style.display='none';
    if($('paths').value!=='none')drawPaths(px);
    if($('contacts').checked){ctx.fillStyle='#6ef0d0';for(const p of snapshot.diagnostic?.map_belief?.contact_points||[]){ctx.beginPath();ctx.arc(p.x,p.y,2.5*px,0,Math.PI*2);ctx.fill();}}
    drawPlanets(px);
    if($('spawns').checked){
      const spawns=snapshot.diagnostic?.bot_state?.observed_spawn_locations||[];
      ctx.save();ctx.strokeStyle='#9ad7ff';ctx.lineWidth=2*px;const r=8*px;
      for(const p of spawns){ctx.strokeRect(p.x-r,p.y-r,2*r,2*r);ctx.beginPath();ctx.moveTo(p.x-r,p.y);ctx.lineTo(p.x+r,p.y);ctx.moveTo(p.x,p.y-r);ctx.lineTo(p.x,p.y+r);ctx.stroke();}
      ctx.restore();
      if(!spawns.length)overlay(()=>{ctx.fillStyle='#9ad7ff';ctx.font=`${13*dpr}px system-ui`;ctx.fillText('No spawn samples recorded in this snapshot.',16*dpr,canvas.height-16*dpr);});
    }
    if(!playing)for(const [id,list] of Object.entries(snapshot.world?.ghosts||{}))list.forEach((g,k)=>{ctx.beginPath();ctx.arc(g.x,g.y,6*px,0,Math.PI*2);ctx.globalAlpha=.12+.1*k;ctx.fillStyle=colors[Number(id)%colors.length];ctx.fill();ctx.globalAlpha=1;});
    drawFlying(px);
    for(const [id,p] of Object.entries(playersNow())){const own=hasDecision&&id===String(snapshot.world?.own_id);ctx.beginPath();ctx.arc(p.x,p.y,(own?8:6)*px,0,Math.PI*2);ctx.fillStyle=own?'#f4f7ff':colors[Number(id)%colors.length];ctx.fill();ctx.strokeStyle='#080d13';ctx.lineWidth=2*px;ctx.stroke();ctx.fillStyle='#fff';ctx.font=`${12*px}px system-ui`;const left=p.x+8*px+ctx.measureText(pname(id)).width>view.x+view.width;ctx.textAlign=left?'right':'left';ctx.fillText(pname(id),p.x+(left?-10:8)*px,p.y+(p.y-20*px<view.y?18:-8)*px);ctx.textAlign='left';}
    drawDeaths(px);
    for(const sim of simulations){const pts=sim.data.points||[];if(!pts.length)continue;ctx.beginPath();ctx.moveTo(pts[0].x,pts[0].y);for(const p of pts)ctx.lineTo(p.x,p.y);ctx.strokeStyle=sim.color;ctx.lineWidth=3*px;ctx.stroke();}
    const shot=sel?.kind==='shot'&&paths().find(p=>p.sequence===sel.sequence);
    if(shot){ctx.strokeStyle='#fff2a8';ctx.lineWidth=3*px;ctx.stroke(shot.path2d);const end=pathEnd(shot);ctx.beginPath();ctx.arc(end.x,end.y,6*px,0,Math.PI*2);ctx.lineWidth=2*px;ctx.stroke();}
    drawShot(px);
    drawFocus(px);
    drawReview(px);
    drawPostmortem(px);
    drawDegrade(px);
    drawSelection(px);
  }
  function render(){
    drawMap();if(!snapshot)return;
    const hasDecision=snapshot.selection_kind==='decision';for(const id of ['simulate','compare','audit'])$(id).disabled=!hasDecision;$('decisionPanel').hidden=!hasDecision;
    const path=footprintPath();if(path!=null&&pathInfo?.sequence!==path)loadPathInfo(path);
    const detail=hasDecision&&!position.startsWith('event:')?selected():shotSel&&pmByBegin.get(shotSel[S.begin])?.sequence;if(detail!=null&&pmDetail?.sequence!==detail)loadPmDetail(detail);
    const decision=currentDecision(),choice=decision.choice||{};$('decisionLabel').textContent=snapshot.selection_kind==='decision'?`Decision #${decision.sequence} · ${decision.bot_name} · ${new Date(decision.timestamp_unix_ms||0).toLocaleTimeString()} · belief ${lagText(decision)||(decision.map_updating?'stale (map updating)':decision.map_updating===false?'up to date':'lag not recorded')}`:snapshot.selection_kind==='timeline_event'?`Event #${snapshot.sequence} · belief as of decision snapshot #${snapshot.diagnostic_sequence??'unavailable'}${newerPathsNote()}`:`Latest state · events through #${snapshot.sequence} · belief snapshot #${snapshot.diagnostic_sequence??'unavailable'}${newerPathsNote()}`;
    renderMetrics(decision);renderChoice(choice);renderSelection();renderDegrade();syncLayerButtons();if(hasDecision)renderPostmortem();
  }
  // ---- The recorded game at the head's exact time: players, shots in the air, kills ----
  let replay=null,shotByBegin=new Map(),shotByFin=new Map(),shotSel=null;
  async function loadReplay(){replay=null;const id=captureId;try{const data=await SH.loadReplay(id);if(id!==captureId)return;replay=data;if(snapshot)drawMap();renderShotPane();}catch(e){setStatus(`Playback unavailable: ${e.message}`);}}
  function playersNow(){if(!replay)return snapshot?.world?.players||{};const out={},t=headTime();for(const id of replay.players.keys()){const p=SH.positionAt(replay,id,t);if(p)out[id]=p;}return out;}
  // Strokes samples [from, to] of a recorded path; `to` may be fractional (the projectile between two ticks). Returns its last point.
  function strokePath(row,from,to){
    const whole=Math.floor(to);ctx.beginPath();let p=replay.at(row[3]+Math.floor(from));ctx.moveTo(p[0],p[1]);
    for(let k=Math.floor(from)+1;k<=whole;k++){p=replay.at(row[3]+k);ctx.lineTo(p[0],p[1]);}
    if(to>whole&&whole+1<row[4]){const q=replay.at(row[3]+whole+1),f=to-whole;p=[p[0]+(q[0]-p[0])*f,p[1]+(q[1]-p[1])*f];ctx.lineTo(p[0],p[1]);}
    ctx.stroke();return p;
  }
  const FADE=450,TICK=1000/60;
  function drawFlying(px){
    if(!replay||!gameStats||!$('flyingShots').checked)return;const t=headTime(),t0=gameStats.started_at_unix_ms,fb=focusIds(),list=replay.paths;
    let i=0,hi=list.length;while(i<hi){const m=(i+hi)>>1;if(list[m][1]<t-FADE)i=m+1;else hi=m;}
    ctx.save();ctx.lineCap='round';
    for(;i<list.length&&list[i][1]<t+40000;i++){
      const row=list[i],n=row[4];if(n<2)continue;const shot=shotByFin.get(row[0]),end=row[1],start=shot?t0+shot[S.launch]:end-n*TICK;if(start>t||shot&&shot===shotSel)continue;
      const fatal=loop?.fatal===row[0],mine=loop?fatal||loop.focus.has(row[2]):fb.has(String(row[2])),color=fatal?'#ff4d6a':shot?colors[row[2]%colors.length]:'#8799af',fade=t>end?1-(t-end)/FADE:1,at=Math.min(n-1,(t-start)/Math.max(1,end-start)*(n-1));
      ctx.strokeStyle=ctx.fillStyle=color;ctx.lineWidth=(fatal?3:mine&&shot?2:1.2)*px;ctx.globalAlpha=fade*(fatal?1:!shot?.3:mine?.95:loop?.22:.6);
      const p=strokePath(row,0,at);
      if(t<=end){if(shot&&!playing){ctx.setLineDash([3*px,4*px]);ctx.globalAlpha=.3;ctx.lineWidth=px;strokePath(row,at,n-1);ctx.setLineDash([]);}ctx.globalAlpha=1;ctx.beginPath();ctx.arc(p[0],p[1],(!shot?1.5:mine?3.5:2.5)*px,0,Math.PI*2);ctx.fill();}
    }
    ctx.restore();
  }
  // A ring opening where a player just died, in the killer's colour.
  function drawDeaths(px){
    if(!replay||!gameStats)return;const t=headTime()-gameStats.started_at_unix_ms,LAST=700;
    for(const k of gameKills){const age=t-k[0];if(age<0)break;if(age>LAST)continue;const row=replay.byFin.get(k[4]);if(!row?.[4])continue;const [x,y]=replay.at(row[3]+row[4]-1);ctx.save();ctx.globalAlpha=1-age/LAST;ctx.strokeStyle=colors[k[1]%colors.length];ctx.lineWidth=3*px;ctx.beginPath();ctx.arc(x,y,(8+age/25)*px,0,Math.PI*2);ctx.stroke();ctx.restore();}
  }
  // While a moment loops: a ring around the bot to watch, and a cross where the target stood when the shot was launched.
  function drawFocus(px){
    if(!loop||!replay||!gameStats)return;const now=playersNow();ctx.save();ctx.strokeStyle='#ffe27a';ctx.lineWidth=2*px;
    for(const id of loop.focus){const p=now[id];if(!p)continue;ctx.beginPath();ctx.arc(p.x,p.y,(15+2.5*Math.sin(performance.now()/180))*px,0,Math.PI*2);ctx.stroke();}
    const target=loop.shot&&pmOf(loop.shot)?.victim,at=target!=null&&SH.positionAt(replay,target,gameStats.started_at_unix_ms+loop.shot[S.launch]);
    if(at){const r=11*px;ctx.strokeStyle='#ff9d4d';for(const [dx,dy] of [[1,0],[-1,0],[0,1],[0,-1]]){ctx.beginPath();ctx.moveTo(at.x+dx*r,at.y+dy*r);ctx.lineTo(at.x+dx*r*2,at.y+dy*r*2);ctx.stroke();}ctx.fillStyle='#ff9d4d';ctx.font=`${11*px}px system-ui`;ctx.textAlign='center';ctx.fillText('target at launch',at.x,at.y+(at.y+45*px>view.y+view.height?-28:34)*px);}
    ctx.restore();
  }
  // The selected shot while the head is not on its decision (there the shot review draws it): predicted dashed, flown bold.
  function drawShot(px){
    if(!shotSel||!replay||!gameStats)return;const pm=pmByBegin.get(shotSel[S.begin]);if(snapshot?.selection_kind==='decision'&&pm&&selected()===pm.sequence&&review?.shot)return;
    const row=replay.byFin.get(shotSel[S.fin]);if(!row||row[4]<2)return;const t0=gameStats.started_at_unix_ms,start=t0+shotSel[S.launch],end=t0+shotSel[S.end],t=headTime(),n=row[4];if(t<start-6000||t>end+4000)return;
    ctx.save();ctx.lineCap='round';
    const points=pm&&pmDetail?.sequence===pm.sequence?pmDetail.predicted?.points:null;if(points?.length){ctx.beginPath();points.forEach(([x,y],i)=>i?ctx.lineTo(x,y):ctx.moveTo(x,y));ctx.strokeStyle='#7ee0ff';ctx.lineWidth=2*px;ctx.setLineDash([7*px,5*px]);ctx.stroke();ctx.setLineDash([]);}
    ctx.strokeStyle='#ffffff66';ctx.lineWidth=1.5*px;strokePath(row,0,n-1);
    const at=Math.max(0,Math.min(n-1,(t-start)/Math.max(1,end-start)*(n-1)));
    if(at>0){ctx.strokeStyle='#080d13';ctx.lineWidth=5.5*px;strokePath(row,0,at);ctx.strokeStyle='#fff';ctx.lineWidth=3*px;const p=strokePath(row,0,at);ctx.beginPath();ctx.arc(p[0],p[1],5*px,0,Math.PI*2);ctx.fillStyle='#ffe27a';ctx.fill();}
    ctx.restore();
  }
  // Paths shown: the last N of the map epoch up to this point ("Paths" select), coloured by inferred outcome, newer ones brighter,
  // the selected bot's on top, paths the belief has not seen dashed. The selected trajectory is always drawn.
  function shownPaths(){const list=paths(),v=$('paths').value;if(v==='none')return [];if(v==='all')return list;return list.slice(-Number(v));}
  function drawPaths(px){
    const list=shownPaths(),n=list.length,bot=$('bot').value,botId=bot==='all'?null:[...botNames].find(([,name])=>name===bot)?.[0],dim=snapshot.selection_kind==='decision'&&review?.shot?.45:1;
    const order=list.map((p,i)=>({p,i,mine:botId!=null&&String(p.player_id)===botId})).sort((a,b)=>a.mine-b.mine||a.i-b.i);
    ctx.save();ctx.lineCap='round';ctx.lineJoin='round';
    for(const {p,i,mine} of order){
      const age=n>1?i/(n-1):1,alpha=(p.label==='trial'?1:p.label?.startsWith('training')?.35:(n>60?.12:.3)+.65*age)*(botId!=null&&!mine?.35:1)*dim;
      ctx.globalAlpha=alpha;ctx.strokeStyle=OUTCOME_COLORS[p.outcome]||OUTCOME_COLORS.unknown;ctx.lineWidth=(p.label==='trial'||mine?2:1.2)*px;
      ctx.setLineDash(newerThanBelief(p)?[5*px,4*px]:[]);ctx.stroke(p.path2d);
    }
    ctx.setLineDash([]);ctx.globalAlpha=1;
    for(const p of list)if(p.label){const s=pathStart(p);ctx.fillStyle='#cfd8e6';ctx.font=`${12*px}px system-ui`;ctx.fillText(p.label,s.x+8*px,s.y+16*px);}
    ctx.restore();
  }
  // Estimated planets as white outlines; truth planets as thin status-coloured outlines with an exaggerated truth → estimate error vector.
  function drawPlanets(px){
    if($('actualPlanets').checked&&snapshot.actual_planets){
      const status=disclosedStatuses(),k=errorExaggeration();
      snapshot.actual_planets.forEach((p,i)=>{const s=status[i]?.status||'ok';ctx.beginPath();ctx.arc(p.x,p.y,Math.max(3*px,p.radius),0,Math.PI*2);ctx.lineWidth=(s==='missing'?1.6:1)*px;ctx.strokeStyle=STATUS_COLORS[s];ctx.setLineDash(s==='missing'?[4*px,3*px]:[]);ctx.stroke();ctx.setLineDash([]);});
      ctx.strokeStyle=ctx.fillStyle='#ff9d4d';ctx.lineWidth=1.5*px;
      for(const m of k?planetMatches():[]){if(!(m.distance>VECTOR_MIN))continue;const dx=(m.estimated.x-m.actual.x)*k,dy=(m.estimated.y-m.actual.y)*k,len=Math.hypot(dx,dy);if(len<2*px)continue;const ex=m.actual.x+dx,ey=m.actual.y+dy,ux=dx/len,uy=dy/len,h=Math.min(6*px,len/2);ctx.beginPath();ctx.moveTo(m.actual.x,m.actual.y);ctx.lineTo(ex,ey);ctx.stroke();ctx.beginPath();ctx.moveTo(ex,ey);ctx.lineTo(ex-ux*h-uy*h*.5,ey-uy*h+ux*h*.5);ctx.lineTo(ex-ux*h+uy*h*.5,ey-uy*h-ux*h*.5);ctx.fill();}
      $('errorScale').textContent=k?`→ centre error (truth to estimate) ×${k}`:'';
    }else $('errorScale').textContent='';
    if($('beliefPlanets').checked){ctx.strokeStyle='#f4f7ff';ctx.lineWidth=1.5*px;for(const p of snapshot.diagnostic?.map_belief?.planets||[]){ctx.beginPath();ctx.arc(p.x,p.y,Math.max(3*px,p.radius||3),0,Math.PI*2);ctx.stroke();}}
  }
  // A path the recorded belief has not seen: it ended after the belief's snapshot (or no belief exists yet).
  function newerPathsNote(){const n=(snapshot.paths||[]).filter(newerThanBelief).length;return n?` · ${n} path${n===1?'':'s'} newer than the belief`:'';}
  const newerThanBelief=item=>item.sequence>(snapshot.diagnostic_sequence??-1);
  function fmtSig(v){if(!Number.isFinite(v))return '—';const a=Math.abs(v);return a>=100?v.toFixed(0):a>=1?v.toFixed(2):v.toPrecision(2);}
  function kv(el,rows){el.replaceChildren();for(const [a,b,hint] of rows){if(b===null){const h=document.createElement('b');h.className='wide';h.textContent=a;el.append(h);continue;}const x=document.createElement('span');x.textContent=a;if(hint)x.title=hint;const y=document.createElement('b');y.textContent=b;el.append(x,y);}}
  const SEARCH_ICONS={settled:['✓','#7de3a1'],work_budget:['…','#2aaa8c'],time_budget:['✂','#ff9d4d'],planet_cap:['⊤','#e8d96d']};
  // The belief summary: status pills (lag, search, covariance), one glyph per planet, and two counts. Long explanations live in hovers.
  function renderMetrics(d){
    const pills=$('pills');pills.replaceChildren();
    if(!snapshot.diagnostic){kv($('metrics'),[['No belief recorded yet at this point; the first targeting decision has not happened.',null]]);renderGlyphs();renderUpdate(null);return;}
    const b=snapshot.diagnostic?.map_belief||{},g=snapshot.field_grid||{};
    // Between decisions the belief is the latest decision snapshot, so read its row rather than the (absent) selected decision.
    const source=decisions.find(x=>x.sequence===snapshot.diagnostic_sequence)||d;
    const pill=(text,color,title,dim)=>{const el=document.createElement('span');el.className='pill';el.textContent=text;el.style.borderColor=color;el.style.color=dim?'#6e7d91':color;el.title=title;pills.append(el);};
    const lag=source.lag;pill(lag?(lag.paths?`lag ${lag.inferred?'≈':''}${lag.paths}`:'up to date'):'lag ?',lag?.paths>=2?'#ff5cc8':lag?.paths===1?'#c56aa9':'#7de3a1',`Belief lag: ${lagText(source)||'not recorded in this capture'}. Paths the estimator had queued or was fitting when this belief was read; ≈ means inferred from the recorded inputs.`,!lag);
    const [icon,color]=SEARCH_ICONS[source.search_state]||['?','#8799af'];pill(`search ${icon}`,color,`Planet search: ${searchText(source.search_state)}`,source.search_state==null);
    const cl=b.count_limit;if(cl?.at_cap||cl?.detected_at_path!=null){const lim=cl.detected_at_path!=null;pill(lim?`K ≥ ${cl.cap}!`:`K = ${cl.cap}`,lim?'#ff2d55':'#8799af',lim?`Planet count limited: the map is at its cap of ${cl.cap} and still leaves planet-sized residuals (since path ${cl.detected_at_path}). The map may have more planets than the cap allows; a larger --planets would let the estimator look for them.`:`The map is at its planet cap of ${cl.cap}; no sign of more planets so far.`,!lim);}
    const fi=snapshot.fog_grid?.info;if(fi)pill(`fog ≈${fmt(fi.expected_unseen,1)}`,'#d6deec',`Fog of war: about ${fmt(fi.expected_unseen,1)} planets not in the map yet (total count ${fmt(fi.count_mean,1)} ± ${fmt(fi.count_sd,1)}, most likely ${fi.count_mode}); ${fmt(fi.entropy_bits,0)} bits of their location left. Fog model ${fi.model_source==='recorded'?'recorded with the belief':'assumed (capture predates it)'}: prior ${fi.model.prior.sd>0?`${fmt(fi.model.prior.centre,1)} ± ${fmt(fi.model.prior.sd,1)}`:`known count ${fi.model.prior.centre}`}; ${fi.paths_fitted} paths fitted${fi.paths_fitted_source==='inferred'?' (inferred from the lag)':''}.`,false);
    pill(g.has_covariance?'σ':'σ ✕',g.has_covariance?'#e8b84a':'#8a6d2a',g.has_covariance?'Fit covariance available: the Fit uncertainty layer and per-planet σ use it.':`Fit covariance unavailable: ${covarianceNote()}`,!g.has_covariance);
    kv($('metrics'),[['Accepted contacts',String(b.contact_points?.length??0),'Path endpoints the estimator accepted as planet-surface contacts.'],['Contacts no planet explains',Number.isFinite(b.unmatched_contacts)?String(b.unmatched_contacts):'—','Possible surface contacts farther than 15 units from every estimated planet: reported, never used to create or move a planet.']]);
    renderGlyphs();renderUpdate(source);
  }
  // Error ramp for the planet glyphs: teal (on target) → yellow (at the tolerance) → red (at the match limit), log-scaled.
  const GLYPH_RAMP=['#3fd0c9','#f2d45c','#ff4d6a'];
  function rampColor(err,tol,limit){const t=Math.log1p(Math.max(0,err))/Math.log1p(limit),tt=Math.log1p(tol)/Math.log1p(limit),c=t<=tt?[0,t/tt]:[1,Math.min(1,(t-tt)/(1-tt))];const h=x=>[1,3,5].map(i=>parseInt(x.slice(i,i+2),16)),a=h(GLYPH_RAMP[c[0]]),b2=h(GLYPH_RAMP[c[0]+1]);return `rgb(${a.map((v,i)=>Math.round(v+(b2[i]-v)*c[1])).join(',')})`;}
  // One glyph per planet. With a truth map: one per truth planet in truth order (found: fill = centre error, ring = radius error; missing: dashed red ring), then one per estimate that matches nothing (violet diamond).
  // Without one: one per estimated planet. The count always comes from the capture, never a constant.
  function renderGlyphs(){
    const el=$('glyphs'),note=$('glyphNote');el.replaceChildren();note.textContent='';
    const b=snapshot?.diagnostic?.map_belief,actual=snapshot?.actual_planets,NS='http://www.w3.org/2000/svg';
    const glyph=(draw,title,onclick,selected)=>{const svg=document.createElementNS(NS,'svg');svg.setAttribute('viewBox','0 0 20 20');svg.setAttribute('class',`glyph${selected?' pinned':''}`);const t=document.createElementNS(NS,'title');t.textContent=title;svg.append(t);for(const [tag,attrs] of draw){const e=document.createElementNS(NS,tag);for(const [k,v] of Object.entries(attrs))e.setAttribute(k,v);svg.append(e);}svg.addEventListener('click',onclick);el.append(svg);};
    const select=o=>()=>{sel=o;showTab('map');render();};
    if(actual&&snapshot.planet_match){
      const statuses=disclosedStatuses();
      actual.forEach((p,i)=>{const s=statuses[i],m=s.match,picked=sel?.kind==='actual'&&sel.index===i;
        if(!m){glyph([['circle',{cx:10,cy:10,r:6.5,fill:'none',stroke:STATUS_COLORS.missing,'stroke-width':1.6,'stroke-dasharray':'3 2'}]],`Truth planet #${i} · missing: no estimate within 80 units · r ${fmt(p.radius,1)}`,select({kind:'actual',index:i}),picked);return;}
        glyph([['circle',{cx:10,cy:10,r:6.5,fill:rampColor(m.distance,LOCATION_TOL,80),stroke:rampColor(Math.abs(m.radiusError),SIZE_TOL,40),'stroke-width':2.5}]],`Truth planet #${i} · ${STATUS_LABEL[s.status]} · ${matchNumbers(m)} (estimate #${m.estimatedIndex})`,select({kind:'actual',index:i}),picked);});
      for(const j of snapshot.planet_match.unmatched_estimated||[]){const p=b.planets[j];glyph([['rect',{x:5,y:5,width:10,height:10,transform:'rotate(45 10 10)',fill:'none',stroke:'#c58cff','stroke-width':1.8}]],`Estimated planet #${j} · extra: matches no truth planet within 80 units · (${fmt(p.x,0)}, ${fmt(p.y,0)}) r ${fmt(p.radius,1)}`,select({kind:'planet',index:j}),sel?.kind==='planet'&&sel.index===j);}
      const count=k=>statuses.filter(x=>x.status===k).length,off=count('location')+count('size')+count('both');
      note.textContent=`${b.planets.length} estimated · ${actual.length} truth: ${count('ok')} close, ${off} off, ${count('missing')} missing, ${snapshot.planet_match.unmatched_estimated?.length??0} extra`;
      $('glyphLegend').hidden=false;return;
    }
    $('glyphLegend').hidden=true;
    if(!b){note.textContent='No belief snapshot at this point.';return;}
    (b.planets||[]).forEach((p,i)=>{const s=planetSigma(i);glyph([['circle',{cx:10,cy:10,r:6.5,fill:'#f4f7ff33',stroke:'#f4f7ff','stroke-width':1.5}]],`Estimated planet #${i} · (${fmt(p.x,0)}, ${fmt(p.y,0)}) · r ${fmt(p.radius,1)} · mass ${fmt(p.mass,0)} · position σ ${s?fmt(s.position,1):'unavailable'}`,select({kind:'planet',index:i}),sel?.kind==='planet'&&sel.index===i);});
    note.textContent=`${b.planets?.length??0} estimated${actual?' · the truth map is from a newer map epoch than this belief':' · no truth map in this capture'}`;
  }
  function renderChoice(c){kv($('choice'),[['Shot',c.velocity==null?'none':`v${c.velocity} at ${c.angle_degrees}° · ${c.reason||'shot'}`],['Predicted',c.predicted_victim!=null?`player ${c.predicted_victim} · centre miss ${fmt(c.miss_distance)}`:'no hit'],['Covered path fraction',fmt(c.covered_fraction,3)],...predictiveRows(),...mapAgeRows()]);}
  // Pairs come from the server's single matching (closest first, one-to-one, within the threshold).
  function planetMatches(){
    const m=snapshot?.planet_match,b=snapshot?.diagnostic?.map_belief;if(!m||!b)return [];
    return m.pairs.map(p=>({index:p.actual,estimatedIndex:p.estimated,estimated:b.planets[p.estimated],actual:snapshot.actual_planets[p.actual],distance:p.center_error,radiusError:p.radius_error,massRatio:p.mass_ratio}));
  }
  function matchStatus(m){const loc=m.distance>LOCATION_TOL,size=Math.abs(m.radiusError)>SIZE_TOL;return loc&&size?'both':loc?'location':size?'size':'ok';}
  // One record per truth planet: {status, match}; missing planets have no match.
  function disclosedStatuses(){
    const matches=planetMatches(),out=(snapshot?.actual_planets||[]).map(()=>({status:snapshot.planet_match?'missing':'unknown',match:null}));
    for(const m of matches)out[m.index]={status:matchStatus(m),match:m};
    return out;
  }
  function nearestSurface(point,planets){return planets?.map((p,i)=>({planet:p,index:i,distance:Math.hypot(point.x-p.x,point.y-p.y),residual:Math.abs(Math.hypot(point.x-p.x,point.y-p.y)-p.radius)})).sort((a,b)=>a.residual-b.residual)[0]||null;}
  async function simulate(){const d=currentDecision();if(!d.sequence)return;try{setStatus('Simulating…');const query=`id=${captureId}&seq=${d.sequence}&velocity=${q($('velocity').value)}&angle=${q($('angle').value)}&model=${$('model').value}`;const result=await api(`/api/simulate?${query}`);simulations=[{data:result,color:result.model==='actual'?'#ff8d68':'#8ee5a4'}];setStatus(`${result.termination.kind.replaceAll('_',' ')}${result.termination.player_id!==undefined?` · player ${result.termination.player_id}`:''}`);render();}catch(e){setStatus(e.message);}}
  async function compare(){const d=currentDecision();try{setStatus('Comparing with truth map…');const result=await api(`/api/compare?id=${captureId}&seq=${d.sequence}`);simulations=[];
      const recorded=result.recorded_choice, runs=[];const sim=(choice,model,color,label)=>api(`/api/simulate?id=${captureId}&seq=${d.sequence}&velocity=${choice.velocity}&angle=${choice.angle_degrees}&model=${model}`).then(data=>{simulations.push({data,color,label});runs.push({label,termination:data.termination});});
      if(recorded?.velocity){await sim(recorded,'belief','#8ee5a4','Recorded shot, captured belief');await sim(recorded,'actual','#ff8d68','Recorded shot, truth map');}
      const oracle=result.actual_map_choice_current_policy;if(oracle?.velocity)await sim(oracle,'actual','#ffe27a','Current policy, truth map');
      const choiceText=c=>c?.velocity?`v${c.velocity} @ ${c.angle_degrees}° · ${c.reason||'shot'}${c.predicted_victim!=null?` · victim ${c.predicted_victim}`:''}`:'no shot',endText=r=>`${r.termination.kind.replaceAll('_',' ')}${r.termination.player_id!==undefined?` · player ${r.termination.player_id}`:''}`;kv($('comparison'),[['Recorded choice',choiceText(recorded)],['Actual-map choice (current policy)',choiceText(oracle)],...runs.map(r=>[r.label,endText(r)]),...(result.note?[[result.note,null]]:[])]);
      setStatus('Green: belief · orange: recorded shot on actual map · yellow: current policy on actual map');render();
    }catch(e){$('comparison').textContent=e.message;setStatus(e.message);}}
  async function audit(){const d=currentDecision();try{setStatus('Replaying observed paths…');const result=await api(`/api/physics-audit?id=${captureId}&seq=${d.sequence}`);simulations=[{data:{points:result.worst_observed_points},color:'#d7e2ff'},{data:{points:result.worst_rust_points},color:'#ff4da6'}];kv($('comparison'),[['Audited shots',String(result.audited_shots)],['Planets in map',String(result.map_planets)],['Timed samples',String(result.timed_samples)],['Coordinate RMSE',fmt(result.coordinate_rmse)],['Median / p95 / max position error',`${fmt(result.median_position_error)} / ${fmt(result.p95_position_error)} / ${fmt(result.max_position_error)}`],['Worst shot',(w=>w?`event #${w.shot_sequence} · player ${w.player_id} · v${fmt(w.velocity,0)} @ ${fmt(w.angle,1)}° · RMSE ${fmt(w.coordinate_rmse)} · max ${fmt(w.max_position_error)} · Rust: ${String(w.rust_termination?.kind||'—').replaceAll('_',' ')}`:'—')(result.worst_shot)],...(result.note?[[result.note,null]]:[])]);setStatus(`Rust path replay: coordinate RMSE ${fmt(result.coordinate_rmse)} units · worst shot overlaid`);render();}catch(e){$('comparison').textContent=e.message;setStatus(e.message);}}
  $('capture').addEventListener('change',()=>{open(currentView==='sessions'?'game':currentView,$('capture').value);});$('bot').addEventListener('change',()=>{pointCache=null;trendCache=null;updateJumpCount();renderCauseLegend();render();writeUrl(false);renderSeek();renderWatch();});$('refresh').addEventListener('click',()=>{if(currentView==='sessions')window.statsPages?.renderSessions(true);else if(currentView==='game')window.statsPages?.renderGame(Number($('capture').value));else{const keep=position;pendingOpen={seq:keep==='none'?undefined:keep,jump:$('jump').value};loadDecisions($('bot').value);}});for(const id of ['beliefPlanets','actualPlanets','contacts','spawns','flyingShots'])$(id).addEventListener('change',render);$('paths').addEventListener('change',loadSnapshot);$('pathResiduals').addEventListener('change',loadSnapshot);$('simulate').addEventListener('click',simulate);$('compare').addEventListener('click',compare);$('audit').addEventListener('click',audit);window.addEventListener('resize',()=>{if(currentView==='map')drawScrub();});
  // The map's size follows the window, the sidebar and the timeline's height.
  new ResizeObserver(()=>{if(currentView==='map')render();}).observe(canvas);
  let viewportTimer=null;function refreshViewport(){clearTimeout(viewportTimer);viewportTimer=setTimeout(loadSnapshot,120);}
  function zoomAt(factor,px=W/2,py=H/2){const width=Math.max(40,Math.min(W,view.width*factor)),height=width*H/W,cx=view.x+px/W*view.width,cy=view.y+py/H*view.height;view={x:Math.max(0,Math.min(W-width,cx-px/W*width)),y:Math.max(0,Math.min(H-height,cy-py/H*height)),width,height};render();refreshViewport();}
  function resetView(load=true){view={x:0,y:0,width:W,height:H};if(load)loadSnapshot();}
  $('resetView').addEventListener('click',()=>resetView());
  // Wheel zooms about the cursor.
  canvas.addEventListener('wheel',e=>{e.preventDefault();const rect=canvas.getBoundingClientRect();zoomAt(Math.exp(e.deltaY*.0015),(e.clientX-rect.left)/rect.width*W,(e.clientY-rect.top)/rect.height*H);},{passive:false});
  canvas.addEventListener('dblclick',()=>resetView());
  canvas.addEventListener('pointerdown',e=>{panned=false;if(!e.shiftKey&&e.button!==1)return;const rect=canvas.getBoundingClientRect();viewDrag={clientX:e.clientX,clientY:e.clientY,rect,view:{...view}};canvas.setPointerCapture(e.pointerId);});
  canvas.addEventListener('pointermove',e=>{if(!viewDrag)return;const dx=(e.clientX-viewDrag.clientX)/viewDrag.rect.width*viewDrag.view.width,dy=(e.clientY-viewDrag.clientY)/viewDrag.rect.height*viewDrag.view.height;view={...viewDrag.view,x:Math.max(0,Math.min(W-viewDrag.view.width,viewDrag.view.x-dx)),y:Math.max(0,Math.min(H-viewDrag.view.height,viewDrag.view.y-dy))};render();});canvas.addEventListener('pointerup',()=>{if(viewDrag){viewDrag=null;panned=true;refreshViewport();}});
  // ---- Views and routing: Games list, Game stats and the Map inspector, all addressed by the URL ----
  // ?view=sessions | ?view=game&id=N | ?view=map&id=N[&seq=S|event:S][&bot=B][&jump=J]
  function middle(values){const a=values.filter(Number.isFinite).sort((x,y)=>x-y);if(!a.length)return null;const m=a.length>>1;return a.length%2?a[m]:(a[m-1]+a[m])/2;}
  let currentView='sessions',liveWin=Number(localStorage.getItem('liveWindow'))||30000;
  function setView(view){
    currentView=view;$('sessions').hidden=view!=='sessions';$('game').hidden=view!=='game';document.querySelector('main').hidden=view!=='map';
    $('botLabel').style.visibility=view==='map'?'':'hidden';
    for(const b of document.querySelectorAll('.tabs button')){b.setAttribute('aria-current',b.dataset.view===view?'page':'false');b.disabled=b.dataset.view!=='sessions'&&captureId==null&&!$('capture').value;}
    tip.style.display='none';
  }
  function writeUrl(push){
    const p=new URLSearchParams();p.set('view',currentView);
    const id=currentView==='sessions'?null:$('capture').value;if(id)p.set('id',id);
    if(currentView==='map'){if(position!=='none')p.set('seq',position);if($('bot').value!=='all')p.set('bot',$('bot').value);if($('jump').value!=='shots')p.set('jump',$('jump').value);}
    const url=`?${p}`;if(url!==location.search)history[push?'pushState':'replaceState'](null,'',url);
  }
  // Opens a view; for the map, optional {seq, bot, jump} select the point in time, bot filter and jump filter.
  async function open(view,id,opts={},push=true){
    if(id!=null){if(![...$('capture').options].some(o=>o.value===String(id)))await fillCaptureSelect();$('capture').value=String(id);}
    const cid=Number($('capture').value)||null;
    setView(view);
    if(view==='sessions')window.statsPages?.renderSessions();
    if(view==='game'&&cid!=null)window.statsPages?.renderGame(cid);
    if(view==='map'&&cid!=null){
      if(opts.jump)setJump(opts.jump);
      pause();
      if(cid!==captureId||opts.bot!==undefined){pendingOpen=opts;resetView(false);await loadDecisions(opts.bot);}
      else applyOpen(opts);
      if(opts.tab)showTab(opts.tab);
      render();drawScrub();
    }
    writeUrl(push);
  }
  let pendingOpen=null;
  // Applies seq/jump once the timeline is loaded.
  function applyOpen(opts){
    if(!opts)return;if(opts.jump)setJump(opts.jump);
    if(opts.t!=null&&timeline.length){const i=indexAtTime(Number(opts.t));position=positionFor(timeline[i]);loadSnapshot();drawScrub();renderSeek();return;}
    if(opts.seq!=null&&opts.seq!==''){position=String(opts.seq);if(!position.startsWith('event:')&&!decisionAt(Number(position)))position=`event:${opts.seq}`;linkShot();loadSnapshot();drawScrub();}
  }
  function readUrl(){const p=new URLSearchParams(location.search);return {view:p.get('view')||(p.get('id')?'map':'sessions'),id:p.get('id'),opts:{seq:p.get('seq')??undefined,bot:p.get('bot')??undefined,jump:p.get('jump')??undefined}};}
  window.addEventListener('popstate',()=>{const u=readUrl();open(u.view,u.id,u.opts,false);});
  for(const b of document.querySelectorAll('.tabs button'))b.addEventListener('click',()=>open(b.dataset.view,b.dataset.view==='sessions'?null:$('capture').value||null));

  // ---- Shot review: what the recorded belief predicted for the chosen shot versus what happened ----
  let review=null,reviewRequest=0,reviewVisible=new Set(),predictive=new Map(),predictiveHorizon=5;
  const REVIEW_COLORS={observed:'#ffffff',corrected:'#7ee0ff',physical:'#9aa7ff',actual:'#ff8d68'};
  function terminationText(t){
    switch(t?.kind){
      case 'planet_collision':return `planet #${t.planet_index}`;
      case 'player_collision':return `player ${pname(t.player_id)}`;
      case 'battlefield_margin':return 'left the battlefield';
      case 'sample_limit':return 'sample limit';
      default:return '—';
    }
  }
  function outcomeText(o){
    switch(o?.kind){
      case 'player':return `player ${pname(o.player_id)} (${fmt(o.distance,1)} units)`;
      case 'planet':return `${o.source} planet #${o.index} surface`;
      case 'battlefield_margin':return 'left the battlefield';
      case 'sample_limit':return 'sample limit';
      default:return 'free space (unexplained)';
    }
  }
  async function loadReview(repairs=false){
    const request=++reviewRequest,id=captureId,seq=position;
    if(snapshot?.selection_kind!=='decision'){review=null;renderReview();return;}
    if(!repairs){review={loading:true};renderReview();render();}
    try{
      const data=await api(`/api/shot-review?id=${id}&seq=${seq}${repairs?'&repairs=1':''}`);
      if(request!==reviewRequest||id!==captureId||seq!==position)return;
      if(!repairs||!review)reviewVisible=new Set(['observed',...(data.variants||[]).filter(v=>v.as_used||v.key==='actual').map(v=>v.key)]);
      review=data;renderReview();render();
    }catch(e){if(request===reviewRequest){review={error:e.message};renderReview();}}
  }
  function renderReview(){
    const summary=$('reviewSummary'),paths=$('reviewPaths'),note=$('reviewNote'),repairs=$('reviewRepairs');
    paths.replaceChildren();note.textContent='';repairs.replaceChildren();
    if(!review){kv(summary,[['Select a decision to review its shot.',null]]);return;}
    if(review.loading){kv(summary,[['Loading shot review…',null]]);return;}
    if(review.error){kv(summary,[[review.error,null]]);return;}
    const d=review.decision,chosen=d.velocity==null?'no shot chosen':`v${d.velocity} at ${d.angle_degrees}° by player ${pname(d.own_id)}`;
    const predicted=d.velocity==null?'—':`${d.reason||'shot'}${d.predicted_victim!=null?` on player ${d.predicted_victim}`:''} · center miss ${fmt(d.miss_distance)} units`;
    if(!review.shot){kv(summary,[['Chosen shot',chosen],['Predicted',predicted],[review.reason,null]]);return;}
    const s=review.shot;
    kv(summary,[['Chosen shot',chosen],['Predicted by the bot',predicted],['Observed (inferred)',outcomeText(s.outcome)],['Observed path',`events #${s.begin_sequence} → #${s.end_sequence} · ${s.points.length} samples`],...(s.launch_offset>1?[['Launch moved after the decision',`${fmt(s.launch_offset,1)} units`]]:[])]);
    const table=document.createElement('table');table.className='table';
    const row=(cells,cls)=>{const tr=document.createElement('tr');if(cls)tr.className=cls;for(const c of cells){const td=document.createElement(cls==='head'?'th':'td');if(c instanceof Node)td.append(c);else td.textContent=c;tr.append(td);}return tr;};
    const toggle=(key,color)=>{const label=document.createElement('label');label.title='Show on the map';const box=document.createElement('input');box.type='checkbox';box.checked=reviewVisible.has(key);box.addEventListener('change',()=>{box.checked?reviewVisible.add(key):reviewVisible.delete(key);render();});const sw=document.createElement('i');sw.className='dot';sw.style.background=color;sw.style.marginLeft='4px';label.append(box,sw);return label;};
    table.append(row(['','path','RMSE','parts at','ends'],'head'));
    table.append(row([toggle('observed',REVIEW_COLORS.observed),'Observed','—','—',outcomeText(s.outcome)]));
    for(const v of review.variants){
      if(!v.available){const tr=row(['',`${v.label} (not recorded)`,'—','—','—']);tr.classList.add('off');table.append(tr);continue;}
      table.append(row([toggle(v.key,REVIEW_COLORS[v.key]),`${v.label}${v.as_used?' ★':''}`,fmt(v.rmse,1),v.diverges_at==null?'never':`sample ${v.diverges_at}`,terminationText(v.termination)]));
    }
    paths.append(table);
    const div=review.divergence,est=div?.nearest_estimated,act=div?.nearest_disclosed;
    note.textContent=`★ is the model the bot used. RMSE is the per-coordinate path error in world units over the timed samples; a path that stops earlier than the other is held at its last point, so an early stop counts as error. “parts at” is the first sample more than 10 units from the observed path. ${div?`The model used leaves the path at (${fmt(div.point.x,0)}, ${fmt(div.point.y,0)}); the nearest estimated planet is #${est?.index} (${fmt(est?.gap,0)} from its surface)${act?`, the nearest truth planet #${act.index} (${fmt(act.gap,0)})`:''}. Distance is not cause: a far planet can bend a path.`:''}`;
    if(snapshot?.actual_planets){
      if(review.repairs?.rows){
        const r=review.repairs,t=document.createElement('table');t.className='table';
        t.append(row(['truth planet','change','RMSE after','improves by'],'head'));
        const status=disclosedStatuses();
        for(const x of r.rows.slice(0,8))t.append(row([`#${x.disclosed_index} (${STATUS_LABEL[status[x.disclosed_index]?.status]||'—'})`,x.kind==='add_missing'?'add to belief':`correct estimate #${x.estimated_index}`,fmt(x.rmse,1),sgn(x.improvement)]));
        const n=document.createElement('div');n.className='note';n.textContent=`Baseline RMSE ${fmt(r.baseline_rmse,1)}; correcting every listed planet at once gives ${fmt(r.all_repaired_rmse,1)}. ${r.note}`;
        repairs.append(t,n);
      }else if(review.repairs?.error){repairs.textContent=review.repairs.error;}
      else{const b=document.createElement('button');b.textContent='Test repairs with the truth map';b.title='Change one planet of the belief to the truth one, re-simulate, and rank by how much the path improves';b.addEventListener('click',()=>{b.disabled=true;b.textContent='Simulating…';loadReview(true);});repairs.append(b);}
    }
  }
  function drawReview(px){
    if(!review?.shot||snapshot?.selection_kind!=='decision'||String(review.decision.sequence)!==position)return;
    const line=(points,color,width,dash)=>{if(!points?.length)return;ctx.beginPath();ctx.moveTo(points[0].x,points[0].y);for(const p of points)ctx.lineTo(p.x,p.y);ctx.strokeStyle=color;ctx.lineWidth=width*px;ctx.setLineDash(dash.map(d=>d*px));ctx.stroke();ctx.setLineDash([]);};
    for(const v of review.variants)if(v.available&&reviewVisible.has(v.key))line(v.points,REVIEW_COLORS[v.key],v.as_used?3:2,[7,5]);
    // The decision's own shot: bold, on top of every other path.
    if(reviewVisible.has('observed')){line(review.shot.points,'#080d13',5.5,[]);line(review.shot.points,REVIEW_COLORS.observed,3,[]);}
    const div=review.divergence;if(div&&reviewVisible.has((review.variants.find(v=>v.as_used)||{}).key)){ctx.beginPath();ctx.arc(div.point.x,div.point.y,9*px,0,Math.PI*2);ctx.strokeStyle='#ffe27a';ctx.lineWidth=2.5*px;ctx.stroke();}
  }
  // ---- Degradation experiment: damage the truth map, let the policy choose, fly the shot on the truth ----
  let degrade=null,degradeRequest=0;
  async function runDegrade(){
    const request=++degradeRequest,id=captureId,seq=position,kind=$('degradeKind').value;
    degrade={loading:true};renderDegrade();
    try{
      const data=await api(`/api/degrade?id=${id}&seq=${seq}&kind=${kind}`);
      if(request!==degradeRequest||id!==captureId||seq!==position)return;
      degrade={...data,selected:null};render();
    }catch(e){if(request===degradeRequest){degrade={error:e.message};renderDegrade();}}
  }
  function renderDegrade(){
    const panel=$('degradePanel'),out=$('degradeResult');
    panel.hidden=!(snapshot?.selection_kind==='decision'&&snapshot.actual_planets);
    out.replaceChildren();$('degradeRun').disabled=Boolean(degrade?.loading)||String(snapshot?.sequence)!==position;
    if(!degrade)return;
    if(degrade.loading){out.textContent='Running the policy on each damaged map…';return;}
    if(degrade.error){out.textContent=degrade.error;return;}
    const rows=degrade.rows,damaged=rows.slice(1).filter(r=>!r.error);
    const claimedHit=damaged.filter(r=>r.claimed?.predicted_hit).length,reallyHit=damaged.filter(r=>r.real?.hit_player!=null).length,perfectStillHits=damaged.filter(r=>r.perfect_shot_on_damaged_map?.hit).length;
    const summary=document.createElement('div');summary.className='note';
    summary.textContent=`${damaged.length} damaged maps: the bot claimed a hit on ${claimedHit} and really hit a player on ${reallyHit}; the perfect-information shot would still hit on ${perfectStillHits}.`;
    const table=document.createElement('table');table.className='table';
    const row=(cells,cls,onclick)=>{const tr=document.createElement('tr');if(cls)tr.className=cls;for(const c of cells){const td=document.createElement(cls==='head'?'th':'td');td.textContent=c;tr.append(td);}if(onclick)tr.addEventListener('click',onclick);return tr;};
    table.append(row(['damage','perfect shot if map were real','bot chose (on damaged map)','on the true map'],'head'));
    rows.forEach((r,i)=>{
      if(r.error){table.append(row([r.label,r.error,'','']));return;}
      const f=r.perfect_shot_on_damaged_map,c=r.claimed,re=r.real;
      const fixed=f.hit?'still hits':`closest approach ${fmt(f.closest_approach,1)}`;
      const chose=!c?'no shot':`${c.reason} v${c.velocity}@${c.angle_degrees}°${c.predicted_victim!=null?` → ${c.predicted_victim}`:''}`;
      const real=!re?'—':re.hit_intended?'hits':re.hit_player!=null?`hits player ${pname(re.hit_player)}${c?.predicted_victim==null?' (the bot expected no hit)':' (not the intended target)'}`:`${re.closest_approach==null?'no target':`closest approach ${fmt(re.closest_approach,1)}`} (${terminationText(re.termination)})`;
      table.append(row([r.label,fixed,chose,real],`row${degrade.selected===i?' pinned':''}`,()=>{degrade.selected=i;renderDegrade();render();}));
    });
    const note=document.createElement('div');note.className='note';note.textContent=`${degrade.note} Distances are center to center (a player's radius is 4). Click a row to draw it: orange dashed is the path the bot expected, blue is what happens on the true map.`;
    out.append(summary,table,note);
  }
  function drawDegrade(px){
    const r=degrade?.rows?.[degrade.selected];if(!r?.claimed||snapshot?.selection_kind!=='decision')return;
    const line=(points,color,dash)=>{if(!points?.length)return;ctx.beginPath();ctx.moveTo(points[0].x,points[0].y);for(const p of points)ctx.lineTo(p.x,p.y);ctx.strokeStyle=color;ctx.lineWidth=3*px;ctx.setLineDash(dash.map(d=>d*px));ctx.stroke();ctx.setLineDash([]);};
    line(r.claimed_points,'#ffb45c',[7,5]);line(r.real_points,'#6ec8ff',[]);
  }
  $('degradeRun').addEventListener('click',runDegrade);
  // Held-out belief quality: each decision's belief scored on the next observed shots (needs no truth map).
  async function loadPredictive(){
    const id=captureId;predictive=new Map();
    try{const data=await api(`/api/predictive?id=${id}`);if(id!==captureId)return;predictive=new Map(data.decisions.map(d=>[d.sequence,d]));predictiveHorizon=data.horizon_shots;const v=[...predictive.values()].map(p=>p.median_rmse).filter(Number.isFinite).sort((a,b)=>a-b);worstThreshold=v.length?v[Math.floor(v.length*.95)]:Infinity;updateJumpCount();if(snapshot)render();}catch(e){/* the strip simply lacks the line */}
  }
  function predictiveRows(){
    const p=predictive.get(selected());if(!p)return [];
    const why={no_belief:'no belief recorded yet',no_later_shots:'no observed shots after this decision in the same map epoch',model_unavailable:'the model this decision used is not recorded',too_short_to_score:'observed shots too short to score'};
    return [[`Next ${predictiveHorizon} observed shots`,p.status==='scored'?`median path error ${fmt(p.median_rmse,1)} · worst ${fmt(p.max_rmse,1)} (${p.shots} shots)`:(why[p.status]||'unavailable')]];
  }


  // ---- Layers: Gravity, Uncertainty and Error are self-contained modes; the client derives every vector from the per-sample fields ----
  function syncLayerButtons(){
    const hasOracle=Boolean(snapshot?.actual_planets),shown=shownLayer();
    const missing={
      uncertainty:snapshot?.field_grid?.sigma?null:covarianceNote()||'no covariance in this snapshot',
      fog:snapshot?.fog_grid?null:'no belief recorded at this point',
      error:hasOracle?null:'needs a truth map; this capture has none at this point'};
    for(const b of document.querySelectorAll('.layer')){
      const name=b.dataset.layer;if(b.dataset.help===undefined)b.dataset.help=b.title;
      b.classList.toggle('active',name===shown);b.classList.toggle('unavailable',Boolean(missing[name]));
      b.title=missing[name]?`Unavailable: ${missing[name]}`:snapshot?.field_grid?.carried?.[name]?`${b.dataset.help} (showing decision #${snapshot.field_grid.carried[name]}: the current decision has none)`:b.dataset.help;
    }
    $('errorLayer').disabled=!hasOracle;
    $('actualPlanetsLabel').style.visibility=$('actualLegend').style.visibility=hasOracle?'':'hidden';
  }
  for(const b of document.querySelectorAll('.layer'))b.addEventListener('click',()=>{layer=b.dataset.layer;render();});
  syncLayerButtons();
  // ---- Time navigation: one time-proportional scrubber over the capture ----
  // The x axis is wall time since the capture's first event (so quiet stretches look quiet and bursts are dense);
  // rows are switchable and each has its own axis. Map resets are red lines across all rows, matches of the "Jump to"
  // filter yellow marks along the top, the end card a grey band. Click or drag to seek; ▶ plays from the head.
  const scrub=$('scrub'),scrubCtx=scrub.getContext('2d'),PAD_L=46,PAD_R=8;
  const ROWS=[
    {key:'shots',label:'shots',h:34,on:true,help:'Every deliberate launch of the bot filter\'s bots (all ours under “All bots”): a bar from launch to end coloured by its outcome (click one to open it); light grey: other players'},
    {key:'kills',label:'kills',h:18,on:true,help:'▲ a kill by the bot filter (all our bots when “All bots”), ▼ its death, grey: other kills'},
    {key:'phases',label:'between shots',h:30,on:true,help:'What each bot of the bot filter was doing, one band per bot: '+Object.values(SH.PHASES).map(p=>p[0]).join(', ')+' (hover for the phase)'},
    {key:'accuracy',label:'accuracy',h:34,on:true,help:'Hits / shots resolved in the trailing window (chosen in the sidebar), one line per bot of the bot filter'},
    {key:'energy',label:'energy',h:34,on:true,help:'Modelled energy of the bot filter\'s bots, averaged over the trailing window'},
    {key:'causes',label:'causes',h:16,on:false,help:'Post-mortem cause of each decision (legend below; click a legend item to step through it)'},
    {key:'planets',label:'planets',h:34,on:true,help:'Estimated planets and, with a truth map, missing truth planets at each decision'},
    {key:'prediction',label:'prediction error',h:34,on:false,help:'Each belief scored on the next observed shots (median path error, log axis); needs no truth map'},
    {key:'decisions',label:'decisions',h:12,on:false,help:'One tick per decision, coloured by bot'},
    {key:'lag',label:'lag / σ',h:12,on:false,help:'Belief lag (pink: one path behind dim, two or more bright) and fit covariance (gold: recorded, dim: not computed yet)'},
    {key:'work',label:'estimator time',h:32,on:false,help:'Phase wall time of the estimator update behind each belief (sqrt height; red cap: a part exceeded its ceiling, orange: time cut)'},
    {key:'info',label:'information',h:40,on:false,help:'What each path taught in bits (green: planet found, blue: space ruled out) and the location entropy left (white)'}];
  const rowOn=Object.assign(Object.fromEntries(ROWS.map(r=>[r.key,r.on])),JSON.parse(localStorage.getItem('timelineRows3')||'{}'));
  function renderRowToggles(){const box=$('rowToggles');box.replaceChildren();for(const r of ROWS){const l=document.createElement('label');l.title=r.help;const c=document.createElement('input');c.type='checkbox';c.checked=rowOn[r.key];c.addEventListener('change',()=>{rowOn[r.key]=c.checked;localStorage.setItem('timelineRows3',JSON.stringify(rowOn));renderCauseLegend();drawScrub();});l.append(c,r.label);box.append(l);}}
  renderRowToggles();
  let scrubDrag=false,timelineIndex=new Map(),pointCache=null,jumpSet=new Set(),jumpList=[],killsLoaded=false,gameStats=null,tl0=0,tl1=1,tView=null;
  const decisionAt=seq=>decisionIndex.get(seq);
  const botVisible=d=>$('bot').value==='all'||d?.bot_name===$('bot').value;
  const positionFor=item=>item.kind==='decision'&&decisionAt(item.sequence)?String(item.sequence):`event:${item.sequence}`;
  // Player ids the kill row and the kill/death jumps follow: the bot filter's bot, or every bot of ours.
  function focusIds(){const bot=$('bot').value;const ids=[...botNames].filter(([,n])=>bot==='all'||n===bot).map(([id])=>id);return new Set(ids.length?ids:(gameStats?.players||[]).filter(p=>p.ours).map(p=>String(p.id)));}
  function headIndex(){
    if(position==='none')return timeline.length-1;
    const seq=Number(position.replace('event:',''));
    return timelineIndex.get(seq)??-1;
  }
  // Time axis: wall ms of each timeline item; the scrubber shows [tv0, tv1] (zoomable with the wheel).
  const itemT=i=>timeline[i]?.timestamp_unix_ms??tl0;
  const tvRange=()=>tView||[tl0,tl1];
  const tX=(t,w)=>{const [a,b]=tvRange();return PAD_L+(t-a)/Math.max(1,b-a)*(w-PAD_L-PAD_R);};
  const scrubX=(i,w)=>tX(itemT(i),w);
  // The last timeline item at or before wall time t.
  function indexAtTime(t){let lo=0,hi=timeline.length;while(lo<hi){const m=(lo+hi)>>1;if(itemT(m)<=t)lo=m+1;else hi=m;}return Math.max(0,lo-1);}
  function timeAtX(clientX){const rect=scrub.getBoundingClientRect(),[a,b]=tvRange();return a+(clientX-rect.left-PAD_L)/(rect.width-PAD_L-PAD_R)*(b-a);}
  function scrubIndexAt(clientX){return indexAtTime(timeAtX(clientX));}
  const headTime=()=>{if(playing)return playing.t;const h=headIndex();return h>=0?itemT(h):tl1;};
  // `follow`: the shot of the decision landed on becomes the selected one (stepping and picking, not scrubbing).
  function goto(target,follow=false){
    endLoop();
    position=target==='none'?'none':positionFor(timeline[target]);if(follow){linkShot(true);showTab('shot');}
    drawHead();if(snapshot)drawMap();refreshViewport();writeUrl(false);renderSeek();
  }
  // A repeated decision with the same aim also matches the launch; only the latest one before it fired it.
  const shotOf=seq=>{const begin=postmortems.get(seq)?.begin_sequence;return pmByBegin.get(begin)?.sequence===seq?shotByBegin.get(begin):undefined;};
  // Selects the shot the position names: a decision's own shot, or the launch or end an event records.
  function linkShot(force=false){
    if(position==='none'){if(force)shotSel=null;renderShotPane();return;}
    const seq=Number(position.replace('event:','')),shot=position.startsWith('event:')?shotByBegin.get(seq)||shotByFin.get(seq):shotOf(seq);
    if(shot||force){shotSel=shot||null;if(shot)showTab('shot');}renderShotPane();
  }
  // Opens a shot at the decision that fired it (or at its launch).
  function selectShot(shot){const again=loop&&playing;pause();const pm=pmByBegin.get(shot[S.begin]),i=timelineIndex.get(pm?.sequence??shot[S.begin]);shotSel=shot;if(i!==undefined)goto(i);showTab('shot');renderShotPane();if(again)replayShot();}
  function stepEvent(dir){if(!timeline.length)return;const i=headIndex()+dir;if(i>=0&&i<timeline.length)goto(i);}
  function stepTime(dms){if(!timeline.length)return;goto(indexAtTime(headTime()+dms));}
  // Shift+arrows and ⏮/⏭ step to the next timeline item matching the "Jump to" filter; from the latest state ⏭ starts at the first match.
  function stepDecision(dir){
    if(!jumpList.length)return;if(position==='none'&&dir>0){goto(jumpList[0],true);return;}const h=headIndex();
    let lo=0,hi=jumpList.length;while(lo<hi){const m=(lo+hi)>>1;if(jumpList[m]<=h)lo=m+1;else hi=m;}
    const k=dir>0?lo:(jumpList[lo-1]===h?lo-2:lo-1);if(k>=0&&k<jumpList.length)goto(jumpList[k],true);
  }
  const causeKey=r=>r.class==='map_error'?`map_error:${r.cause?.kind||'?'}`:r.class;
  let worstThreshold=Infinity;
  function jumpMatches(item){
    const j=$('jump').value;
    if(j==='kills'||j==='deaths'){if(item.kind!=='shot_fin')return false;const k=killsByFin.get(item.sequence);if(!k)return false;const f=focusIds();return j==='kills'?f.has(String(k[1]))&&k[1]!==k[2]:f.has(String(k[2]));}
    if(item.kind!=='decision')return false;const d=decisionAt(item.sequence);if(!d||!botVisible(d))return false;
    if(j==='all')return true;if(j==='waits')return postmortems.get(item.sequence)?.class==='wait';
    if(j==='shots'||j==='hits'||j==='misses'||j==='lost'||j.startsWith('out:')){const shot=shotOf(item.sequence);return Boolean(shot)&&shotMatches(shot);}
    if(j==='worst')return predictive.get(item.sequence)?.median_rmse>=worstThreshold;
    const r=postmortems.get(item.sequence);if(!r)return false;
    if(j.startsWith('class:'))return causeKey(r)===j.slice(6);
    return false;
  }
  const pmOf=shot=>pmByBegin.get(shot[S.begin]),outcomeOf=shot=>SH.outcome(shot,pmOf(shot));
  // Whether a shot belongs to the "Jump to" filter; filters that are not about shots keep all of them.
  function shotMatches(shot){
    const j=$('jump').value,key=outcomeOf(shot).key,ended=shot[S.fin]!=null;
    if(j==='hits'||j==='kills')return key==='hit';if(j==='misses')return ended&&key!=='hit';if(j==='lost')return !ended;if(j==='deaths')return key==='died';
    if(j.startsWith('out:')){const [want,known]=j.slice(4).split(':');return key===want&&(!known||SH.foresight(shot,pmOf(shot),gameStats)?.key===known);}if(j.startsWith('class:')){const r=pmByBegin.get(shot[S.begin]);return Boolean(r)&&causeKey(r)===j.slice(6);}return true;
  }
  $('jumpOutcomes').append(...SH.OUTCOMES.filter(o=>o.key!=='hit'&&o.key!=='other').flatMap(o=>[new Option(o.label,`out:${o.key}`),...(o.key==='died'||o.key==='target_gone'?Object.entries(SH.FORESIGHT).map(([k,[label]])=>new Option(`${o.label}: ${label}`,`out:${o.key}:${k}`)):[])]));
  function updateJumpCount(){
    jumpList=[];timeline.forEach((item,i)=>{if(jumpMatches(item))jumpList.push(i);});jumpSet=new Set(jumpList);
    const j=$('jump').value,needs=j==='kills'||j==='deaths'?killsLoaded:j==='all'||j==='worst'?true:postmortems.size>0&&killsLoaded;
    $('jumpCount').textContent=timeline.length?(needs?`${jumpList.length} match${jumpList.length===1?'':'es'}`:'loading…'):'';
    drawScrub();renderShotPane();
  }
  function setJump(value){
    const select=$('jump');if(![...select.options].some(o=>o.value===value)){if(!value.startsWith('class:'))return;const [cls,kind]=value.slice(6).split(':');select.append(new Option(`cause: ${kind?`map error, ${(MAP_ERROR_KINDS[kind]||kind).replace('a planet ','planet ')}`:(CAUSES[cls]||CAUSES.unknown).label}`,value));}
    select.value=value;updateJumpCount();
  }
  $('jump').addEventListener('change',()=>{updateJumpCount();writeUrl(false);});
  function scrubPoints(){
    const key=`${captureId}|${timeline.length}|${decisions.length}|${$('bot').value}`;if(pointCache?.key===key)return pointCache.points;
    const points=[];timeline.forEach((item,i)=>{if(item.kind!=='decision')return;const d=decisionAt(item.sequence);if(d&&botVisible(d))points.push({item,i,d});});
    pointCache={key,points};return points;
  }
  const SP=()=>window.statsPages;
  // One line per focus bot over the game; `top` fixes the axis (null: fits the values).
  function botLines(c,w,[top,bot],u,max,name,series,show){
    if(!gameStats){c.fillStyle='#6e7d91';c.fillText('loading…',PAD_L+4,bot-4);return;}
    const dur=gameStats.duration_ms,step=Math.max(500,dur/300),lines=[...focusIds()].map(id=>[id,series(id,dur,step)]),m=max??Math.max(1,...lines.flatMap(([,p])=>p.map(q=>q[1]??0))),y=v=>bot-2-v/m*(bot-top-5);
    u.axisLabel(show(m),top+5);u.axisLabel(name,bot-6);
    for(const [id,p] of lines){c.strokeStyle=colors[Number(id)%colors.length];c.lineWidth=1.4;c.beginPath();let pen=false;for(const [t,v] of p){if(v==null){pen=false;continue;}const x=tX(gameStats.started_at_unix_ms+t,w);pen?c.lineTo(x,y(v)):c.moveTo(x,y(v));pen=true;}c.stroke();}
  }
  let phaseCache=null,momentCache=null;
  // Per bot of the bot filter: [{id, list: phases}].
  function phaseRows(){
    const ids=[...focusIds()].map(Number),key=ids.join();if(phaseCache?.key===key&&phaseCache.stats===gameStats&&phaseCache.pm===postmortems)return phaseCache.rows;
    const all=[...postmortems.values()],rows=ids.map(id=>({id,list:SH.phases(gameStats,all,id)}));phaseCache={key,stats:gameStats,pm:postmortems,rows};return rows;
  }
  let scrubShots=[];
  const ROW_DRAW={
    shots(c,w,[top,bot],points,u){
      u.axisLabel('shots',(top+bot)/2);const s=gameStats;if(!s?.shots){c.fillStyle='#6e7d91';c.fillText(killsLoaded?'no shots':'loading…',PAD_L+4,bot-4);return;}
      const f=focusIds(),t0=s.started_at_unix_ms,mine=[],other=[];
      for(const x of s.shots)(f.has(String(x[S.player]))?mine:other).push(x);
      const [a,b]=tvRange();
      // Others: a faint density strip at the bottom.
      c.fillStyle='#ffffff14';for(const x of other){const t=t0+x[S.launch];if(t<a||t>b)continue;c.fillRect(tX(t,w)-.5,bot-4,1,3);}
      scrubShots=[];const packed=SP().packRows(mine,6),rowH=Math.max(2,Math.floor((bot-top-7)/Math.max(1,packed.count)));
      mine.forEach((x,i)=>{const ta=t0+x[S.launch],tb=t0+(x[S.end]??x[S.launch]);if(tb<a||ta>b)return;const x0=tX(ta,w),x1=Math.max(x0+1.5,tX(tb,w)),y=top+2+packed.rows[i]*rowH;c.fillStyle=outcomeOf(x).color;c.globalAlpha=x[S.fate]<SP().ENDED?.95:.75;scrubShots.push({x0,x1,y,h:rowH,shot:x});c.fillRect(x0,y,x1-x0,Math.max(1,rowH-1));c.globalAlpha=1;});
    },
    phases(c,w,[top,bot],points,u){
      u.axisLabel('doing',(top+bot)/2);if(!gameStats||!postmortems.size){c.fillStyle='#6e7d91';c.fillText(pmLoaded&&killsLoaded?'no decisions recorded':'loading…',PAD_L+4,bot-4);return;}
      const rows=phaseRows(),h=(bot-top-2)/Math.max(1,rows.length),t0=gameStats.started_at_unix_ms;
      rows.forEach(({list},i)=>{for(const [a,b,k] of list){const x0=tX(t0+a,w),x1=tX(t0+b,w);if(x1<PAD_L||x0>w-PAD_R)continue;c.fillStyle=SH.PHASES[k][1];c.fillRect(x0,top+1+i*h,Math.max(.6,x1-x0),Math.max(1,h-1));}});
    },
    planets(c,w,[top,bot],points,u){
      const withTruth=points.filter(p=>p.d.accuracy);let max=1;for(const p of points)max=Math.max(max,p.d.map_planets||0,p.d.accuracy?.actual_planets||0);
      const y=v=>bot-2-v/max*(bot-top-14);u.title(top,[['planets: estimated','#ffc45b'],...(withTruth.length?[['missing truth','#ff4d6a']]:[])]);u.axisLabel(String(max),y(max));u.axisLabel('0',y(0));
      u.series(points,p=>p.d.map_planets||0,y,'#ffc45b',true);if(withTruth.length)u.series(withTruth,p=>p.d.accuracy.missing_planets,y,'#ff4d6a',true);
    },
    prediction(c,w,[top,bot],points,u){
      const scored=points.filter(p=>predictive.get(p.d.sequence)?.median_rmse>0),pv=p=>predictive.get(p.d.sequence).median_rmse;
      u.title(top,[[`next-${predictiveHorizon}-shot median path error (log)`,'#7de3a1']]);
      if(!scored.length){c.fillStyle='#6e7d91';c.fillText(predictive.size?'no scored decisions':'loading…',PAD_L+4,bot-4);return;}
      let mn=Infinity,mx=0;for(const p of scored){const v=pv(p);mn=Math.min(mn,v);mx=Math.max(mx,v);}
      const lo=Math.floor(Math.log10(mn)),hi=Math.max(lo+1,Math.ceil(Math.log10(mx))),y=v=>bot-2-(Math.log10(v)-lo)/(hi-lo)*(bot-top-14);
      for(let k=lo;k<=hi;k++){const yy=y(10**k);c.strokeStyle='#1c2735';c.lineWidth=1;c.beginPath();c.moveTo(PAD_L,yy);c.lineTo(w-PAD_R,yy);c.stroke();if(k===lo||k===hi)u.axisLabel(10**k>=1000?`${10**(k-3)}k`:String(10**k),yy);}
      u.series(scored,pv,y,'#7de3a1',false);
    },
    accuracy(c,w,box,points,u){botLines(c,w,box,u,1,'acc',(id,dur,step)=>SH.rollingAccuracy(gameStats.shots.filter(x=>x[S.player]===Number(id)),dur,liveWin,step),v=>`${Math.round(100*v)}%`);},
    energy(c,w,box,points,u){botLines(c,w,box,u,null,'energy',(id,dur,step)=>SH.rollingEnergy(gameStats.energy,[id],dur,liveWin,step),v=>String(Math.round(v)));},
    kills(c,w,[top,bot],points,u){
      u.axisLabel('kills',(top+bot)/2);
      if(!gameKills.length){c.fillStyle='#6e7d91';c.fillText(killsLoaded?'no kills inferred':'loading…',PAD_L+4,bot-4);return;}
      const f=focusIds(),mid=(top+bot)/2,t0=gameStats?.started_at_unix_ms??tl0;
      for(const k of gameKills){const x=tX(t0+k[0],w),killer=String(k[1]),victim=String(k[2]);
        if(f.has(killer)&&killer!==victim){c.fillStyle='#7de3a1';c.beginPath();c.moveTo(x,top+1);c.lineTo(x+3,mid-.5);c.lineTo(x-3,mid-.5);c.fill();}
        else if(f.has(victim)){c.fillStyle=killer===victim?'#ff9dcf':'#ff4d6a';c.beginPath();c.moveTo(x,bot-1);c.lineTo(x+3,mid+.5);c.lineTo(x-3,mid+.5);c.fill();}
        else{c.fillStyle='#3a4a60';c.fillRect(x-.5,mid-1,1.2,2);}}
    },
    causes(c,w,[top,bot],points,u){drawCauses(c,w,points,(top+bot)/2,u);},
    decisions(c,w,[top,bot],points,u){u.axisLabel('dec',(top+bot)/2);const bots=[...new Set(decisions.map(d=>d.bot_name))];for(const p of points){c.fillStyle=colors[Math.max(0,bots.indexOf(p.d.bot_name))%colors.length];c.fillRect(scrubX(p.i,w)-.6,top+1,1.2,bot-top-2);}},
    lag(c,w,[top,bot],points,u){
      u.axisLabel('lag σ',(top+bot)/2);const m=(top+bot)/2;
      for(const p of points){const d=p.d,x=scrubX(p.i,w),lag=d.lag?.paths;c.fillStyle=lag>=2?'#ff5cc8':lag===1?'#8a3a76':'#1c2735';c.fillRect(x-1,top+1,2,m-top-1);c.fillStyle=d.covariance?'#e8b84a':d.covariance_reason==='not_computed'?'#8a6d2a':'#1c2735';c.fillRect(x-1,m+1,2,bot-m-2);}
    },
    work(c,w,[top,bot],points,u){
      u.axisLabel('update',(top+bot)/2);let maxPhase=1e-9;for(const p of points)maxPhase=Math.max(maxPhase,p.d.update?.phase_ms||0);const workH=bot-top-4;
      for(const p of points){const d=p.d,x=scrubX(p.i,w),up=d.update;if(!up?.phase_ms)continue;const height=Math.sqrt(up.phase_ms/maxPhase)*workH;let y=bot;
        for(const part of up.parts){if(!part.phase||!(part.total_ms>0))continue;const h=height*part.total_ms/up.phase_ms;c.fillStyle=PART_COLORS[part.part]||'#8799af';c.fillRect(x-1,y-h,2,h);y-=h;}
        if(up.violations?.length||d.search_state==='time_budget'){c.fillStyle=up.violations?.length?'#ff2d55':'#ff9d4d';c.fillRect(x-1.5,y-3,3,3);}}
    },
    info(c,w,[top,bot],points,u){
      u.title(top,[['bits per path: ','#7d8ea5'],['planet found','#2fbf8f'],['space ruled out','#4f8fe8'],['bits left','#e7edf6']]);
      if(!fogTimeline.size){c.fillStyle='#6e7d91';c.fillText('no paths',PAD_L+4,bot-4);return;}
      const base=bot-6,hgt=bot-top-18,bh=b=>Math.sqrt(Math.min(1,Math.abs(b)/40))*hgt;u.axisLabel('40 b',base-hgt);u.axisLabel('0',base);
      for(const [seq,p] of fogTimeline){const i=timelineIndex.get(seq);if(i===undefined)continue;const x=scrubX(i,w);let y=base;
        for(const [key,b] of [['ruled_out',p.ruled_out_bits],['found',p.found_bits]]){if(!(b>0))continue;const hh=Math.max(1,bh(b));c.fillStyle=INFO_COLORS[key];c.fillRect(x-1,y-hh,2.5,hh);y-=hh;}
        if(p.bits<0){c.fillStyle='#ff6b6b';c.fillRect(x-1,base,2.5,Math.min(5,1+bh(p.bits)));}}
      for(const e of fogEpochs){const max=Math.max(1,e.start_entropy_bits),yE=v=>base-v/max*hgt;c.strokeStyle='#e7edf6';c.lineWidth=1;c.beginPath();let pen=false;
        const i0=timelineIndex.get(e.paths[0]?.sequence);if(i0!==undefined){c.moveTo(scrubX(i0,w)-2,yE(e.start_entropy_bits));pen=true;}
        for(const p of e.paths){const i=timelineIndex.get(p.sequence);if(i===undefined)continue;const x=scrubX(i,w),y=yE(p.entropy_bits);pen?c.lineTo(x,y):c.moveTo(x,y);pen=true;}c.stroke();}
    },
  };
  let hoverT=null;const scrubBase=document.createElement('canvas');
  function drawScrub(){
    const rows=ROWS.filter(r=>rowOn[r.key]),height=24+rows.reduce((s,r)=>s+r.h+5,0);scrub.style.height=`${height}px`;document.documentElement.style.setProperty('--scrub',`${height}px`);
    const dpr=window.devicePixelRatio||1,w=scrub.getBoundingClientRect().width;if(!w)return;
    scrub.width=Math.round(w*dpr);scrub.height=Math.round(height*dpr);
    const c=scrubCtx;c.setTransform(dpr,0,0,dpr,0,0);c.fillStyle='#080d13';c.fillRect(0,0,w,height);
    if(!timeline.length){c.fillStyle='#8799af';c.font='12px system-ui';c.fillText('Loading timeline…',PAD_L,height/2);return;}
    const points=scrubPoints(),labels=[];c.font='10px ui-monospace,monospace';
    const u={
      title:(top,parts)=>{let x=PAD_L+4;for(const [text,color] of parts){c.fillStyle=color;c.fillText(text,x,top+10);x+=c.measureText(text).width+10;}},
      axisLabel:(text,y)=>labels.push([text,y+3]),
      series:(list,value,y,color,steps)=>{c.strokeStyle=color;c.lineWidth=1.5;c.beginPath();let pen=false,last=null;for(const p of list){const v=value(p);if(!Number.isFinite(v)){pen=false;continue;}const x=scrubX(p.i,w),yy=y(v);if(pen&&steps)c.lineTo(x,last);pen?c.lineTo(x,yy):c.moveTo(x,yy);pen=true;last=yy;}c.stroke();},
    };
    c.save();c.beginPath();c.rect(PAD_L-1,0,w-PAD_L-PAD_R+2,height);c.clip();
    let y=7;
    for(const r of rows){c.fillStyle='#0d1520';c.fillRect(PAD_L,y,w-PAD_L-PAD_R,r.h);ROW_DRAW[r.key](c,w,[y,y+r.h],points,u);y+=r.h+5;}
    if(gameStats?.end_card_ms!=null){const x=tX(gameStats.started_at_unix_ms+gameStats.end_card_ms,w);c.fillStyle='#ffffff0d';c.fillRect(x,0,w-x,height-16);c.fillStyle='#8799af';c.fillText('end card',Math.min(x+3,w-PAD_R-c.measureText('end card').width-2),height-19);}
    c.globalAlpha=.7;c.strokeStyle='#ff6b6b';c.lineWidth=1.5;for(let i=0;i<timeline.length;i++)if(timeline[i].kind==='planets'){const x=scrubX(i,w);c.beginPath();c.moveTo(x,0);c.lineTo(x,height-16);c.stroke();}c.globalAlpha=1;
    if(!['all','shots'].includes($('jump').value)){c.fillStyle='#ffe27a';for(const i of jumpList)c.fillRect(scrubX(i,w)-.75,0,1.5,5);}
    c.restore();
    c.fillStyle='#7d8ea5';c.textAlign='right';for(const [text,ly] of labels)c.fillText(text,PAD_L-4,ly);c.textAlign='left';
    // Time axis: game clock since the capture's first event.
    const [a,b]=tvRange(),span=b-a,stepS=[1,2,5,10,15,30,60,120,300,600].find(s=>s*1000*8>=span)||900;
    c.fillStyle='#7d8ea5';c.textAlign='center';for(let t=Math.ceil((a-tl0)/1000/stepS)*stepS;t*1000+tl0<=b;t+=stepS){const x=tX(tl0+t*1000,w);c.fillRect(x,height-15,1,3);c.fillText(window.statsPages?SP().clockT(t*1000).replace(/\.0$/,''):String(t),x,height-4);}c.textAlign='left';
    if(tView){c.fillStyle='#ffe27a';c.fillText('zoomed · double-click to reset',PAD_L+4,height-4);}
    scrubBase.width=scrub.width;scrubBase.height=scrub.height;scrubBase.getContext('2d').drawImage(scrub,0,0);drawHead();
  }
  // The head, the hover line and the selected shot over the unchanged timeline (all that playback and scrubbing move).
  function drawHead(){
    if(!timeline.length||!scrubBase.width)return;const c=scrubCtx,dpr=window.devicePixelRatio||1,w=scrub.width/dpr,height=scrub.height/dpr;
    c.setTransform(1,0,0,1,0,0);c.drawImage(scrubBase,0,0);c.setTransform(dpr,0,0,dpr,0,0);
    const line=(t,color,width)=>{const x=tX(t,w);if(x<PAD_L-1||x>w-PAD_R+1)return null;c.strokeStyle=color;c.lineWidth=width;c.beginPath();c.moveTo(x,0);c.lineTo(x,height-16);c.stroke();return x;};
    if(loop){const a=Math.max(PAD_L,tX(loop.a,w)),b=Math.min(w-PAD_R,Math.max(tX(loop.b,w),tX(loop.a,w)+2));if(b>a){c.fillStyle='#ffe27a26';c.fillRect(a,0,b-a,height-16);c.fillStyle='#ffe27a';c.fillRect(a,height-18,b-a,2);}}
    const bar=shotSel&&rowOn.shots&&scrubShots.find(b=>b.shot===shotSel);if(bar&&bar.x1>PAD_L&&bar.x0<w-PAD_R){c.strokeStyle='#fff';c.lineWidth=1.5;c.strokeRect(bar.x0-2,bar.y-2,bar.x1-bar.x0+4,bar.h+3);}
    if(hoverT!=null&&!scrubDrag)line(hoverT,'#ffe27a44',1);
    const x=line(headTime(),'#ffe27a',2);if(x!=null){c.fillStyle='#ffe27a';c.beginPath();c.moveTo(x-5,0);c.lineTo(x+5,0);c.lineTo(x,7);c.fill();}
  }
  function scrubTip(i){
    const item=timeline[i],d=item.kind==='decision'?decisionAt(item.sequence):null;
    const lines=[`${SP()?.clockT(item.timestamp_unix_ms-tl0)??''} · #${item.sequence} ${item.kind} · ${item.detail.replace(/player (\d+)/g,(m,id)=>`player ${pname(id)}`)}`];
    const pm=d&&postmortems.get(d.sequence);if(pm)lines.push(`cause: ${causeText(pm)}`);
    const k=killsByFin.get(item.sequence);if(k)lines.push(k[1]===k[2]?`kill: player ${pname(k[2])} killed itself`:`kill: player ${pname(k[1])} killed player ${pname(k[2])}${k[3]?' (debris)':''}`);
    if(d)lines.push(`${d.bot_name} · ${d.map_planets} planets · belief ${lagText(d)||'lag not recorded'}`);
    if(rowOn.phases&&gameStats&&postmortems.size){const t=item.timestamp_unix_ms-gameStats.started_at_unix_ms;for(const {id,list} of phaseRows()){const p=SH.lastAt(list,t);if(p&&t<p[1])lines.push(`${short(id)}: ${SH.PHASES[p[2]][0]} (${fmt((p[1]-p[0])/1000,1)} s)`);}}
    const pr=d&&predictive.get(d.sequence);if(pr?.shots)lines.push(`next ${predictiveHorizon} shots: median path error ${fmt(pr.median_rmse,1)} (${pr.shots} observed)`);
    if(d?.accuracy)lines.push(`${d.accuracy.missing_planets} of ${d.accuracy.actual_planets} truth planets missing · median center error ${fmt(d.accuracy.median_center_error,1)}`);
    if(d&&rowOn.lag)lines.push(`fit covariance: ${d.covariance?'recorded':(COVARIANCE_REASONS[d.covariance_reason]||'not recorded')} · planet search: ${searchText(d.search_state)}`);
    if(d?.update&&rowOn.work)lines.push(`update: ${d.update.evaluations} evaluations · phases ${fmt(d.update.phase_ms,0)} ms`);
    const fi=fogTimeline.get(item.sequence);if(fi&&rowOn.info)lines.push(`path ${fi.index}: +${fmt(fi.bits,1)} bits · ${fmt(fi.entropy_bits,0)} bits left`);
    return lines;
  }
  scrub.addEventListener('pointerdown',e=>{if(!timeline.length)return;pause();scrubDrag=true;scrub.setPointerCapture(e.pointerId);const bar=scrubShotAt(e);if(bar){scrubDrag=false;selectShot(bar);return;}goto(scrubIndexAt(e.clientX));});
  function scrubShotAt(e){const r=scrub.getBoundingClientRect(),x=e.clientX-r.left,y=e.clientY-r.top;return rowOn.shots?scrubShots.find(b=>x>=b.x0-1&&x<=b.x1+1&&y>=b.y-1&&y<=b.y+b.h)?.shot:null;}
  scrub.addEventListener('pointermove',e=>{
    if(!timeline.length)return;const i=scrubIndexAt(e.clientX);hoverT=timeAtX(e.clientX);
    if(scrubDrag&&i!==headIndex())goto(i);else drawHead();
    const bar=!scrubDrag&&scrubShotAt(e);scrub.style.cursor=bar?'pointer':'ew-resize';
    tip.replaceChildren(...(bar?shotTip(bar):scrubTip(i)).map((t,k)=>{const d=document.createElement('div');if(!k)d.style.fontWeight='600';d.textContent=t;return d;}));
    tip.style.display='block';tip.style.left=`${Math.min(e.clientX+14,window.innerWidth-350)}px`;tip.style.top=`${e.clientY+16}px`;
  });
  for(const type of ['pointerup','pointercancel','lostpointercapture'])scrub.addEventListener(type,()=>{scrubDrag=false;});
  scrub.addEventListener('mouseleave',()=>{tip.style.display='none';hoverT=null;drawHead();});
  scrub.addEventListener('wheel',e=>{if(!timeline.length)return;e.preventDefault();const t=timeAtX(e.clientX),[a,b]=tvRange(),f=Math.exp(e.deltaY*.0015),span=Math.max(3000,Math.min(tl1-tl0,(b-a)*f));let a2=Math.max(tl0,Math.min(tl1-span,t-(t-a)*span/(b-a)));tView=span>=tl1-tl0?null:[a2,a2+span];drawScrub();},{passive:false});
  scrub.addEventListener('dblclick',()=>{tView=null;drawScrub();});
  $('prevDecision').addEventListener('click',()=>stepDecision(-1));$('nextDecision').addEventListener('click',()=>stepDecision(1));
  $('prevEvent').addEventListener('click',()=>stepEvent(-1));$('nextEvent').addEventListener('click',()=>stepEvent(1));
  $('latest').addEventListener('click',()=>{pause();endLoop();position='none';drawScrub();loadSnapshot();writeUrl(false);renderSeek();});
  // ---- Playback: the head advances in game time at the chosen speed; snapshots load as fast as the server answers ----
  let playing=null;
  // Selects and checkboxes give the keyboard back to the player once changed; open menus close on a click elsewhere.
  document.querySelector('main').addEventListener('change',e=>{if(e.target.matches('select,input[type=checkbox]'))e.target.blur();});
  document.addEventListener('click',e=>{for(const m of document.querySelectorAll('.menu[open]'))if(!m.contains(e.target))m.open=false;});
  function pause(){if(playing){const i=indexAtTime(playing.t);cancelAnimationFrame(playing.frame);playing=null;$('play').textContent='▶';position=positionFor(timeline[i]);refreshViewport();}}
  // A looped moment: {from, a, b, to} in Unix ms (a to b is the moment, the rest its lead-in and lead-out), what to look at,
  // the bots to ring, the path that decided it and the captions shown as they happen.
  let loop=null;
  const LEAD_IN=1000,LEAD_OUT=600,HOLD=900;
  function startLoop({a,b,...rest}){
    const t0=gameStats.started_at_unix_ms;pause();a+=t0;b=Math.max(b+t0,a+1);
    loop={...rest,a,b,from:Math.max(tl0,a-LEAD_IN),to:Math.min(tl1,b+LEAD_OUT)};
    $('loopTitle').textContent=loop.title;$('loopLook').textContent=loop.look||'';$('loopBar').hidden=false;
    const span=loop.to-loop.from;$('loopCore').style.left=`${100*(a-loop.from)/span}%`;$('loopCore').style.width=`${100*(b-a)/span}%`;
    placeLoop();play(loop.from);
  }
  // The bar sits above the map, which shrinks to make room; the veil covers the map.
  function placeLoop(){if(!loop)return;const v=$('loopVeil').style;$('loopBar').style.width=`${canvas.offsetWidth}px`;v.left=`${canvas.offsetLeft}px`;v.top=`${canvas.offsetTop}px`;v.width=`${canvas.offsetWidth}px`;v.height=`${canvas.offsetHeight}px`;}
  window.addEventListener('resize',placeLoop);
  function endLoop(){if(!loop)return;loop=null;$('loopBar').hidden=true;$('loopVeil').classList.remove('on');}
  // Auto: the moment lasts about four seconds, long ones up to 15.
  const loopSpeed=()=>Number($('loopPace').value)||Math.max(.05,Math.min(1,(loop.b-loop.a)/4000)*Math.max(1,(loop.b-loop.a)/15000));
  function showLoop(){
    const t=playing.t,at=loop.captions.findLast(c=>c.t<=t),text=t<loop.a?'Coming up…':at?`${fmt((at.t-loop.a)/1000,1)} s: ${at.text}`:'';
    $('loopHead').style.left=`${100*(t-loop.from)/(loop.to-loop.from)}%`;const box=$('loopText');if(box.textContent!==text){box.textContent=text;box.className=t<loop.a?'note':at?.cls||'';}
  }
  // Plays from the head, or from `start`. A loop repeats: its last frame holds under a veil, then it starts over.
  function play(start=null){
    if(playing){pause();return;}if(!timeline.length)return;clearTimeout(viewportTimer);
    const from=start??(loop?Math.max(loop.from,Math.min(loop.to-1,headTime())):position==='none'||headTime()>=tl1?tl0:headTime());
    playing={t:from,last:performance.now(),frame:0,panels:0,belief:null,hold:0};$('play').textContent='⏸';
    const tick=now=>{if(!playing)return;const dt=now-playing.last;playing.last=now;
      if(playing.hold){if(now>=playing.hold){playing.hold=0;playing.t=loop.from;$('loopVeil').classList.remove('on');}}
      else playing.t+=dt*(!loop?Number($('speed').value):playing.t>=loop.a&&playing.t<loop.b?loopSpeed():Math.max(1,loopSpeed()));
      if(loop&&!playing.hold&&playing.t>=loop.to){playing.t=loop.to;playing.hold=now+HOLD;$('loopVeil').classList.add('on');}
      if(!loop&&playing.t>=tl1){playing.t=tl1;pause();if(live)position='none';renderSeek();return;}
      const i=indexAtTime(playing.t);position=`event:${timeline[i].sequence}`;drawMap();drawHead();if(loop)showLoop();
      if(now-playing.panels>250){playing.panels=now;renderSeekNow();
        // The belief behind the game: refreshed whenever a newer decision recorded one.
        let k=i;while(k>0&&timeline[k].kind!=='decision')k--;if(!snapshotBusy&&k!==playing.belief){playing.belief=k;loadSnapshot();}}
      playing.frame=requestAnimationFrame(tick);};
    playing.frame=requestAnimationFrame(tick);
  }
  function shotLoop(shot,title){
    const t0=gameStats.started_at_unix_ms,pm=pmOf(shot),told=SH.chronicle(shot,{stats:gameStats,pm,decision:null,replay,name:short}),o=told.o;
    startLoop({a:shot[S.launch],b:shot[S.end]??shot[S.launch]+500,title:title||told.headline,look:SH.LOOK[o.key]||o.help,shot,fatal:(told.fatal||told.fate?.kill)?.[4],focus:new Set([o.key==='target_gone'&&pm?.victim!=null?pm.victim:shot[S.player]]),captions:told.steps.map(c=>({...c,t:c.t+t0}))});
  }
  function replayShot(){if(shotSel&&gameStats)shotLoop(shotSel);}
  function replayMoment(){
    const m=watched;if(!m||!gameStats)return;if(m.shot){shotLoop(m.shot,m.title);return;}
    startLoop({a:m.t,b:m.to,title:m.title,look:m.look,focus:new Set([m.player]),captions:SH.happenings(gameStats,m.player,m.t-LEAD_IN,m.to+LEAD_OUT,pmOf,short).map(c=>({...c,t:c.t+gameStats.started_at_unix_ms}))});
  }
  $('loopClose').addEventListener('click',()=>{pause();endLoop();});
  $('play').addEventListener('click',()=>play());
  $('back5').addEventListener('click',()=>{pause();stepTime(-5000);});$('fwd5').addEventListener('click',()=>{pause();stepTime(5000);});
  document.addEventListener('keydown',e=>{
    if(currentView!=='map'||['INPUT','SELECT','TEXTAREA'].includes(document.activeElement?.tagName)||e.metaKey||e.ctrlKey||e.altKey)return;
    if(e.key==='ArrowLeft'||e.key==='ArrowRight'){e.preventDefault();pause();const dir=e.key==='ArrowLeft'?-1:1;if(e.shiftKey)stepDecision(dir);else if(e.altKey)stepEvent(dir);else stepEvent(dir);}
    else if(e.key===','||e.key==='.'){e.preventDefault();pause();stepTime(e.key===','?-5000:5000);}
    else if(e.key===' '){e.preventDefault();play();}
    else if(e.key==='r'){e.preventDefault();watched&&!$('watchList').parentElement.hidden?replayMoment():replayShot();}
    else if(e.key==='Escape'&&loop){e.preventDefault();pause();endLoop();}
    else if(e.key==='Home'&&timeline.length){e.preventDefault();pause();goto(0);}
    else if(e.key==='End'){e.preventDefault();pause();endLoop();position='none';drawScrub();loadSnapshot();writeUrl(false);renderSeek();}
  });
  // ---- The game at the head: clock, live stats (relative to the game so far), shots in flight ----
  let seekFrame=0;
  function renderSeek(){if(seekFrame)return;seekFrame=requestAnimationFrame(()=>{seekFrame=0;renderSeekNow();});}
  let trendCache=null;
  // Rolling series of the focus bots together, for the sparklines and their value at the head.
  function trends(){
    const ids=[...focusIds()].map(Number),key=`${captureId}|${ids}|${liveWin}`;if(trendCache?.key===key&&trendCache.stats===gameStats)return trendCache;
    const s=gameStats,dur=s.duration_ms,step=Math.max(500,dur/300),n=Math.max(1,ids.length),own=new Set(ids),shots=s.shots.filter(x=>own.has(x[S.player])),kills=s.kills.filter(k=>own.has(k[1])&&k[1]!==k[2]).map(k=>k[0]),deaths=s.kills.filter(k=>own.has(k[2])).map(k=>k[0]),launches=shots.map(x=>x[S.launch]);
    const upTo=(list,t)=>{let lo=0,hi=list.length;while(lo<hi){const m=(lo+hi)>>1;if(list[m]<=t)lo=m+1;else hi=m;}return lo;},rate=list=>({points:SH.rollingRate(list,dur,liveWin,step,n),until:t=>t>1000?upTo(list,t)*60000/t/n:null});
    const resolved=t=>shots.filter(x=>x[S.end]!=null&&x[S.end]<=t&&x[S.fate]!==9),energy=SH.rollingEnergy(s.energy,ids,dur,liveWin,step),every=s.energy?.step_ms||1000,known=ids.map(id=>s.energy?.series?.[id]).filter(Boolean);
    const rows=[['Kills / min',rate(kills),v=>fmt(v,1),1,'#7de3a1'],['Deaths / min',rate(deaths),v=>fmt(v,1),-1,'#ff7a8a'],['Accuracy',{points:SH.rollingAccuracy(shots,dur,liveWin,step),until:t=>{const r=resolved(t);return r.length?r.filter(x=>x[S.fate]===0).length/r.length:null;}},SH.pct,1,'#54c8ff'],['Shots / min',rate(launches),v=>fmt(v,1),0,'#b791ff'],['Energy held',{points:energy,until:t=>{let sum=0,c=0;for(const v of known)for(let k=0;k<v.length&&k*every<=t;k++)if(v[k]!=null){sum+=v[k];c++;}return c?sum/c:null;}},v=>fmt(v,0),0,'#ffc45b']];
    return trendCache={key,stats:s,shots,dur,step,rows:rows.map(r=>[...r,r[1].until(dur)])};
  }
  function renderSeekNow(){
    const box=$('seekPanel');if(!timeline.length||!box)return;const t=headTime()-tl0,el=SH.el;
    $('seekClock').textContent=`${SP()?.clockT(t)??''} / ${SP()?.clockT(tl1-tl0)??''}`;if(box.parentElement.hidden)return;
    if(!gameStats||!SP()){box.replaceChildren(el('div',{className:'note'},killsLoaded?'Game statistics are unavailable.':'Loading game statistics…'));return;}
    if(box.contains(document.activeElement)&&document.activeElement.tagName==='SELECT')return; // an open window selector
    const tr=trends(),seek=ms=>{pause();goto(indexAtTime(tl0+ms));},bot=$('bot').value,who=bot==='all'?'our bots, average per bot':bot,at=Math.min(tr.rows[0][1].points.length-1,Math.max(0,Math.round(t/tr.step)));
    const win=el('select',{title:'Trailing window, also used by the accuracy and energy rows of the timeline',onchange:e=>{liveWin=Number(e.target.value);localStorage.setItem('liveWindow',liveWin);e.target.blur();drawScrub();renderSeekNow();}},...[10000,30000,60000].map(v=>new Option(`last ${v/1000} s`,v,false,v===liveWin)));
    const table=el('table',{className:'trends'},el('tr',{},...['','over the game','now','so far','game'].map(h=>el('th',{},h))),...tr.rows.map(([label,m,show,good,color,whole])=>{
      const now=m.points[at]?.[1]??null,r=now!=null&&whole?now/whole:1,cls=good&&Math.abs(r-1)>.15?((r>1)===(good>0)?'pos':'neg'):'';
      return el('tr',{},el('td',{},label),el('td',{},SH.spark(m.points,t,tr.dur,color,{seek,max:label==='Accuracy'?1:undefined})),el('td',{className:`now ${cls}`},now==null?'—':show(now)),el('td',{},show(m.until(t))),el('td',{},show(whole)));}));
    const groups=SH.breakdown(tr.shots.filter(x=>x[S.end]!=null&&x[S.end]<=t),pmOf,gameStats),j=$('jump').value;
    box.replaceChildren(...[el('div',{className:'headline'},el('b',{},SP().clockT(t)),el('span',{className:'note'},`${who}${gameStats.end_card_ms!=null&&t>=gameStats.end_card_ms?' · end card':''}`),el('label',{},win)),table,
      postmortems.size&&phaseRows().some(({list})=>t<list.at(-1)?.[1])?el('div',{className:'now-doing'},...phaseRows().flatMap(({id,list})=>{const p=SH.lastAt(list,t),on=p&&t<p[1];return [el('span',{},el('i',{className:'dot',style:`background:${colors[id%colors.length]}`}),short(id)),el('span',{title:on?SH.PHASES[p[2]][2]:''},on?SH.PHASES[p[2]][0]:'—'),el('span',{className:'since'},on?`${fmt((t-p[0])/1000,1)} of ${fmt((p[1]-p[0])/1000,1)} s`:'')];})):null,
      el('h2',{},'Where the shots went so far'),postmortems.size?SH.outcomeTable(groups,key=>{setJump(`out:${key}`);const first=jumpList.find(i=>itemT(i)-tl0<=t);goto(first??jumpList[0],true);},j.startsWith('out:')?j.slice(4):null):el('div',{className:'note'},'Working out why each shot missed…'),
      el('h2',{},'Every player'),SP().liveTable(gameStats,t,{win:liveWin,bare:true})].filter(Boolean));
  }
  // ---- The Shots pane: the selected shot's story and the filtered list ----
  function showTab(tab){for(const b of document.querySelectorAll('.sidetabs button'))b.setAttribute('aria-selected',String(b.dataset.tab===tab));for(const p of document.querySelectorAll('[data-pane]'))p.hidden=p.dataset.pane!==tab;if(tab==='game')renderSeek();if(tab==='shot')markShot();if(tab==='watch')renderWatch();}
  // ---- Worth watching: the game's moments, stepped like shots ----
  let watched=null;
  function gameMoments(){
    const ids=[...focusIds()].map(Number),key=ids.join();if(momentCache?.key===key&&momentCache.stats===gameStats&&momentCache.pm===postmortems)return momentCache.list;
    momentCache={key,stats:gameStats,pm:postmortems,list:SH.moments(gameStats,ids,pmOf,short)};watched=null;return momentCache.list;
  }
  // Shows a moment's start; its shot, if it is about one, becomes the selected shot without leaving the list.
  function watch(m){const again=loop&&playing;pause();watched=m;if(m.shot)shotSel=m.shot;goto(indexAtTime(gameStats.started_at_unix_ms+m.t));renderShotPane();renderWatch();if(again)replayMoment();}
  function renderWatch(){
    const box=$('watchList'),el=SH.el;if(box.parentElement.hidden)return;
    if(!gameStats||!pmLoaded){box.replaceChildren(el('div',{className:'note'},'Working through the game…'));return;}
    const list=gameMoments(),at=list.indexOf(watched),step=dir=>{const m=list[at<0?(dir>0?0:list.length-1):at+dir];if(m)watch(m);};
    box.replaceChildren(el('div',{className:'shotnav'},el('button',{onclick:replayMoment,disabled:!watched,title:'Loop this moment (R); Space pauses, Esc ends'},'↻ Replay moment'),el('span',{className:'grow'}),el('button',{onclick:()=>step(-1)},'‹ Previous'),el('button',{onclick:()=>step(1)},'Next ›')),SH.momentList(list,SP().clockT,watch,watched));
  }
  for(const b of document.querySelectorAll('.sidetabs button'))b.addEventListener('click',()=>showTab(b.dataset.tab));
  const short=id=>botNames.get(String(id))||`player ${id}`;
  function shotTip(shot){const o=outcomeOf(shot),pm=pmByBegin.get(shot[S.begin]);return [`${short(shot[S.player])}${pm?.victim!=null?` → ${short(pm.victim)}`:''} · ${SP().clockT(shot[S.launch])}`,o.label,'Click to open this shot'];}
  let listKey=null,listed=[];
  function renderShotPane(){
    const card=$('shotCard'),box=$('shotList'),el=SH.el;if(!gameStats){card.replaceChildren(el('div',{className:'note'},killsLoaded?'Game statistics are unavailable.':'Loading shots…'));box.replaceChildren();listKey=null;return;}
    if(!shotSel)card.replaceChildren(el('div',{className:'note'},'Pick a shot below, on the timeline or on the map.'));
    else{const pm=pmByBegin.get(shotSel[S.begin]);
      card.replaceChildren(SH.story(shotSel,{stats:gameStats,pm,decision:pm&&decisionAt(pm.sequence),replay,name:short,seek:ms=>{pause();goto(indexAtTime(tl0+ms));}}),
        el('div',{className:'shotnav'},el('button',{onclick:replayShot,title:'Loop this shot in slow motion (R); Space pauses, Esc ends'},'↻ Replay shot'),el('span',{className:'grow'}),el('button',{onclick:()=>stepShot(-1)},'‹ Previous'),el('button',{onclick:()=>stepShot(1)},'Next ›')));}
    const key=[captureId,$('bot').value,$('jump').value,postmortems.size,replay?1:0].join('|');
    if(key!==listKey){listKey=key;const own=focusIds(),t0=gameStats.started_at_unix_ms;listed=gameStats.shots.filter(x=>own.has(String(x[S.player]))&&shotMatches(x));
      box.replaceChildren(el('h2',{},`${listed.length} shots · ${$('jump').selectedOptions[0]?.text||''}`),el('div',{className:'shotlist'},...listed.map(x=>{const o=outcomeOf(x),pm=pmByBegin.get(x[S.begin]),near=o.key==='hit'?null:SH.closest(replay,x,t0,pm?.victim);
        const row=el('div',{className:'srow',title:o.help,onclick:()=>selectShot(x)},el('span',{},SP().clockT(x[S.launch])),el('span',{},el('i',{className:'dot',style:`background:${colors[x[S.player]%colors.length]}`}),pm?.victim!=null?`→ ${short(pm.victim)}`:short(x[S.player])),el('span',{},el('i',{className:'dot',style:`background:${o.color}`}),o.label),el('span',{className:'end',title:near?'How far the path passed from where the target stood, in units':''},near?fmt(near.distance,near.distance<10?1:0):''));row._shot=x;return row;})));}
    markShot();
  }
  function markShot(){const list=document.querySelector('.shotlist');if(!list)return;for(const row of list.children){const on=row._shot===shotSel;row.classList.toggle('picked',on);if(on&&list.offsetParent)list.scrollTop=row.offsetTop-list.offsetTop-list.clientHeight/2;}}
  // The next or previous shot of the list, counted from the selected shot or else from the head.
  function stepShot(dir){if(!listed.length)return;const t=shotSel?shotSel[S.launch]:headTime()-tl0,at=listed.indexOf(shotSel);let i=at>=0?at+dir:dir>0?listed.findIndex(x=>x[S.launch]>t):listed.findLastIndex(x=>x[S.launch]<t);if(i>=0&&i<listed.length)selectShot(listed[i]);}
  // ---- Object inspection: hit testing, tooltip, pinned selection, planet list ----
  const tip=$('tip');
  const sgn=v=>Number.isFinite(v)?(v>0?'+':'')+v.toFixed(2):'—';
  function mapPoint(e){const rect=canvas.getBoundingClientRect();return {x:view.x+(e.clientX-rect.left)/rect.width*view.width,y:view.y+(e.clientY-rect.top)/rect.height*view.height,tol:Math.max(3,view.width/rect.width*8)};}
  function planetSigma(i){
    const b=snapshot?.diagnostic?.map_belief,c=b?.covariance,n=b?.planets?.length||0;
    if(!Array.isArray(c)||c.length!==3*n)return null;
    const s=k=>{const d=c[k]?.[k];return typeof d==='number'&&d>=0?Math.sqrt(d):null;};
    const x=s(3*i),y=s(3*i+1),mass=s(3*i+2);
    return x===null||y===null?null:{x,y,mass,position:Math.hypot(x,y)};
  }
  function nearestPlanetIndex(x,y,tol,planets){let best=-1,score=Infinity;planets.forEach((p,i)=>{const d=Math.hypot(x-p.x,y-p.y)-p.radius;if(d<=tol&&d<score){score=d;best=i;}});return best;}
  function segmentDistance(x,y,a,b){const dx=b.x-a.x,dy=b.y-a.y,t=Math.max(0,Math.min(1,((x-a.x)*dx+(y-a.y)*dy)/(dx*dx+dy*dy||1)));return Math.hypot(x-(a.x+t*dx),y-(a.y+t*dy));}
  // Only layers that are currently drawn can be hovered or selected.
  function hitTest(x,y,tol){
    const d=snapshot?.diagnostic,belief=d?.map_belief||{};
    for(const [id,p] of Object.entries(playersNow()))if(Math.hypot(x-p.x,y-p.y)<=8+tol)return {kind:'player',id};
    if($('spawns').checked){const index=(d?.bot_state?.observed_spawn_locations||[]).findIndex(p=>Math.hypot(x-p.x,y-p.y)<=8+tol);if(index>=0)return {kind:'spawn',index};}
    if($('contacts').checked){const index=(belief.contact_points||[]).findIndex(p=>Math.hypot(x-p.x,y-p.y)<=3+tol);if(index>=0)return {kind:'contact',index};}
    if($('beliefPlanets').checked){const index=nearestPlanetIndex(x,y,tol,belief.planets||[]);if(index>=0)return {kind:'planet',index};}
    if($('actualPlanets').checked){const index=nearestPlanetIndex(x,y,tol,snapshot.actual_planets||[]);if(index>=0)return {kind:'actual',index};}
    if($('paths').value!=='none'){
      let best=null;
      for(const p of shownPaths()){const pts=p.points;let dist=Infinity;for(let i=2;i<pts.length;i+=2)dist=Math.min(dist,segmentDistance(x,y,{x:pts[i-2],y:pts[i-1]},{x:pts[i],y:pts[i+1]}));if(dist<=tol&&(!best||dist<best.dist||(dist===best.dist&&p.sequence>best.sequence)))best={dist,sequence:p.sequence};}
      if(best)return {kind:'shot',sequence:best.sequence};
    }
    return null;
  }
  // 0° = right, 90° = down (screen coordinates, y grows downward).
  const COMPASS=['→','↘','↓','↙','←','↖','↑','↗'];
  function dirText(v){const m=Math.hypot(v.x,v.y);if(!(m>0))return '0';const a=(Math.atan2(v.y,v.x)*180/Math.PI+360)%360;return `${fmt(m,6)} ${COMPASS[Math.round(a/45)%8]} ${fmt(a,0)}°`;}
  function pointRows(x,y){
    const p=gridAt(x,y),l=shownLayer(),b=snapshot.diagnostic?.map_belief||{};
    const near=(point,planets)=>{const n=nearestSurface(point,planets);return n?`#${n.index} · ${fmt(n.distance,1)} from center · surface residual ${fmt(n.residual,1)}`:'none';};
    const AXES='Value is |g| then direction: the arrow and angle are on screen, 0° right and 90° down.';
    const carried=snapshot.field_grid.carried?.[l],scalar=l==='uncertainty'?['Field σ (fit covariance)',Number.isFinite(p?.sigma)?fmt(p.sigma,6)+(carried?` · carried from #${carried}`:''):'unavailable','Spread of the gravity belief implied by the planet-fit covariance. Ignores unseen planets and model error.']:null;
    const belief=['Belief pull',p?.total?dirText(p.total):'no value here',`Gravity the bot simulates with at this point: the fitted planets. ${AXES}`];
    const truth=['Truth pull',p?.oracle?dirText(p.oracle):'no truth map',`Gravity of the truth map at this point (the planets the server disclosed; diagnosis only, never fit input). ${AXES}`];
    const error=['Error (belief − truth)',p?.delta?`${dirText(p.delta)}${p.oracle&&Math.hypot(p.oracle.x,p.oracle.y)>0?` · ${fmt(100*Math.hypot(p.delta.x,p.delta.y)/Math.hypot(p.oracle.x,p.oracle.y),0)}% of truth`:''}`:'unavailable','The arrow points to where the belief pulls extra compared with truth; the opposite way means the belief pulls too little.'];
    const fa=fogAt(x,y),fi=snapshot.fog_grid?.info,fogRows=fa?[['Unseen planet within 100',`${fmt(100*fa.risk,0)}%`,`Chance that a planet the map does not hold yet has its centre within 100 units (≈${fmt(fi?.expected_unseen,1)} unseen; fog model ${fi?.model_source}, ${fi?.paths_fitted} paths fitted${fi?.paths_fitted_source==='inferred'?' (inferred)':''}).`],['Unseen pull (rms)',`${fmtSig(fa.pull)}${Number.isFinite(p?.sigma)?` · fit σ ${fmtSig(p.sigma)}`:''}`,'Root mean square acceleration the unseen planets could add here (Campbell second moment); the fit σ of the found planets is a separate layer. Heavy-tailed: near a missing planet the real pull is often larger.']]:[];
    if(l==='fog')return [...fogRows,belief,['Position',`(${fmt(x,1)}, ${fmt(y,1)})`],['Nearest estimated planet',near({x,y},b.planets)],['Nearest truth planet',snapshot.actual_planets?near({x,y},snapshot.actual_planets):'unavailable']];
    return [...(scalar?[scalar]:[]),...(l==='error'?[error,belief,truth]:[belief,truth,error]),...fogRows,
      ['Position',`(${fmt(x,1)}, ${fmt(y,1)})`],['Nearest estimated planet',near({x,y},b.planets)],['Nearest truth planet',snapshot.actual_planets?near({x,y},snapshot.actual_planets):'unavailable']];
  }
  // Returns {title, rows} for a selection, or null when the object is not in this snapshot.
  function describe(o){
    const d=snapshot?.diagnostic,b=d?.map_belief||{},actual=snapshot?.actual_planets;
    if(o.kind==='planet'){
      const p=b.planets?.[o.index];if(!p)return null;
      const s=planetSigma(o.index),match=planetMatches().find(m=>m.estimatedIndex===o.index);
      return {title:`Estimated planet #${o.index}`,rows:[['Center',`(${fmt(p.x,1)}, ${fmt(p.y,1)})`],['Radius',fmt(p.radius,1)],['Mass',fmt(p.mass,0)],['Position σ (x, y)',s?`${fmt(s.x,1)}, ${fmt(s.y,1)}`:'unavailable'],['Mass σ',s?fmt(s.mass,0):'unavailable'],['Truth match',!actual?'no truth map':match?`#${match.index} · ${STATUS_LABEL[matchStatus(match)]} · ${matchNumbers(match)}`:'no truth planet within 80 units (unmatched estimate)']]};
    }
    if(o.kind==='actual'){
      const p=actual?.[o.index];if(!p)return null;
      const match=planetMatches().find(m=>m.index===o.index);
      const st=disclosedStatuses()[o.index];
      return {title:`Truth planet #${o.index}`,rows:[['Center',`(${fmt(p.x,1)}, ${fmt(p.y,1)})`],['Radius',fmt(p.radius,1)],['Mass',fmt(p.mass,0)],['Status',`${STATUS_LABEL[st.status]} (center > ${LOCATION_TOL} or radius > ${SIZE_TOL} units off)`],['Estimated match',match?`#${match.estimatedIndex} · ${matchNumbers(match)}`:'no estimate within 80 units']]};
    }
    if(o.kind==='player'){
      const p=playersNow()[o.id];if(!p)return null;
      const flying=(snapshot.world?.in_flight||[]).filter(s=>String(s.player_id)===String(o.id)).map(s=>`v${fmt(s.velocity,0)} @ ${fmt(s.angle_degrees,0)}°`);
      return {title:`Player ${pname(o.id)}${String(snapshot.world?.own_id)===String(o.id)?' (this bot)':''}`,rows:[['Last known position',`(${fmt(p.x,1)}, ${fmt(p.y,1)})`],['Shots in flight',flying.join(', ')||'none']]};
    }
    if(o.kind==='spawn'){
      const p=d?.bot_state?.observed_spawn_locations?.[o.index];if(!p)return null;
      return {title:`Observed spawn sample #${o.index}`,rows:[['Position',`(${fmt(p.x,1)}, ${fmt(p.y,1)})`],['Meaning','a place a player was seen to appear in this map epoch; the set is incomplete and new spawns elsewhere are possible']]};
    }
    if(o.kind==='contact'){
      const c=b.contact_points?.[o.index];if(!c)return null;
      const e=nearestSurface(c,b.planets),a=nearestSurface(c,actual);
      return {title:`Accepted contact #${o.index}`,rows:[['Position',`(${fmt(c.x,1)}, ${fmt(c.y,1)})`],['Nearest estimated planet',e?`#${e.index} · surface residual ${fmt(e.residual,2)}`:'none'],['Nearest truth planet',a?`#${a.index} · surface residual ${fmt(a.residual,2)}`:'unavailable']]};
    }
    if(o.kind==='shot'){
      const e=(snapshot.paths||[]).find(p=>p.sequence===o.sequence);if(!e?.points.length)return null;const end=pathEnd(e);
      const est=nearestSurface(end,b.planets),act=nearestSurface(end,actual);
      return {title:`Trajectory${e.label?` (${e.label})`:''} · event #${o.sequence}`,rows:[['Outcome (inferred)',OUTCOME_LABELS[e.outcome]||e.outcome],['Player',pname(e.player_id)],...(e.label?[['Scenario role',e.label]]:[]),['Shot',`v${fmt(e.velocity,0)} at ${fmt(e.angle,1)}°`],['Samples',String(e.samples)],['Endpoint',`(${fmt(end.x,1)}, ${fmt(end.y,1)})`],['Nearest estimated planet',est?`#${est.index} · surface residual ${fmt(est.residual,2)}`:'none'],['Nearest truth planet',act?`#${act.index} · surface residual ${fmt(act.residual,2)}${act.residual<1?' · on surface (likely impact)':''}`:'unavailable'],['Belief snapshot',`#${snapshot.diagnostic_sequence??'unavailable'}${d?.map_updating?' · map update pending':''}`]]};
    }
    if(o.kind==='point')return {title:'Map point',rows:pointRows(o.x,o.y)};
    return null;
  }
  function renderSelection(){
    const el=$('selection'),info=sel&&snapshot?describe(sel):null;
    if(!info){kv(el,[[sel?'The selected object is not in this snapshot.':'Hover the map for a summary; click a planet, player, contact or trajectory to pin it.',null]]);return;}
    kv(el,[[info.title,null],...info.rows]);
    if(sel.kind==='shot'){const box=document.createElement('div');box.className='wide';box.style.gridColumn='1/-1';
      if(pathInfo?.sequence===sel.sequence&&pathInfo.information){box.append(infoBar(pathInfo.information));const n=document.createElement('div');n.className='infolegend';n.textContent='Orange on the map: where the fog thinned because of this path. A planet counts as found on the first path after which a recorded belief held it.';box.append(n);}
      else box.textContent=pathInfo?.sequence===sel.sequence&&pathInfo.error?`Information unavailable: ${pathInfo.error}`:'Information: loading…';
      el.append(box);
      const ds=pmByFin.get(sel.sequence),r=ds!=null&&postmortems.get(ds);
      if(r){const why=document.createElement('div');why.className='pm';why.style.gridColumn='1/-1';const head=document.createElement('div');head.className='head';const k=CAUSES[r.class]||CAUSES.unknown;const t=document.createElement('div');const b=document.createElement('b');b.textContent=`Our shot · decision #${ds}: ${k.label}`;t.append(b,document.createElement('br'),causeText(r));head.append(glyphSvg(causeShape(r),k.color),t);const go=document.createElement('button');go.textContent=`Open decision #${ds}`;go.addEventListener('click',()=>{const i=timeline.findIndex(item=>item.sequence===ds&&item.kind==='decision');if(i>=0)goto(i);});why.append(head,go);el.append(why);}}
  }
  function drawSelection(px){
    if(!sel||!snapshot)return;
    const b=snapshot.diagnostic?.map_belief||{};
    const ring=(x,y,r)=>{ctx.beginPath();ctx.arc(x,y,r,0,Math.PI*2);ctx.strokeStyle='#ffe27a';ctx.lineWidth=3*px;ctx.stroke();};
    if(sel.kind==='planet'){const p=b.planets?.[sel.index];if(p)ring(p.x,p.y,p.radius+5*px);}
    else if(sel.kind==='actual'){const p=snapshot.actual_planets?.[sel.index];if(p)ring(p.x,p.y,p.radius+5*px);}
    else if(sel.kind==='player'){const p=playersNow()[sel.id];if(p)ring(p.x,p.y,13*px);}
    else if(sel.kind==='contact'){const p=b.contact_points?.[sel.index];if(p)ring(p.x,p.y,8*px);}
    else if(sel.kind==='spawn'){const p=snapshot.diagnostic?.bot_state?.observed_spawn_locations?.[sel.index];if(p)ring(p.x,p.y,13*px);}
    else if(sel.kind==='point')ring(sel.x,sel.y,5*px);
  }
  const matchNumbers=m=>`center ${fmt(m.distance,1)} off · radius ${sgn(m.radiusError)} · mass ×${fmt(m.massRatio,2)}`;
  function mapAgeRows(){const d=snapshot?.diagnostic||{},rows=[],lag=lagText(currentDecision());if(lag)rows.push(['Belief used',lag]);if(d.map_wait_ms!=null)rows.push(['Waited for map',`${d.map_wait_ms} ms${d.map_wait_fallback?' (gave up waiting)':''}`]);return rows;}
  canvas.addEventListener('mousemove',e=>{
    if(!snapshot||viewDrag)return;
    const m=mapPoint(e),hit=hitTest(m.x,m.y,m.tol),info=hit?describe(hit):null;
    const shown=info||describe({kind:'point',x:m.x,y:m.y}),lines=[shown.title,...shown.rows.slice(0,3).map(([a,v])=>`${a}: ${v}`)];
    tip.replaceChildren(...lines.map((t,i)=>{const d=document.createElement('div');if(i===0)d.style.fontWeight='600';d.textContent=t;return d;}));
    tip.style.display='block';tip.style.left=`${Math.min(e.clientX+14,window.innerWidth-340)}px`;tip.style.top=`${Math.min(e.clientY+14,window.innerHeight-90)}px`;
    canvas.style.cursor=hit?'pointer':'crosshair';
  });
  canvas.addEventListener('mouseleave',()=>{tip.style.display='none';});
  canvas.addEventListener('click',e=>{if(panned){panned=false;return;}if(!snapshot||viewDrag)return;const m=mapPoint(e);sel=hitTest(m.x,m.y,m.tol)||{kind:'point',x:m.x,y:m.y};const shot=sel.kind==='shot'&&shotByFin.get(sel.sequence);if(shot){shotSel=shot;showTab('shot');renderShotPane();}else showTab('map');render();});
  // The sidebar is resizable; its width is remembered in this browser.
  const handle=$('sideHandle'),main=document.querySelector('main'),setSide=px=>{main.style.setProperty('--side',`${Math.round(Math.max(300,Math.min(900,px)))}px`);};
  if(Number(localStorage.getItem('sideWidth')))setSide(Number(localStorage.getItem('sideWidth')));
  handle.addEventListener('pointerdown',e=>{handle.setPointerCapture(e.pointerId);handle.dataset.drag='1';});
  handle.addEventListener('pointermove',e=>{if(handle.dataset.drag!=='1')return;setSide(window.innerWidth-e.clientX);drawScrub();});
  handle.addEventListener('pointerup',()=>{handle.dataset.drag='';localStorage.setItem('sideWidth',getComputedStyle(main).getPropertyValue('--side').replace('px',''));});
  // ---- Games still being recorded: a cheap poll notices new events and refreshes the open view in place ----
  let live=false,refreshing=false,refreshedAt=0,refreshCost=0,seenSequence=null,seenCapture=null,seenNewest='';
  // Replaces the open game's data without moving the seeker, the selection or the filter. At “Latest” the map follows the game.
  async function refreshMap(id){
    const get=path=>api(`/api/${path}?id=${id}`),[dec,tl,pm,stats,rep]=await Promise.all([get('decisions'),get('timeline'),get('postmortem'),get('game-stats'),SH.loadReplay(id)]);
    if(id!==captureId||currentView!=='map'||loop)return false;
    decisions=dec.decisions;decisionIndex=new Map(decisions.map(d=>[d.sequence,d]));for(const d of decisions)if(d.own_id!=null&&d.bot_name!=='scenario')botNames.set(String(d.own_id),d.bot_name);
    const bot=$('bot');for(const name of new Set(decisions.map(d=>d.bot_name)))if(![...bot.options].some(o=>o.value===name))bot.append(new Option(name,name));
    timeline=tl.timeline;timelineIndex=new Map(timeline.map((item,i)=>[item.sequence,i]));pointCache=null;tl0=timeline[0]?.timestamp_unix_ms??0;tl1=Math.max(tl0+1,timeline.at(-1)?.timestamp_unix_ms??1);
    setPostmortems(pm);setStats(stats);killsLoaded=true;replay=rep;if(shotSel)shotSel=shotByBegin.get(shotSel[S.begin])||null;
    const scroll=document.querySelector('.shotlist')?.scrollTop;listKey=null;renderCauseLegend();updateJumpCount();if(!shotSel&&scroll){const list=document.querySelector('.shotlist');if(list)list.scrollTop=scroll;}
    renderSeek();renderWatch();if(rowOn.info)loadFogTimeline();if(rowOn.prediction)loadPredictive();
    if(position==='none')loadSnapshot();else if(snapshot)drawMap();
    return true;
  }
  function showLive(pulse){
    const box=$('live'),cap=pulse.capture,next=pulse.newest,el=SH.el;live=Boolean(cap?.live);
    const newer=next?.live&&cap&&next.id>cap.id?el('button',{onclick:()=>openGame(next.id)},`Live now: #${next.id} ›`):null;
    box.className=live?'':'stale';box.title=live?`Still being recorded. Refreshed ${refreshedAt?`${Math.round((Date.now()-refreshedAt)/1000)} s ago`:'on opening'}; a longer game refreshes less often.`:'';
    box.replaceChildren(...[live?'● live':currentView==='sessions'&&next?.live?`● #${next.id} is being recorded`:'',newer].filter(Boolean));
  }
  const openGame=id=>open(currentView==='sessions'?'game':currentView,id);
  async function pollLive(){
    if(!document.hidden&&!refreshing)try{
      const view=currentView,id=view==='sessions'?null:Number($('capture').value)||null,pulse=await api(`/api/pulse${id?`?id=${id}`:''}`),cap=pulse.capture,next=pulse.newest;
      if(view===currentView&&(id===null||id===Number($('capture').value))){
        const wasLive=live;showLive(pulse);
        // The next map of the same session: a view that follows the game moves on with it.
        if(wasLive&&!live&&seenCapture===id&&next?.live&&next.id>id&&next.session&&next.session===cap?.session&&(view==='map'?position==='none':window.statsPages?.following()))await openGame(next.id);
        else{
          if(seenCapture!==id){seenCapture=id;seenSequence=cap?.last_sequence??null;refreshedAt=0;refreshCost=0;}
          // Refresh a growing game every 5 s, or five times as long as the last refresh took, so that watching costs little.
          const due=Date.now()-refreshedAt>Math.max(5000,5*refreshCost),grown=cap&&cap.last_sequence!==seenSequence;
          if(id&&grown&&(due||!live)&&!(view==='map'&&(loop||!pmLoaded||!killsLoaded))){
            refreshing=true;const began=Date.now();
            if(view==='map'?await refreshMap(id):await window.statsPages.refreshGame(id)){seenSequence=cap.last_sequence;refreshedAt=Date.now();refreshCost=refreshedAt-began;}
          }
          const newest=`${next?.id}|${next?.last_sequence}`;
          if(view==='sessions'&&newest!==seenNewest&&due){if(seenNewest)window.statsPages.renderSessions(true);seenNewest=newest;refreshedAt=Date.now();}
        }
      }
    }catch(e){/* the next poll tries again */}
    refreshing=false;setTimeout(pollLive,2000);
  }
  setTimeout(pollLive,2000);
  // Opens the page the URL names (the Games list by default).
  window.inspector={open,CAUSES,MAP_ERROR_KINDS,causeText};
  showTab('game');setView('sessions');
  fillCaptureSelect().then(()=>{const u=readUrl();return open(u.view,u.id,u.opts,false);}).catch(e=>setStatus(e.message));
})();
