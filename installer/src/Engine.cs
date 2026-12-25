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
                int original = 0, patched = 0, known = 0;
                foreach (var file in set.Files)
                {
                    string hash;
                    if (!identity.Hashes.TryGetValue(file.Path, out hash)) continue;
                    known++;
                    if (Util.SameHash(hash, file.Patched.Sha256)) patched++;
                    else if (file.Original.Exists(o => Util.SameHash(o, hash))) original++;
                }
                if (known == 0 || original + patched < known) continue;
                identity.Set = set;
                identity.State = patched == known ? PatchState.Patched
                    : original == known ? PatchState.NotPatched : PatchState.Mixed;
                break;
            }
            return identity;
        }

        public Dictionary<string, object> ReadState(PortInstall port)
        {
            var path = System.IO.Path.Combine(port.DataDir, StateFile);
            return File.Exists(path) ? Json.Object(Json.Parse(File.ReadAllText(path, Encoding.UTF8))) : null;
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
            var before = ReadState(port);
            var ours = new Dictionary<string, object>(StringComparer.OrdinalIgnoreCase);
            if (before != null)
                foreach (var file in Json.List(Json.Get(before, "files"))) ours[Json.Text(file, "path")] = file;
            var carried = new List<object>();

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

            progress(Strings.Format("Downloading", mod.Asset.Name), 0);
            var archive = manifest.Fetch(mod.Asset, cache, (done, total) =>
                progress(Strings.Format("Downloading", mod.Asset.Name), total > 0 ? done / (double)total : 0));

            var staging = System.IO.Path.Combine(cache, "staging");
            if (Directory.Exists(staging)) Directory.Delete(staging, true);
            progress(Strings.Get("Unpacking"), 0);
            var modsRelative = Util.Relative(port.Root, port.ModsDir);
            foreach (var entry in Unpack(archive, staging))
            {
                var target = System.IO.Path.Combine(modsRelative, entry);
                var keep = keeps.Exists(k => string.Equals(k.Replace('/', '\\'), entry, StringComparison.OrdinalIgnoreCase));
                if (keep && File.Exists(port.Full(target)))
                {
                    object mine;
                    if (ours.TryGetValue(target, out mine)) carried.Add(mine);
                    continue;
                }
                if (Strings.Spanish && string.Equals(entry, MenuSettings, StringComparison.OrdinalIgnoreCase))
                    SetMenuLanguage(System.IO.Path.Combine(staging, entry), "es-MX");
                sources[target] = System.IO.Path.Combine(staging, entry);
            }

            var patchSettings = System.IO.Path.Combine(staging, PatchSettings);
            if (File.Exists(patchSettings))
                foreach (var executable in executables)
                {
                    var folder = System.IO.Path.Combine(System.IO.Path.GetDirectoryName(executable) ?? "", "mods");
                    if (string.Equals(folder, modsRelative, StringComparison.OrdinalIgnoreCase)) continue;
                    var beside = System.IO.Path.Combine(folder, PatchSettings);
                    if (!File.Exists(port.Full(beside)) || ours.ContainsKey(beside)) sources[beside] = patchSettings;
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

            progress(Strings.Get("SavingRestorePoint"), 0);
            var statePath = Util.Relative(port.Root, System.IO.Path.Combine(port.DataDir, StateFile));
            var label = Strings.Format("PointBefore", set.Version);
            SavePoint(port, sources, statePath, label);

            var written = new List<object>(carried);
            var count = 0;
            foreach (var pair in sources)
            {
                progress(Strings.Get("Copying"), count++ / (double)sources.Count);
                var target = port.Full(pair.Key);
                var hash = Util.Sha256(pair.Value);
                if (!File.Exists(target) || !Util.SameHash(Util.Sha256(target), hash)) Util.Replace(pair.Value, target);
                written.Add(new Dictionary<string, object>
                {
                    { "path", pair.Key }, { "sha256", hash }, { "executable", executables.Contains(pair.Key) },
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
            {
                var wasOn = before != null && Json.Get(before, "menu_was_on") != null ? Json.Flag(before, "menu_was_on") : Ports.OwnMenuOn(port);
                state["menu_was_on"] = wasOn;
                Ports.SetOwnMenu(port, false);
            }
            Directory.CreateDirectory(port.DataDir);
            File.WriteAllText(port.Full(statePath), Json.Write(state), new UTF8Encoding(false));
            Directory.Delete(staging, true);
            Prune(port);
            progress(Strings.Get("Done"), 1);
        }

const string MenuSettings = "Kerosene\\settings.ini";

        static void SetMenuLanguage(string file, string language)
        {
            var lines = File.ReadAllLines(file, Encoding.UTF8);
            for (var i = 0; i < lines.Length; i++)
                if (lines[i].StartsWith("language=", StringComparison.Ordinal)) lines[i] = "language=" + language;
            File.WriteAllLines(file, lines, new UTF8Encoding(false));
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

        void SavePoint(PortInstall port, Dictionary<string, string> sources, string statePath, string label)
        {
            var id = DateTime.Now.ToString("yyyyMMdd-HHmmss");
            var folder = System.IO.Path.Combine(port.DataDir, "restore", id);
            var point = new RestorePoint { Folder = folder, Id = id };
            var first = !File.Exists(port.Full(statePath));
            var entries = new List<object>();

            var paths = new List<string>(sources.Keys) { statePath };
            foreach (var path in paths)
            {
                var current = port.Full(path);
                var existed = File.Exists(current);
                var original = false;
                if (existed)
                {
                    string source;
                    var hash = Util.Sha256(current);
                    if (sources.TryGetValue(path, out source) && Util.SameHash(hash, Util.Sha256(source))) continue;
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
                { "label", label }, { "first", first }, { "entries", entries },
            };
            File.WriteAllText(System.IO.Path.Combine(folder, "point.json"), Json.Write(record), new UTF8Encoding(false));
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
                var root = Json.Parse(File.ReadAllText(record, Encoding.UTF8));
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
                points.Add(point);
            }
            points.Sort((a, b) => string.CompareOrdinal(b.Id, a.Id));
            return points;
        }

        public void Restore(PortInstall port, RestorePoint point, Progress progress)
        {
            RequireClosed(port);
            var count = 0;
            foreach (var entry in point.Entries)
            {
                progress(Strings.Get("Restoring"), count++ / (double)point.Entries.Count);
                var target = Util.Inside(port.Root, entry.Path);
                if (entry.Existed) Util.Replace(point.Stored(entry), target);
                else if (File.Exists(target))
                {
                    File.Delete(target);
                    Util.DeleteEmptyFolders(System.IO.Path.GetDirectoryName(target), port.Root);
                }
            }
            progress(Strings.Get("Done"), 1);
        }

        public List<string> Uninstall(PortInstall port, Progress progress)
        {
            RequireClosed(port);
            var state = ReadState(port);
            if (state == null) throw new InstallerException(Strings.Get("NothingInstalled"));
            var points = Points(port);
            var current = Identify(port).Set;
            var missing = new List<string>();
            var files = Json.List(Json.Get(state, "files"));
            var count = 0;

            foreach (var file in files)
            {
                progress(Strings.Get("Removing"), count++ / (double)files.Count);
                var path = Json.Text(file, "path");
                var target = Util.Inside(port.Root, path);
                if (Json.Flag(file, "settings")) continue;
                if (Json.Flag(file, "executable"))
                {
                    if (!File.Exists(target) || IsOriginal(port, path, Util.Sha256(target))) continue;
                    var from = FindOriginal(points, path, current);
                    if (from != null) Util.Replace(from, target);
                    else missing.Add(path);
                    continue;
                }
                if (File.Exists(target)) File.Delete(target);
                var before = points.Count > 0 && points[points.Count - 1].First
                    ? FindStored(points.GetRange(points.Count - 1, 1), path, e => e.Existed) : null;
                if (before != null) Util.Replace(before, target);
                else Util.DeleteEmptyFolders(System.IO.Path.GetDirectoryName(target), port.Root);
            }
            if (port.Kind.MenuFile != null && Json.Get(state, "menu_was_on") != null && Json.Flag(state, "menu_was_on")) Ports.SetOwnMenu(port, true);
            File.Delete(System.IO.Path.Combine(port.DataDir, StateFile));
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
