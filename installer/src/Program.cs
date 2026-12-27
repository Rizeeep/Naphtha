using System;
using System.Collections.Generic;
using System.IO;
using System.Reflection;
using System.Windows.Forms;

[assembly: AssemblyTitle("Mod installer")]
[assembly: AssemblyVersion("1.1.1.0")]

namespace Naphtha.Installer
{
    static class Program
    {
        [STAThread]
        static int Main(string[] args)
        {
            var words = new List<string>(args);
            var source = Option(words, "--source") ?? BesideOrDefault();
            var cache = Option(words, "--cache") ?? Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "ModInstaller", "cache");
            var language = Option(words, "--language");
            var allowCustomBinary = words.Remove("--allow-custom-binary");
            if (language != null) Strings.Spanish = language == "es";
            else Strings.Recall();

            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            if (words.Count == 0)
            {
                if (Environment.GetEnvironmentVariable(MainForm.NoSplash) == null) Application.Run(new Splash(MainForm.MenuName));
                Application.Run(new MainForm(source, cache));
                return 0;
            }
            try
            {
                return Command(words, source, cache, allowCustomBinary);
            }
            catch (InstallerException error)
            {
                Console.WriteLine("refused: " + error.Message);
                return 2;
            }
        }

        static string Option(List<string> words, string name)
        {
            var at = words.IndexOf(name);
            if (at < 0 || at + 1 >= words.Count) return null;
            var value = words[at + 1];
            words.RemoveRange(at, 2);
            return value;
        }

        static string BesideOrDefault()
        {
            var beside = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "offline");
            return File.Exists(Path.Combine(beside, "manifest.json")) ? beside : Manifest.DefaultSource;
        }

        static PortInstall Open(string folder)
        {
            var port = Ports.At(folder);
            if (port == null) throw new InstallerException(Strings.Get("NotAPort"));
            return port;
        }

        static void Print(string step, double fraction) { }

        static int Command(List<string> words, string source, string cache, bool allowCustomBinary)
        {
            if (words[0] == "detect")
            {
                foreach (var found in Ports.Detect()) Console.WriteLine(found.Kind.Id + "\t" + found.Root);
                return 0;
            }
            var manifest = Manifest.Load(source);
            var engine = new Engine(manifest, cache);
            if (words[0] == "shot")
            {
                using (var form = new MainForm(source, cache)) form.Snapshot(words[1], words.Count > 2 ? words[2] : null);
                return 0;
            }
            var port = Open(words[1]);
            switch (words[0])
            {
                case "identify":
                    var identity = engine.Identify(port);
                    Console.WriteLine(port.Kind.Id + " " + identity.State + " " + (identity.Set == null ? "-" : identity.Set.Version) + (identity.Outdated ? " outdated" : "")
                        + " installed=" + (engine.ReadState(port) != null)
                        + (identity.PlaysOther != null ? " plays=" + identity.PlaysOther : "") + (identity.SetupPending ? " setup-pending" : "")
                        + " mods=" + Util.Relative(port.Root, port.ModsDir));
                    return 0;
                case "install":
                    var sets = manifest.SetsFor(port.Kind.Id);
                    var set = words.Count > 2 ? sets.Find(s => s.Version == words[2]) : engine.Identify(port).Set;
                    if (set == null) throw new InstallerException(Strings.Get("StateUnknown"));
                    engine.Install(port, set, allowCustomBinary, Print);
                    Console.WriteLine("installed " + set.Version);
                    return 0;
                case "points":
                    foreach (var point in engine.Restorable(port)) Console.WriteLine(point.Id + "\t" + point.Label + "\t" + point.Entries.Count);
                    return 0;
                case "restore":
                    var chosen = engine.Restorable(port).Find(p => p.Id == words[2]);
                    if (chosen == null) throw new InstallerException(Strings.Get("NoPoints"));
                    engine.Restore(port, chosen, Print);
                    Console.WriteLine("restored " + chosen.Id);
                    return 0;
                case "uninstall":
                    var missing = engine.Uninstall(port, Print);
                    Console.WriteLine("uninstalled, missing=" + missing.Count);
                    return 0;
                case "models":
                    if (engine.Moved(port)) throw new InstallerException(Strings.Get("NeedMod"));
                    var plan = Models.Inspect(words[2], manifest);
                    Models.Install(plan, port, words[3], Print);
                    Console.WriteLine("models known=" + (plan.Known != null) + " files=" + plan.Files);
                    return 0;
                case "remove-models":
                    Console.WriteLine("size=" + Models.Size(port));
                    Models.Remove(port, Print);
                    Console.WriteLine("models removed");
                    return 0;
                case "report":
                    Console.Write(Diagnostics.Report(new[] { port }, engine));
                    return 0;
            }
            Console.WriteLine("unknown command");
            return 1;
        }
    }
}
