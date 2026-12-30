param([Parameter(Mandatory=$true)][string]$Output)
$ErrorActionPreference = 'Stop'
if (Test-Path -LiteralPath $Output) { throw 'Use a new output directory' }
New-Item -ItemType Directory -Path $Output | Out-Null
Add-Type -AssemblyName System.Speech
$voice = 'Microsoft Zira Desktop'
$sentences = @(
  'Show the current screen status.',
  'List the visible objects.',
  'What changed since the last update?',
  'Read the current scene without making changes.',
  'Do not open the settings window.',
  'Cancel the pending action.',
  'Compare the previous and current scene.',
  'Find the button near the bottom of the window.'
)
$s = New-Object System.Speech.Synthesis.SpeechSynthesizer
try {
  $s.SelectVoice($voice)
  $format = New-Object System.Speech.AudioFormat.SpeechAudioFormatInfo(16000, [System.Speech.AudioFormat.AudioBitsPerSample]::Sixteen, [System.Speech.AudioFormat.AudioChannel]::Mono)
  $rows = @()
  foreach ($rate in @(0,3)) {
    $s.Rate = $rate
    for ($i=0; $i -lt $sentences.Length; $i++) {
      $id = 'en-{0:D2}-r{1}' -f ($i+1),$rate
      $file = Join-Path $Output ($id+'.wav')
      $s.SetOutputToWaveFile($file,$format)
      $s.Speak($sentences[$i])
      $s.SetOutputToNull()
      $rows += @{id=$id;file=($id+'.wav');reference=$sentences[$i];rate=$rate;sha256=(Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLowerInvariant()}
    }
  }
  $manifest = @{voice=$voice;culture=$s.Voice.Culture.Name;generator='Windows System.Speech';fixtures=$rows}
  [IO.File]::WriteAllText((Join-Path $Output 'manifest.json'),($manifest | ConvertTo-Json -Depth 5),(New-Object Text.UTF8Encoding($false)))
} finally { $s.Dispose() }
