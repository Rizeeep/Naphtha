using System;
using System.Collections.Generic;
using System.Globalization;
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
        public string VersionKey;
        public string Mods;
        public string Card;
        public string CardNote;
        public string MenuFile;
        public string MenuKey;
        public bool SlowStart;
        public string Program;
        public string[] Converted;
        public string[] ConvertedNote;
        public string[] Hosted;
        public string PluginHost;
        public string EarlyLoader;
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
            get
            {
                if (Kind.Mods != null) return Full(Kind.Mods);
                var found = Executables();
                return Path.Combine(Path.GetDirectoryName(Full(found.Count > 0 ? found[0] : Kind.Executables[0])), "mods");
            }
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
                VersionKey = "selected",
                Mods = "mods",
                Candidates = () => new[] { Environment.GetEnvironmentVariable("VICTORY_SUSPECT_HOME"), Local("VIctorySuspect") },
                Card = "NVIDIA",
                CardNote = "CardNvidia",
                SlowStart = true,
            },
            new PortKind
            {
                Id = "lmb-native",
                Name = "larp-more-better",
                Executables = new[] { "tools\\larp_runtime.dll", "tools\\larp_runtime_znver5.dll" },
                Processes = new[] { "larp", "larp-launcher", "larp-convert", "larp-baker", "larp-shader-baker" },
                Marker = "release-manifest.json",
                PendingUpdate = ".launcher-update",
                Candidates = () => new[] { Local("larp-more-better") },
                Mods = "mods",
                Program = "larp.exe",
                Converted = new[] { "larp_runtime.dll", "native_vi_runtime.dll" },
                ConvertedNote = new[] { "larp-manifest.json", "native-vi-manifest.json" },
                Hosted = new[] { "bin\\larp.exe", "bin\\larp-znver5.exe", "bin\\larp-alderlake.exe" },
                PluginHost = "ViceHook.dll",
                EarlyLoader = "xinput1_4.dll",
            },
            new PortKind
            {
                Id = "lmb",
                Name = "larp-more-better",
                Executables = new[] { "bin\\larp.exe", "bin\\larp-znver5.exe" },
                Processes = new[] { "larp", "larp-znver5", "larp-alderlake" },
                Marker = "bin\\version.json",
                PendingUpdate = ".launcher-update",
                Candidates = () => new[] { Local("larp-more-better") },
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
                    Add(found, Latest(At(candidate, kind)));

            foreach (var path in Remembered())
            {
                try
                {
                    if (!path.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) || !File.Exists(path)) continue;
                    var leaf = Path.GetFileName(path);
                    foreach (var kind in Kinds)
                        foreach (var exe in kind.Program != null ? new[] { kind.Program } : kind.Executables)
                            if (string.Equals(Path.GetFileName(exe), leaf, StringComparison.OrdinalIgnoreCase))
                                Add(found, Latest(At(Path.GetDirectoryName(path), kind)));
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

        public static PortInstall Earlier(PortInstall port)
        {
            return port.Kind.Id != "lmb-native" ? null : new PortInstall { Kind = Array.Find(Kinds, k => k.Id == "lmb"), Root = port.Root };
        }

        static PortInstall Latest(PortInstall port)
        {
            if (port == null || port.Kind.Id != "lmb") return port;
            return At(port.Root, Array.Find(Kinds, k => k.Id == "lmb-native")) ?? port;
        }

        static void Add(List<PortInstall> found, PortInstall port)
        {
            if (port == null) return;
            if (found.Exists(p => string.Equals(p.Root, port.Root, StringComparison.OrdinalIgnoreCase) && p.Kind == port.Kind)) return;
            found.Add(port);
        }

        public static string Plays(PortInstall port)
        {
            if (port.Kind.Versions == null) return null;
            try
            {
                var found = new List<Release>();
                foreach (var exe in port.Executables())
                {
                    var tag = Path.GetFileName(Path.GetDirectoryName(exe));
                    if (IsTag(tag)) found.Add(new Release(tag, port.Full(Path.GetDirectoryName(exe))));
                }
                if (found.Count == 0) return null;
                var chosen = Chosen(port);
                if (found.Exists(release => release.Tag == chosen)) return chosen;
                found.Sort((a, b) => b.CompareTo(a));
                return found[0].Tag;
            }
            catch (IOException) { return null; }
            catch (UnauthorizedAccessException) { return null; }
        }

        public static string Chosen(PortInstall port)
        {
            if (port.Kind.VersionKey == null || !File.Exists(port.Full(port.Kind.MenuFile))) return null;
            try { return Json.Get(Json.Parse(File.ReadAllText(port.Full(port.Kind.MenuFile), new UTF8Encoding(false, true))), port.Kind.VersionKey) as string; }
            catch (Exception) { return null; }
        }

        static bool IsTag(string name)
        {
            return name.Length <= 64 && !name.Contains("..") && System.Text.RegularExpressions.Regex.IsMatch(name, "\\Av[A-Za-z0-9.-]*\\z");
        }

        class Release : IComparable<Release>
        {
            const string Note = "suspect-install.json";

            public readonly string Tag;
            readonly ulong[] numbers = new ulong[3];
            readonly string[] trial;
            readonly long installed;

            public Release(string tag, string folder)
            {
                Tag = tag;
                string version = null;
                try
                {
                    var note = Json.Parse(File.ReadAllText(Path.Combine(folder, Note), Encoding.UTF8));
                    version = Json.Get(note, "version") as string;
                    installed = Json.Number(note, "installed");
                }
                catch (Exception) { version = null; installed = 0; }
                if (string.IsNullOrEmpty(version)) version = tag;
                version = version.TrimStart('v');
                var dash = version.IndexOf('-');
                var core = (dash < 0 ? version : version.Substring(0, dash)).Split('.');
                for (var i = 0; i < numbers.Length && i < core.Length; i++) ulong.TryParse(core[i], NumberStyles.None, CultureInfo.InvariantCulture, out numbers[i]);
                trial = dash < 0 ? new string[0] : version.Substring(dash + 1).Split(new[] { '.' }, StringSplitOptions.RemoveEmptyEntries);
                if (dash >= 0 && dash == version.Length - 1) trial = new string[0];
            }

            public int CompareTo(Release other)
            {
                for (var i = 0; i < numbers.Length; i++)
                    if (numbers[i] != other.numbers[i]) return numbers[i].CompareTo(other.numbers[i]);
                if ((trial.Length == 0) != (other.trial.Length == 0)) return trial.Length == 0 ? 1 : -1;
                for (var i = 0; i < Math.Min(trial.Length, other.trial.Length); i++)
                {
                    var order = Part(trial[i], other.trial[i]);
                    if (order != 0) return order;
                }
                if (trial.Length != other.trial.Length) return trial.Length.CompareTo(other.trial.Length);
                return installed != other.installed ? installed.CompareTo(other.installed) : string.CompareOrdinal(other.Tag, Tag);
            }

            static int Part(string a, string b)
            {
                ulong left, right;
                var numeric = ulong.TryParse(a, NumberStyles.None, CultureInfo.InvariantCulture, out left);
                if (numeric != ulong.TryParse(b, NumberStyles.None, CultureInfo.InvariantCulture, out right)) return numeric ? -1 : 1;
                return numeric ? left.CompareTo(right) : string.CompareOrdinal(a, b);
            }
        }

        static readonly string[] HostedNotes = { "larp-hosted-legacy.json", "native-vi-hosted-legacy.json" };

        public static List<string> PlaysHosted(PortInstall port)
        {
            var found = new List<string>();
            if (port.Kind.Hosted == null) return found;
            foreach (var exe in port.Kind.Hosted) if (File.Exists(port.Full(exe))) found.Add(exe);
            if (found.Count > 0 && !HostedPending(port) && HasNative(port)) found.Clear();
            return found;
        }

        static bool HostedPending(PortInstall port)
        {
            var note = Array.Find(HostedNotes, name => File.Exists(port.Full(name)));
            if (note == null) return false;
            try { return Json.Get(Json.Parse(File.ReadAllText(port.Full(note), Encoding.UTF8)), "state") as string != "Superseded"; }
            catch (Exception) { return true; }
        }

        static bool HasNative(PortInstall port)
        {
            if (File.Exists(port.Full("Native-VI.exe"))) return true;
            if (!File.Exists(port.Full(port.Kind.Program))) return false;
            if (File.Exists(port.Full(port.Kind.ConvertedNote[0]))) return true;
            try
            {
                using (var stream = new FileStream(port.Full(port.Kind.Program), FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
                {
                    var head = new byte[65536];
                    var read = stream.Read(head, 0, head.Length);
                    return Encoding.ASCII.GetString(head, 0, read).Contains(".nvi");
                }
            }
            catch (IOException) { return true; }
            catch (UnauthorizedAccessException) { return true; }
        }

        public static string RuntimeOverride(PortInstall port)
        {
            var file = port.Full(LmbSettings);
            if (port.Kind.Converted == null || !File.Exists(file)) return null;
            var found = System.Text.RegularExpressions.Regex.Match(File.ReadAllText(file, Encoding.UTF8),
                "(?m)^[ \\t]*[\"']?(?:LARP_RUNTIME_DLL|LARP_NATIVE_VI_RUNTIME)[\"']?[ \\t]*=[ \\t]*(\\S.*?)\\s*$");
            return found.Success ? found.Groups[1].Value : null;
        }

        public static string Converted(PortInstall port)
        {
            if (port.Kind.Converted == null) return null;
            for (var i = 0; i < port.Kind.Converted.Length; i++)
                if (File.Exists(port.Full(port.Kind.ConvertedNote[i])))
                    return File.Exists(port.Full(port.Kind.Converted[i])) ? port.Kind.Converted[i] : null;
            return Array.Find(port.Kind.Converted, name => File.Exists(port.Full(name)));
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

        const string HostKey = "LARP_PLUGIN_HOST";

        public static string PluginHost(string text)
        {
            var inside = false;
            string host = null;
            foreach (var raw in text.Replace("\r\n", "\n").Split('\n'))
            {
                if (IsSection(raw)) inside = IsOverrides(raw);
                else if (inside && IsHost(raw)) host = Value(raw);
            }
            return host;
        }

        static bool IsSection(string line) { return line.TrimStart().StartsWith("[", StringComparison.Ordinal); }

        static bool IsOverrides(string line)
        {
            return line.Split('#')[0].Replace(" ", "").Replace("\t", "").TrimStart('\uFEFF') == "[overrides]";
        }

        static bool IsHost(string line)
        {
            var equals = line.IndexOf('=');
            return equals > 0 && string.Equals(line.Substring(0, equals).Trim().Trim('"', '\''), HostKey, StringComparison.OrdinalIgnoreCase);
        }

        static string Value(string line)
        {
            var value = line.Substring(line.IndexOf('=') + 1).Trim();
            if (value.Length > 0 && (value[0] == '"' || value[0] == '\''))
            {
                var end = value.IndexOf(value[0], 1);
                return end > 0 ? value.Substring(1, end - 1) : value.Substring(1);
            }
            return value.Split('#')[0].Trim();
        }

        public static string WithPluginHost(string text, string host)
        {
            var lines = new List<string>(text.Replace("\r\n", "\n").Split('\n'));
            var inside = false;
            for (var i = 0; i < lines.Count;)
            {
                if (IsSection(lines[i])) inside = IsOverrides(lines[i]);
                if (inside && IsHost(lines[i])) lines.RemoveAt(i);
                else i++;
            }
            var start = lines.FindIndex(IsOverrides);
            if (host == null && start >= 0)
            {
                var end = start + 1;
                while (end < lines.Count && lines[end].Trim() == "") end++;
                if (end == lines.Count) lines.RemoveRange(start, end - start);
                else if (lines[end].TrimStart().StartsWith("[", StringComparison.Ordinal)) lines.RemoveRange(start, end - start);
            }
            if (host != null)
            {
                if (start < 0)
                {
                    while (lines.Count > 0 && lines[lines.Count - 1].Trim() == "") lines.RemoveAt(lines.Count - 1);
                    if (lines.Count > 0) lines.Add("");
                    lines.Add("[overrides]");
                    lines.Add("");
                    start = lines.Count - 2;
                }
                lines.Insert(start + 1, HostKey + " = \"" + host + "\"");
            }
            return string.Join(text.Contains("\r\n") ? "\r\n" : "\n", lines.ToArray());
        }

        public static string CustomBinaryAs(string text, string other)
        {
            var lines = new List<string>(text.Replace("\r\n", "\n").Split('\n'));
            var others = new List<string>(other.Replace("\r\n", "\n").Split('\n'));
            int at = CustomBinary(lines), was = CustomBinary(others);
            if (at < 0) return text;
            if (was < 0) lines.RemoveAt(at);
            else lines[at] = others[was];
            return string.Join(text.Contains("\r\n") ? "\r\n" : "\n", lines.ToArray());
        }

        static int CustomBinary(List<string> lines)
        {
            var inside = false;
            for (var i = 0; i < lines.Count; i++)
            {
                if (IsSection(lines[i])) inside = lines[i].Trim() == "[launcher]";
                else if (inside && lines[i].Split('=')[0].Trim() == "allow_custom_binary") return i;
            }
            return -1;
        }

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
