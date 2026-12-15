[CmdletBinding()]param()
$ErrorActionPreference='Stop'
$build=Join-Path $PSScriptRoot 'target\release\window-pinger.exe'
$art=Join-Path $PSScriptRoot 'assets\starlight.ico'
$license=Join-Path $PSScriptRoot 'assets\icons\LICENSE'
if(!(Test-Path -LiteralPath $build)){throw 'Build the release executable first.'}
if(!(Test-Path -LiteralPath $art)){throw 'Missing assets\starlight.ico.'}

$dest=Join-Path $env:LOCALAPPDATA 'WindowPinger'
$exe=Join-Path $dest 'window-pinger.exe'
$icon=Join-Path $dest 'starlight.ico'
$desktop=[Environment]::GetFolderPath('DesktopDirectory')
$publicDesktop=[Environment]::GetFolderPath('CommonDesktopDirectory')
$folder=(New-Object -ComObject Shell.Application).Namespace($desktop)
$legacy='Window Pinger.lnk'

# WScript.Shell cannot open names containing U+2800. Use Explorer to identify our
# link by its target and arguments, leaving the other blank shortcuts alone.
$matchesFound=@(foreach($file in Get-ChildItem -LiteralPath $desktop -Filter '*.lnk' -File -Force){
    if($file.Name -ne $legacy -and $file.BaseName -notmatch '^\u2800+$'){continue}
    $candidate=$folder.ParseName($file.Name).GetLink
    if($candidate.Path -in @($exe,$build) -and $candidate.Arguments -cin @('--ping','--monitor')){
        $file.Name
    }elseif($file.Name -eq $legacy){
        throw 'An unrelated Window Pinger shortcut already exists.'
    }
})
if($matchesFound.Count -gt 1){throw 'Multiple Window Pinger shortcuts found. No changes made.'}

$null=New-Item -ItemType Directory -Path $dest -Force
foreach($source in $build,$art,$license){
    $target=Join-Path $dest (Split-Path $source -Leaf)
    $hash=(Get-FileHash -LiteralPath $source).Hash
    if((Test-Path -LiteralPath $target) -and (Get-FileHash -LiteralPath $target).Hash -eq $hash){continue}
    Copy-Item -LiteralPath $source -Destination $target -Force
    if((Get-FileHash -LiteralPath $target).Hash -ne $hash){throw "Installation failed for $target"}
}

if($matchesFound.Count){
    $name=$matchesFound[0]
}else{
    # Bootstrap a new shortcut with a name WScript.Shell can save.
    $name=$legacy
    $newLink=(New-Object -ComObject WScript.Shell).CreateShortcut((Join-Path $desktop $name))
    $newLink.TargetPath=$exe
    $newLink.Arguments='--monitor'
    $newLink.Save()
}

$link=$folder.ParseName($name).GetLink
$link.Path=$exe
$link.Arguments='--monitor'
$link.WorkingDirectory=$dest
$link.Description='Window Pinger - View usage and ping eligible accounts.'
$link.SetIconLocation($icon,0)
$link.Save()

if($name -eq $legacy){
    $blank=[string][char]0x2800
    $stem=''
    do{
        $stem+=$blank
        $freeName=$stem+'.lnk'
    }while((Test-Path -LiteralPath (Join-Path $desktop $freeName)) -or
           (Test-Path -LiteralPath (Join-Path $publicDesktop $freeName)))
    Rename-Item -LiteralPath (Join-Path $desktop $name) -NewName $freeName
    $name=$freeName
}

$verify=$folder.ParseName($name).GetLink
$iconPath=''
$index=$verify.GetIconLocation([ref]$iconPath)
if($verify.Path -ne $exe -or $verify.Arguments -cne '--monitor' -or $verify.WorkingDirectory -ne $dest -or
   $iconPath -ne $icon -or $index -ne 0){throw 'Shortcut verification failed.'}
"Installed Window Pinger on the desktop with an invisible label ($($name.Length-4) blank characters)."
