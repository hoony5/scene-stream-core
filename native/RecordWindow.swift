// Opt-in, bounded recording of one explicitly selected owner/window, never a display.
import AppKit
import ScreenCaptureKit
import Foundation
import CoreGraphics
import ImageIO
import UniformTypeIdentifiers

@main struct RecordWindow {
    @MainActor static func main() async throws {
        _ = NSApplication.shared
        let a = CommandLine.arguments
        guard a.count == 4, let seconds = Int(a[3]), (1...20).contains(seconds) else { throw NSError(domain:"PID-list NEW-directory SECONDS",code:1) }
        let owners = Set(a[1].split(separator:",").compactMap {Int32($0)})
        guard !owners.isEmpty, CGPreflightScreenCaptureAccess() else { throw NSError(domain:"screen recording permission unavailable",code:2) }
        let content = try await SCShareableContent.excludingDesktopWindows(true,onScreenWindowsOnly:false)
        let windows = content.windows.filter { w in
            guard let pid=w.owningApplication?.processID, owners.contains(pid) else{return false}
            return w.title?.contains("switch-web-qa") == true
        }
        guard windows.count == 1, let target=windows.first, let pid=target.owningApplication?.processID else { throw NSError(domain:"unique owned editor window unavailable",code:3) }
        let dir=URL(fileURLWithPath:a[2],isDirectory:true)
        try FileManager.default.createDirectory(at:dir,withIntermediateDirectories:false)
        let cfg=SCStreamConfiguration()
        let scale=min(1,960/target.frame.width,540/target.frame.height)
        cfg.width=max(1,Int(target.frame.width*scale));cfg.height=max(1,Int(target.frame.height*scale));cfg.showsCursor=false;cfg.capturesAudio=false
        let filter=SCContentFilter(desktopIndependentWindow:target)
        let clock=ContinuousClock(),start=clock.now
        for i in 0..<(seconds*4) {
            guard kill(pid,0)==0 else {throw NSError(domain:"owned process exited",code:4)}
            let image=try await SCScreenshotManager.captureImage(contentFilter:filter,configuration:cfg)
            let url=dir.appendingPathComponent(String(format:"%04d.jpg",i))
            guard let dest=CGImageDestinationCreateWithURL(url as CFURL,UTType.jpeg.identifier as CFString,1,nil) else {throw NSError(domain:"image destination",code:5)}
            CGImageDestinationAddImage(dest,image,[kCGImageDestinationLossyCompressionQuality:0.75] as CFDictionary)
            guard CGImageDestinationFinalize(dest) else {throw NSError(domain:"image write",code:6)}
            try await clock.sleep(until:start.advanced(by:.milliseconds((i+1)*250)))
        }
    }
}
