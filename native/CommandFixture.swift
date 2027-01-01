import AppKit
let app=NSApplication.shared
app.setActivationPolicy(.accessory)
final class Fixture:NSObject {
    let panel=NSPanel(contentRect:NSRect(x:40,y:40,width:360,height:200),styleMask:[.titled,.nonactivatingPanel],backing:.buffered,defer:false)
    let slider=NSSlider(value:0,minValue:0,maxValue:100,target:nil,action:nil)
    let indicator=NSButton(title:"Indicator",target:nil,action:nil)
    var item:NSButton?
    override init(){
        super.init()
        panel.title="Scene Command QA"
        func button(_ name:String,_ identifier:String,_ x:Int,_ action:Selector){
            let b=NSButton(title:name,target:self,action:action);b.setAccessibilityIdentifier(identifier)
            b.frame=NSRect(x:x,y:20,width:100,height:32);panel.contentView!.addSubview(b)
        }
        button("Create","qa.create",10,#selector(createItem))
        button("Delete","qa.delete",120,#selector(deleteItem))
        button("Disable","qa.disable",230,#selector(disable))
        slider.setAccessibilityIdentifier("qa.slider");slider.frame=NSRect(x:10,y:70,width:220,height:35)
        panel.contentView!.addSubview(slider)
        indicator.setAccessibilityIdentifier("qa.indicator");indicator.frame=NSRect(x:10,y:120,width:100,height:32)
        panel.contentView!.addSubview(indicator)
        panel.orderFront(nil)
    }
    @objc func createItem(){if item==nil{let b=NSButton(title:"Item",target:nil,action:nil);b.setAccessibilityIdentifier("qa.item");b.frame=NSRect(x:130,y:120,width:100,height:32);panel.contentView!.addSubview(b);item=b;NSAccessibility.post(element:panel,notification:.layoutChanged)}}
    @objc func deleteItem(){item?.removeFromSuperview();item=nil;NSAccessibility.post(element:panel,notification:.layoutChanged)}
    @objc func disable(){indicator.isEnabled=false;NSAccessibility.post(element:indicator,notification:.valueChanged)}
}
let fixture=Fixture()
Timer.scheduledTimer(withTimeInterval:600,repeats:false){_ in app.terminate(nil)}
print("ready");fflush(stdout)
if CommandLine.arguments.contains("--capture-fixture") {
    print(fixture.panel.windowNumber);fflush(stdout)
    let view=NSView(frame:NSRect(x:230,y:70,width:60,height:35));view.wantsLayer=true;fixture.panel.contentView!.addSubview(view)
    var flip=false
    Timer.scheduledTimer(withTimeInterval:1.0/60,repeats:true){_ in flip.toggle();view.layer?.backgroundColor=(flip ? NSColor.red : NSColor.blue).cgColor}
}
app.run()
