import AppKit
let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let panel = NSPanel(contentRect: NSRect(x: 20, y: 20, width: 240, height: 100), styleMask: [.titled,.nonactivatingPanel], backing: .buffered, defer: false)
panel.title = "Scene Stream QA"
let button = NSButton(title: "Fixture", target: nil, action: nil)
button.frame = NSRect(x: 20,y: 20,width: 100,height: 32)
panel.contentView!.addSubview(button)
let slider = NSSlider(value:0,minValue:0,maxValue:100,target:nil,action:nil)
slider.frame=NSRect(x:120,y:20,width:100,height:32)
panel.contentView!.addSubview(slider)
panel.orderFront(nil)
var i = 0
Timer.scheduledTimer(withTimeInterval: 0.4, repeats: true) { _ in
    i += 1
    if i % 2 == 0 { panel.setFrameOrigin(NSPoint(x: 20+i*2,y:20)) } else { button.isEnabled.toggle(); slider.intValue=Int32(i); NSAccessibility.post(element: slider, notification: .valueChanged); NSAccessibility.post(element: button, notification: .valueChanged) }
    if i >= 15 { app.terminate(nil) }
}
app.run()
