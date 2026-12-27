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
            using (var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete, 1 << 20))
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
            Swap(staged, to);
        }

        static void Swap(string staged, string to)
        {
            File.SetAttributes(staged, FileAttributes.Normal);
            for (var tries = 0; ; tries++)
            {
                try
                {
                    if (!File.Exists(to))
                    {
                        File.Move(staged, to);
                        return;
                    }
                    File.SetAttributes(to, FileAttributes.Normal);
                    try { File.Replace(staged, to, null, true); }
                    catch (IOException error)
                    {
                        var code = error.HResult & 0xFFFF;
                        if (code != 1 && code != 50 && code != 87) throw;
                        Exchange(staged, to);
                    }
                    return;
                }
                catch (Exception error)
                {
                    if (tries < 10 && (error is IOException || error is UnauthorizedAccessException) && File.Exists(staged))
                    {
                        System.Threading.Thread.Sleep(200);
                        continue;
                    }
                    try { File.Delete(staged); }
                    catch (IOException) { }
                    catch (UnauthorizedAccessException) { }
                    throw;
                }
            }
        }

        static void Exchange(string staged, string to)
        {
            var aside = to + ".old";
            File.Delete(aside);
            File.Move(to, aside);
            try { File.Move(staged, to); }
            catch (Exception)
            {
                File.Move(aside, to);
                throw;
            }
            File.Delete(aside);
        }

        public static void Write(string path, string text)
        {
            var staged = path + ".new";
            var bytes = new UTF8Encoding(false).GetBytes(text);
            using (var stream = new FileStream(staged, FileMode.Create, FileAccess.Write))
            {
                stream.Write(bytes, 0, bytes.Length);
                stream.Flush(true);
            }
            Swap(staged, path);
        }

        const string Spare = ".bak";

        public static void WriteRecord(string path, string text)
        {
            Write(path, text);
            Write(path + Spare, text);
        }

        public static System.Collections.Generic.Dictionary<string, object> ReadRecord(string path, string key)
        {
            if (!File.Exists(path)) return null;
            return Whole(path, key) ?? (File.Exists(path + Spare) ? Whole(path + Spare, key) : null);
        }

        static System.Collections.Generic.Dictionary<string, object> Whole(string path, string key)
        {
            try
            {
                var record = Json.Parse(File.ReadAllText(path, Encoding.UTF8)) as System.Collections.Generic.Dictionary<string, object>;
                return record != null && record.ContainsKey(key) ? record : null;
            }
            catch (ArgumentException) { return null; }
            catch (InvalidOperationException) { return null; }
        }

        public static void MatchRecord(string path, string key)
        {
            if (!File.Exists(path)) File.Delete(path + Spare);
            else if (Whole(path, key) != null) File.Copy(path, path + Spare, true);
        }

        public static void MendRecord(string path, string key)
        {
            if (File.Exists(path) && Whole(path, key) == null && ReadRecord(path, key) != null) File.Copy(path + Spare, path, true);
        }

        public static void Delete(string file)
        {
            if (!File.Exists(file)) return;
            File.SetAttributes(file, FileAttributes.Normal);
            File.Delete(file);
        }

        public static void RequireFree(System.Collections.Generic.IEnumerable<string> files)
        {
            foreach (var file in files)
                for (var tries = 0; File.Exists(file); tries++)
                {
                    using (var handle = CreateFile(file, 0x00010000, 7, IntPtr.Zero, 3, 0, IntPtr.Zero))
                        if (!handle.IsInvalid || Marshal.GetLastWin32Error() != 32) break;
                    if (tries == 5) throw new InstallerException(Strings.Format("FileInUse", file));
                    System.Threading.Thread.Sleep(200);
                }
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
