# Items of a window's trees, lists and boxes with their ticks (Windows PowerShell 5.1, which knows classic controls).
param([long]$Window)
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, UIAutomationClientsideProviders
$AE = [System.Windows.Automation.AutomationElement]
$types = 'TreeItem', 'ListItem', 'DataItem', 'CheckBox', 'RadioButton'
function Walk($e, $deep) {
  $c = $e.Current; $ty = $c.ControlType.ProgrammaticName -replace 'ControlType.', ''; $d = $deep
  if ($ty -in $types) {
    $t = $null; $s = ''
    if ($e.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$t)) { $s = "[$($t.Current.ToggleState)]" }
    elseif ($e.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$t) -and $ty -eq 'RadioButton') { $s = "[$($t.Current.IsSelected)]" }
    if ($c.Name) { "  TREE $('  ' * $deep)$ty$s $($c.Name)"; $d++ }
  }
  $w = [System.Windows.Automation.TreeWalker]::RawViewWalker; $k = $w.GetFirstChild($e)
  while ($k) { Walk $k $d; $k = $w.GetNextSibling($k) }
}
try { Walk ($AE::FromHandle([IntPtr]$Window)) 0 } catch { "  TREE failed: $_" }
