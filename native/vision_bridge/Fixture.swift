import AppKit
let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let panel = NSPanel(contentRect:NSRect(x:50,y:50,width:1440,height:900),styleMask:[.borderless,.nonactivatingPanel],backing:.buffered,defer:false)
guard let image=NSImage(contentsOfFile:CommandLine.arguments[1]) else{exit(1)}
let view=NSImageView(frame:NSRect(x:0,y:0,width:1440,height:900))
view.image=image;view.imageScaling = .scaleAxesIndependently
panel.contentView=view
let mark=NSView(frame:NSRect(x:1,y:1,width:6,height:6))
mark.wantsLayer=true;mark.layer?.backgroundColor=NSColor.red.cgColor;view.addSubview(mark)
panel.orderFrontRegardless()
print(panel.windowNumber);fflush(stdout)
var n=0
Timer.scheduledTimer(withTimeInterval:0.5,repeats:true){_ in n+=1;mark.layer?.backgroundColor=(n%2==0 ? NSColor.red:NSColor.blue).cgColor}
app.run()
