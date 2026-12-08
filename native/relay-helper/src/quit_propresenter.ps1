# Closes ProPresenter for Windows and answers its "Are you sure you want to quit?" popup. That popup ignores UI
# Automation's press and the Enter key, so its OK gets a real mouse click, only after checking that the point under the
# pointer belongs to ProPresenter. The pointer is put back. Exit: 0 closed (or was not running), 2 no popup appeared,
# 3 another window covers the button, 4 ProPresenter did not exit.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, WindowsBase
Add-Type -Namespace Relay -Name Mouse -MemberDefinition @'
[StructLayout(LayoutKind.Sequential)] public struct POINT { public int X; public int Y; }
[DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT p);
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void mouse_event(uint flags, int x, int y, uint data, UIntPtr extra);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
[DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
'@
[Relay.Mouse]::SetProcessDPIAware() | Out-Null
$A = [System.Windows.Automation.AutomationElement]
$scope = [System.Windows.Automation.TreeScope]
function Prop($property, $value) { New-Object System.Windows.Automation.PropertyCondition($property, $value) }

$app = @(Get-Process ProPresenter -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 })[0]
if (-not $app) { exit 0 }
$app.CloseMainWindow() | Out-Null

$ok = $null
for ($i = 0; $i -lt 16 -and -not $ok; $i++) {
    Start-Sleep -Milliseconds 500
    foreach ($top in $A::RootElement.FindAll($scope::Children, (Prop $A::ProcessIdProperty $app.Id))) {
        if ($top.FindFirst($scope::Descendants, (Prop $A::NameProperty 'Are you sure you want to quit ProPresenter?'))) {
            $ok = $top.FindFirst($scope::Descendants, (Prop $A::AutomationIdProperty 'DialogButton.OK'))
        }
    }
}
if (-not $ok) { if ($app.WaitForExit(2000)) { exit 0 } else { exit 2 } }

$app.Refresh()
[Relay.Mouse]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
Start-Sleep -Milliseconds 500
$box = $ok.Current.BoundingRectangle
$x = [int]($box.X + $box.Width / 2)
$y = [int]($box.Y + $box.Height / 2)
if ($A::FromPoint((New-Object System.Windows.Point($x, $y))).Current.ProcessId -ne $app.Id) { exit 3 }
$was = New-Object Relay.Mouse+POINT
[Relay.Mouse]::GetCursorPos([ref]$was) | Out-Null
[Relay.Mouse]::SetCursorPos($x, $y) | Out-Null
Start-Sleep -Milliseconds 200
[Relay.Mouse]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
Start-Sleep -Milliseconds 80
[Relay.Mouse]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
Start-Sleep -Milliseconds 200
[Relay.Mouse]::SetCursorPos($was.X, $was.Y) | Out-Null
if ($app.WaitForExit(12000)) { exit 0 } else { exit 4 }
