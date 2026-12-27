param(
    [string]$ExePath = "target\release\hiddeit.exe",
    [string]$IcoPath = "assets\icon.ico",
    [string]$CargoTomlPath = "Cargo.toml"
)

$ErrorActionPreference = 'Stop'

$resolvedExe = (Resolve-Path $ExePath).Path
$resolvedIco = (Resolve-Path $IcoPath).Path
$cargoText = Get-Content (Resolve-Path $CargoTomlPath).Path -Raw

if ($cargoText -match '(?m)^version\s*=\s*"([^"]+)"') {
    $version = $matches[1]
} else {
    throw "Could not find version in $CargoTomlPath"
}

if ($cargoText -match '(?m)^description\s*=\s*"([^"]+)"') {
    $description = $matches[1]
} else {
    $description = "Hiddeit"
}

$vParts = $version.Split('.')
$vMajor = [uint16]($vParts[0])
$vMinor = if ($vParts.Count -gt 1) { [uint16]($vParts[1]) } else { [uint16]0 }
$vPatch = if ($vParts.Count -gt 2) { [uint16]($vParts[2]) } else { [uint16]0 }
$vBuild = [uint16]0
$versionStr4 = "$vMajor.$vMinor.$vPatch.$vBuild"

Add-Type @"
using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

public static class PeResourceTool {
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern IntPtr BeginUpdateResourceW(string pFileName, bool bDeleteExistingResources);

    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern bool UpdateResourceW(IntPtr hUpdate, IntPtr lpType, IntPtr lpName, ushort wLanguage, byte[] lpData, uint cbData);

    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern bool EndUpdateResourceW(IntPtr hUpdate, bool fDiscard);

    static readonly IntPtr RT_ICON = new IntPtr(3);
    static readonly IntPtr RT_GROUP_ICON = new IntPtr(14);
    static readonly IntPtr RT_VERSION = new IntPtr(16);
    const ushort LANG_NEUTRAL = 0;

    static void Align4(MemoryStream ms) {
        while ((ms.Position % 4) != 0) ms.WriteByte(0);
    }

    static byte[] BuildStringBlock(string key, string value) {
        using (var ms = new MemoryStream())
        using (var bw = new BinaryWriter(ms)) {
            byte[] keyBytes = Encoding.Unicode.GetBytes(key + "\0");
            byte[] valBytes = Encoding.Unicode.GetBytes(value + "\0");
            ushort valLenChars = (ushort)(valBytes.Length / 2);

            bw.Write((ushort)0); // wLength placeholder
            bw.Write(valLenChars); // wValueLength (in UTF-16 words)
            bw.Write((ushort)1); // wType = text
            bw.Write(keyBytes);
            Align4(ms);
            bw.Write(valBytes);
            Align4(ms);

            long end = ms.Position;
            ms.Position = 0;
            bw.Write((ushort)end);
            return ms.ToArray();
        }
    }

    static byte[] BuildVersionInfo(
        ushort major, ushort minor, ushort patch, ushort build,
        string version4, string productName, string description,
        string fileName, string internalName, string company, string copyright)
    {
        var entries = new[] {
            new KeyValuePair<string, string>("CompanyName", company),
            new KeyValuePair<string, string>("FileDescription", description),
            new KeyValuePair<string, string>("FileVersion", version4),
            new KeyValuePair<string, string>("InternalName", internalName),
            new KeyValuePair<string, string>("LegalCopyright", copyright),
            new KeyValuePair<string, string>("OriginalFilename", fileName),
            new KeyValuePair<string, string>("ProductName", productName),
            new KeyValuePair<string, string>("ProductVersion", version4),
        };

        // StringTable ("040904B0" = US English, Unicode)
        byte[] stringTable;
        using (var ms = new MemoryStream())
        using (var bw = new BinaryWriter(ms)) {
            bw.Write((ushort)0); // wLength
            bw.Write((ushort)0); // wValueLength
            bw.Write((ushort)1); // wType = text
            bw.Write(Encoding.Unicode.GetBytes("040904B0\0"));
            Align4(ms);
            foreach (var kv in entries) {
                bw.Write(BuildStringBlock(kv.Key, kv.Value));
            }
            long end = ms.Position;
            ms.Position = 0;
            bw.Write((ushort)end);
            stringTable = ms.ToArray();
        }

        // StringFileInfo
        byte[] stringFileInfo;
        using (var ms = new MemoryStream())
        using (var bw = new BinaryWriter(ms)) {
            bw.Write((ushort)0);
            bw.Write((ushort)0);
            bw.Write((ushort)1);
            bw.Write(Encoding.Unicode.GetBytes("StringFileInfo\0"));
            Align4(ms);
            bw.Write(stringTable);
            long end = ms.Position;
            ms.Position = 0;
            bw.Write((ushort)end);
            stringFileInfo = ms.ToArray();
        }

        // VarFileInfo -> Translation (0x0409, 0x04B0)
        byte[] varBlock;
        using (var ms = new MemoryStream())
        using (var bw = new BinaryWriter(ms)) {
            bw.Write((ushort)0);
            bw.Write((ushort)4); // 4 bytes value
            bw.Write((ushort)0); // binary
            bw.Write(Encoding.Unicode.GetBytes("Translation\0"));
            Align4(ms);
            bw.Write((ushort)0x0409);
            bw.Write((ushort)0x04B0);
            long end = ms.Position;
            ms.Position = 0;
            bw.Write((ushort)end);
            varBlock = ms.ToArray();
        }

        byte[] varFileInfo;
        using (var ms = new MemoryStream())
        using (var bw = new BinaryWriter(ms)) {
            bw.Write((ushort)0);
            bw.Write((ushort)0);
            bw.Write((ushort)1);
            bw.Write(Encoding.Unicode.GetBytes("VarFileInfo\0"));
            Align4(ms);
            bw.Write(varBlock);
            long end = ms.Position;
            ms.Position = 0;
            bw.Write((ushort)end);
            varFileInfo = ms.ToArray();
        }

        // VS_FIXEDFILEINFO (52 bytes)
        byte[] fixedInfo;
        using (var ms = new MemoryStream())
        using (var bw = new BinaryWriter(ms)) {
            uint msVer = ((uint)major << 16) | minor;
            uint lsVer = ((uint)patch << 16) | build;
            bw.Write(0xFEEF04BDu); // dwSignature
            bw.Write(0x00010000u); // dwStrucVersion
            bw.Write(msVer);       // dwFileVersionMS
            bw.Write(lsVer);       // dwFileVersionLS
            bw.Write(msVer);       // dwProductVersionMS
            bw.Write(lsVer);       // dwProductVersionLS
            bw.Write(0x3Fu);       // dwFileFlagsMask
            bw.Write(0u);          // dwFileFlags
            bw.Write(0x00040004u); // VOS_NT_WINDOWS32
            bw.Write(0x00000001u); // VFT_APP
            bw.Write(0u);          // dwFileSubtype
            bw.Write(0u);          // dwFileDateMS
            bw.Write(0u);          // dwFileDateLS
            fixedInfo = ms.ToArray();
        }

        // Root VS_VERSION_INFO
        using (var ms = new MemoryStream())
        using (var bw = new BinaryWriter(ms)) {
            bw.Write((ushort)0);
            bw.Write((ushort)fixedInfo.Length);
            bw.Write((ushort)0); // binary value
            bw.Write(Encoding.Unicode.GetBytes("VS_VERSION_INFO\0"));
            Align4(ms);
            bw.Write(fixedInfo);
            Align4(ms);
            bw.Write(stringFileInfo);
            bw.Write(varFileInfo);
            long end = ms.Position;
            ms.Position = 0;
            bw.Write((ushort)end);
            return ms.ToArray();
        }
    }

    public static void EmbedAll(
        string exePath, string icoPath,
        ushort major, ushort minor, ushort patch, ushort build,
        string version4, string productName, string description,
        string fileName, string internalName, string company, string copyright)
    {
        byte[] ico = File.ReadAllBytes(icoPath);
        ushort count = BitConverter.ToUInt16(ico, 4);

        IntPtr hUpdate = BeginUpdateResourceW(exePath, false);
        if (hUpdate == IntPtr.Zero)
            throw new Exception("BeginUpdateResourceW failed: " + Marshal.GetLastWin32Error());

        byte[] grp = new byte[6 + 14 * count];
        Array.Copy(ico, 0, grp, 0, 6);

        for (int i = 0; i < count; i++) {
            int srcEntry = 6 + i * 16;
            int dstEntry = 6 + i * 14;
            ushort iconId = (ushort)(i + 1);

            Array.Copy(ico, srcEntry, grp, dstEntry, 12);
            byte[] idBytes = BitConverter.GetBytes(iconId);
            grp[dstEntry + 12] = idBytes[0];
            grp[dstEntry + 13] = idBytes[1];

            uint size = BitConverter.ToUInt32(ico, srcEntry + 8);
            uint offset = BitConverter.ToUInt32(ico, srcEntry + 12);
            byte[] img = new byte[size];
            Array.Copy(ico, offset, img, 0, size);

            if (!UpdateResourceW(hUpdate, RT_ICON, new IntPtr(iconId), LANG_NEUTRAL, img, size))
                throw new Exception("UpdateResourceW(RT_ICON) failed: " + Marshal.GetLastWin32Error());
        }

        if (!UpdateResourceW(hUpdate, RT_GROUP_ICON, new IntPtr(1), LANG_NEUTRAL, grp, (uint)grp.Length))
            throw new Exception("UpdateResourceW(RT_GROUP_ICON) failed: " + Marshal.GetLastWin32Error());

        byte[] verData = BuildVersionInfo(
            major, minor, patch, build, version4,
            productName, description, fileName, internalName, company, copyright);

        if (!UpdateResourceW(hUpdate, RT_VERSION, new IntPtr(1), 0x0409, verData, (uint)verData.Length))
            throw new Exception("UpdateResourceW(RT_VERSION) failed: " + Marshal.GetLastWin32Error());

        if (!EndUpdateResourceW(hUpdate, false))
            throw new Exception("EndUpdateResourceW failed: " + Marshal.GetLastWin32Error());
    }
}
"@

[PeResourceTool]::EmbedAll(
    $resolvedExe, $resolvedIco,
    $vMajor, $vMinor, $vPatch, $vBuild, $versionStr4,
    "Hiddeit", $description, "hiddeit.exe", "hiddeit", "J-Ciro", "Copyright (c) 2026 J-Ciro"
)

$info = [System.Diagnostics.FileVersionInfo]::GetVersionInfo($resolvedExe)
Write-Host "Embedded resources OK -> ProductName=$($info.ProductName) FileVersion=$($info.FileVersion) Description=$($info.FileDescription)"
