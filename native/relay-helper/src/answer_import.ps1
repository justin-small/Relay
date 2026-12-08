# Presses OK on the two windows ProPresenter for Windows shows when a file is opened with it: "Import Presentation"
# (which library; the one it offers is kept) and "Import Warning". Runs only just after the helper opens songs: it
# gives up if nothing appears while ProPresenter starts, and stops shortly after the last window, so an operator's own
# later import is left alone. No other window is touched.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$A = [System.Windows.Automation.AutomationElement]
$scope = [System.Windows.Automation.TreeScope]
function Prop($property, $value) { New-Object System.Windows.Automation.PropertyCondition($property, $value) }
$isWindow = Prop $A::ControlTypeProperty ([System.Windows.Automation.ControlType]::Window)
# Window title to the id of its OK button.
$buttons = @{ 'Import Presentation' = 'okButton'; 'Import Presentations' = 'okButton'; 'Import Warning' = 'DialogButton.OK' }

$pressed = 0
$end = (Get-Date).AddSeconds(180)
$until = (Get-Date).AddSeconds(90)
while ((Get-Date) -lt $until -and (Get-Date) -lt $end) {
    Start-Sleep -Milliseconds 500
    foreach ($process in @(Get-Process ProPresenter -ErrorAction SilentlyContinue)) {
        try {
            $mine = Prop $A::ProcessIdProperty $process.Id
            foreach ($top in $A::RootElement.FindAll($scope::Children, $mine)) {
                foreach ($window in $top.FindAll($scope::Descendants, $isWindow)) {
                    $id = $buttons[$window.Current.Name]
                    if (-not $id) { continue }
                    $ok = $window.FindFirst($scope::Descendants, (Prop $A::AutomationIdProperty $id))
                    if (-not $ok -or -not $ok.Current.IsEnabled) { continue }
                    $ok.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
                    $pressed++
                    $until = (Get-Date).AddSeconds(20)
                    Start-Sleep -Milliseconds 1000
                }
            }
        } catch {
            # The window closed while it was being read.
        }
    }
}
Write-Output "pressed $pressed"
