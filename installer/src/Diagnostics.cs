using System;
using System.Collections.Generic;
using System.IO;
using System.Text;

namespace Naphtha.Installer
{
    public static class Diagnostics
    {
        public static string Report(IEnumerable<PortInstall> ports, Engine engine)
        {
            var text = new StringBuilder();
            text.AppendLine("Installer " + typeof(Diagnostics).Assembly.GetName().Version);
            text.AppendLine("Windows " + Environment.OSVersion.Version + (Environment.Is64BitOperatingSystem ? " x64" : " x86"));
            text.AppendLine("Running: " + string.Join(", ", Util.Running(Ports.AllProcesses()).ToArray()));

            foreach (var port in ports)
            {
                text.AppendLine();
                text.AppendLine("== " + port.Kind.Name + " == " + port.Root);
                try
                {
                    text.AppendLine("Free space: " + Util.Size(Util.FreeSpace(port.Root)));
                    var identity = engine.Identify(port);
                    text.AppendLine("State: " + identity.State + (identity.Set != null ? " (" + identity.Set.Version + ")" : ""));
                    foreach (var pair in identity.Hashes) text.AppendLine("  " + pair.Key + "  " + pair.Value);

                    var state = engine.ReadState(port);
                    if (state == null) text.AppendLine("Mod: not installed");
                    else text.AppendLine("Mod: " + Json.Text(state, "mod") + " for " + Json.Text(state, "version")
                        + ", installed " + Json.Text(state, "installed"));
                    text.AppendLine("Models: " + (Models.InstalledFolder(port) ?? "not installed"));

                    text.AppendLine("Restore points:");
                    foreach (var point in engine.Points(port)) text.AppendLine("  " + point);

                    text.AppendLine("Mods folder:");
                    if (Directory.Exists(port.ModsDir))
                    {
                        foreach (var entry in Directory.GetFileSystemEntries(port.ModsDir))
                        {
                            var size = File.Exists(entry) ? "  " + new FileInfo(entry).Length : "  <folder>";
                            text.AppendLine("  " + Path.GetFileName(entry) + size);
                        }
                        Tail(text, Path.Combine(port.ModsDir, "ViceHook.log"), 40);
                    }
                    else text.AppendLine("  (none)");
                }
                catch (Exception error)
                {
                    text.AppendLine("Error: " + error.Message);
                }
            }
            return Anonymous(text.ToString());
        }

        static void Tail(StringBuilder text, string file, int lines)
        {
            if (!File.Exists(file)) return;
            text.AppendLine("Last lines of " + Path.GetFileName(file) + ":");
            string[] all;
            using (var stream = new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.ReadWrite))
            using (var reader = new StreamReader(stream))
                all = reader.ReadToEnd().Split('\n');
            for (var i = Math.Max(0, all.Length - lines); i < all.Length; i++) text.AppendLine("  " + all[i].TrimEnd('\r'));
        }

        static string Anonymous(string text)
        {
            var home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
            if (!string.IsNullOrEmpty(home))
                text = System.Text.RegularExpressions.Regex.Replace(text, System.Text.RegularExpressions.Regex.Escape(home),
                    "%USERPROFILE%", System.Text.RegularExpressions.RegexOptions.IgnoreCase);
            var user = Environment.UserName;
            if (!string.IsNullOrEmpty(user) && user.Length > 2)
                text = System.Text.RegularExpressions.Regex.Replace(text, "\\\\Users\\\\" + System.Text.RegularExpressions.Regex.Escape(user),
                    "\\Users\\%USERNAME%", System.Text.RegularExpressions.RegexOptions.IgnoreCase);
            return text;
        }
    }
}
