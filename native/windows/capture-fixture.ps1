param([int]$ExitAfterSeconds=0)
Add-Type -AssemblyName PresentationFramework
$w = New-Object Windows.Window
$w.Title = "Scene capture test fixture"
$w.Width=640; $w.Height=480
$w.WindowStyle="None"; $w.ResizeMode="NoResize"; $w.ShowActivated=$false
$c=New-Object Windows.Controls.Canvas
$c.Background=[Windows.Media.Brushes]::Black
$r=New-Object Windows.Shapes.Rectangle
$r.Width=32; $r.Height=32; $r.Fill=[Windows.Media.Brushes]::Red
[Windows.Controls.Canvas]::SetLeft($r,64); [Windows.Controls.Canvas]::SetTop($r,64)
[void]$c.Children.Add($r); $w.Content=$c
$t=New-Object Windows.Threading.DispatcherTimer
$t.Interval=[TimeSpan]::FromMilliseconds(17)
$t.Add_Tick({if($r.Fill -eq [Windows.Media.Brushes]::Red){$r.Fill=[Windows.Media.Brushes]::Blue}else{$r.Fill=[Windows.Media.Brushes]::Red}})
$w.Add_Loaded({[Console]::WriteLine("$PID $(([Windows.Interop.WindowInteropHelper]::new($w)).Handle.ToInt64())"); $t.Start()})
if($ExitAfterSeconds -gt 0){
 $exitTimer=New-Object Windows.Threading.DispatcherTimer
 $exitTimer.Interval=[TimeSpan]::FromSeconds($ExitAfterSeconds)
 $exitTimer.Add_Tick({$exitTimer.Stop();$w.Close()})
 $w.Add_Loaded({$exitTimer.Start()})
}
[void]$w.ShowDialog()
