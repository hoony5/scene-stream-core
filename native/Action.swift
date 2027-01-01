import AppKit
import ApplicationServices
import Foundation

// Only the explicitly selected application. No keyboard injection or arbitrary shell.
let watching=CommandLine.arguments.contains("--watch")
let pid:Int32=CommandLine.arguments.count>1 ? (Int32(CommandLine.arguments[1]) ?? 0) : 0
guard CommandLine.arguments.count == (watching ? 3 : 2), pid > 0 else { fatalError("PID required") }
guard AXIsProcessTrusted() else { fatalError("AX permission unavailable") }
let application=NSRunningApplication(processIdentifier:pid)
guard application != nil, application?.isTerminated == false else { fatalError("application unavailable") }
let root = AXUIElementCreateApplication(pid)
AXUIElementSetMessagingTimeout(root, 0.5)
var identities: [(AXUIElement, UInt64)] = []
let base:UInt64=watching ? UInt64(UInt32(bitPattern:pid)) << 32 : 0
var nextID: UInt64 = base + 1
var observer:AXObserver?
var registered=Set<UInt64>()
var sequence:UInt64=0
let notifications=[kAXValueChangedNotification,kAXUIElementDestroyedNotification,kAXMovedNotification,kAXResizedNotification,kAXLayoutChangedNotification,kAXWindowCreatedNotification,kAXFocusedUIElementChangedNotification]
var pending=false
var observed: [UInt64: [String: Any]] = [:]
enum Failure: Error { case unavailable, incomplete, stale, invalid, denied, action(Int32) }
@MainActor enum Bridge {
static func attr(_ x: AXUIElement, _ k: String) -> CFTypeRef? {
    var v: CFTypeRef?
    return AXUIElementCopyAttributeValue(x,k as CFString,&v) == .success ? v : nil
}
static func id(_ x: AXUIElement) -> UInt64 {
    if let old=identities.first(where:{CFEqual($0.0,x)}) { return old.1 }
    let n=nextID;nextID+=1;identities.append((x,n));return n
}
static func attributes(_ x:AXUIElement, _ identityOnly:Bool=false) -> [Any]? {
    let identity=[kAXRoleAttribute,kAXIdentifierAttribute,kAXEnabledAttribute]
    let keys=identityOnly ? identity : identity+[kAXPositionAttribute,kAXSizeAttribute]
    var out:CFArray?
    guard AXUIElementCopyMultipleAttributeValues(x,keys as CFArray,AXCopyMultipleAttributeOptions(rawValue:0),&out) == .success,let values=out as? [Any],values.count==keys.count else{return nil}
    return values
}
static func coords(_ position:Any?,_ size:Any?) -> [Int] {
    var p=CGPoint.zero;var s=CGSize.zero
    if let v=position as CFTypeRef?,CFGetTypeID(v)==AXValueGetTypeID(){AXValueGetValue(v as! AXValue,.cgPoint,&p)}
    if let v=size as CFTypeRef?,CFGetTypeID(v)==AXValueGetTypeID(){AXValueGetValue(v as! AXValue,.cgSize,&s)}
    return [p.x,p.y,s.width,s.height].map{$0.isFinite ? Int(max(CGFloat(Int32.min),min(CGFloat(Int32.max),$0))) : 0}
}
static func metadata(_ x:AXUIElement,_ n:UInt64,_ parent:UInt64?,_ operation:String?=nil) throws -> [String:Any]{
    let batch=attributes(x,operation != nil)
    func get(_ index:Int,_ key:String)->Any? {if let batch=batch{return batch[index]};return attr(x,key)}
    guard let role=get(0,kAXRoleAttribute) as? String else {throw Failure.incomplete}
    let identifier=(get(1,kAXIdentifierAttribute) as? String) ?? ""
    guard identifier.utf8.count<=256 else{throw Failure.incomplete}
    let enabled=(get(2,kAXEnabledAttribute) as? Bool) ?? false
    var actions:CFArray?
    let press=operation != "number" && AXUIElementCopyActionNames(x,&actions) == .success && ((actions as? [String]) ?? []).contains(kAXPressAction)
    // Only explicitly numeric slider values. No text/password/clipboard data.
    var value:Any=NSNull();var settable=DarwinBoolean(false)
    if role==kAXSliderRole && operation != "press" {
        if let v=attr(x,kAXValueAttribute) as? NSNumber {
            let d=v.doubleValue
            if d.isFinite && d.rounded()==d && d>=Double(Int32.min) && d<=Double(Int32.max){value=Int(d)}
        }
        if AXUIElementIsAttributeSettable(x,kAXValueAttribute as CFString,&settable) != .success {settable=false}
    }
    var row:[String:Any]=["id":n,"parent":parent.map{ $0 as Any } ?? NSNull(),"role":role,"identifier":identifier,"enabled":enabled,"press":press,"number":value,"set_number":settable.boolValue]
    if operation == nil {row["bounds"]=coords(get(3,kAXPositionAttribute),get(4,kAXSizeAttribute))}
    return row
}
static func snapshot() throws -> [[String:Any]] {
    guard application?.isTerminated == false else{throw Failure.unavailable}
    var rows:[[String:Any]]=[];var visited=Set<UInt64>()
    func walk(_ x:AXUIElement,_ parent:UInt64?,_ depth:Int) throws {
        guard depth<=64,rows.count<4096 else{throw Failure.incomplete}
        let n=id(x);if !visited.insert(n).inserted{return}
        rows.append(try metadata(x,n,parent))
        if let observer=observer,registered.insert(n).inserted{for name in notifications{AXObserverAddNotification(observer,x,name as CFString,nil)}}
        var v:CFTypeRef?
        let err=AXUIElementCopyAttributeValue(x,kAXChildrenAttribute as CFString,&v)
        if err == .success {guard let children=v as? [AXUIElement] else{throw Failure.incomplete};for child in children{try walk(child,n,depth+1)}}
        else if err != .attributeUnsupported && err != .noValue {throw Failure.incomplete}
    }
    do {try walk(root,nil,0)} catch {observed.removeAll();throw error}
    if let observer=observer {for (el,n) in identities where !visited.contains(n){for name in notifications{AXObserverRemoveNotification(observer,el,name as CFString)};registered.remove(n)}}
    identities.removeAll{!visited.contains($0.1)}
    observed=Dictionary(uniqueKeysWithValues: rows.map{($0["id"] as! UInt64,$0)})
    return rows
}
static func reply(_ value:[String:Any]){
    if let data=try? JSONSerialization.data(withJSONObject:value),let text=String(data:data,encoding:.utf8){print(text);fflush(stdout)}
}
static func publish(_ event:Bool)throws {let rows=try snapshot();sequence+=1;var msg:[String:Any] = ["objects":rows,"seq":sequence];if event{msg["event"]="observation"};reply(msg)}
static func handle(_ line:String){
    do {
        guard line.utf8.count<8192,let data=line.data(using:.utf8),let request=try JSONSerialization.jsonObject(with:data) as? [String:Any],let op=request["op"] as? String else{throw Failure.invalid}
        if op=="observe"{if watching{try publish(false)}else{reply(["objects":try snapshot()])};return}
        guard op=="press"||op=="number",application?.isTerminated == false,let n=(request["id"] as? NSNumber)?.uint64Value,let prior=observed[n],let element=identities.first(where:{$0.1==n})?.0 else{throw Failure.stale}
        let fresh=try metadata(element,n,nil,op)
        guard fresh["identifier"] as? String==request["identifier"] as? String,
              fresh["role"] as? String==request["role"] as? String,
              fresh["enabled"] as? Bool==true,
              prior["identifier"] as? String==fresh["identifier"] as? String,
              prior["role"] as? String==fresh["role"] as? String else{throw Failure.stale}
        let result:AXError
        if op=="press"{
            guard fresh["press"] as? Bool==true else{throw Failure.denied}
            result=AXUIElementPerformAction(element,kAXPressAction as CFString)
        }else{
            guard fresh["set_number"] as? Bool==true,let val=request["number"] as? NSNumber,let prev=request["before"] as? NSNumber,let actual=fresh["number"] as? NSNumber,actual==prev,
                  let min=attr(element,kAXMinValueAttribute) as? NSNumber,let max=attr(element,kAXMaxValueAttribute) as? NSNumber,
                  val.doubleValue>=min.doubleValue,val.doubleValue<=max.doubleValue else{throw Failure.denied}
            result=AXUIElementSetAttributeValue(element,kAXValueAttribute as CFString,val)
        }
        guard result == .success else{throw Failure.action(result.rawValue)}
        reply(["ok":true])
    }catch{reply(["error":String(describing:error)])}
}

}
final class WatchPump {
    @MainActor static func schedule(){
        if pending{return};pending=true
        DispatchQueue.main.asyncAfter(deadline:.now()+0.005){pending=false;do{try Bridge.publish(true)}catch{FileHandle.standardError.write(Data("native watch incomplete; retained prior snapshot\n".utf8))}}
    }
}
let watchCallback:AXObserverCallback = { _,_,_,_ in MainActor.assumeIsolated{WatchPump.schedule()} }
if watching {
    var obs:AXObserver?
    guard AXObserverCreate(pid,watchCallback,&obs) == .success,let obs=obs else{fatalError("observer unavailable")}
    observer=obs;CFRunLoopAddSource(CFRunLoopGetMain(),AXObserverGetRunLoopSource(obs),.defaultMode)
    do{try MainActor.assumeIsolated{try Bridge.publish(true)}}catch{fatalError("initial watch snapshot unavailable")}
    DispatchQueue.global().async {while let line=readLine(){DispatchQueue.main.sync{Bridge.handle(line)}};DispatchQueue.main.async{exit(0)}}
    RunLoop.main.run()
}else{while let line=readLine(){MainActor.assumeIsolated{Bridge.handle(line)}}}
