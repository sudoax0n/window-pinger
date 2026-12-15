[CmdletBinding()]param()
$ErrorActionPreference='Stop'
$oldPath=$env:Path
$oldFlags=$env:RUSTFLAGS
$oldLinker=$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER
Push-Location $PSScriptRoot
try {
    if((rustc -vV) -match '^host: x86_64-pc-windows-gnu$'){
        $tools=Join-Path (rustc --print sysroot) 'lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained'
        if(!(Get-Command dlltool.exe -ErrorAction SilentlyContinue)){
            throw 'Add MinGW binutils (dlltool.exe) to PATH first.'
        }
        $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=Join-Path $tools 'x86_64-w64-mingw32-gcc.exe'
        $env:RUSTFLAGS='-C link-self-contained=yes'
    }
    cargo test --locked --quiet
    if($LASTEXITCODE){throw 'Tests failed'}
    cargo build --locked --release --quiet
    if($LASTEXITCODE){throw 'Build failed'}
}finally{
    Pop-Location
    $env:Path=$oldPath
    $env:RUSTFLAGS=$oldFlags
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=$oldLinker
}
