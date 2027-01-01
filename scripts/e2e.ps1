# End-to-end test on the live desktop: presses the real shortcut and checks that text lands in another application.
# It sends key presses for about a minute, so don't type while it runs. It uses its own data folder and its own target
# window, and a WAV file instead of the microphone. Build first: npx tauri build --no-bundle --features test-mic
param([string]$Exe = "$PSScriptRoot\..\target\release\sotto.exe", [string]$Wav = "$PSScriptRoot\..\core\tests\data\jfk.wav")
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @"
using System; using System.Text; using System.Runtime.InteropServices;
public static class Win {
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out Rect r);
  [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr c);
  public struct Rect { public int L, T, R, B; }
  delegate bool Each(IntPtr h, IntPtr p);
  [DllImport("user32.dll")] static extern bool EnumWindows(Each e, IntPtr p);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  public static IntPtr Overlay(uint pid) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, p) => { uint id; GetWindowThreadProcessId(h, out id); var s = new StringBuilder(64); GetWindowText(h, s, 64);
      if (id == pid && s.ToString() == "Sotto") { found = h; return false; } return true; }, IntPtr.Zero);
    return found;
  }
}
"@
[void][Win]::SetProcessDpiAwarenessContext([IntPtr]-4) # otherwise screen positions are wrong on scaled displays
$data = Join-Path $env:TEMP "sotto-e2e-$PID"
$env:SOTTO_DATA_DIR = $data; $env:SOTTO_TEST_WAV = (Resolve-Path $Wav).Path
$failed = 0
function Check($name, $ok, $detail = "") { if ($ok) { "PASS  $name  $detail" } else { $script:failed++; "FAIL  $name  $detail" } }
function Pump($ms) { $t = [Diagnostics.Stopwatch]::StartNew(); while ($t.ElapsedMilliseconds -lt $ms) { [Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 10 } }
function Key($vk, $up = $false) { $f = if ($up) { 2 } else { 0 }; if ($vk -eq 0x5B) { $f = $f -bor 1 }; [Win]::keybd_event($vk, 0, $f, [UIntPtr]::Zero) }
function Hold { Key 0x11; Key 0x5B }
function Release { Key 0x5B $true; Key 0x11 $true }

$app = Start-Process $Exe -ArgumentList "--hidden" -PassThru
$form = New-Object Windows.Forms.Form -Property @{ Text = "Sotto test target"; Width = 620; Height = 240; TopMost = $true; StartPosition = "CenterScreen" }
$box = New-Object Windows.Forms.TextBox -Property @{ Multiline = $true; Dock = "Fill" }
$form.Controls.Add($box); $form.Show(); $form.Activate(); [void]$box.Focus()
try {
  Pump 3000
  $overlay = [Win]::Overlay($app.Id)
  Check "overlay exists, hidden" ($overlay -ne [IntPtr]::Zero -and -not [Win]::IsWindowVisible($overlay))
  [void][Win]::SetForegroundWindow($form.Handle); Pump 300
  if ([Win]::GetForegroundWindow() -ne $form.Handle) { throw "the test window could not get focus; nothing was pressed" }
  $content = [Windows.Forms.Clipboard]::GetDataObject()
  if ($content -and $content.GetFormats().Count -and -not [Windows.Forms.Clipboard]::ContainsText()) { throw "the clipboard holds something other than text; copy some text first so nothing is lost" }
  $had = [Windows.Forms.Clipboard]::GetText()
  [Windows.Forms.Clipboard]::SetText("clipboard before")

  $t = [Diagnostics.Stopwatch]::StartNew(); Hold
  while (-not [Win]::IsWindowVisible($overlay) -and $t.ElapsedMilliseconds -lt 3000) { Pump 5 }
  Check "overlay appears" ([Win]::IsWindowVisible($overlay)) "$($t.ElapsedMilliseconds) ms after the shortcut"
  Pump 5000
  Check "focus stays with the target" ([Win]::GetForegroundWindow() -eq $form.Handle)
  $r = New-Object Win+Rect; [void][Win]::GetWindowRect($overlay, [ref]$r)
  $shot = New-Object Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
  [Drawing.Graphics]::FromImage($shot).CopyFromScreen($r.L, $r.T, 0, 0, $shot.Size); $shot.Save("$env:TEMP\sotto-overlay.png")
  $orange = 0; for ($x = 0; $x -lt $shot.Width; $x += 2) { for ($y = 0; $y -lt $shot.Height; $y += 2) { $c = $shot.GetPixel($x, $y); if ($c.R -gt 230 -and $c.G -in 90..120 -and $c.B -in 55..85) { $orange++ } } }
  Check "overlay is drawn" ($orange -gt 50) "$orange accent-coloured samples"
  Pump 6200
  $t.Restart(); Release
  while ($box.TextLength -eq 0 -and $t.ElapsedMilliseconds -lt 8000) { Pump 5 }
  Check "text arrives" ($box.Text -match "fellow Americans.*your country") "$($t.ElapsedMilliseconds) ms after release: $($box.Text)"
  Pump 1200
  Check "clipboard is restored" ([Windows.Forms.Clipboard]::GetText() -eq "clipboard before")
  Check "overlay hides" (-not [Win]::IsWindowVisible($overlay))
  Check "Start menu stays closed" ([Win]::GetForegroundWindow() -eq $form.Handle)

  $box.Clear(); Hold; Pump 2500; Key 0x1B; Key 0x1B $true; Pump 200; Release; Pump 2000
  Check "Esc cancels" ($box.TextLength -eq 0 -and -not [Win]::IsWindowVisible($overlay)) $box.Text

  Hold; Pump 4000; Release; Pump 2500
  Check "works again after cancelling" ($box.Text -match "fellow Americans") $box.Text
  $p = Get-Process -Id $app.Id
  "INFO  sotto.exe private memory $([int]($p.PrivateMemorySize64/1MB)) MB, CPU $([math]::Round($p.TotalProcessorTime.TotalSeconds, 1)) s"
} finally {
  Key 0x5B $true; Key 0x11 $true
  if ($null -ne $had) { if ($had) { [Windows.Forms.Clipboard]::SetText($had) } else { [Windows.Forms.Clipboard]::Clear() } }
  $form.Close(); Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue; Start-Sleep -Milliseconds 500
  Get-ChildItem "$data\logs" -ErrorAction SilentlyContinue | Get-Content
  Remove-Item $data -Recurse -Force -ErrorAction SilentlyContinue
}
exit $failed
