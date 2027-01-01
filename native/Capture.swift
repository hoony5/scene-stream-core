// ScreenCaptureKit: one explicitly selected window, no raw pixels leave this process.
import AppKit
import ScreenCaptureKit
import CoreMedia
import CoreVideo
import Foundation
import Darwin

// Explicit, trusted Rust bridge. Called only by the selected capture worker.
final class VisionBridge: @unchecked Sendable {
    typealias Open = @convention(c) (UnsafePointer<CChar>,UInt8)->UnsafeMutableRawPointer?
    typealias Submit = @convention(c) (UnsafeMutableRawPointer,UInt64,UnsafeRawPointer,Int,Int,Int,Int)->Int32
    typealias Poll = @convention(c) (UnsafeMutableRawPointer,UnsafeMutableRawPointer)->Int32
    typealias Close = @convention(c) (UnsafeMutableRawPointer)->Void
    let lib:UnsafeMutableRawPointer
    let instance:UnsafeMutableRawPointer
    let submit:Submit
    let poll:Poll
    let close:Close
    init(_ bridge:String,_ policy:String,_ digit:UInt8) throws {
        guard bridge.hasPrefix("/"), policy.hasPrefix("/"), let handle=dlopen(bridge,RTLD_NOW|RTLD_LOCAL) else {throw NSError(domain:"vision library",code:1)}
        guard let a=dlsym(handle,"scene_vision_open"),let b=dlsym(handle,"scene_vision_submit"),let c=dlsym(handle,"scene_vision_poll"),let d=dlsym(handle,"scene_vision_close") else{dlclose(handle);throw NSError(domain:"vision ABI",code:2)}
        let open=unsafeBitCast(a,to:Open.self)
        guard let ptr=policy.withCString({open($0,digit)}) else{dlclose(handle);throw NSError(domain:"vision model",code:3)}
        lib=handle;instance=ptr;submit=unsafeBitCast(b,to:Submit.self);poll=unsafeBitCast(c,to:Poll.self);close=unsafeBitCast(d,to:Close.self)
    }
    deinit {close(instance);dlclose(lib)}
    func frame(_ p:UnsafeRawPointer,_ w:Int,_ h:Int,_ stride:Int,_ rev:UInt32,_ changed:Bool) {
        if changed && submit(instance,UInt64(rev),p,stride*h,w,h,stride)<0 {return}
    }
    func publish(_ scope:UInt64) {
        var result=[UInt64](repeating:0,count:7)
        result.withUnsafeMutableBytes { buf in
            guard let p=buf.baseAddress,poll(instance,p)==1 else{return}
            let revision=p.load(as:UInt64.self)
            let intent=p.load(fromByteOffset:8,as:Int32.self),query=p.load(fromByteOffset:16,as:Int32.self)
            let x=p.load(fromByteOffset:20,as:Int32.self),y=p.load(fromByteOffset:24,as:Int32.self)
            let elapsed=p.load(fromByteOffset:48,as:UInt64.self)
            print("V \(scope) \(revision) \(intent) \(query) \(x) \(y) \(elapsed)");fflush(stdout)
        }
    }
}
final class Tiles: NSObject, SCStreamOutput, SCStreamDelegate, @unchecked Sendable {
    let scope: UInt64
    let tile = 64
    var prior = Data()
    var width = 0, height = 0
    var revision: UInt32 = 0
    var count = 0
    let vision:VisionBridge?
    init(pid: UInt32,vision:VisionBridge?=nil) { scope = (UInt64(pid) << 32) + 2;self.vision=vision }
    func stream(_ stream: SCStream, didStopWithError error: any Error) {
        FileHandle.standardError.write(Data("capture stopped\n".utf8)); exit(1)
    }
    func stream(_ stream: SCStream, didOutputSampleBuffer sample: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, sample.isValid, let pixel = sample.imageBuffer,
              let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false) as? [[SCStreamFrameInfo:Any]],
              let raw = attachments.first?[.status] as? Int,
              SCFrameStatus(rawValue: raw) == .complete else { return }
        let w=CVPixelBufferGetWidth(pixel), h=CVPixelBufferGetHeight(pixel)
        guard w>0,h>0,w<=1920,h<=1080,CVPixelBufferGetPixelFormatType(pixel)==kCVPixelFormatType_32BGRA else { exit(2) }
        guard CVPixelBufferLockBaseAddress(pixel,.readOnly)==kCVReturnSuccess else { exit(2) }
        defer { CVPixelBufferUnlockBaseAddress(pixel,.readOnly) }
        guard let ptr=CVPixelBufferGetBaseAddress(pixel) else { exit(2) }
        let stride=CVPixelBufferGetBytesPerRow(pixel)
        let full=width != w || height != h
        if full {width=w;height=h;prior=Data(count:w*h*4)}
        guard revision<UInt32.max else {exit(2)};revision+=1
        let root=scope-2+0x40000000
        var anyChanged=full
        var line=full ? "\(scope) \(root),0,250,0,0,0,\(w),\(h)" : "P \(scope)"
        prior.withUnsafeMutableBytes { buf in
            guard let previous=buf.baseAddress else { return }
            for y in strideBy(h,tile) {
                for x in strideBy(w,tile) {
                    let tw=min(tile,w-x),th=min(tile,h-y)
                    var changed=full
                    for yy in y..<y+th {
                        let src=ptr.advanced(by:yy*stride+x*4),dst=previous.advanced(by:(yy*w+x)*4)
                        if !changed && memcmp(src,dst,tw*4) != 0 {changed=true}
                        memcpy(dst,src,tw*4)
                    }
                    if changed {
                        anyChanged=true
                        let id=root+1+UInt64((y/tile)*((w+tile-1)/tile)+x/tile)
                        line+=" \(id),\(root),251,\(revision),\(x),\(y),\(tw),\(th)"
                    }
                }
            }
        }
        print(line);fflush(stdout); count+=1
        vision?.frame(ptr,w,h,stride,revision,anyChanged)
        vision?.publish(scope)
    }
    private func strideBy(_ end:Int,_ step:Int)->StrideTo<Int>{Swift.stride(from:0,to:end,by:step)}
}
@main struct Capture {
    @MainActor static func main() async throws {
        _ = NSApplication.shared
        let a=CommandLine.arguments
        guard (a.count==4||a.count==7),let pid=UInt32(a[1]),pid>0,let window=UInt32(a[2]),window>0,let hz=Int(a[3]),[60,120].contains(hz) else{throw NSError(domain:"PID WINDOW_ID 60|120",code:1)}
        guard CGPreflightScreenCaptureAccess() else{throw NSError(domain:"Screen recording permission unavailable; no prompt",code:2)}
        let content=try await SCShareableContent.excludingDesktopWindows(true,onScreenWindowsOnly:false)
        guard let selected=content.windows.first(where:{$0.windowID==window && $0.owningApplication?.processID==Int32(pid)}) else{throw NSError(domain:"selected window unavailable",code:3)}
        let filter=SCContentFilter(desktopIndependentWindow:selected)
        let cfg=SCStreamConfiguration()
        cfg.width=max(1,min(1920,Int(selected.frame.width)))
        cfg.height=max(1,min(1080,Int(selected.frame.height)))
        cfg.minimumFrameInterval=CMTime(value:1,timescale:Int32(hz))
        cfg.pixelFormat=kCVPixelFormatType_32BGRA;cfg.queueDepth=3;cfg.showsCursor=false;cfg.capturesAudio=false
        var vision:VisionBridge?=nil
        if a.count==7 {guard let digit=UInt8(a[6]),digit<=9 else{throw NSError(domain:"vision digit",code:4)};vision=try VisionBridge(a[4],a[5],digit)}
        let tiles=Tiles(pid:pid,vision:vision),stream=SCStream(filter:filter,configuration:cfg,delegate:tiles)
        let queue=DispatchQueue(label:"scene.capture")
        try stream.addStreamOutput(tiles,type:.screen,sampleHandlerQueue:queue)
        let timer=vision.map { v in
            let t=DispatchSource.makeTimerSource(queue:queue)
            t.schedule(deadline:.now(),repeating:.milliseconds(8))
            t.setEventHandler {v.publish(tiles.scope)}
            t.resume()
            return t
        }
        defer {timer?.cancel()}
        try await stream.startCapture()
        // Owner kills the process; no persistent capture or files.
        while true {try await Task.sleep(for:.seconds(1))}
    }
}
