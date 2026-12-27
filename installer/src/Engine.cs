using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.IO.Compression;
using System.Text;

namespace Naphtha.Installer
{
    public enum PatchState { NotPatched, Patched, Mixed, Unknown }

    public class Identity
    {
        public PatchState State = PatchState.Unknown;
        public PatchSet Set;
        public bool Outdated;
        public string PlaysOther;
        public string Converted;
        public string ConvertedHash;
        public bool SetupStale;
        public List<string> PlaysHosted = new List<string>();
        public bool SetupPending;
        public Dictionary<string, string> Hashes = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
    }

    public class RestoreEntry
    {
        public string Path;
        public bool Existed;
        public bool Original;
    }

    public class RestorePoint
    {
        public string Folder;
        public string Id;
        public string Label;
        public bool First;
        public bool Rebuilt;
        public List<RestoreEntry> Entries = new List<RestoreEntry>();

        public string Stored(RestoreEntry entry) { return System.IO.Path.Combine(Folder, "files", entry.Path); }

        public override string ToString()
        {
            DateTime made;
            var when = DateTime.TryParseExact(Id, "yyyyMMdd-HHmmss", CultureInfo.InvariantCulture, DateTimeStyles.None, out made)
                ? made.ToString("g") : Id;
            return when + "  -  " + Label;
        }
    }

    public delegate void Progress(string step, double fraction);

    public class Engine
    {
        const string StateFile = "state.json";
        const int PointsKept = 5;

        readonly Manifest manifest;
        readonly string cache;

        public Engine(Manifest manifest, string cache)
        {
            this.manifest = manifest;
            this.cache = cache;
        }

        public Identity Identify(PortInstall port)
        {
            var identity = new Identity();
            foreach (var exe in port.Executables()) identity.Hashes[exe] = Util.Sha256(port.Full(exe));

            foreach (var set in manifest.SetsFor(port.Kind.Id))
            {
                int original = 0, patched = 0, earlier = 0, known = 0;
                foreach (var file in set.Files)
                {
                    string hash;
                    if (!identity.Hashes.TryGetValue(file.Path, out hash)) continue;
                    known++;
                    if (Util.SameHash(hash, file.Patched.Sha256)) patched++;
                    else if (file.Earlier.Exists(o => Util.SameHash(o, hash))) { patched++; earlier++; }
                    else if (file.Original.Exists(o => Util.SameHash(o, hash))) original++;
                }
                if (known == 0 || original + patched < known) continue;
                identity.Set = set;
                identity.State = patched == known ? PatchState.Patched
                    : original == known ? PatchState.NotPatched : PatchState.Mixed;
                identity.Outdated = identity.State == PatchState.Patched && earlier > 0;
                break;
            }

            identity.Converted = Ports.Converted(port);
            if (identity.Converted != null)
            {
                try { identity.ConvertedHash = Util.Sha256(port.Full(identity.Converted)); }
                catch (IOException) { }
                catch (UnauthorizedAccessException) { }
            }
            identity.SetupStale = identity.ConvertedHash != null
                && !new List<string>(identity.Hashes.Values).Exists(hash => Util.SameHash(hash, identity.ConvertedHash));
            identity.PlaysHosted = Ports.PlaysHosted(port);
            if (identity.PlaysHosted.Count > 0 && identity.PlaysHosted.TrueForAll(exe => IsPatched(port.Full(exe)))) identity.PlaysHosted.Clear();
            if (identity.Set == null) return identity;
            identity.PlaysOther = PlaysOther(port, identity.Set);
            identity.SetupPending = identity.State == PatchState.Patched && (identity.SetupStale || identity.PlaysHosted.Count > 0);
            return identity;
        }

        bool IsPatched(string file)
        {
            try
            {
                var hash = Util.Sha256(file);
                foreach (var set in manifest.Sets)
                    foreach (var known in set.Files)
                        if (Util.SameHash(hash, known.Patched.Sha256) || known.Earlier.Exists(o => Util.SameHash(o, hash))) return true;
            }
            catch (IOException) { }
            catch (UnauthorizedAccessException) { }
            return false;
        }

        public static string PlaysOther(PortInstall port, PatchSet set)
        {
            var plays = Ports.Plays(port);
            return plays == null || string.Equals(plays, Tag(set), StringComparison.OrdinalIgnoreCase) ? null : plays;
        }

        public static string Tag(PatchSet set)
        {
            return System.IO.Path.GetFileName(System.IO.Path.GetDirectoryName(set.Files[0].Path));
        }

        public Dictionary<string, object> ReadState(PortInstall port)
        {
            return Util.ReadRecord(System.IO.Path.Combine(port.DataDir, StateFile), "files");
        }

        public bool Lost(PortInstall port)
        {
            return File.Exists(System.IO.Path.Combine(port.DataDir, StateFile)) && ReadState(port) == null;
        }

        static void RequireClosed(PortInstall port)
        {
            var busy = Ports.Busy(port);
            if (busy != null) throw new InstallerException(busy);
        }

        const string PatchSettings = "dibujo.ini";

        public void Install(PortInstall port, PatchSet set, bool allowCustomBinary, Progress progress)
        {
            RequireClosed(port);
            if (Ports.NeedsCustomBinary(port) && !allowCustomBinary) throw new InstallerException(Strings.Get("NeedsCustomBinary"));
            var mod = manifest.ModFor(set);
            var keeps = new List<string>(mod.Keep);
            keeps.AddRange(set.Keep);
            var carried = new List<object>();
            if (Moved(port))
            {
                foreach (var file in set.Files) manifest.Fetch(file.Patched, cache, (done, total) => { });
                Util.RequireFree(Touched(port, set, keeps, manifest.Fetch(mod.Asset, cache, (done, total) => { })));
                carried = Move(port, keeps, progress);
                if (carried.Count > 0)
                {
                    Directory.CreateDirectory(port.DataDir);
                    Util.WriteRecord(System.IO.Path.Combine(port.DataDir, StateFile), Json.Write(new Dictionary<string, object>
                    {
                        { "port", port.Kind.Id }, { "version", set.Version }, { "mod", mod.Version }, { "installed", DateTime.Now.ToString("s") },
                        { "files", carried }, { Unfinished, true },
                    }));
                }
            }
            else if (ReadState(port) == null && Ports.Earlier(port) != null && Models.InstalledFolder(port) != null)
            {
                Util.RequireFree(Touched(port, set, keeps, manifest.Fetch(mod.Asset, cache, (done, total) => { })));
                Carry(port, Ports.Earlier(port), new Dictionary<string, object>(), keeps);
            }
            Util.MendRecord(System.IO.Path.Combine(port.DataDir, StateFile), "files");
            var before = ReadState(port);
            var lost = Lost(port);
            var ours = new Dictionary<string, object>(StringComparer.OrdinalIgnoreCase);
            if (before != null)
                foreach (var file in Json.List(Json.Get(before, "files"))) ours[Json.Text(file, "path")] = file;

            var sources = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            var executables = new List<string>();
            foreach (var file in set.Files)
            {
                if (!File.Exists(port.Full(file.Path))) continue;
                var name = file.Patched.Name;
                progress(Strings.Format("Downloading", name), 0);
                sources[file.Path] = manifest.Fetch(file.Patched, cache, (done, total) =>
                    progress(Strings.Format("Downloading", name), total > 0 ? done / (double)total : 0));
                executables.Add(file.Path);
            }
            if (executables.Count == 0) throw new InstallerException(Strings.Get("NoExecutable"));
            var saved = Points(port);
            foreach (var file in set.Files)
            {
                if (sources.ContainsKey(file.Path) || !Directory.Exists(System.IO.Path.GetDirectoryName(port.Full(file.Path)))
                    || FindOriginal(saved, file.Path, set) == null) continue;
                sources[file.Path] = manifest.Fetch(file.Patched, cache, (done, total) => { });
                executables.Add(file.Path);
            }

            progress(Strings.Format("Downloading", mod.Asset.Name), 0);
            var archive = manifest.Fetch(mod.Asset, cache, (done, total) =>
                progress(Strings.Format("Downloading", mod.Asset.Name), total > 0 ? done / (double)total : 0));

            var staging = System.IO.Path.Combine(cache, "staging");
            if (Directory.Exists(staging)) Directory.Delete(staging, true);
            progress(Strings.Get("Unpacking"), 0);
            var modsRelative = Util.Relative(port.Root, port.ModsDir);
            foreach (var entry in Unpack(archive, staging))
            {
                if (string.Equals(entry, port.Kind.EarlyLoader, StringComparison.OrdinalIgnoreCase)) continue;
                var target = System.IO.Path.Combine(modsRelative, entry);
                var keep = keeps.Exists(k => string.Equals(k.Replace('/', '\\'), entry, StringComparison.OrdinalIgnoreCase));
                if (keep && File.Exists(port.Full(target)))
                {
                    object mine;
                    if (ours.TryGetValue(target, out mine)) carried.Add(mine);
                    else if (lost && Brought(port, set, target)) carried.Add(Plain(port, target));
                    continue;
                }
                if (Strings.Spanish && string.Equals(entry, MenuSettings, StringComparison.OrdinalIgnoreCase))
                    SetMenuLanguage(System.IO.Path.Combine(staging, entry), "es-MX");
                sources[target] = System.IO.Path.Combine(staging, entry);
            }

            var patchSettings = System.IO.Path.Combine(staging, PatchSettings);
            if (File.Exists(patchSettings) && port.Kind.Program == null)
                foreach (var executable in executables)
                {
                    var folder = System.IO.Path.Combine(System.IO.Path.GetDirectoryName(executable) ?? "", "mods");
                    if (string.Equals(folder, modsRelative, StringComparison.OrdinalIgnoreCase)) continue;
                    var beside = System.IO.Path.Combine(folder, PatchSettings);
                    object mine;
                    if (!File.Exists(port.Full(beside))) sources[beside] = patchSettings;
                    else if (ours.TryGetValue(beside, out mine)) carried.Add(mine);
                    else if (lost && Brought(port, set, beside)) carried.Add(Plain(port, beside));
                }

            var settings = new List<string>();
            if (Ports.NeedsCustomBinary(port))
            {
                var file = Ports.SettingsFile(port);
                var current = File.Exists(port.Full(file)) ? File.ReadAllText(port.Full(file), Encoding.UTF8) : "";
                var staged = System.IO.Path.Combine(staging, "_settings", file);
                Directory.CreateDirectory(System.IO.Path.GetDirectoryName(staged));
                File.WriteAllText(staged, Ports.AllowCustomBinary(current), new UTF8Encoding(false));
                sources[file] = staged;
                settings.Add(file);
            }

            string hostBefore = null;
            if (port.Kind.PluginHost != null)
            {
                var file = Ports.SettingsFile(port);
                var current = File.Exists(port.Full(file)) ? File.ReadAllText(port.Full(file), Encoding.UTF8) : "";
                hostBefore = Ports.PluginHost(current);
                if (!string.Equals(hostBefore, port.Kind.PluginHost, StringComparison.OrdinalIgnoreCase))
                {
                    var staged = System.IO.Path.Combine(staging, "_settings", file);
                    Directory.CreateDirectory(System.IO.Path.GetDirectoryName(staged));
                    File.WriteAllText(staged, Ports.WithPluginHost(current, port.Kind.PluginHost), new UTF8Encoding(false));
                    sources[file] = staged;
                    settings.Add(file);
                }
                if (before != null && Json.Get(before, "host_before") != null) hostBefore = Json.Text(before, "host_before");
                else if (lost && string.Equals(hostBefore, port.Kind.PluginHost, StringComparison.OrdinalIgnoreCase)) hostBefore = HostAtFirst(port);
            }

            var removed = new List<string>();
            if (port.Kind.EarlyLoader != null)
            {
                var early = System.IO.Path.Combine(modsRelative, port.Kind.EarlyLoader);
                object mine;
                if (File.Exists(port.Full(early)) && LoadsHost(port.Full(early))) removed.Add(early);
                else if (ours.TryGetValue(early, out mine)) carried.Add(mine);
                else if (lost && FindStored(Points(port), early, e => e.Existed) != null)
                    carried.Add(new Dictionary<string, object> { { "path", early }, { "removed", true } });
            }
            var touched = new List<string>(sources.Keys);
            touched.AddRange(removed);
            Util.RequireFree(touched.ConvertAll(path => port.Full(path)));
            progress(Strings.Get("SavingRestorePoint"), 0);
            var statePath = Util.Relative(port.Root, System.IO.Path.Combine(port.DataDir, StateFile));
            var label = Strings.Format("PointBefore", set.Version);
            SavePoint(port, sources, removed, statePath, label);

            var written = new List<object>(carried);
            foreach (var path in removed) written.Add(new Dictionary<string, object> { { "path", path }, { "removed", true } });
            var hashes = new Dictionary<string, string>();
            foreach (var pair in sources)
            {
                hashes[pair.Key] = Util.Sha256(pair.Value);
                written.Add(new Dictionary<string, object>
                {
                    { "path", pair.Key }, { "sha256", hashes[pair.Key] }, { "executable", executables.Contains(pair.Key) },
                    { "settings", settings.Contains(pair.Key) },
                });
            }
            var state = new Dictionary<string, object>
            {
                { "port", port.Kind.Id },
                { "version", set.Version },
                { "mod", mod.Version },
                { "installed", DateTime.Now.ToString("s") },
                { "files", written },
            };
            if (port.Kind.MenuFile != null)
                state["menu_was_on"] = before != null && Json.Get(before, "menu_was_on") != null ? Json.Flag(before, "menu_was_on") : lost || Ports.OwnMenuOn(port);
            if (port.Kind.PluginHost != null) state["host_before"] = hostBefore ?? "";
            Directory.CreateDirectory(port.DataDir);
            Util.WriteRecord(port.Full(statePath), Json.Write(state));

            foreach (var path in removed) Util.Delete(port.Full(path));
            var count = 0;
            foreach (var pair in sources)
            {
                progress(Strings.Get("Copying"), count++ / (double)sources.Count);
                var target = port.Full(pair.Key);
                if (!File.Exists(target) || !Util.SameHash(Util.Sha256(target), hashes[pair.Key])) Util.Replace(pair.Value, target);
            }
            if (port.Kind.MenuFile != null) Ports.SetOwnMenu(port, false);
            Directory.Delete(staging, true);
            Prune(port);
            progress(Strings.Get("Done"), 1);
        }

        const string Unfinished = "unfinished";

        List<string> Touched(PortInstall port, PatchSet set, List<string> keeps, string archive)
        {
            var state = ReadState(port);
            var old = state != null ? Owner(port, state) : Ports.Earlier(port);
            var files = new List<string>();
            foreach (var file in Json.List(Json.Get(state, "files"))) files.Add(Util.Inside(port.Root, Json.Text(file, "path")));
            foreach (var place in new[] { old, port })
            {
                foreach (var keep in keeps) files.Add(System.IO.Path.Combine(place.ModsDir, keep.Replace('/', '\\')));
                files.Add(port.Full(Ports.SettingsFile(place)));
            }
            var menu = System.IO.Path.Combine(old.ModsDir, "Kerosene");
            if (Directory.Exists(menu)) files.AddRange(Directory.GetFiles(menu, "*", SearchOption.AllDirectories));
            foreach (var file in set.Files) files.Add(port.Full(file.Path));
            using (var zip = ZipFile.OpenRead(archive))
                foreach (var entry in zip.Entries)
                    if (!entry.FullName.EndsWith("/", StringComparison.Ordinal)) files.Add(Util.Inside(port.ModsDir, entry.FullName));
            return files;
        }

        RestorePoint FirstPoint(PortInstall port)
        {
            var point = Points(port).Find(p => p.First);
            return point == null || point.Rebuilt ? null : point;
        }

        bool Brought(PortInstall port, PatchSet set, string path)
        {
            if (set.Keep.Exists(k => string.Equals(System.IO.Path.Combine(port.ModsDir, k.Replace('/', '\\')), port.Full(path), StringComparison.OrdinalIgnoreCase))) return false;
            var point = FirstPoint(port);
            var entry = point == null ? null : point.Entries.Find(e => string.Equals(e.Path, path, StringComparison.OrdinalIgnoreCase));
            return entry != null && !entry.Existed;
        }

        string HostAtFirst(PortInstall port)
        {
            var point = FirstPoint(port);
            var entry = point == null ? null : point.Entries.Find(e => string.Equals(e.Path, Ports.SettingsFile(port), StringComparison.OrdinalIgnoreCase));
            if (point != null && entry == null) return port.Kind.PluginHost;
            return entry == null || !entry.Existed || !File.Exists(point.Stored(entry)) ? null : Ports.PluginHost(File.ReadAllText(point.Stored(entry), Encoding.UTF8));
        }

        static Dictionary<string, object> Plain(PortInstall port, string path)
        {
            return new Dictionary<string, object> { { "path", path }, { "sha256", Util.Sha256(port.Full(path)) }, { "executable", false }, { "settings", false } };
        }

        public bool Moved(PortInstall port)
        {
            var state = ReadState(port);
            return state != null && Owner(port, state).Kind != port.Kind;
        }

        static PortInstall Owner(PortInstall port, Dictionary<string, object> state)
        {
            var kind = Array.Find(Ports.Kinds, k => k.Id == Json.Text(state, "port"));
            return kind == null || kind == port.Kind ? port : new PortInstall { Kind = kind, Root = port.Root };
        }

        List<object> Move(PortInstall port, List<string> keeps, Progress progress)
        {
            var state = ReadState(port);
            var old = Owner(port, state);
            var ours = new Dictionary<string, object>(StringComparer.OrdinalIgnoreCase);
            foreach (var file in Json.List(Json.Get(state, "files"))) ours[Json.Text(file, "path")] = file;
            var moved = Carry(port, old, ours, keeps);
            Uninstall(port, progress);
            return moved;
        }

        static List<object> Carry(PortInstall port, PortInstall old, Dictionary<string, object> ours, List<string> keeps)
        {
            var moved = new List<object>();
            var from = System.IO.Path.Combine(old.ModsDir, "Kerosene");
            var files = new List<string>();
            if (Directory.Exists(from)) files.AddRange(Directory.GetFiles(from, "*", SearchOption.AllDirectories));
            foreach (var keep in keeps)
            {
                var file = System.IO.Path.Combine(old.ModsDir, keep.Replace('/', '\\'));
                if (File.Exists(file) && !files.Exists(f => string.Equals(f, file, StringComparison.OrdinalIgnoreCase))) files.Add(file);
            }
            foreach (var file in files)
            {
                var inside = Util.Relative(old.ModsDir, file);
                var mine = ours.ContainsKey(Util.Relative(port.Root, file));
                if (mine && !keeps.Exists(k => string.Equals(k.Replace('/', '\\'), inside, StringComparison.OrdinalIgnoreCase))) continue;
                var target = System.IO.Path.Combine(port.ModsDir, inside);
                if (File.Exists(target)) continue;
                Directory.CreateDirectory(System.IO.Path.GetDirectoryName(target));
                File.Move(file, target);
                Util.DeleteEmptyFolders(System.IO.Path.GetDirectoryName(file), port.Root);
                if (mine) moved.Add(new Dictionary<string, object>
                {
                    { "path", Util.Relative(port.Root, target) }, { "sha256", Util.Sha256(target) }, { "executable", false }, { "settings", false },
                });
            }
            Models.Moved(port, from, System.IO.Path.Combine(port.ModsDir, "Kerosene"));
            return moved;
        }

        const string MenuSettings = "Kerosene\\settings.ini";

        static void SetMenuLanguage(string file, string language)
        {
            var lines = File.ReadAllLines(file, Encoding.UTF8);
            for (var i = 0; i < lines.Length; i++)
                if (lines[i].StartsWith("language=", StringComparison.Ordinal)) lines[i] = "language=" + language;
            File.WriteAllLines(file, lines, new UTF8Encoding(false));
        }

        static bool LoadsHost(string file)
        {
            return Encoding.Unicode.GetString(File.ReadAllBytes(file)).Contains("ViceHookLoader.log")
                || Encoding.Unicode.GetString(File.ReadAllBytes(file), 1, (int)(new FileInfo(file).Length - 1) & ~1).Contains("ViceHookLoader.log");
        }

        static List<string> Unpack(string archive, string folder)
        {
            var entries = new List<string>();
            using (var zip = ZipFile.OpenRead(archive))
            {
                foreach (var entry in zip.Entries)
                {
                    if (entry.FullName.EndsWith("/", StringComparison.Ordinal)) continue;
                    var target = Util.Inside(folder, entry.FullName);
                    Directory.CreateDirectory(System.IO.Path.GetDirectoryName(target));
                    entry.ExtractToFile(target, true);
                    entries.Add(Util.Relative(folder, target));
                }
            }
            return entries;
        }

        void SavePoint(PortInstall port, Dictionary<string, string> sources, List<string> removed, string statePath, string label)
        {
            var made = DateTime.Now;
            while (Directory.Exists(System.IO.Path.Combine(port.DataDir, "restore", made.ToString("yyyyMMdd-HHmmss")))) made = made.AddSeconds(1);
            var id = made.ToString("yyyyMMdd-HHmmss");
            var folder = System.IO.Path.Combine(port.DataDir, "restore", id);
            var point = new RestorePoint { Folder = folder, Id = id };
            var empty = Json.Flag(ReadState(port), Unfinished) || Lost(port) && !Points(port).Exists(p => p.First);
            var first = empty || !File.Exists(port.Full(statePath));
            var entries = new List<object>();
            var shared = first && HasOwnPlugins(port, sources);

            var paths = new List<string>(sources.Keys) { statePath };
            paths.AddRange(removed);
            foreach (var path in paths)
            {
                var current = port.Full(path);
                var existed = File.Exists(current) && !(empty && path == statePath);
                var original = false;
                if (existed)
                {
                    string source;
                    var hash = Util.Sha256(current);
                    if (sources.TryGetValue(path, out source) && Util.SameHash(hash, Util.Sha256(source))
                        && !(shared && path.EndsWith(".dll", StringComparison.OrdinalIgnoreCase) && Beside(port, path))) continue;
                    original = IsOriginal(port, path, hash);
                    Util.Copy(current, System.IO.Path.Combine(folder, "files", path));
                }
                entries.Add(new Dictionary<string, object>
                {
                    { "path", path }, { "existed", existed }, { "original", original },
                });
            }
            Directory.CreateDirectory(folder);
            var record = new Dictionary<string, object>
            {
                { "port", port.Kind.Id }, { "label", label }, { "first", first }, { "entries", entries },
            };
            Util.WriteRecord(System.IO.Path.Combine(folder, "point.json"), Json.Write(record));
        }

        static bool Beside(PortInstall port, string path)
        {
            return string.Equals(System.IO.Path.GetDirectoryName(port.Full(path)), port.ModsDir.TrimEnd('\\'), StringComparison.OrdinalIgnoreCase);
        }

        static bool HasOwnPlugins(PortInstall port, Dictionary<string, string> sources)
        {
            if (!Directory.Exists(port.ModsDir)) return false;
            foreach (var file in Directory.GetFiles(port.ModsDir, "*.asi"))
            {
                string source;
                if (!sources.TryGetValue(Util.Relative(port.Root, file), out source) || !Util.SameHash(Util.Sha256(file), Util.Sha256(source))) return true;
            }
            return false;
        }

        bool IsOriginal(PortInstall port, string path, string hash)
        {
            foreach (var set in manifest.SetsFor(port.Kind.Id))
                foreach (var file in set.Files)
                    if (string.Equals(file.Path, path, StringComparison.OrdinalIgnoreCase)
                        && file.Original.Exists(o => Util.SameHash(o, hash))) return true;
            return false;
        }

        public List<RestorePoint> Points(PortInstall port)
        {
            var points = new List<RestorePoint>();
            var folder = System.IO.Path.Combine(port.DataDir, "restore");
            if (!Directory.Exists(folder)) return points;
            foreach (var dir in Directory.GetDirectories(folder))
            {
                var record = System.IO.Path.Combine(dir, "point.json");
                if (!File.Exists(record)) continue;
                var root = Util.ReadRecord(record, "entries");
                var point = new RestorePoint
                {
                    Folder = dir,
                    Id = System.IO.Path.GetFileName(dir),
                    Label = Json.Text(root, "label"),
                    First = Json.Flag(root, "first"),
                };
                foreach (var entry in Json.List(Json.Get(root, "entries")))
                {
                    point.Entries.Add(new RestoreEntry
                    {
                        Path = Json.Text(entry, "path"),
                        Existed = Json.Flag(entry, "existed"),
                        Original = Json.Flag(entry, "original"),
                    });
                }
                if (root == null) Rebuild(port, point);
                var made = Json.Text(root, "port");
                if (made != null ? made != port.Kind.Id : port.Kind.Program != null
                    && !point.Entries.Exists(e => e.Path.StartsWith("tools\\", StringComparison.OrdinalIgnoreCase)
                        || e.Path.StartsWith("mods\\", StringComparison.OrdinalIgnoreCase))) continue;
                points.Add(point);
            }
            points.Sort((a, b) => string.CompareOrdinal(b.Id, a.Id));
            return points;
        }

        void Rebuild(PortInstall port, RestorePoint point)
        {
            point.Rebuilt = true;
            point.Label = "";
            var stored = System.IO.Path.Combine(point.Folder, "files");
            if (Directory.Exists(stored))
                foreach (var file in Directory.GetFiles(stored, "*", SearchOption.AllDirectories))
                {
                    var path = Util.Relative(stored, file);
                    point.Entries.Add(new RestoreEntry { Path = path, Existed = true, Original = IsOriginal(port, path, Util.Sha256(file)) });
                }
            var state = Util.Relative(port.Root, System.IO.Path.Combine(port.DataDir, StateFile));
            point.First = !point.Entries.Exists(e => string.Equals(e.Path, state, StringComparison.OrdinalIgnoreCase));
        }

        public List<RestorePoint> Restorable(PortInstall port)
        {
            var points = Points(port);
            var first = ReadState(port) == null ? -1 : points.FindIndex(p => p.First);
            var kept = new List<RestorePoint>();
            for (var i = 0; i < points.Count; i++) if (!points[i].Rebuilt && (points[i].First || i < first)) kept.Add(points[i]);
            return kept;
        }

        public void Restore(PortInstall port, RestorePoint point, Progress progress)
        {
            RequireClosed(port);
            var state = ReadState(port);
            if (Lost(port)) state = new Dictionary<string, object> { { "menu_was_on", true }, { "host_before", port.Kind.PluginHost == null ? "" : HostAtFirst(port) ?? "" } };
            var statePath = System.IO.Path.Combine(port.DataDir, StateFile);
            if (point.Entries.Exists(e => e.Existed && !File.Exists(point.Stored(e)))) throw new InstallerException(Strings.Get("PointIncomplete"));
            Util.RequireFree(point.Entries.ConvertAll(e => Util.Inside(port.Root, e.Path)));
            var own = point.Entries.Find(e => string.Equals(Util.Inside(port.Root, e.Path), statePath, StringComparison.OrdinalIgnoreCase));
            var without = own != null ? !own.Existed : !File.Exists(statePath);
            var count = 0;
            foreach (var entry in point.Entries)
            {
                var target = Util.Inside(port.Root, entry.Path);
                if (entry == own || Models.OwnsCast(port, entry.Path)) continue;
                if (string.Equals(entry.Path, Ports.SettingsFile(port), StringComparison.OrdinalIgnoreCase))
                {
                    if (port.Kind.PluginHost == null && File.Exists(target))
                        File.WriteAllText(target, Ports.CustomBinaryAs(File.ReadAllText(target, Encoding.UTF8),
                            entry.Existed ? File.ReadAllText(point.Stored(entry), Encoding.UTF8) : ""), new UTF8Encoding(false));
                    continue;
                }
                progress(Strings.Get("Restoring"), count++ / (double)point.Entries.Count);
                if (entry.Existed) Util.Replace(point.Stored(entry), target);
                else if (File.Exists(target))
                {
                    Util.Delete(target);
                    Util.DeleteEmptyFolders(System.IO.Path.GetDirectoryName(target), port.Root);
                }
            }
            if (port.Kind.MenuFile != null && without && Json.Flag(state, "menu_was_on")) Ports.SetOwnMenu(port, true);
            if (port.Kind.PluginHost != null)
            {
                if (without) ReleaseHost(port, state);
                else
                {
                    var file = port.Full(Ports.SettingsFile(port));
                    var text = File.Exists(file) ? File.ReadAllText(file, Encoding.UTF8) : "";
                    if (!string.Equals(Ports.PluginHost(text), port.Kind.PluginHost, StringComparison.OrdinalIgnoreCase))
                        File.WriteAllText(file, Ports.WithPluginHost(text, port.Kind.PluginHost), new UTF8Encoding(false));
                }
            }
            if (own != null)
            {
                if (own.Existed) Util.Replace(point.Stored(own), statePath);
                else File.Delete(statePath);
                Util.MatchRecord(statePath, "files");
                Util.DeleteEmptyFolders(port.DataDir, port.Root);
            }
            progress(Strings.Get("Done"), 1);
        }

        static void ReleaseHost(PortInstall port, Dictionary<string, object> state)
        {
            var file = port.Full(Ports.SettingsFile(port));
            if (port.Kind.PluginHost == null || state == null || Json.Get(state, "host_before") == null || !File.Exists(file)) return;
            var text = File.ReadAllText(file, Encoding.UTF8);
            var host = Json.Text(state, "host_before");
            if (!string.Equals(Ports.PluginHost(text), port.Kind.PluginHost, StringComparison.OrdinalIgnoreCase)) return;
            text = Ports.WithPluginHost(text, string.IsNullOrEmpty(host) ? null : host);
            if (text.Trim() == "") File.Delete(file);
            else File.WriteAllText(file, text, new UTF8Encoding(false));
        }

        public List<string> Uninstall(PortInstall port, Progress progress)
        {
            RequireClosed(port);
            var state = ReadState(port);
            if (state == null) throw new InstallerException(Strings.Get("NothingInstalled"));
            var moved = Moved(port);
            port = Owner(port, state);
            var points = Points(port);
            var identity = Identify(port);
            var current = identity.Set;
            if (current == null && identity.Hashes.Count == 0) current = manifest.SetsFor(port.Kind.Id).Find(s => s.Version == Json.Text(state, "version"));
            var missing = new List<string>();
            var files = Json.List(Json.Get(state, "files"));
            Util.RequireFree(files.ConvertAll(file => Util.Inside(port.Root, Json.Text(file, "path"))));
            var count = 0;

            foreach (var file in files)
            {
                progress(Strings.Get("Removing"), count++ / (double)files.Count);
                var path = Json.Text(file, "path");
                var target = Util.Inside(port.Root, path);
                if (Json.Flag(file, "settings") || Models.OwnsCast(port, path)) continue;
                if (Json.Flag(file, "removed"))
                {
                    var stored = FindStored(points, path, e => e.Existed);
                    if (stored != null && !File.Exists(target)) Util.Replace(stored, target);
                    continue;
                }
                if (Json.Flag(file, "executable"))
                {
                    if (!File.Exists(target) && (moved || current == null || !Directory.Exists(System.IO.Path.GetDirectoryName(target)))) continue;
                    if (File.Exists(target) && IsOriginal(port, path, Util.Sha256(target))) continue;
                    var from = FindOriginal(points, path, current);
                    if (from != null) Util.Replace(from, target);
                    else if (File.Exists(target) && Json.Text(file, "sha256") != null && !Util.SameHash(Json.Text(file, "sha256"), Util.Sha256(target))) continue;
                    else missing.Add(path);
                    continue;
                }
                Util.Delete(target);
                var before = Before(points, path);
                if (before != null) Util.Replace(before, target);
                else Util.DeleteEmptyFolders(System.IO.Path.GetDirectoryName(target), port.Root);
            }
            if (port.Kind.MenuFile != null && Json.Get(state, "menu_was_on") != null && Json.Flag(state, "menu_was_on")) Ports.SetOwnMenu(port, true);
            ReleaseHost(port, state);
            File.Delete(System.IO.Path.Combine(port.DataDir, StateFile));
            Util.MatchRecord(System.IO.Path.Combine(port.DataDir, StateFile), "files");
            progress(Strings.Get("Done"), 1);
            return missing;
        }

        static string FindOriginal(List<RestorePoint> points, string path, PatchSet current)
        {
            if (current == null) return null;
            var file = current.Files.Find(f => string.Equals(f.Path, path, StringComparison.OrdinalIgnoreCase));
            if (file == null) return null;
            foreach (var point in points)
                foreach (var entry in point.Entries)
                    if (entry.Existed && entry.Original && string.Equals(entry.Path, path, StringComparison.OrdinalIgnoreCase)
                        && File.Exists(point.Stored(entry))
                        && file.Original.Exists(o => Util.SameHash(o, Util.Sha256(point.Stored(entry))))) return point.Stored(entry);
            return null;
        }

        static string Before(List<RestorePoint> points, string path)
        {
            var first = points.FindIndex(p => p.First);
            for (var i = first; i >= 0 && i < points.Count; i++)
            {
                var entry = points[i].Entries.Find(e => string.Equals(e.Path, path, StringComparison.OrdinalIgnoreCase));
                if (entry != null) return entry.Existed && File.Exists(points[i].Stored(entry)) ? points[i].Stored(entry) : null;
                if (points[i].Rebuilt) return null;
            }
            return null;
        }

        static string FindStored(List<RestorePoint> points, string path, Predicate<RestoreEntry> wanted)
        {
            foreach (var point in points)
                foreach (var entry in point.Entries)
                    if (entry.Existed && wanted(entry) && string.Equals(entry.Path, path, StringComparison.OrdinalIgnoreCase)
                        && File.Exists(point.Stored(entry))) return point.Stored(entry);
            return null;
        }

        void Prune(PortInstall port)
        {
            var points = Points(port);
            var keptOriginal = false;
            for (var i = 0; i < points.Count; i++)
            {
                var holdsOriginal = points[i].Entries.Exists(e => e.Original);
                var keep = i < PointsKept || points[i].First || (holdsOriginal && !keptOriginal);
                keptOriginal |= holdsOriginal;
                if (!keep) Directory.Delete(points[i].Folder, true);
            }
        }
    }
}
