using System;
using System.Collections.Generic;
using System.IO;
using System.Net;
using System.Text;

namespace Naphtha.Installer
{
    public class Asset
    {
        public string Name;
        public string Url;
        public string Sha256;
        public long Size;
    }

    public class SetFile
    {
        public string Path;
        public List<string> Original = new List<string>();
        public List<string> Earlier = new List<string>();
        public Asset Patched;
    }

    public class PatchSet
    {
        public string Port;
        public string Version;
        public string Mod;
        public bool Tested;
        public List<string> Keep = new List<string>();
        public List<SetFile> Files = new List<SetFile>();

        public override string ToString() { return Version; }
    }

    public class ModPackage
    {
        public string Version;
        public Asset Asset;
        public List<string> Keep = new List<string>();
    }

    public class ModelPack
    {
        public string Name;
        public string Sha256;
        public long Size;
    }

    public class Manifest
    {
        public const string DefaultSource = "https://github.com/Rizeeep/Naphtha/releases/latest/download/";

        public string Source;
        public string ModelsPage;
        public string SupportPage;
        public List<PatchSet> Sets = new List<PatchSet>();
        public List<ModPackage> Mods = new List<ModPackage>();
        public List<ModelPack> Packs = new List<ModelPack>();

        public static Manifest Load(string source)
        {
            var manifest = new Manifest { Source = source };
            var root = Json.Parse(manifest.ReadText("manifest.json"));
            manifest.ModelsPage = Json.Text(root, "models_page");
            manifest.SupportPage = Json.Text(root, "support_page");
            foreach (var item in Json.List(Json.Get(root, "mods")))
            {
                manifest.Mods.Add(new ModPackage
                {
                    Version = Json.Text(item, "version"),
                    Asset = ReadAsset(Json.Get(item, "asset")),
                    Keep = Json.Texts(item, "keep"),
                });
            }
            foreach (var item in Json.List(Json.Get(root, "sets")))
            {
                var set = new PatchSet
                {
                    Port = Json.Text(item, "port"),
                    Version = Json.Text(item, "version"),
                    Mod = Json.Text(item, "mod"),
                    Tested = Json.Flag(item, "tested"),
                    Keep = Json.Texts(item, "keep"),
                };
                foreach (var file in Json.List(Json.Get(item, "files")))
                {
                    set.Files.Add(new SetFile
                    {
                        Path = Json.Text(file, "path"),
                        Original = Json.Texts(file, "original"),
                        Earlier = Json.Texts(file, "earlier"),
                        Patched = ReadAsset(Json.Get(file, "patched")),
                    });
                }
                if (!Json.Flag(item, "superseded")) manifest.Sets.Add(set);
            }
            foreach (var item in Json.List(Json.Get(root, "packs")))
            {
                manifest.Packs.Add(new ModelPack
                {
                    Name = Json.Text(item, "name"),
                    Sha256 = Json.Text(item, "sha256"),
                    Size = Json.Number(item, "size"),
                });
            }
            return manifest;
        }

        static Asset ReadAsset(object item)
        {
            return new Asset
            {
                Name = Json.Text(item, "name"),
                Url = Json.Text(item, "url"),
                Sha256 = Json.Text(item, "sha256"),
                Size = Json.Number(item, "size"),
            };
        }

        public ModPackage ModFor(PatchSet set)
        {
            foreach (var mod in Mods) if (mod.Version == set.Mod) return mod;
            throw new InstallerException("The manifest names mod " + set.Mod + " and does not describe it.");
        }

        public List<PatchSet> SetsFor(string port)
        {
            var sets = new List<PatchSet>();
            foreach (var set in Sets) if (set.Port == port) sets.Add(set);
            return sets;
        }

        static bool IsWeb(string location)
        {
            return location.StartsWith("https://", StringComparison.OrdinalIgnoreCase);
        }

        string Locate(string name, string url)
        {
            if (!string.IsNullOrEmpty(url)) return url;
            return IsWeb(Source) ? Source.TrimEnd('/') + "/" + name : System.IO.Path.Combine(Source, name);
        }

        string ReadText(string name)
        {
            var location = Locate(name, null);
            if (!IsWeb(location)) return File.ReadAllText(location, Encoding.UTF8);
            using (var client = NewClient()) return client.DownloadString(location);
        }

        static WebClient NewClient()
        {
            ServicePointManager.SecurityProtocol = (SecurityProtocolType)3072;
            var client = new WebClient { Encoding = Encoding.UTF8 };
            client.Headers[HttpRequestHeader.UserAgent] = "mod-installer";
            return client;
        }

        public string Fetch(Asset asset, string cache, Action<long, long> progress)
        {
            if (string.IsNullOrEmpty(asset.Sha256)) throw new InstallerException("No hash for " + asset.Name + ".");
            Directory.CreateDirectory(cache);
            var local = System.IO.Path.Combine(cache, asset.Sha256.ToLowerInvariant() + "-" + asset.Name);
            if (File.Exists(local) && Util.SameHash(Util.Sha256(local), asset.Sha256)) return local;

            var location = Locate(asset.Name, asset.Url);
            var partial = local + ".part";
            if (IsWeb(location)) Download(location, partial, asset.Size, progress);
            else File.Copy(location, partial, true);

            var hash = Util.Sha256(partial);
            if (!Util.SameHash(hash, asset.Sha256))
            {
                File.Delete(partial);
                throw new InstallerException(Strings.Format("BadDownload", asset.Name));
            }
            if (File.Exists(local)) File.Delete(local);
            File.Move(partial, local);
            return local;
        }

        static void Download(string url, string to, long expected, Action<long, long> progress)
        {
            ServicePointManager.SecurityProtocol = (SecurityProtocolType)3072;
            var request = (HttpWebRequest)WebRequest.Create(url);
            request.UserAgent = "mod-installer";
            using (var response = request.GetResponse())
            using (var from = response.GetResponseStream())
            using (var file = new FileStream(to, FileMode.Create, FileAccess.Write))
            {
                var total = response.ContentLength > 0 ? response.ContentLength : expected;
                var buffer = new byte[1 << 16];
                long done = 0;
                int read;
                while ((read = from.Read(buffer, 0, buffer.Length)) > 0)
                {
                    file.Write(buffer, 0, read);
                    done += read;
                    if (progress != null) progress(done, total);
                }
            }
        }
    }
}
