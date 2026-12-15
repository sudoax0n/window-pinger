# Adds a second, account-specific model name. Existing unprefixed routes stay available.
[CmdletBinding()]param([switch]$Remove)
$ErrorActionPreference='Stop'
$ProgressPreference='SilentlyContinue'
$prefix='windowping'
$dir=Join-Path $HOME '.cli-proxy-api'
function Test-CpaPath([string]$p){ if($env:WINDOW_PINGER_CPA_EXE){ return $p -eq $env:WINDOW_PINGER_CPA_EXE }; (Split-Path $p -Leaf) -eq 'cli-proxy-api.exe' }
$listener=@(Get-NetTCPConnection -LocalPort 8317 -State Listen)
if($listener.Count -ne 1 -or $listener[0].LocalAddress -ne '127.0.0.1' -or
   -not (Test-CpaPath (Get-Process -Id $listener[0].OwningProcess).Path)){throw 'Start the local CPA installation first.'}
function Read-PingerModels {
    $headers=@{Authorization='Bearer '+[Environment]::GetEnvironmentVariable('CLIPROXY_API_KEY','User')}
    (Invoke-RestMethod 'http://127.0.0.1:8317/v1/models' -Headers $headers -TimeoutSec 5 -MaximumRedirection 0 -NoProxy).data.id
}
$before=@(Read-PingerModels)
$records=foreach($f in Get-ChildItem -LiteralPath $dir -File -Filter '*.json'){
    $rec=Get-Content -LiteralPath $f.FullName -Raw | ConvertFrom-Json
    if($rec.type -eq 'codex' -or $rec.prefix -eq $prefix){
        [pscustomobject]@{record=$rec;file=$f;priority=[int]$rec.priority}
    }
}
$pinned=@($records | Where-Object {$_.record.prefix -eq $prefix})
if($Remove){
    if(!$pinned.Count){return}
    if($pinned.Count -ne 1){throw 'Ambiguous prefix'}
    $target=$pinned[0]
}else{
    $ranked=@($records | Where-Object {$_.record.type -eq 'codex'} | Sort-Object priority -Descending)
    if(!$ranked.Count -or $ranked[0].priority -ne 300 -or $ranked[0].record.disabled -or
       ($ranked.Count -gt 1 -and $ranked[1].priority -eq $ranked[0].priority)){throw 'Expected one active top priority 300 account'}
    $target=$ranked[0]
    if($pinned.Count -eq 1 -and $pinned[0].file.FullName -eq $target.file.FullName -and "$prefix/gpt-6-luna" -in $before){return}
    if($pinned.Count -or $target.record.prefix -or ($before -like "$prefix/*")){throw 'Prefix conflict'}
}
$path=$target.file.FullName
if($target.file.Attributes -band [IO.FileAttributes]::ReparsePoint){throw 'Unexpected link'}
$enc=[Text.UTF8Encoding]::new($false,$true)
function Set-PingerMetadata([byte[]]$expected,[byte[]]$replacement) {
    $temp=Join-Path $dir ([guid]::NewGuid().ToString('N')+'.tmp')
    try {
        [IO.File]::WriteAllBytes($temp,$replacement)
        if(![Linq.Enumerable]::SequenceEqual([byte[]][IO.File]::ReadAllBytes($path),$expected)){throw 'Account record changed during setup'}
        [IO.File]::Replace($temp,$path,[System.Management.Automation.Language.NullString]::Value)
    }finally{if(Test-Path -LiteralPath $temp){Remove-Item -LiteralPath $temp}}
}
$original=[IO.File]::ReadAllBytes($path)
$text=$enc.GetString($original)
$current=$text | ConvertFrom-Json
if($current.account_id -ne $target.record.account_id -or $current.prefix -ne $target.record.prefix -or [int]$current.priority -ne $target.priority){throw 'Account changed'}
if($Remove){
    $current.PSObject.Properties.Remove('prefix')
    $updated=$current | ConvertTo-Json -Depth 80 -Compress
}else{
    if(!$text.StartsWith('{') -or $null -ne $current.PSObject.Properties['prefix']){throw 'Unexpected account format'}
    $updated='{"prefix":"windowping",'+$text.Substring(1)
}
$nextBytes=$enc.GetBytes($updated)
Set-PingerMetadata $original $nextBytes
try{
    for($n=0;$n -lt 24;$n++){
        Start-Sleep -Milliseconds 450
        $after=@(Read-PingerModels)
        $lost=@($before | Where-Object {$_ -notlike "$prefix/*" -and $_ -notin $after})
        if(!$lost.Count -and (("$prefix/gpt-6-luna" -in $after) -ne [bool]$Remove)){
            "Verified all existing unprefixed model names. Dedicated Luna route present = $(!$Remove)"
            return
        }
    }
    throw 'CPA did not register the expected model names.'
}catch{
    Set-PingerMetadata $nextBytes $original
    throw
}


