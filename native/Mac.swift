import AppKit
import ApplicationServices

// Metadata only. No titles, text, keystrokes, screenshots, or persistence.
let workspace = NSWorkspace.shared
let args = CommandLine.arguments
let seconds = args.count > 1 ? (Double(args[1]) ?? 5) : 5
let selectedPid: pid_t? = args.count > 2 ? Int32(args[2]) : nil
let selectedOnly = args.contains("--selected-only")
func appId(_ pid: pid_t) -> UInt64 { UInt64(UInt32(bitPattern: pid)) << 32 }
func send(_ scope: UInt64, _ nodes: [String], partial: Bool = false) {
    print(((partial ? ["P",String(scope)] : [String(scope)]) + nodes).joined(separator: " "))
    fflush(stdout)
}
func appNode(_ app: NSRunningApplication) -> String {
    "\(appId(app.processIdentifier)),0,1,\(app.isActive ? 1 : 0),0,0,0,0"
}
func emitApp(_ app: NSRunningApplication) {
    if selectedOnly && app.processIdentifier != selectedPid { return }
    send(appId(app.processIdentifier), [appNode(app)])
}
var active: NSRunningApplication? = workspace.frontmostApplication
for app in workspace.runningApplications { emitApp(app) }
var tokens: [NSObjectProtocol] = []
let center = workspace.notificationCenter
for name in [NSWorkspace.didLaunchApplicationNotification, NSWorkspace.didTerminateApplicationNotification, NSWorkspace.didActivateApplicationNotification] {
    tokens.append(center.addObserver(forName: name, object: nil, queue: .main) { note in
        guard let app = note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication else { return }
        if selectedOnly && app.processIdentifier != selectedPid { return }
        if note.name == NSWorkspace.didTerminateApplicationNotification {
            if app.processIdentifier == selectedPid { root = nil; send(appId(app.processIdentifier) + 1, []) }
            send(appId(app.processIdentifier), [])
        } else {
            if note.name == NSWorkspace.didActivateApplicationNotification {
                if let previous = active, previous.processIdentifier != app.processIdentifier, !previous.isTerminated { emitApp(previous) }
                active = app
            }
            emitApp(app)
        }
    })
}
func attribute(_ el: AXUIElement, _ key: String) -> CFTypeRef? {
    var value: CFTypeRef?
    return AXUIElementCopyAttributeValue(el, key as CFString, &value) == .success ? value : nil
}
func roleCode(_ role: String) -> UInt32 {
    role.utf8.reduce(UInt32(2166136261)) { ($0 ^ UInt32($1)) &* 16777619 }
}
var observer: AXObserver?
var root: AXUIElement?
var identities: [(AXUIElement, UInt64)] = []
var nextId: UInt64 = 2
var pending = false
var registrations = 0
var snapshots = 0
var patches = 0
var reconciles = 0
var reconcilePending = false
struct CachedNode {let parent:UInt64;let role:String;let rawParent:CFTypeRef?;let children:Set<UInt64>}
var metadata: [UInt64:CachedNode] = [:]
var dirty: [UInt64:AXUIElement] = [:]
var structural = false
var denseMode = false
var notificationCounts: [String:Int] = [:]
var fallbackCounts: [String:Int] = [:]
var snapshotValid = false
func nodeMetadata(_ el: AXUIElement, _ id: UInt64, _ parent: UInt64, _ role: String) -> String {
    let enabled = (attribute(el,kAXEnabledAttribute) as? Bool) ?? false
    var pos = CGPoint.zero; var size = CGSize.zero
    if let v = attribute(el,kAXPositionAttribute), CFGetTypeID(v) == AXValueGetTypeID() {
        AXValueGetValue(v as! AXValue,.cgPoint,&pos)
    }
    if let v = attribute(el,kAXSizeAttribute), CFGetTypeID(v) == AXValueGetTypeID() {
        AXValueGetValue(v as! AXValue,.cgSize,&size)
    }
    func coord(_ v: CGFloat) -> Int32 { v.isFinite ? Int32(max(CGFloat(Int32.min),min(CGFloat(Int32.max),v))) : 0 }
    return "\(id),\(parent),\(roleCode(role)),\(enabled ? 1 : 0),\(coord(pos.x)),\(coord(pos.y)),\(coord(size.width)),\(coord(size.height))"
}

func nodeId(_ el: AXUIElement, _ base: UInt64) -> UInt64 {
    if let old = identities.first(where: { CFEqual($0.0, el) }) { return old.1 }
    let id = base + nextId
    nextId += 1
    identities.append((el,id))
    return id
}
func snapshot() {
    guard let root = root, let pid = selectedPid else { return }
    let base = appId(pid)
    var nodes: [String] = []
    var visited = Set<UInt64>()
    var nextMetadata: [UInt64:CachedNode] = [:]
    var ok = true
    func walk(_ el: AXUIElement, _ parent: UInt64, _ depth: Int) {
        if depth > 64 || nodes.count >= 4096 { ok = false; return }
        let id = nodeId(el,base)
        if !visited.insert(id).inserted { return }
        guard let role = attribute(el,kAXRoleAttribute) as? String else { ok = false; return }
        nodes.append(nodeMetadata(el,id,parent,role))
        if let obs = observer {
            for name in [kAXUIElementDestroyedNotification,kAXValueChangedNotification,kAXMovedNotification,kAXResizedNotification,kAXLayoutChangedNotification] {
                if AXObserverAddNotification(obs,el,name as CFString,nil) == .success { registrations += 1 }
            }
        }
        var children: CFTypeRef?
        let result = AXUIElementCopyAttributeValue(el,kAXChildrenAttribute as CFString,&children)
        if result == .success {
            guard let list = children as? [AXUIElement] else { ok = false; return }
            let childIds=Set(list.map{nodeId($0,base)})
            nextMetadata[id]=CachedNode(parent:parent,role:role,rawParent:attribute(el,kAXParentAttribute),children:childIds)
            for child in list { walk(child,id,depth+1); if !ok { break } }
        } else if result == .attributeUnsupported || result == .noValue {nextMetadata[id]=CachedNode(parent:parent,role:role,rawParent:attribute(el,kAXParentAttribute),children:[])} else { ok = false }
    }
    walk(root,base,0)
    if ok {
        if let obs=observer {
            for (el,id) in identities where !visited.contains(id) {
                for name in [kAXUIElementDestroyedNotification,kAXValueChangedNotification,kAXMovedNotification,kAXResizedNotification,kAXLayoutChangedNotification] {
                    AXObserverRemoveNotification(obs,el,name as CFString)
                }
            }
        }
        identities.removeAll { !visited.contains($0.1) }
        metadata=nextMetadata; snapshotValid=true
        send(base+1,nodes); snapshots += 1
    } else { snapshotValid=false; FileHandle.standardError.write(Data("AX incomplete snapshot; previous state retained\n".utf8)) }
}
// A property notification on a known node may use a topology-verified subtree patch.
// Window moves, layout, focus and unknown notifications retain full subtree recovery.
let callback: AXObserverCallback = { _,el,note,_ in
    notificationCounts[note as String, default:0] += 1
    if snapshotValid, note as String == kAXValueChangedNotification,
       let id=identities.first(where:{CFEqual($0.0,el)})?.1,metadata[id] != nil {
        dirty[id]=el
    } else {
        structural=true
        let reason: String
        if !snapshotValid {reason="invalid_snapshot"}
        else if note as String != kAXValueChangedNotification {reason="structural_notification"}
        else if let id=identities.first(where:{CFEqual($0.0,el)})?.1 {reason=metadata[id]==nil ? "uncached":"unknown"}
        else {reason="identity_missing"}
        fallbackCounts[reason,default:0]+=1
    }
    if !pending {
        pending=true
        DispatchQueue.main.async {
            pending=false
            let batch=dirty;dirty.removeAll(keepingCapacity:true)
            let full=structural;structural=false
            guard root != nil,let pid=selectedPid else{return}
            // Conservative cutoff: dense leaf change batches use an authoritative snapshot.
            if full || !snapshotValid {fallbackCounts["full",default:0]+=1;snapshot();return}
            if !batch.isEmpty {
                let cutoff=denseMode ? 30 : 50
                denseMode = batch.count*100 >= max(1,identities.count)*cutoff
            }
            if denseMode {fallbackCounts["dense",default:0]+=1;snapshot();return}
            var nodes:[String]=[]
            var visited=Set<UInt64>()
            func collect(_ id:UInt64,_ el:AXUIElement)->Bool {
                guard visited.insert(id).inserted else{return true}
                let cutoff=denseMode ? 30 : 50
                if visited.count*100 >= max(1,metadata.count)*cutoff {denseMode=true;fallbackCounts["dense_subtree",default:0]+=1;return false}
                guard let cached=metadata[id],attribute(el,kAXRoleAttribute) as? String==cached.role else{fallbackCounts["role",default:0]+=1;return false}
                let raw=attribute(el,kAXParentAttribute)
                switch(raw,cached.rawParent){
                    case (nil,nil):break
                    case (let a?,let b?) where CFEqual(a,b):break
                    default:fallbackCounts["parent",default:0]+=1;return false
                }
                var children:CFTypeRef?
                let result=AXUIElementCopyAttributeValue(el,kAXChildrenAttribute as CFString,&children)
                var list:[AXUIElement]=[]
                if result == .success {
                    guard let value=children as? [AXUIElement] else{return false};list=value
                } else if result != .attributeUnsupported && result != .noValue{return false}
                var childIds:[(UInt64,AXUIElement)]=[]
                for child in list {
                    guard let cid=identities.first(where:{CFEqual($0.0,child)})?.1 else{fallbackCounts["unknown_child",default:0]+=1;return false}
                    childIds.append((cid,child))
                }
                guard Set(childIds.map{$0.0})==cached.children else{fallbackCounts["topology",default:0]+=1;return false}
                nodes.append(nodeMetadata(el,id,cached.parent,cached.role))
                for (cid,child) in childIds {if !collect(cid,child){return false}}
                return true
            }
            for (id,el) in batch {if !collect(id,el){snapshot();return}}
            if !nodes.isEmpty {
                send(appId(pid)+1,nodes,partial:true);patches+=1
                // Provider notifications may omit sibling side effects. One bounded,
                // event-triggered reconciliation (not a continuous polling loop).
                if !reconcilePending {
                    reconcilePending=true
                    DispatchQueue.main.asyncAfter(deadline:.now()+0.10) {
                        reconcilePending=false
                        if root != nil {reconciles+=1;snapshot()}
                    }
                }
            }
        }
    }
}
if let pid = selectedPid {
    if !AXIsProcessTrusted() { FileHandle.standardError.write(Data("AX permission unavailable; app lifecycle only\n".utf8)) }
    else if let app = NSRunningApplication(processIdentifier:pid), !app.isTerminated {
        emitApp(app)
        root = AXUIElementCreateApplication(pid)
        var obs: AXObserver?
        if AXObserverCreate(pid, callback, &obs) == .success, let obs = obs, let root = root {
            observer = obs
            CFRunLoopAddSource(CFRunLoopGetMain(), AXObserverGetRunLoopSource(obs), .defaultMode)
            for name in [kAXWindowCreatedNotification,kAXFocusedWindowChangedNotification,kAXFocusedUIElementChangedNotification,kAXLayoutChangedNotification] {
                if AXObserverAddNotification(obs,root,name as CFString,nil) == .success { registrations += 1 }
            }
            snapshot()
        } else { FileHandle.standardError.write(Data("AX observer unavailable\n".utf8)) }
    }
}
if selectedOnly && selectedPid != nil && args.contains("--continuous") {
    // Owned by the runtime; it terminates this child on shutdown.
    RunLoop.current.run()
} else {
    RunLoop.current.run(until: Date().addingTimeInterval(max(0.1,min(seconds,120))))
}
if let obs=observer { CFRunLoopRemoveSource(CFRunLoopGetMain(),AXObserverGetRunLoopSource(obs),.defaultMode) }
for token in tokens { center.removeObserver(token) }
FileHandle.standardError.write(Data("native_notifications=\(notificationCounts) fallbacks=\(fallbackCounts)\n".utf8))
FileHandle.standardError.write(Data("native_ax_trusted=\(AXIsProcessTrusted()) ax_registrations=\(registrations) ax_snapshots=\(snapshots) ax_patches=\(patches) ax_reconciles=\(reconciles)\n".utf8))
