using System;
using System.Collections.Generic;
using System.IO;
using System.IO.Compression;
using System.Text;

namespace Naphtha.Installer
{
    public static class Models
    {
        const string CastFolder = "Kerosene\\addons\\local.elenco";
        const string CastFile = "elenco.json";

        public class Plan
        {
            public string Archive;
            public string Hash;
            public ModelPack Known;
            public long Needed;
            public int Files;
            public long ModelBytes;
            public Dictionary<string, int> Tables = new Dictionary<string, int>(StringComparer.OrdinalIgnoreCase);
            public string Id;
            public string Name;
            public List<KeyValuePair<string, string>> Requires = new List<KeyValuePair<string, string>>();
        }

        public static Plan Inspect(string archive, Manifest manifest)
        {
            var plan = new Plan { Archive = archive, Hash = Util.Sha256(archive) };
            plan.Known = manifest.Packs.Find(p => Util.SameHash(p.Sha256, plan.Hash));
            using (var zip = ZipFile.OpenRead(archive))
            {
                var cast = false;
                foreach (var entry in zip.Entries)
                {
                    if (entry.FullName.EndsWith("/", StringComparison.Ordinal)) continue;
                    plan.Needed += entry.Length;
                    if (entry.FullName.StartsWith("models/", StringComparison.OrdinalIgnoreCase)) plan.ModelBytes += entry.Length;
                    plan.Files++;
                    cast |= entry.FullName.Equals("cast/cast.json", StringComparison.OrdinalIgnoreCase);
                    if (entry.FullName.Equals("pack.json", StringComparison.OrdinalIgnoreCase)) Describe(plan, entry);
                }
                if (!cast) throw new InstallerException(Strings.Get("NotAPack"));
            }
            return plan;
        }

        static void Describe(Plan plan, ZipArchiveEntry entry)
        {
            object about;
            using (var reader = new StreamReader(entry.Open(), Encoding.UTF8)) about = Json.Parse(reader.ReadToEnd());
            plan.Id = Json.Text(about, "id");
            plan.Name = Json.Text(about, "name");
            foreach (var needed in Json.List(Json.Get(about, "requires")))
                plan.Requires.Add(new KeyValuePair<string, string>(Json.Text(needed, "id"), Json.Text(needed, "name") ?? Json.Text(needed, "id")));
            foreach (var table in Json.List(Json.Get(about, "paths")))
                plan.Tables[(Json.Text(table, "file") ?? "").Replace('\\', '/')] = (int)Json.Number(table, "column");
        }

        public static long Room(Plan plan, bool compressed)
        {
            return compressed ? plan.Needed - plan.ModelBytes / 2 : plan.Needed;
        }

        public static List<string> Missing(Plan plan, PortInstall port)
        {
            var installed = Installed(port);
            var missing = new List<string>();
            foreach (var needed in plan.Requires)
                if (!installed.Contains(needed.Key)) missing.Add(needed.Value);
            return missing;
        }

        public static List<string> Installed(PortInstall port)
        {
            var record = Path.Combine(port.DataDir, "models.json");
            return Json.Texts(Record(record), "packs");
        }

        public static string DefaultFolder(PortInstall port)
        {
            return Path.Combine(port.ModsDir, "models");
        }

        public static void Install(Plan plan, PortInstall port, string modelsDir, Progress progress)
        {
            var busy = Ports.Busy(port);
            if (busy != null) throw new InstallerException(busy);
            var missing = Missing(plan, port);
            if (missing.Count > 0) throw new InstallerException(Strings.Format("PackNeeds", string.Join(", ", missing)));
            Directory.CreateDirectory(modelsDir);
            var room = Room(plan, Util.Compress(modelsDir));
            if (Util.FreeSpace(modelsDir) < room + (64L << 20))
                throw new InstallerException(Strings.Format("NoSpace", Util.Size(room), Path.GetPathRoot(Path.GetFullPath(modelsDir))));

            var castDir = Path.Combine(port.ModsDir, CastFolder);
            string castText = null;
            long done = 0;
            var written = new List<string>();
            try
            {
                using (var zip = ZipFile.OpenRead(plan.Archive))
                {
                    foreach (var entry in zip.Entries)
                    {
                        var name = entry.FullName.Replace('\\', '/');
                        if (name.EndsWith("/", StringComparison.Ordinal)) continue;
                        progress(Strings.Get("UnpackingModels"), plan.Needed > 0 ? done / (double)plan.Needed : 0);
                        done += entry.Length;

                        if (name.Equals("cast/cast.json", StringComparison.OrdinalIgnoreCase))
                        {
                            using (var reader = new StreamReader(entry.Open(), Encoding.UTF8)) castText = reader.ReadToEnd();
                            continue;
                        }
                        string target;
                        var shared = false;
                        if (name.StartsWith("models/", StringComparison.OrdinalIgnoreCase)) target = Util.Inside(modelsDir, name.Substring(7));
                        else if (name.StartsWith("cast/", StringComparison.OrdinalIgnoreCase)) target = Util.Inside(castDir, name.Substring(5));
                        else if (name.StartsWith("data/", StringComparison.OrdinalIgnoreCase)) target = Util.Inside(Path.Combine(port.ModsDir, "Kerosene", "addons", "local.dibujo", "datos"), name.Substring(5));
                        else continue;
                        shared = name.StartsWith("data/", StringComparison.OrdinalIgnoreCase);
                        if (shared && File.Exists(target) && File.GetLastWriteTimeUtc(target) > entry.LastWriteTime.UtcDateTime) continue;
                        Directory.CreateDirectory(Path.GetDirectoryName(target));
                        entry.ExtractToFile(target, true);
                        written.Add(Path.GetFullPath(target));
                        int column;
                        if (shared && plan.Tables.TryGetValue(name.Substring(5), out column))
                        {
                            Point(target, column, modelsDir);
                            File.SetLastWriteTimeUtc(target, entry.LastWriteTime.UtcDateTime);
                        }
                    }
                }
            }
            finally
            {
                Note(port, written);
            }

            progress(Strings.Get("WritingCast"), 1);
            var cast = Json.Object(Json.Parse(castText));
            Locate(cast, modelsDir);
            var castPath = Path.Combine(castDir, CastFile);
            if (File.Exists(castPath)) cast = Merge(Json.Object(Json.Parse(File.ReadAllText(castPath, Encoding.UTF8))), cast);
            Directory.CreateDirectory(castDir);
            Util.Write(castPath, Json.Write(cast));

            var packs = Installed(port);
            if (plan.Id != null && !packs.Contains(plan.Id)) packs.Add(plan.Id);
            var record = new Dictionary<string, object>
            {
                { "folder", Path.GetFullPath(modelsDir) }, { "pack", plan.Hash }, { "installed", DateTime.Now.ToString("s") },
                { "packs", packs.ConvertAll(id => (object)id) },
            };
            Directory.CreateDirectory(port.DataDir);
            Util.WriteRecord(Path.Combine(port.DataDir, "models.json"), Json.Write(record));
            progress(Strings.Get("Done"), 1);
        }

        static void Note(PortInstall port, List<string> written)
        {
            var known = new HashSet<string>(Files(port), StringComparer.OrdinalIgnoreCase);
            known.UnionWith(written);
            if (known.Count == 0) return;
            Directory.CreateDirectory(port.DataDir);
            Util.Write(Path.Combine(port.DataDir, FilesList), string.Join("\r\n", new List<string>(known).ToArray()) + "\r\n");
        }

        const string FilesList = "models-files.txt";

        public static void Moved(PortInstall port, string from, string to)
        {
            var files = Files(port);
            if (files.Count == 0) return;
            from = Path.GetFullPath(from).TrimEnd('\\') + "\\";
            to = Path.GetFullPath(to).TrimEnd('\\') + "\\";
            for (var i = 0; i < files.Count; i++)
                if (files[i].StartsWith(from, StringComparison.OrdinalIgnoreCase) && !File.Exists(files[i])) files[i] = to + files[i].Substring(from.Length);
            Util.Write(Path.Combine(port.DataDir, FilesList), string.Join("\r\n", files.ToArray()) + "\r\n");
        }

        static List<string> Files(PortInstall port)
        {
            var list = Path.Combine(port.DataDir, FilesList);
            return File.Exists(list) ? new List<string>(File.ReadAllLines(list, Encoding.UTF8)) : new List<string>();
        }

        public static long Size(PortInstall port)
        {
            var files = Files(port);
            if (files.Count == 0) return -1;
            long total = 0;
            foreach (var file in files)
                if (File.Exists(file)) total += new FileInfo(file).Length;
            return total;
        }

        public static void Remove(PortInstall port, Progress progress)
        {
            var busy = Ports.Busy(port);
            if (busy != null) throw new InstallerException(busy);
            var files = Files(port);
            var folder = InstalledFolder(port);
            var count = 0;
            foreach (var file in files)
            {
                progress(Strings.Get("Removing"), count++ / (double)Math.Max(1, files.Count));
                if (!File.Exists(file)) continue;
                File.Delete(file);
                var parent = Path.GetDirectoryName(file);
                var top = folder != null && parent.StartsWith(folder, StringComparison.OrdinalIgnoreCase) ? Path.GetDirectoryName(folder) : port.ModsDir;
                if (top != null) Util.DeleteEmptyFolders(parent, top);
            }
            var installed = File.Exists(Path.Combine(port.DataDir, "state.json"));
            foreach (var place in new[] { port, Ports.Earlier(port) })
            {
                if (place == null) continue;
                var cast = Path.Combine(place.ModsDir, CastFolder, CastFile);
                if (!File.Exists(cast)) continue;
                var own = Own(cast, new HashSet<string>(files, StringComparer.OrdinalIgnoreCase));
                if (own != null) Util.Write(cast, own);
                else if (installed) File.WriteAllText(cast, "{\"sagas\": []}\n", new UTF8Encoding(false));
                else
                {
                    File.Delete(cast);
                    Util.DeleteEmptyFolders(Path.GetDirectoryName(cast), port.Root);
                }
            }
            File.Delete(Path.Combine(port.DataDir, "models.json"));
            Util.MatchRecord(Path.Combine(port.DataDir, "models.json"), "folder");
            File.Delete(Path.Combine(port.DataDir, FilesList));
            progress(Strings.Get("Done"), 1);
        }

        static string Own(string cast, HashSet<string> removed)
        {
            try
            {
                var list = Json.Object(Json.Parse(File.ReadAllText(cast, Encoding.UTF8)));
                var kept = Without(Json.Get(list, "sagas"), 0, removed);
                if (kept.Count == 0) return null;
                list["sagas"] = kept;
                return Json.Write(list);
            }
            catch (ArgumentException) { return null; }
            catch (InvalidOperationException) { return null; }
        }

        static List<object> Without(object items, int level, HashSet<string> removed)
        {
            var kept = new List<object>();
            foreach (var item in Json.List(items))
            {
                if (level == Children.Length)
                {
                    var model = Json.Text(item, "modelo");
                    if (model != null && !removed.Contains(Whole(model))) kept.Add(item);
                    continue;
                }
                var map = Json.Object(item);
                var inside = Without(Json.Get(map, Children[level]), level + 1, removed);
                if (inside.Count == 0) continue;
                map[Children[level]] = inside;
                kept.Add(map);
            }
            return kept;
        }

        static string Whole(string path)
        {
            try { return Path.GetFullPath(path); }
            catch (NotSupportedException) { return path; }
            catch (ArgumentException) { return path; }
        }

        public static bool OwnsCast(PortInstall port, string path)
        {
            return File.Exists(Path.Combine(port.DataDir, "models.json"))
                && string.Equals(port.Full(path), Path.Combine(port.ModsDir, CastFolder, CastFile), StringComparison.OrdinalIgnoreCase);
        }

        public static string InstalledFolder(PortInstall port)
        {
            var record = Path.Combine(port.DataDir, "models.json");
            return Json.Text(Record(record), "folder");
        }

        static object Record(string file)
        {
            return Util.ReadRecord(file, "folder");
        }

        static void Point(string file, int column, string modelsDir)
        {
            var bytes = File.ReadAllBytes(file);
            var mark = bytes.Length >= 3 && bytes[0] == 0xEF && bytes[1] == 0xBB && bytes[2] == 0xBF;
            var lines = new UTF8Encoding(false).GetString(bytes, mark ? 3 : 0, bytes.Length - (mark ? 3 : 0)).Split('\n');
            for (var i = 0; i < lines.Length; i++)
            {
                var ending = lines[i].EndsWith("\r", StringComparison.Ordinal) ? "\r" : "";
                var cells = lines[i].Substring(0, lines[i].Length - ending.Length).Split('\t');
                if (column < 1 || cells.Length < column || cells[0].StartsWith("#", StringComparison.Ordinal)) continue;
                var value = cells[column - 1];
                if (value.Length == 0 || Path.IsPathRooted(value)) continue;
                cells[column - 1] = Util.Inside(modelsDir, value).Replace('\\', '/');
                lines[i] = string.Join("\t", cells) + ending;
            }
            File.WriteAllText(file, string.Join("\n", lines), new UTF8Encoding(mark));
        }

        static void Locate(object node, string modelsDir)
        {
            var map = node as Dictionary<string, object>;
            if (map != null)
            {
                foreach (var key in new List<string>(map.Keys))
                {
                    var text = map[key] as string;
                    if (key == "modelo" && text != null && !Path.IsPathRooted(text)) map[key] = Util.Inside(modelsDir, text);
                    else Locate(map[key], modelsDir);
                }
                return;
            }
            if (node is string) return;
            foreach (var item in Json.List(node)) Locate(item, modelsDir);
        }

        static Dictionary<string, object> Merge(Dictionary<string, object> current, Dictionary<string, object> added)
        {
            current["sagas"] = Join(Json.Get(current, "sagas"), Json.Get(added, "sagas"), 0);
            return current;
        }

        static readonly string[] Names = { "nombre", "nombre", "creador", "nombre" };
        static readonly string[] Children = { "personajes", "versiones", "estilos" };

        static List<object> Join(object current, object added, int level)
        {
            var list = Json.List(current);
            foreach (var incoming in Json.List(added))
            {
                var name = Json.Text(incoming, Names[level]);
                var at = list.FindIndex(item => Json.Text(item, Names[level]) == name);
                if (at < 0) { list.Add(incoming); continue; }
                if (level == Children.Length) { list[at] = incoming; continue; }
                var kept = Json.Object(list[at]);
                var fresh = Json.Object(incoming);
                foreach (var pair in fresh)
                    if (pair.Key != Children[level]) kept[pair.Key] = pair.Value;
                kept[Children[level]] = Join(Json.Get(kept, Children[level]), Json.Get(fresh, Children[level]), level + 1);
            }
            return list;
        }
    }
}
