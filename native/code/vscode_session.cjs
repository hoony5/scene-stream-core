// Explicit, isolated VS Code session. No arbitrary path/command IPC.
const vscode=require('vscode'),fs=require('node:fs'),path=require('node:path'),net=require('node:net'),crypto=require('node:crypto');
exports.run=async function(){
 const root=fs.realpathSync(vscode.workspace.workspaceFolders[0].uri.fsPath);
 const cfg=JSON.parse(fs.readFileSync(path.join(root,'session.json'),'utf8'));
 if(!/^[a-f0-9]{64}$/.test(cfg.token)||!Array.isArray(cfg.entries)||cfg.entries.length<1||cfg.entries.length>32||
    !Number.isInteger(cfg.idle_seconds)||cfg.idle_seconds<5||cfg.idle_seconds>600)throw Error('scope');
 const entries=new Map();
 for(const e of cfg.entries){
  if(!/^[a-z0-9-]{1,40}\.html$/.test(e.name)||entries.has(e.name)||typeof e.before!=='string'||typeof e.after!=='string'||e.before===e.after||e.before.length>65536||e.after.length>65536)throw Error('entry');
  entries.set(e.name,e);
 }
 const used=new Set();let busy=false,closing=false,drained=false,idle;
 let finish;const done=new Promise(r=>{finish=r});
 function stop(){
  if(closing)return;closing=true;clearTimeout(idle);
  server.close(()=>{drained=true;if(!busy)finish()});
 }
 function arm(){clearTimeout(idle);if(!closing)idle=setTimeout(stop,cfg.idle_seconds*1000)}
 const server=net.createServer(socket=>{
  socket.setTimeout(5000,()=>socket.destroy());let buffer=Buffer.alloc(0),handled=false,mutating=false,responded=false;
  socket.on('error',()=>{});
  // An ambiguous disconnect after mutation starts quarantines this session.
  socket.on('close',()=>{if(mutating&&!responded)stop()});
  socket.on('data',async chunk=>{
   if(handled)return;buffer=Buffer.concat([buffer,chunk]);
   if(buffer.length>4096){socket.destroy();return}
   const newline=buffer.indexOf(10);if(newline<0)return;handled=true;
   let own=false;
   try{
    const q=JSON.parse(buffer.subarray(0,newline));
    if(newline!==buffer.length-1||typeof q.token!=='string'||q.token.length!==64||!crypto.timingSafeEqual(Buffer.from(q.token),Buffer.from(cfg.token))||busy||closing)throw Error('request');
    busy=true;own=true;clearTimeout(idle);
    if(q.op==='close'&&Object.keys(q).length===2){socket.end('{"closed":true}\n');stop();return}
    if(q.op!=='edit'||Object.keys(q).length!==3||!entries.has(q.name)||used.has(q.name))throw Error('operation');
    used.add(q.name); // consume before mutation; no ambiguous retry
    const e=entries.get(q.name),file=path.join(root,e.name);
    if(fs.realpathSync(file)!==file||!fs.lstatSync(file).isFile()||fs.readFileSync(file,'utf8')!==e.before)throw Error('preimage');
    const uri=vscode.Uri.file(file),doc=await vscode.workspace.openTextDocument(uri);
    if(doc.isDirty||doc.getText()!==e.before)throw Error('buffer');
    await vscode.window.showTextDocument(doc,{preview:false,preserveFocus:true});
    if(socket.destroyed||closing||doc.isDirty||doc.getText()!==e.before||fs.realpathSync(file)!==file||fs.readFileSync(file,'utf8')!==e.before)throw Error('preimage/cancellation');
    const t=process.hrtime.bigint(),edit=new vscode.WorkspaceEdit();
    edit.replace(uri,new vscode.Range(doc.positionAt(0),doc.positionAt(e.before.length)),e.after);
    mutating=true;
    if(!await vscode.workspace.applyEdit(edit)||!await doc.save()||fs.readFileSync(file,'utf8')!==e.after)throw Error('readback');
    if(socket.destroyed||closing){stop();throw Error('uncertain result')}
    socket.end(JSON.stringify({name:e.name,ms:Number(process.hrtime.bigint()-t)/1e6,rss_mib:process.memoryUsage().rss/1048576,vscode:vscode.version})+'\n',()=>{responded=true});
   }catch(_){if(mutating)stop();socket.end('{"error":"operation not verified"}\n')}
   finally{if(own){busy=false;if(closing&&drained)finish();else if(!closing)arm()}}
  });
 });
 server.maxConnections=4;
 await new Promise((resolve,reject)=>{server.once('error',reject);server.listen(0,'127.0.0.1',resolve)});
 const timer=setTimeout(stop,600000);
 try{fs.writeFileSync(path.join(root,'ready.json'),JSON.stringify({port:server.address().port,pid:process.pid}),{flag:'wx'});arm();await done}
 finally{clearTimeout(timer);clearTimeout(idle);server.close()}
};
