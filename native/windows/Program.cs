// Selected PID only. UI Automation metadata and explicitly verified invoke/range primitives.
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text.Json;
using System.Windows.Automation;

if (args.Length == 0 || !int.TryParse(args[0], out var pid) || pid <= 0) return 2;
var watch = args.Length == 2 && args[1] == "--watch";
var readWindow = IntPtr.Zero;
if (args.Length == 3 && args[1] == "--read-window"
    && long.TryParse(args[2], out var handle) && handle > 0)
{
    readWindow = new IntPtr(handle);
}
else if (args.Length != 1 && !watch)
{
    return 2;
}
using var app = Process.GetProcessById(pid);
var started = app.StartTime;
int[]? windowIdentity = null;
AutomationElement SelectedReadWindow()
{
    if (NativeMethods.GetWindowThreadProcessId(readWindow, out var owner) == 0
        || owner != (uint)pid || NativeMethods.GetAncestor(readWindow, 2) != readWindow)
        throw new InvalidOperationException("selected window mismatch");
    var element = AutomationElement.FromHandle(readWindow);
    if (element.Current.ProcessId != pid)
        throw new InvalidOperationException("foreign window provider");
    var currentIdentity = element.GetRuntimeId();
    windowIdentity ??= currentIdentity;
    if (!windowIdentity.SequenceEqual(currentIdentity))
        throw new InvalidOperationException("selected window changed");
    return element;
}
ulong next=watch ? ((ulong)(uint)pid<<32)+1 : 1, seq=0;
var ids=new Dictionary<string,ulong>();var observed=new Dictionary<ulong,(AutomationElement el,Row row)>();
var subscriptions=new Dictionary<string,AutomationElement>();int dirty=1;
StructureChangedEventHandler structural=(_,_)=>Interlocked.Exchange(ref dirty,1);
AutomationPropertyChangedEventHandler property=(_,_)=>Interlocked.Exchange(ref dirty,1);
string Key(AutomationElement el)=>string.Join(",",el.GetRuntimeId());
bool OwnForeground(){NativeMethods.GetWindowThreadProcessId(NativeMethods.GetForegroundWindow(),out var owner);return owner==(uint)pid;}
void Check(){if(app.HasExited || app.StartTime!=started)throw new InvalidOperationException("application no longer available");}
string Role(ControlType t)=>t==ControlType.Button?"AXButton":t==ControlType.Slider?"AXSlider":t==ControlType.Window?"AXWindow":t==ControlType.Pane?"AXGroup":t==ControlType.Edit?"AXTextField":t==ControlType.List?"AXList":t==ControlType.ListItem?"AXRow":"UIA."+t.ProgrammaticName;
int Coord(double x)=>double.IsFinite(x)?(int)Math.Clamp(x,int.MinValue,int.MaxValue):0;
Row Metadata(AutomationElement e,ulong id,ulong? parent){if(e.Current.ProcessId!=pid)throw new InvalidOperationException("foreign provider");var role=Role(e.Current.ControlType);var identifier=e.Current.AutomationId??"";if(identifier.Length>256)throw new InvalidOperationException("identifier bound");var b=e.Current.BoundingRectangle;var press=e.TryGetCurrentPattern(InvokePattern.Pattern,out _);long? number=null;bool set=false;if(role=="AXSlider"&&e.TryGetCurrentPattern(RangeValuePattern.Pattern,out var p)){var range=((RangeValuePattern)p).Current;var v=range.Value;if(double.IsFinite(v)&&v==Math.Truncate(v)&&v>=int.MinValue&&v<=int.MaxValue)number=(long)v;set=!range.IsReadOnly;}return new(id,parent,role,identifier,[Coord(b.X),Coord(b.Y),Coord(b.Width),Coord(b.Height)],e.Current.IsEnabled,press,number,set);}
bool SameNativeRead(Row previous, AutomationElement first, AutomationElement second)
{
    if (readWindow == IntPtr.Zero)
        return false;
    var handle = first.Current.NativeWindowHandle;
    if (handle == 0 || second.Current.NativeWindowHandle != handle)
        return false;
    var hwnd = new IntPtr(handle);
    if (!NativeMethods.IsChild(readWindow, hwnd)
        || NativeMethods.GetWindowThreadProcessId(hwnd, out var owner) == 0 || owner != (uint)pid)
        return false;
    var current = Metadata(second, previous.id, previous.parent);
    return previous.role == current.role && previous.identifier == current.identifier
        && previous.enabled == current.enabled && previous.press == current.press
        && previous.number == current.number && previous.SetNumber == current.SetNumber
        && previous.bounds.SequenceEqual(current.bounds);
}
List<Row> Snapshot(){Check();var windows=readWindow!=IntPtr.Zero
    ? new[]{SelectedReadWindow()}
    : AutomationElement.RootElement.FindAll(TreeScope.Children,new PropertyCondition(AutomationElement.ProcessIdProperty,pid)).Cast<AutomationElement>().ToArray();var visited=new HashSet<string>();var rows=new List<Row>();var fresh=new Dictionary<ulong,(AutomationElement,Row)>();var walker=TreeWalker.ControlViewWalker;
 var encounters = 0;
 var ambiguousLeaves = new HashSet<ulong>();
 void Walk(AutomationElement e, ulong? parent, int depth)
 {
     if (depth > 64 || ++encounters > 4096)
         throw new InvalidOperationException("snapshot bound");
     if (e.Current.ProcessId != pid)
         return;
     var key = Key(e);
     if (!visited.Add(key))
     {
         var (first, previous) = fresh[ids[key]];
         if (!SameNativeRead(previous, first, e))
             throw new InvalidOperationException("duplicate identity");
         if (previous.parent != parent)
         {
             if (walker.GetFirstChild(first) != null || walker.GetFirstChild(e) != null)
                 throw new InvalidOperationException("duplicate identity");
             ambiguousLeaves.Add(previous.id);
         }
         return;
     }
     if (!ids.TryGetValue(key, out var id))
         ids[key] = id = next++;
     var row = Metadata(e, id, parent);
     rows.Add(row);
     fresh[id] = (e, row);
     for (var child = walker.GetFirstChild(e); child != null; child = walker.GetNextSibling(child))
         Walk(child, id, depth + 1);
 }
 foreach(var w in windows)Walk(w,null,0);var rootKeys=windows.Select(Key).ToHashSet();if(watch){foreach(var old in subscriptions.Keys.Where(k=>!rootKeys.Contains(k)).ToArray()){try{Automation.RemoveStructureChangedEventHandler(subscriptions[old],structural);Automation.RemoveAutomationPropertyChangedEventHandler(subscriptions[old],property);}catch(ElementNotAvailableException){}subscriptions.Remove(old);}foreach(var w in windows){var k=Key(w);if(subscriptions.ContainsKey(k))continue;Automation.AddStructureChangedEventHandler(w,TreeScope.Subtree,structural);Automation.AddAutomationPropertyChangedEventHandler(w,TreeScope.Subtree,property,AutomationElement.BoundingRectangleProperty,AutomationElement.IsEnabledProperty,RangeValuePattern.ValueProperty);subscriptions[k]=w;}}
 foreach (var key in ids.Keys.Where(key => !visited.Contains(key) || ambiguousLeaves.Contains(ids[key])).ToArray())
     ids.Remove(key);
 foreach (var id in ambiguousLeaves)
     fresh.Remove(id);
 observed = fresh;
 return rows.Where(row => !ambiguousLeaves.Contains(row.id)).OrderBy(row => row.id).ToList();
}
void Emit(object o){Console.WriteLine(JsonSerializer.Serialize(o));Console.Out.Flush();}
string? previous=null;void Publish(bool ev){var rows=Snapshot();if(ev){var signature=JsonSerializer.Serialize(rows);if(previous==signature)return;previous=signature;Emit(new {@event="observation",seq=++seq,objects=rows});}else Emit(watch?new {seq=++seq,objects=rows}: (object)new {objects=rows});}
void Handle(string line){try{if(line.Length>8192)throw new InvalidOperationException("request bound");using var d=JsonDocument.Parse(line);var q=d.RootElement;var op=q.GetProperty("op").GetString();if(op=="observe"){Publish(false);return;}Check();if(op=="preflight_write"){Emit(new{allowed=readWindow==IntPtr.Zero&&OwnForeground()});return;}if(readWindow!=IntPtr.Zero)throw new InvalidOperationException("selected window is read-only");if(q.TryGetProperty("require_foreground",out var fg)&&fg.GetBoolean()&&!OwnForeground())throw new InvalidOperationException("foreground not owned");var id=q.GetProperty("id").GetUInt64();if(!observed.TryGetValue(id,out var prior))throw new InvalidOperationException("stale target");var row=Metadata(prior.el,id,prior.row.parent);if(row.identifier!=q.GetProperty("identifier").GetString()||row.role!=q.GetProperty("role").GetString()||!row.enabled||row.identifier!=prior.row.identifier||row.role!=prior.row.role)throw new InvalidOperationException("stale target");if(op=="press"&&row.press){((InvokePattern)prior.el.GetCurrentPattern(InvokePattern.Pattern)).Invoke();}else if(op=="number"&&row.SetNumber){var p=(RangeValuePattern)prior.el.GetCurrentPattern(RangeValuePattern.Pattern);var val=q.GetProperty("number").GetInt64();if(row.number!=q.GetProperty("before").GetInt64()||val<p.Current.Minimum||val>p.Current.Maximum)throw new InvalidOperationException("stale/range");p.SetValue(val);}else throw new InvalidOperationException("capability denied");Emit(new{ok=true});}catch(Exception e){Emit(new{error=e.GetType().Name});}}
try{if(!watch){string? line;while((line=Console.ReadLine())!=null)Handle(line);}else{Publish(true);var input=Task.Run(() => Console.ReadLine());var reconcile=Stopwatch.StartNew();while(!app.HasExited){if(input.IsCompleted){var line=input.GetAwaiter().GetResult();if(line==null)break;Handle(line);input=Task.Run(() => Console.ReadLine());}if(Interlocked.Exchange(ref dirty,0)!=0||reconcile.ElapsedMilliseconds>=500){try{Publish(true);}catch(ElementNotAvailableException){}reconcile.Restart();}Thread.Sleep(5);}}}finally{Automation.RemoveAllEventHandlers();}return 0;
record Row(ulong id,ulong? parent,string role,string identifier,int[] bounds,bool enabled,bool press,long? number,[property:System.Text.Json.Serialization.JsonPropertyName("set_number")] bool SetNumber);

static class NativeMethods { [DllImport("user32.dll")] internal static extern IntPtr GetForegroundWindow(); [DllImport("user32.dll")] internal static extern uint GetWindowThreadProcessId(IntPtr hwnd,out uint pid); [DllImport("user32.dll")] internal static extern IntPtr GetAncestor(IntPtr hwnd,uint flags);
    [DllImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] internal static extern bool IsChild(IntPtr parent, IntPtr child);
}
