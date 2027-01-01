// Called by an explicitly installed/authorized VS Code extension, never by a model.
// Inject the vscode API and one approved WorkspaceFolder. No file contents or paths emitted.
export function observeBuffers(vscode, folder, epoch, publish) {
  if (!folder || !Number.isSafeInteger(epoch) || epoch<1) throw new Error("workspace scope");
  let next=1, revision=0, active=new Map(), stopped=false;
  const inScope = doc => vscode.workspace.getWorkspaceFolder(doc.uri)?.uri.toString() === folder.uri.toString();
  function reconcile() {
    const rows=new Map(), changes=[];
    for (const doc of vscode.workspace.textDocuments) {
      if (!inScope(doc)) continue;
      if (rows.size>=256) throw new Error("buffer bound");
      const key=doc.uri.toString(), old=active.get(key);
      const id=old?.id ?? next++;
      const version=old ? old.version+Number(old.docVersion!==doc.version || old.dirty!==doc.isDirty) : 1;
      rows.set(key,{id,version,docVersion:doc.version,dirty:doc.isDirty});
      if (!old || version!==old.version) changes.push({id,parent:null,version});
    }
    for (const [key,old] of active) if (!rows.has(key)) changes.push({id:old.id,remove:true});
    if (changes.length>256) throw new Error("buffer delta bound");
    if (revision===0 || changes.length) {
      publish({op:"observe",source:"buffer",epoch,revision:revision+1,snapshot:revision===0,changes});
      revision++;active=rows;
    }
  }
  reconcile();
  let handles=[];
  function update() {
    if (stopped) return;
    try {reconcile();} catch (_) {
      stopped=true;for(const h of handles)h.dispose();
      publish({op:"observe",source:"buffer",epoch,revision:revision+2,snapshot:false,changes:[]});
    }
  }
  handles=[vscode.workspace.onDidOpenTextDocument(update),vscode.workspace.onDidCloseTextDocument(update),vscode.workspace.onDidChangeTextDocument(update),vscode.workspace.onDidSaveTextDocument(update)];
  return {dispose(){stopped=true;for(const h of handles)h.dispose();},
    resolve(id){if(stopped)return undefined;for(const [uri,row] of active)if(row.id===id)return {uri,documentVersion:row.docVersion,dirty:row.dirty};}};
}
// Explicit one-document symbol query; new epoch rather than guessing symbol identity
// across parse/rename. Structured provider output is caller evidence, not a proof of call graph.
export async function observeSymbols(vscode,folder,document,epoch,publish) {
  if (!folder || !Number.isSafeInteger(epoch) || epoch<1 ||
      vscode.workspace.getWorkspaceFolder(document.uri)?.uri.toString()!==folder.uri.toString())
    throw new Error("document scope");
  const before=document.version;
  const result=await vscode.commands.executeCommand("vscode.executeDocumentSymbolProvider",document.uri);
  if (!Array.isArray(result) || document.version!==before) throw new Error("symbol evidence unavailable/stale");
  const changes=[], symbols=new Map(), queue=result.map(x=>[x,null]);
  for (let i=0;i<queue.length;i++) {
    if (queue.length>256) throw new Error("symbols bound");
    const [symbol,parent]=queue[i],id=i+1;
    changes.push({id,parent,version:1});symbols.set(id,symbol);
    for (const child of symbol.children??[]) queue.push([child,id]);
  }
  publish({op:"observe",source:"lsp",epoch,revision:1,snapshot:true,changes});
  return {epoch,documentVersion:before,resolve:id=>document.version===before?symbols.get(id):undefined};
}
