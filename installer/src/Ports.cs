using System;
using System.Collections.Generic;
using System.IO;
using System.Text;
using Microsoft.Win32;

namespace Naphtha.Installer
{
    public class PortKind
    {
        public string Id;
        public string Name;
        public string[] Executables;
        public string[] Processes;
        public string Marker;
        public string LockFile;
        public string PendingUpdate;
        public Func<IEnumerable<string>> Candidates;
        public string Versions;
        public string Mods;
        public string Card;
        public string CardNote;
        public string MenuFile;
        public string MenuKey;
        public bool SlowStart;
    }

    public class PortInstall
    {
        public PortKind Kind;
        public string Root;

        public string Full(string relative) { return Path.Combine(Root, relative); }

        public List<string> Executables()
        {
            var found = new List<string>();
            if (Kind.Versions != null)
            {
                if (!Directory.Exists(Full(Kind.Versions))) return found;
                var folders = Directory.GetDirectories(Full(Kind.Versions));
                Array.Sort(folders, StringComparer.OrdinalIgnoreCase);
                foreach (var folder in folders)
                {
                    var exe = Path.Combine(Kind.Versions, Path.GetFileName(folder), Kind.Executables[0]);
                    if (File.Exists(Full(exe))) found.Add(exe);
                }
                return found;
            }
            foreach (var exe in Kind.Executables) if (File.Exists(Full(exe))) found.Add(exe);
            return found;
        }

        public string ModsDir
        {
            get { return Kind.Mods != null ? Full(Kind.Mods) : Path.Combine(Path.GetDirectoryName(Full(Executables()[0])), "mods"); }
        }

        public string DataDir { get { return Path.Combine(Root, "_mod"); } }

        public override string ToString() { return Kind.Name + "  -  " + Root; }
    }

    public static class Ports
    {
        public static readonly PortKind[] Kinds =
        {
            new PortKind
            {
                Id = "vodka",
                Name = "Vodka",
                Executables = new[] { "vodka.exe", "bin\\vodka.exe" },
                Processes = new[] { "vodka" },
                LockFile = ".vodka-install.lock",
                Candidates = () => new[]
                {
                    VodkaConfigured(),
                    Registry("Software\\VODKA", "InstallDir"),
                    Registry("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\VODKA", "InstallLocation"),
                    Local("VODKA"),
                },
            },
            new PortKind
            {
                Id = "bogdy",
                Name = "VIctory Bogdy",
                Executables = new[] { "victory-amd.exe" },
                Processes = new[] { "victory-amd" },
                Candidates = () => Search(Local("VIctoryBogdy"), "victory-amd.exe", 4),
                Card = "AMD",
                CardNote = "CardAmd",
            },
            new PortKind
            {
                Id = "suspect",
                Name = "VIctory Suspect",
                Executables = new[] { "victory-suspect.exe" },
                Processes = new[] { "victory-suspect", "victory-suspect-launcher", "VIctory Suspect Launcher" },
                MenuFile = "launcher\\config.json",
                MenuKey = "mod_menu",
                Versions = "versions",
                Mods = "mods",
                Candidates = () => new[] { Environment.GetEnvironmentVariable("VICTORY_SUSPECT_HOME"), Local("VIctorySuspect") },
                Card = "NVIDIA",
                CardNote = "CardNvidia",
                SlowStart = true,
            },
            new PortKind
            {
                Id = "lmb",
                Name = "larp-more-better",
                Executables = new[] { "bin\\larp.exe", "bin\\larp-znver5.exe" },
                Processes = new[] { "larp", "larp-znver5", "larp-alderlake" },
                Marker = "bin\\version.json",
                PendingUpdate = ".launcher-update",
                Candidates = () => new string[0],
            },
        };

        static string Registry(string key, string value)
        {
            try
            {
                using (var opened = Microsoft.Win32.Registry.CurrentUser.OpenSubKey(key))
                    return opened == null ? null : opened.GetValue(value) as string;
            }
            catch (Exception) { return null; }
        }

        static string Local(string folder)
        {
            return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), folder);
        }

        static string VodkaConfigured()
        {
            try
            {
                var file = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData),
                    "app.skuza.vodka", "launcher-config.json");
                if (!File.Exists(file)) return null;
                var config = Json.Parse(File.ReadAllText(file, Encoding.UTF8).TrimStart('\uFEFF'));
                var exe = Json.Text(Json.Get(config, "paths"), "larpExe");
                return string.IsNullOrEmpty(exe) ? null : Path.GetDirectoryName(exe);
            }
            catch (Exception) { return null; }
        }

        static IEnumerable<string> Search(string folder, string file, int depth)
        {
            var found = new List<string>();
            Search(folder, file, depth, found);
            return found;
        }

        static void Search(string folder, string file, int depth, List<string> found)
        {
            try
            {
                if (!Directory.Exists(folder)) return;
                if (File.Exists(Path.Combine(folder, file))) found.Add(folder);
                if (depth == 0) return;
                foreach (var inner in Directory.GetDirectories(folder)) Search(inner, file, depth - 1, found);
            }
            catch (Exception) { }
        }

        static IEnumerable<string> Remembered()
        {
            var paths = new List<string>();
            try
            {
                using (var key = Microsoft.Win32.Registry.CurrentUser.OpenSubKey("Software\\Microsoft\\DirectX\\UserGpuPreferences"))
                    if (key != null) paths.AddRange(key.GetValueNames());
                using (var key = Microsoft.Win32.Registry.CurrentUser.OpenSubKey("System\\GameConfigStore\\Children"))
                {
                    if (key != null)
                    {
                        foreach (var name in key.GetSubKeyNames())
                            using (var child = key.OpenSubKey(name))
                            {
                                var path = child == null ? null : child.GetValue("MatchedExeFullPath") as string;
                                if (path != null) paths.Add(path);
                            }
                    }
                }
            }
            catch (Exception) { }
            return paths;
        }

        public static List<PortInstall> Detect()
        {
            var found = new List<PortInstall>();
            foreach (var kind in Kinds)
                foreach (var candidate in kind.Candidates())
                    Add(found, At(candidate, kind));

            foreach (var path in Remembered())
            {
                try
                {
                    if (!path.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) || !File.Exists(path)) continue;
                    var leaf = Path.GetFileName(path);
                    foreach (var kind in Kinds)
                        foreach (var exe in kind.Executables)
                            if (string.Equals(Path.GetFileName(exe), leaf, StringComparison.OrdinalIgnoreCase))
                                Add(found, At(Path.GetDirectoryName(path), kind));
                }
                catch (Exception) { }
            }
            return found;
        }

        static readonly string[] Ours = { "Kerosene.asi", "Dibujo.asi", "Armas.asi", "ViceHook.dll", "xinput1_4.dll" };

        public static List<string> OtherPlugins(PortInstall port)
        {
            var found = new List<string>();
            if (!Directory.Exists(port.ModsDir)) return found;
            foreach (var file in Directory.GetFiles(port.ModsDir))
            {
                var name = Path.GetFileName(file);
                var plugin = name.EndsWith(".asi", StringComparison.OrdinalIgnoreCase) || name.EndsWith(".dll", StringComparison.OrdinalIgnoreCase);
                if (plugin && Array.FindIndex(Ours, own => own.Equals(name, StringComparison.OrdinalIgnoreCase)) < 0) found.Add(name);
            }
            return found;
        }

        public static PortInstall At(string folder)
        {
            foreach (var kind in Kinds)
            {
                var port = At(folder, kind);
                if (port != null) return port;
            }
            return null;
        }

        static PortInstall At(string folder, PortKind kind)
        {
            if (string.IsNullOrEmpty(folder) || !Directory.Exists(folder)) return null;
            folder = Path.GetFullPath(folder).TrimEnd('\\');
            if (kind.Versions != null)
            {
                for (var depth = 0; depth < 3 && folder != null; depth++, folder = Path.GetDirectoryName(folder))
                {
                    var port = new PortInstall { Kind = kind, Root = folder };
                    if (port.Executables().Count > 0) return port;
                }
                return null;
            }
            foreach (var exe in kind.Executables)
            {
                var root = folder;
                for (var depth = exe.Split('\\').Length; depth > 0 && root != null; depth--)
                {
                    if (File.Exists(Path.Combine(root, exe))
                        && (kind.Marker == null || File.Exists(Path.Combine(root, kind.Marker))))
                        return new PortInstall { Kind = kind, Root = root };
                    root = Path.GetDirectoryName(root);
                }
            }
            return null;
        }

        static void Add(List<PortInstall> found, PortInstall port)
        {
            if (port == null) return;
            if (found.Exists(p => string.Equals(p.Root, port.Root, StringComparison.OrdinalIgnoreCase) && p.Kind == port.Kind)) return;
            found.Add(port);
        }

        public static bool OwnMenuOn(PortInstall port)
        {
            if (port.Kind.MenuFile == null) return false;
            var file = port.Full(port.Kind.MenuFile);
            if (!File.Exists(file)) return true;
            var found = System.Text.RegularExpressions.Regex.Match(File.ReadAllText(file, Encoding.UTF8),
                "\"" + port.Kind.MenuKey + "\"\\s*:\\s*(true|false)");
            return !found.Success || found.Groups[1].Value == "true";
        }

        public static void SetOwnMenu(PortInstall port, bool on)
        {
            var file = port.Full(port.Kind.MenuFile);
            var key = "\"" + port.Kind.MenuKey + "\"";
            var value = on ? "true" : "false";
            if (!File.Exists(file))
            {
                if (on) return;
                Directory.CreateDirectory(Path.GetDirectoryName(file));
                File.WriteAllText(file, "{\n  " + key + ": false,\n  \"defaults_round\": 2\n}\n", new UTF8Encoding(false));
                return;
            }
            var text = File.ReadAllText(file, Encoding.UTF8);
            var pattern = new System.Text.RegularExpressions.Regex(key + "\\s*:\\s*(true|false)");
            if (pattern.IsMatch(text)) text = pattern.Replace(text, key + ": " + value, 1);
            else
            {
                var open = text.IndexOf('{');
                if (open < 0) return;
                var round = text.Contains("\"defaults_round\"") ? "" : "\n  \"defaults_round\": 1,";
                text = text.Substring(0, open + 1) + "\n  " + key + ": " + value + "," + round + text.Substring(open + 1);
            }
            File.WriteAllText(file, text, new UTF8Encoding(false));
        }

        public static List<string> Cards()
        {
            var names = new List<string>();
            try
            {
                using (var cards = Microsoft.Win32.Registry.LocalMachine.OpenSubKey(
                    "SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}"))
                {
                    if (cards == null) return names;
                    foreach (var name in cards.GetSubKeyNames())
                    {
                        try
                        {
                            using (var card = cards.OpenSubKey(name))
                            {
                                var text = card == null ? null : card.GetValue("DriverDesc") as string;
                                if (!string.IsNullOrEmpty(text)) names.Add(text);
                            }
                        }
                        catch (System.Security.SecurityException) { }
                    }
                }
            }
            catch (Exception) { }
            return names;
        }

        public static bool HasCard(PortKind kind)
        {
            if (kind.Card == null) return true;
            var cards = Cards();
            if (cards.Count == 0) return true;
            var names = kind.Card == "AMD" ? new[] { "AMD", "Radeon" } : new[] { "NVIDIA", "GeForce" };
            return cards.Exists(card => Array.Exists(names, n => card.IndexOf(n, StringComparison.OrdinalIgnoreCase) >= 0));
        }

        public static IEnumerable<string> AllProcesses()
        {
            foreach (var kind in Kinds) foreach (var name in kind.Processes) yield return name;
        }

        public static string Busy(PortInstall port)
        {
            var running = Util.Running(port.Kind.Processes);
            if (running.Count > 0) return Strings.Format("GameOpen", string.Join(", ", running));
            if (port.Kind.PendingUpdate != null && (File.Exists(port.Full(port.Kind.PendingUpdate))
                || Directory.Exists(port.Full(port.Kind.PendingUpdate)))) return Strings.Get("UpdatePending");
            if (port.Kind.LockFile != null && File.Exists(port.Full(port.Kind.LockFile)))
            {
                try
                {
                    using (new FileStream(port.Full(port.Kind.LockFile), FileMode.Open, FileAccess.ReadWrite, FileShare.None)) { }
                }
                catch (IOException) { return Strings.Get("PortBusy"); }
                catch (UnauthorizedAccessException) { return Strings.Get("PortBusy"); }
            }
            return null;
        }

        const string SignedList = "launcher-manifest.json";
        const string LmbSettings = "lmb.toml";

        public static bool NeedsCustomBinary(PortInstall port)
        {
            if (port.Kind.Id != "lmb" || !File.Exists(port.Full(SignedList))) return false;
            var file = port.Full(LmbSettings);
            return !File.Exists(file) || AllowCustomBinary(File.ReadAllText(file, Encoding.UTF8)) != null;
        }

        public static string SettingsFile(PortInstall port) { return LmbSettings; }

        public static string AllowCustomBinary(string text)
        {
            const string Line = "allow_custom_binary = true";
            var lines = new List<string>(text.Replace("\r\n", "\n").Split('\n'));
            var section = lines.FindIndex(l => l.Trim() == "[launcher]");
            if (section < 0)
            {
                if (lines.Count > 0 && lines[lines.Count - 1].Trim() != "") lines.Add("");
                lines.Add("[launcher]");
                lines.Add(Line);
                lines.Add("");
                return string.Join("\r\n", lines.ToArray());
            }
            for (var i = section + 1; i < lines.Count && !lines[i].TrimStart().StartsWith("[", StringComparison.Ordinal); i++)
            {
                var entry = lines[i].Split('#')[0].Replace(" ", "").Replace("\t", "");
                if (!entry.StartsWith("allow_custom_binary=", StringComparison.Ordinal)) continue;
                if (entry == "allow_custom_binary=true") return null;
                lines[i] = Line;
                return string.Join("\r\n", lines.ToArray());
            }
            lines.Insert(section + 1, Line);
            return string.Join("\r\n", lines.ToArray());
        }
    }
}
