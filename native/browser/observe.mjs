// Explicitly supplied, approved document root. No URL, text, forms, storage or network.
// Callback receives opaque hierarchy deltas; caller owns delivery and epoch renewal.
export function observeDom(root, epoch, publish) {
  if (!root || !Number.isSafeInteger(epoch) || epoch < 1 || typeof publish !== "function")
    throw new Error("invalid DOM scope");
  const ids = new WeakMap();
  let next = 1, revision = 0, state = new Map(), stopped = false;
  function snapshot() {
    const rows = new Map(), queue = [[root, null]];
    for (let i = 0; i < queue.length; i++) {
      if (queue.length > 256) throw new Error("DOM bound");
      const [el, parent] = queue[i];
      if (!ids.has(el)) ids.set(el, next++);
      const id = ids.get(el);
      // Only role/kind changes influence the version; values are never emitted.
      const role=el.getAttribute("role") || "";
      if (role.length>128) throw new Error("role bound");
      const signature = el.localName + ":" + role;
      const old = state.get(id);
      const version = old ? old.version + Number(old.parent !== parent || old.signature !== signature) : 1;
      rows.set(id, {id, parent, version, signature, element:el});
      for (const child of el.children) {
        if (queue.length >= 256) throw new Error("DOM bound");
        queue.push([child,id]);
      }
    }
    const changes = [];
    for (const [id, row] of rows) {
      if (!state.has(id) || state.get(id).version !== row.version) {
        changes.push({id, parent:row.parent, version:row.version});
      }
    }
    for (const [id,old] of state) if (!rows.has(id)) { changes.push({id, remove:true}); ids.delete(old.element); }
    if (changes.length > 256) throw new Error("DOM delta bound");
    if (revision === 0 || changes.length) {
      publish({op:"observe",source:"dom",epoch,revision:revision+1,snapshot:revision===0,changes});
      revision++;
      state=rows;
    }
  }
  snapshot();
  const observer = new MutationObserver(() => {
    if (stopped) return;
    try {snapshot();} catch (_) {
      stopped=true;observer.disconnect();
      // Explicit continuity gap; consumer must create a new epoch.
      publish({op:"observe",source:"dom",epoch,revision:revision+2,snapshot:false,changes:[]});
    }
  });
  observer.observe(root,{subtree:true,childList:true,attributes:true,attributeFilter:["role"]});
  const stop=()=>{stopped=true;observer.disconnect();};
  stop.resolve=id=>{const row=state.get(id);return !stopped&&row&&root.contains(row.element)?row.element:undefined;};
  return stop;
}
