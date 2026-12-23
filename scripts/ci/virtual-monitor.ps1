# A second monitor for a Windows machine that has none (CI): the Virtual Display Driver
# (github.com/VirtualDrivers/Virtual-Display-Driver, MIT), one fixed version, checked by its hash.
# It installs a driver: for throw-away machines only.
$ErrorActionPreference = 'Stop'
$url = 'https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/download/26.12.3/VirtualDisplayDriver-x64.Driver.Only.zip'
$hash = '9238068C6288E05445381E7BFB111D71E1A554D44F5F9293D5156D181C83C066'
if (-not $env:CI) { throw 'This script installs a display driver. It only runs on a CI machine.' }
$dir = Join-Path $env:RUNNER_TEMP 'vdd'
New-Item -ItemType Directory -Force $dir | Out-Null
Invoke-WebRequest $url -OutFile "$dir\vdd.zip"
if ((Get-FileHash "$dir\vdd.zip" -Algorithm SHA256).Hash -ne $hash) { throw 'The driver is not the one this was written for.' }
Expand-Archive "$dir\vdd.zip" "$dir\x" -Force
Get-ChildItem "$dir\x" -Recurse -File | ForEach-Object { "$($_.Length) $($_.FullName.Substring($dir.Length))" }
$inf = (Get-ChildItem "$dir\x" -Recurse -Filter *.inf | Select-Object -First 1).FullName
$cat = (Get-ChildItem "$dir\x" -Recurse -Filter *.cat | Select-Object -First 1).FullName
New-Item -ItemType Directory -Force 'C:\VirtualDisplayDriver' | Out-Null
Get-ChildItem "$dir\x" -Recurse -Filter vdd_settings.xml | Select-Object -First 1 | Copy-Item -Destination 'C:\VirtualDisplayDriver'
$sig = Get-AuthenticodeSignature $cat
"signature: $($sig.Status), $($sig.SignerCertificate.Subject)"
Export-Certificate -Cert $sig.SignerCertificate -FilePath "$dir\signer.cer" | Out-Null
Import-Certificate "$dir\signer.cer" -CertStoreLocation Cert:\LocalMachine\TrustedPublisher | Out-Null

$id = (Select-String -Path $inf -Pattern '(Root\\[A-Za-z0-9_]+)' | Select-Object -First 1).Matches[0].Value
"hardware id: $id"
Add-Type @'
using System; using System.Runtime.InteropServices; using System.Text;
public static class Dev {
  [StructLayout(LayoutKind.Sequential)] public struct Info { public int Size; public Guid Class; public uint Inst; public IntPtr Reserved; }
  [DllImport("setupapi.dll", SetLastError = true)] static extern IntPtr SetupDiCreateDeviceInfoList(ref Guid c, IntPtr w);
  [DllImport("setupapi.dll", SetLastError = true, CharSet = CharSet.Unicode)] static extern bool SetupDiCreateDeviceInfoW(IntPtr s, string n, ref Guid c, string d, IntPtr w, uint f, ref Info i);
  [DllImport("setupapi.dll", SetLastError = true)] static extern bool SetupDiSetDeviceRegistryPropertyW(IntPtr s, ref Info i, uint p, byte[] b, uint n);
  [DllImport("setupapi.dll", SetLastError = true)] static extern bool SetupDiCallClassInstaller(uint f, IntPtr s, ref Info i);
  [DllImport("newdev.dll", SetLastError = true, CharSet = CharSet.Unicode)] static extern bool UpdateDriverForPlugAndPlayDevicesW(IntPtr w, string id, string inf, uint f, out bool reboot);
  static void Ok(bool r, string w) { if (!r) throw new Exception(w + ": " + Marshal.GetLastWin32Error().ToString("x")); }
  public static bool Add(string id, string inf) {
    var c = new Guid("4d36e968-e325-11ce-bfc1-08002be10318");
    IntPtr s = SetupDiCreateDeviceInfoList(ref c, IntPtr.Zero);
    var i = new Info(); i.Size = Marshal.SizeOf(typeof(Info));
    Ok(SetupDiCreateDeviceInfoW(s, "Display", ref c, "phase test monitor", IntPtr.Zero, 1, ref i), "create");
    var b = Encoding.Unicode.GetBytes(id + "\0\0");
    Ok(SetupDiSetDeviceRegistryPropertyW(s, ref i, 1, b, (uint)b.Length), "hardware id");
    Ok(SetupDiCallClassInstaller(0x19, s, ref i), "register");
    bool reboot; Ok(UpdateDriverForPlugAndPlayDevicesW(IntPtr.Zero, id, inf, 1, out reboot), "driver"); return reboot;
  }
}
'@
"reboot wanted: $([Dev]::Add($id, $inf))"
Add-Type -AssemblyName System.Windows.Forms
for ($i = 0; $i -lt 20; $i++) {
    Start-Sleep 1
    if ($i -eq 3) { Start-Process DisplaySwitch.exe /extend }
    $all = & powershell -NoProfile -Command "Add-Type -AssemblyName System.Windows.Forms; [Windows.Forms.Screen]::AllScreens | ForEach-Object { `"`$(`$_.DeviceName) `$(`$_.Bounds) primary=`$(`$_.Primary)`" }"
    if (@($all).Count -gt 1) { break }
}
$all
if (@($all).Count -lt 2) { throw 'There is still one monitor only.' }
