# Builds the installer with the C# compiler that ships with Windows (.NET Framework 4.x). Nothing to install.
#   powershell -NoProfile -ExecutionPolicy Bypass -File build.ps1
$csc = "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$sources = Get-ChildItem "$here\src\*.cs" | ForEach-Object { $_.FullName }
$refs = '/r:System.dll', '/r:System.Core.dll', '/r:System.Drawing.dll', '/r:System.Windows.Forms.dll',
        '/r:System.IO.Compression.dll', '/r:System.IO.Compression.FileSystem.dll', '/r:System.Web.Extensions.dll',
        "/resource:$here\resources\avatar.jpg,avatar.jpg"
New-Item -ItemType Directory -Force "$here\out" | Out-Null
& $csc /nologo /optimize+ /codepage:65001 /platform:anycpu /target:winexe "/out:$here\out\ModInstaller.exe" $refs $sources
exit $LASTEXITCODE
