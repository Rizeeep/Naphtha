using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using Microsoft.Win32.SafeHandles;

namespace Naphtha.Installer
{
    public class InstallerException : Exception
    {
        public InstallerException(string message) : base(message) { }
    }

    public static class Util
    {
        public static string Sha256(string path)
        {
            using (var sha = SHA256.Create())
            using (var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read, 1 << 20))
            {
                return Hex(sha.ComputeHash(stream));
            }
        }

        public static string Hex(byte[] bytes)
        {
            var text = new StringBuilder(bytes.Length * 2);
            foreach (var b in bytes) text.Append(b.ToString("x2"));
            return text.ToString();
        }

        public static bool SameHash(string a, string b)
        {
            return a != null && b != null && string.Equals(a.Trim(), b.Trim(), StringComparison.OrdinalIgnoreCase);
        }

        public static void Copy(string from, string to)
        {
            Directory.CreateDirectory(Path.GetDirectoryName(to));
            File.Copy(from, to, true);
        }

        public static void Replace(string from, string to)
        {
            Directory.CreateDirectory(Path.GetDirectoryName(to));
            var staged = to + ".new";
            File.Copy(from, staged, true);
            if (File.Exists(to))
            {
                File.SetAttributes(to, FileAttributes.Normal);
                File.Delete(to);
            }
            File.Move(staged, to);
        }

        public static string Relative(string root, string full)
        {
            var prefix = Path.GetFullPath(root).TrimEnd('\\') + "\\";
            var path = Path.GetFullPath(full);
            if (!path.StartsWith(prefix, StringComparison.OrdinalIgnoreCase))
                throw new InstallerException("Path outside of its folder: " + full);
            return path.Substring(prefix.Length);
        }

        public static string Inside(string root, string relative)
        {
            var full = Path.GetFullPath(Path.Combine(root, relative.Replace('/', '\\')));
            Relative(root, full);
            return full;
        }

        public static string Size(long bytes)
        {
            if (bytes >= 1L << 30) return (bytes / (double)(1L << 30)).ToString("0.0") + " GB";
            if (bytes >= 1L << 20) return (bytes / (double)(1L << 20)).ToString("0") + " MB";
            return (bytes / 1024.0).ToString("0") + " KB";
        }

        [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
        static extern SafeFileHandle CreateFile(string name, uint access, uint share, IntPtr security, uint creation, uint flags, IntPtr template);

        [DllImport("kernel32.dll", SetLastError = true)]
        static extern bool DeviceIoControl(SafeFileHandle device, uint code, ref ushort input, uint size, IntPtr output, uint outputSize, out uint returned, IntPtr overlapped);

        public static bool Compress(string folder)
        {
            try
            {
                const uint readWrite = 0xC0000000, shareAll = 7, openExisting = 3, backupSemantics = 0x02000000, setCompression = 0x9C040;
                using (var handle = CreateFile(folder, readWrite, shareAll, IntPtr.Zero, openExisting, backupSemantics, IntPtr.Zero))
                {
                    if (handle.IsInvalid) return false;
                    ushort format = 1;
                    uint returned;
                    return DeviceIoControl(handle, setCompression, ref format, 2, IntPtr.Zero, 0, out returned, IntPtr.Zero);
                }
            }
            catch (Exception)
            {
                return false;
            }
        }

        public static long FreeSpace(string path)
        {
            var root = Path.GetPathRoot(Path.GetFullPath(path));
            return new DriveInfo(root).AvailableFreeSpace;
        }

        public static List<string> Running(IEnumerable<string> processNames)
        {
            var found = new List<string>();
            foreach (var name in processNames)
            {
                var processes = Process.GetProcessesByName(name);
                if (processes.Length > 0) found.Add(name + ".exe");
                foreach (var p in processes) p.Dispose();
            }
            return found;
        }

        public static void DeleteEmptyFolders(string folder, string stopAt)
        {
            while (folder != null && folder.Length > stopAt.Length && Directory.Exists(folder)
                && Directory.GetFileSystemEntries(folder).Length == 0)
            {
                Directory.Delete(folder);
                folder = Path.GetDirectoryName(folder);
            }
        }
    }
}
