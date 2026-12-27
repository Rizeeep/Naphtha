using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.IO;
using System.Threading.Tasks;
using System.Windows.Forms;

namespace Naphtha.Installer
{
    public class MainForm : Form, IBackdrop
    {
        readonly string source;
        readonly string cache;
        Manifest manifest;
        Engine engine;
        Identity identity;
        bool manual;
        Bitmap backdrop, overlay, small;
        Prism prism;

        public const string MenuName = "Naphtha";
        public const string NoSplash = "MODINSTALLER_NOSPLASH";

        readonly Segments ports = new Segments();
        readonly Pill detect = new Pill();
        readonly Pill browse = new Pill();
        readonly Label where = new Label { AutoEllipsis = true };
        readonly Check mark = new Check();
        readonly Label state = new Label();
        bool acting;
        bool working;
        string closing;
        bool recorded;
        string characters;
        int looks;
        string unreadable;
        readonly Label versionLabel = new Label { AutoSize = true };
        readonly Segments versions = new Segments();
        readonly Pill install = new Pill { Primary = true };
        readonly LinkLabel why = new LinkLabel { AutoSize = true };
        readonly Label modelsHelp = new Label();
        readonly Pill modelsPage = new Pill();
        readonly Pill modelsPack = new Pill();
        readonly Meter bar = new Meter();
        readonly Label status = new Label();
        readonly StatusMark loading = new StatusMark();
        readonly LinkLabel restore = new LinkLabel { AutoSize = true };
        readonly LinkLabel uninstall = new LinkLabel { AutoSize = true };
        readonly LinkLabel diagnostics = new LinkLabel { AutoSize = true };

        public MainForm(string source, string cache)
        {
            this.source = source;
            this.cache = cache;
            Build();
            Shown += (s, e) => { if (!manual) Start(); };
        }

        PortInstall Port { get { return ports.SelectedItem as PortInstall; } }

        static Card Panel(string heading, int left, int top, int width, int height)
        {
            var card = new Card { Location = new Point(left, top), Size = new Size(width, height) };
            card.Controls.Add(new Label
            {
                Text = heading.ToUpper(), Font = new Font("Segoe UI Semibold", 8.25f), ForeColor = Theme.Soft, BackColor = Color.Transparent,
                Location = new Point(20, 16), AutoSize = true,
            });
            return card;
        }

        static void Quiet(LinkLabel link, Color colour)
        {
            link.LinkColor = colour;
            link.ActiveLinkColor = Color.White;
            link.DisabledLinkColor = Theme.Faint;
            link.LinkBehavior = LinkBehavior.HoverUnderline;
        }

        string PortName(object item)
        {
            var port = (PortInstall)item;
            int same = 0, alike = 0;
            foreach (PortInstall other in ports.Items)
            {
                if (other.Kind.Name != port.Kind.Name) continue;
                same++;
                if (string.Equals(Leaf(other.Root), Leaf(port.Root), StringComparison.OrdinalIgnoreCase)) alike++;
            }
            if (same < 2) return port.Kind.Name;
            var above = alike > 1 ? Leaf(Path.GetDirectoryName(port.Root.TrimEnd('\\', '/')) ?? "") : "";
            var folder = above != "" ? above : Leaf(port.Root);
            return ports.Items.Count > 2 ? folder : port.Kind.Name + "  \u00B7  " + folder;
        }

        static string Leaf(string folder)
        {
            return Path.GetFileName(folder.TrimEnd('\\', '/'));
        }

        void Build()
        {
            Text = MenuName;
            Font = new Font("Segoe UI", 9f);
            ClientSize = new Size(872, 596);
            DoubleBuffered = true;
            FormBorderStyle = FormBorderStyle.None;
            MaximizeBox = false;
            StartPosition = FormStartPosition.CenterScreen;
            BackColor = Theme.Back;
            ForeColor = Theme.Ink;

            var loop = new Marquee
            {
                Bounds = new Rectangle(24, 92, 824, 26), Font = new Font("Segoe UI Semibold", 8.5f),
                Items = new[] { "VICTORY BOGDY", "VICTORY SUSPECT", "LARP-MORE-BETTER" },
            };
            var shrink = new WindowButton { Bounds = new Rectangle(786, 12, 28, 28) };
            var close = new WindowButton { Bounds = new Rectangle(820, 12, 28, 28), Closes = true };
            shrink.Pressed += (s, e) => WindowState = FormWindowState.Minimized;
            close.Pressed += (s, e) => Close();
            var language = new Segments { Location = new Point(664, 50), Size = new Size(184, 34) };
            language.Add("English");
            language.Add("Español");
            language.SelectedIndex = Strings.Spanish ? 1 : 0;
            language.SelectedIndexChanged += (s, e) =>
            {
                if ((language.SelectedIndex == 1) == Strings.Spanish) return;
                Strings.Remember(language.SelectedIndex == 1);
                Environment.SetEnvironmentVariable(NoSplash, "1");
                Application.Restart();
            };

            var portCard = Panel(Strings.Get("PortGroup"), 17, 124, 630, 254);
            ports.SetBounds(20, 44, 384, 40);
            ports.Label = PortName;
            ports.Placeholder = Strings.Get("NoPortShort");
            detect.SetBounds(414, 44, 92, 40);
            detect.Text = Strings.Get("Detect");
            browse.SetBounds(514, 44, 82, 40);
            browse.Text = Strings.Get("Browse");
            where.SetBounds(22, 92, 574, 18);
            where.ForeColor = Theme.Faint;
            where.BackColor = Color.Transparent;
            mark.SetBounds(18, 116, 26, 26);
            state.SetBounds(52, 119, 544, 38);
            state.BackColor = Color.Transparent;
            versionLabel.Location = new Point(22, 160);
            versionLabel.Text = Strings.Get("Version");
            versionLabel.ForeColor = Theme.Soft;
            versionLabel.BackColor = Color.Transparent;
            versions.SetBounds(96, 154, 220, 30);
            install.SetBounds(20, 190, 270, 40);
            install.Font = new Font("Segoe UI Semibold", 10f);
            why.Location = new Point(308, 202);
            why.Text = Strings.Get("Why");
            why.BackColor = Color.Transparent;
            Quiet(why, Theme.Soft);
            portCard.Controls.AddRange(new Control[] { ports, detect, browse, where, mark, state, versionLabel, versions, install, why });

            var modelsCard = Panel(Strings.Get("ModelsGroup"), 17, 378, 630, 142);
            modelsHelp.SetBounds(22, 42, 574, 34);
            modelsHelp.ForeColor = Theme.Soft;
            modelsHelp.BackColor = Color.Transparent;
            modelsPage.SetBounds(20, 80, 284, 38);
            modelsPage.Text = Strings.Get("OpenModelsPage");
            modelsPack.SetBounds(312, 80, 284, 38);
            modelsPack.Text = Strings.Get("InstallPack");
            modelsCard.Controls.AddRange(new Control[] { modelsHelp, modelsPage, modelsPack });

            var giveCard = Panel(Strings.Get("Donations"), 645, 124, 210, 396);
            var photo = new Portrait { Bounds = new Rectangle(8, 52, 180, 180) };
            var name = new Label
            {
                Text = "Rize", Font = new Font("Segoe UI Semibold", 15f), ForeColor = Color.White, BackColor = Color.Transparent,
                Bounds = new Rectangle(8, 238, 180, 32), TextAlign = ContentAlignment.MiddleCenter,
            };
            var hint = new Label
            {
                Text = Strings.Get("DonateHint"), ForeColor = Theme.Soft, BackColor = Color.Transparent,
                Bounds = new Rectangle(14, 274, 168, 60), TextAlign = ContentAlignment.TopCenter,
            };
            photo.Pressed += (s, e) =>
            {
                var page = manifest == null ? null : manifest.SupportPage;
                using (var card = new ProfileCard(IsLink(page) ? page : null)) card.ShowDialog(this);
            };
            giveCard.Controls.AddRange(new Control[] { photo, name, hint });

            foreach (var card in new[] { portCard, modelsCard, giveCard })
                foreach (Control inside in card.Controls) inside.Left += 7;

            bar.SetBounds(24, 528, 824, 6);
            loading.SetBounds(22, 539, 22, 22);
            status.SetBounds(50, 540, 798, 20);
            status.BackColor = Color.Transparent;
            status.ForeColor = Theme.Soft;

            var links = new FlowLayoutPanel { Location = new Point(20, 564), Size = new Size(620, 24), BackColor = Color.Transparent };
            restore.Text = Strings.Get("Restore");
            uninstall.Text = Strings.Get("Uninstall");
            diagnostics.Text = Strings.Get("Diagnostics");
            foreach (var link in new[] { restore, uninstall, diagnostics })
            {
                link.Margin = new Padding(4, 2, 18, 0);
                link.BackColor = Color.Transparent;
                Quiet(link, Theme.Soft);
                links.Controls.Add(link);
            }

            Controls.AddRange(new Control[] { shrink, close, loop, language, portCard, modelsCard, giveCard, bar, loading, status, links });

            small = new Bitmap(ClientSize.Width / 8, ClientSize.Height / 8, System.Drawing.Imaging.PixelFormat.Format32bppRgb);
            prism = new Prism(small.Width, small.Height);
            Pulse.Start();
            Pulse.Tick += Flow;
            FormClosed += (s, e) => { Pulse.Tick -= Flow; prism.Stop(); };

            ports.SelectedIndexChanged += (s, e) => Refresh(true);
            versions.SelectedIndexChanged += (s, e) => ShowState();
            detect.Pressed += (s, e) => Do(Detect);
            browse.Pressed += (s, e) => Do(Browse);
            install.Pressed += (s, e) => Act(InstallMod);
            why.LinkClicked += (s, e) => Do(() => MessageBox.Show(this, Strings.Get("WhyText"), Strings.Get("Why")));
            modelsPage.Pressed += (s, e) => Open(manifest == null ? null : manifest.ModelsPage);
            modelsPack.Pressed += (s, e) => Act(InstallModels);
            restore.LinkClicked += (s, e) => Act(RestorePoint);
            uninstall.LinkClicked += (s, e) => Act(Uninstall);
            diagnostics.LinkClicked += (s, e) => Do(SaveDiagnostics);
            Activated += (s, e) => LookAgain();
            FormClosing += (s, e) => { if (working && e.CloseReason == CloseReason.UserClosing) e.Cancel = true; };
        }

        [System.Runtime.InteropServices.DllImport("dwmapi.dll")]
        static extern int DwmSetWindowAttribute(IntPtr window, int attribute, ref int value, int size);

        protected override CreateParams CreateParams
        {
            get
            {
                var style = base.CreateParams;
                style.Style |= 0x20000 | 0x80000;
                style.ClassStyle |= 0x20000;
                return style;
            }
        }

        protected override void OnHandleCreated(EventArgs e)
        {
            base.OnHandleCreated(e);
            var round = 2;
            try { DwmSetWindowAttribute(Handle, 33, ref round, sizeof(int)); }
            catch (DllNotFoundException) { }
            catch (EntryPointNotFoundException) { }
        }

        protected override void WndProc(ref Message m)
        {
            base.WndProc(ref m);
            if (m.Msg != 0x84 || (int)m.Result != 1) return;
            var at = PointToClient(new Point(unchecked((short)(long)m.LParam), unchecked((short)((long)m.LParam >> 16))));
            if (at.Y < 92) m.Result = (IntPtr)2;
        }

        public void PaintBackdrop(Graphics g)
        {
            if (backdrop == null) Compose();
            g.DrawImageUnscaled(backdrop, 0, 0);
        }

        void Flow()
        {
            if (IsDisposed || !Visible || WindowState == FormWindowState.Minimized) return;
            if (!prism.Take(small)) return;
            Compose();
            Invalidate(true);
        }

        void Compose()
        {
            if (backdrop == null) backdrop = new Bitmap(ClientSize.Width, ClientSize.Height, System.Drawing.Imaging.PixelFormat.Format32bppPArgb);
            if (overlay == null) overlay = Scenery();
            using (var g = Graphics.FromImage(backdrop))
            using (var edges = new System.Drawing.Imaging.ImageAttributes())
            {
                edges.SetWrapMode(WrapMode.TileFlipXY);
                g.InterpolationMode = InterpolationMode.HighQualityBilinear;
                g.PixelOffsetMode = PixelOffsetMode.Half;
                g.DrawImage(small, new Rectangle(0, 0, backdrop.Width, backdrop.Height), 0, 0, small.Width, small.Height, GraphicsUnit.Pixel, edges);
                g.DrawImageUnscaled(overlay, 0, 0);
            }
        }

        protected override void OnPaintBackground(PaintEventArgs e) { PaintBackdrop(e.Graphics); }

        Bitmap Scenery()
        {
            var picture = new Bitmap(ClientSize.Width, ClientSize.Height, System.Drawing.Imaging.PixelFormat.Format32bppPArgb);
            using (var g = Graphics.FromImage(picture))
            {
                g.SmoothingMode = SmoothingMode.AntiAlias;
                using (var dot = new SolidBrush(Color.FromArgb(20, 255, 255, 255)))
                    for (var y = 12; y < picture.Height; y += 22)
                        for (var x = 12; x < picture.Width; x += 22) g.FillRectangle(dot, x, y, 1, 1);

                using (var pen = new Pen(Color.FromArgb(64, 255, 255, 255)))
                using (var frame = Theme.Round(new RectangleF(0.5f, 0.5f, picture.Width - 1, picture.Height - 1), 9)) g.DrawPath(pen, frame);
                using (var family = new FontFamily("Segoe UI"))
                using (var words = new GraphicsPath())
                {
                    words.AddString(MenuName, family, (int)FontStyle.Bold, g.DpiY * 20f / 72f, new PointF(24, 30), StringFormat.GenericTypographic);
                    var box = words.GetBounds();
                    box.Inflate(2, 2);
                    using (var shade = new SolidBrush(Color.FromArgb(120, 0, 0, 0)))
                    {
                        var state = g.Save();
                        g.TranslateTransform(0, 2);
                        g.FillPath(shade, words);
                        g.Restore(state);
                    }
                    using (var brush = new LinearGradientBrush(box, Color.White, Color.FromArgb(150, 236, 248), 0f)) g.FillPath(brush, words);
                }
            }
            return picture;
        }

        void Do(Action work)
        {
            Act(() => { work(); return Task.FromResult(true); });
        }

        async void Act(Func<Task> work)
        {
            if (acting || UseWaitCursor) return;
            acting = true;
            try { await work(); }
            catch (IOException error) { Tell(error); }
            catch (UnauthorizedAccessException error) { Tell(error); }
            finally { acting = false; }
        }

        void Tell(Exception error)
        {
            MessageBox.Show(this, error.Message, Text, MessageBoxButtons.OK, MessageBoxIcon.Warning);
        }

        async void LookAgain()
        {
            var port = Port;
            if (acting || manual || UseWaitCursor || port == null || engine == null) return;
            if (Renew())
            {
                Refresh(true);
                return;
            }
            var turn = ++looks;
            Look found;
            try { found = await Task.Run(() => LookAt(port)); }
            catch (Exception) { return; }
            if (turn != looks || acting || IsDisposed) return;
            if (identity == null || found.Identity.Set != identity.Set)
            {
                Refresh(true);
                return;
            }
            Take(found);
            ShowState();
        }

        class Look
        {
            public Identity Identity;
            public bool Installed;
            public string Characters;
        }

        Look LookAt(PortInstall port)
        {
            return new Look { Identity = engine.Identify(port), Installed = engine.ReadState(port) != null, Characters = Models.InstalledFolder(port) };
        }

        void Take(Look found)
        {
            identity = found == null ? null : found.Identity;
            recorded = found != null && found.Installed;
            characters = found == null ? null : found.Characters;
        }

        bool Renew()
        {
            var port = Port;
            var now = port == null ? null : Ports.At(port.Root);
            if (now == null || now.Kind == port.Kind || !string.Equals(now.Root, port.Root, StringComparison.OrdinalIgnoreCase)) return false;
            ports.Items[ports.Items.IndexOf(port)] = now;
            ports.Invalidate();
            return true;
        }

        PortInstall Current()
        {
            if (!Renew()) return Port;
            Changed();
            return null;
        }

        void Changed()
        {
            Refresh(true);
            MessageBox.Show(this, Strings.Get("PortChanged"), Text, MessageBoxButtons.OK, MessageBoxIcon.Information);
        }

        async Task<bool> Same(PortInstall port)
        {
            var shown = identity;
            if (shown == null) return false;
            SetBusy(true, Strings.Get("Checking"));
            try
            {
                var now = await Task.Run(() => LookAt(port));
                return now.Identity.Set == shown.Set && now.Identity.State == shown.State && now.Installed == recorded;
            }
            finally { SetBusy(false, ""); }
        }

        void Detect()
        {
            var found = Ports.Detect();
            foreach (var port in found)
            {
                var known = false;
                foreach (PortInstall item in ports.Items) known |= string.Equals(item.Root, port.Root, StringComparison.OrdinalIgnoreCase);
                if (!known) ports.Add(port);
            }
            if (ports.Items.Count == 0)
            {
                MessageBox.Show(this, Strings.Get("NoneDetected"), Text, MessageBoxButtons.OK, MessageBoxIcon.Information);
                return;
            }
            closing = Strings.Format("DetectedCount", ports.Items.Count);
            if (ports.SelectedIndex < 0) ports.SelectedIndex = 0;
            else Refresh(true);
        }

        async void Start()
        {
            SetBusy(true, Strings.Get("Checking"));
            try
            {
                manifest = await Task.Run(() => Manifest.Load(source));
                engine = new Engine(manifest, cache);
            }
            catch (Exception error)
            {
                SetBusy(false, "");
                MessageBox.Show(this, Strings.Format("NoManifest", error.Message), Text, MessageBoxButtons.OK, MessageBoxIcon.Warning);
                Close();
                return;
            }
            foreach (var port in Ports.Detect()) ports.Add(port);
            modelsPage.Enabled = IsLink(manifest.ModelsPage);
            SetBusy(false, "");
            if (ports.Items.Count > 0) ports.SelectedIndex = 0;
            else Refresh(true);
        }

        static bool IsLink(string page)
        {
            return page != null && page.StartsWith("https://", StringComparison.OrdinalIgnoreCase);
        }

        void Open(string page)
        {
            if (IsLink(page)) Process.Start(page);
        }

        void Browse()
        {
            var picked = FolderPicker.Pick(this, Strings.Get("PickPortFolder"), null);
            if (picked == null) return;
            var port = Ports.At(picked);
            if (port == null)
            {
                MessageBox.Show(this, Strings.Get("NotAPort"), Text, MessageBoxButtons.OK, MessageBoxIcon.Information);
                return;
            }
            foreach (PortInstall known in ports.Items)
            {
                if (!string.Equals(known.Root, port.Root, StringComparison.OrdinalIgnoreCase)) continue;
                if (ports.SelectedItem == known) Refresh(true);
                else ports.SelectedItem = known;
                return;
            }
            ports.Add(port);
            ports.SelectedItem = port;
        }

        async void Refresh(bool pickVersion)
        {
            if (Renew()) pickVersion = true;
            var port = Port;
            var turn = ++looks;
            unreadable = null;
            Take(null);
            if (port == null || engine == null)
            {
                ShowState();
                return;
            }
            SetBusy(true, Strings.Get("Checking"));
            try
            {
                var found = await Task.Run(() => LookAt(port));
                if (turn != looks) return;
                Take(found);
            }
            catch (Exception error)
            {
                if (turn != looks) return;
                unreadable = error.Message;
            }
            if (pickVersion)
            {
                versions.Clear();
                foreach (var set in manifest.SetsFor(port.Kind.Id)) versions.Add(set);
                if (identity != null && identity.Set != null) versions.SelectedItem = identity.Set;
                else if (versions.Items.Count > 0) versions.SelectedIndex = 0;
            }
            SetBusy(false, unreadable ?? closing ?? "");
            closing = null;
            ShowState();
        }

        void ShowState()
        {
            var port = Port;
            var chosen = versions.SelectedItem as PatchSet;
            versionLabel.Visible = versions.Visible = versions.Items.Count > 1;
            var installed = recorded;

            if (port == null)
            {
                state.Text = Strings.Get("NoPort");
                mark.Set(false, Theme.Faint);
                install.Text = Strings.Get("Install");
                install.Enabled = false;
            }
            else if (identity == null || identity.Set == null)
            {
                state.Text = Strings.Get(unreadable != null ? "StateUnreadable" : "StateUnknown");
                mark.Set(false, Theme.Warn);
                install.Text = Strings.Get("Install");
                install.Enabled = unreadable == null && chosen != null && versions.Items.Count > 1;
            }
            else
            {
                var version = identity.Set.Version;
                var tested = Strings.Get(chosen != null && chosen.Tested ? "Tested" : "Untested");
                var idle = identity.State == PatchState.Patched && (identity.PlaysOther != null || identity.SetupPending);
                mark.Set(identity.State == PatchState.Patched && !identity.Outdated && !idle,
                    identity.Outdated || idle ? Theme.Warn : identity.State == PatchState.Patched ? Theme.Good : identity.State == PatchState.NotPatched && !installed ? Theme.Soft : Theme.Warn);
                if (identity.Outdated)
                {
                    state.Text = Strings.Format("StateOutdated", version) + "\n" + tested;
                    install.Text = Strings.Get("Update");
                }
                else if (identity.State == PatchState.Patched)
                {
                    state.Text = identity.PlaysOther != null ? Strings.Format("StateOtherVersion", version, identity.PlaysOther, Engine.Tag(identity.Set))
                        : identity.SetupPending ? Strings.Format("StateSetupPending", version)
                        : Strings.Format("StatePatched", version) + "\n" + tested;
                    install.Text = Strings.Get("Reinstall");
                }
                else if (identity.State == PatchState.Mixed)
                {
                    state.Text = Strings.Format("StateMixed", version) + "\n" + tested;
                    install.Text = Strings.Get("Repatch");
                }
                else if (installed)
                {
                    state.Text = Strings.Format("StateUpdated", version) + "\n" + tested;
                    install.Text = Strings.Get("Repatch");
                }
                else
                {
                    state.Text = Strings.Format("StateNotPatched", version) + "\n" + tested;
                    install.Text = Strings.Get("Install");
                }
                install.Enabled = chosen != null;
            }
            var warned = identity != null && identity.State == PatchState.Patched && !identity.Outdated && identity.PlaysOther != null;
            if (port != null && port.Kind.CardNote != null && !warned && unreadable == null) state.Text += " " + Strings.Get(port.Kind.CardNote);

            where.Text = port == null ? "" : port.Root;
            modelsHelp.Text = characters == null ? Strings.Get("ModelsHelp") : Strings.Format("ModelsAt", characters);
            modelsPack.Enabled = port != null;
            restore.Links[0].Enabled = uninstall.Links[0].Enabled = port != null;
        }

        void SetBusy(bool busy, string text)
        {
            foreach (Control control in Controls) if (control != bar && control != status) control.Enabled = !busy;
            status.Text = text;
            if (!busy) bar.Value = 0;
            loading.Mode = busy ? StatusMark.State.Busy : loading.Mode == StatusMark.State.Busy ? StatusMark.State.Done : loading.Mode;
            Invalidate(true);
            UseWaitCursor = busy;
        }

        void Report(string step, double fraction)
        {
            if (IsDisposed) return;
            BeginInvoke((Action)(() =>
            {
                status.Text = step;
                bar.Value = Math.Max(0, Math.Min(1000, (int)(fraction * 1000)));
            }));
        }

        async Task<bool> Run(Action work)
        {
            SetBusy(true, "");
            working = true;
            try
            {
                await Task.Run(work);
                return true;
            }
            catch (InstallerException error)
            {
                loading.Mode = StatusMark.State.Idle;
                MessageBox.Show(this, error.Message, Text, MessageBoxButtons.OK, MessageBoxIcon.Warning);
            }
            catch (Exception error)
            {
                MessageBox.Show(this, error.Message, Text, MessageBoxButtons.OK, MessageBoxIcon.Error);
            }
            finally
            {
                working = false;
                SetBusy(false, "");
            }
            return false;
        }

        bool Confirm(string question)
        {
            return MessageBox.Show(this, question, Text, MessageBoxButtons.YesNo, MessageBoxIcon.Question) == DialogResult.Yes;
        }

        static string Again(PortInstall port)
        {
            return port.Kind.PluginHost != null ? "\n\n" + Strings.Get("SetupAgain") : "";
        }

        async Task InstallMod()
        {
            var port = Current();
            var set = versions.SelectedItem as PatchSet;
            if (port == null || set == null) return;
            if (!await Same(port))
            {
                Changed();
                return;
            }
            if ((identity == null || identity.Set != set) && !Confirm(Strings.Format("ConfirmOther", set.Version))) return;
            if (!Ports.HasCard(port.Kind) && !Confirm(Strings.Format("CardMissing", port.Kind.Name, Strings.Get(port.Kind.CardNote),
                string.Join(", ", Ports.Cards())))) return;
            if (!set.Tested && !Confirm(Strings.Get("ConfirmUntested"))) return;
            if (Ports.OwnMenuOn(port) && !Confirm(Strings.Format("OwnMenuOn", port.Kind.Name))) return;
            if (!File.Exists(Path.Combine(port.DataDir, "state.json")))
            {
                var note = Strings.Get("OtherMenus");
                if (File.Exists(Path.Combine(port.ModsDir, "Kerosene.asi"))) note += "\n\n" + Strings.Get("HasKerosene");
                var others = Ports.OtherPlugins(port);
                if (others.Count > 0) note += "\n\n" + Strings.Format("HasPlugins", string.Join(", ", others));
                if (!Confirm(note + "\n\n" + Strings.Get("Continue"))) return;
            }
            var allowCustom = Ports.NeedsCustomBinary(port);
            if (allowCustom && !Confirm(Strings.Get("ConfirmCustomBinary"))) return;

            var done = await Run(() => engine.Install(port, set, allowCustom, Report));
            Refresh(false);
            var other = done ? Engine.PlaysOther(port, set) : null;
            if (done) MessageBox.Show(this, Strings.Get("InstalledOk") + (other != null ? "\n\n" + Strings.Format("ChooseVersion", other, Engine.Tag(set)) : "") + (port.Kind.Versions != null ? "\n\n" + Strings.Format("StayOnVersion", Engine.Tag(set)) : "") + (port.Kind.SlowStart ? "\n\n" + Strings.Get("SlowStart") : "") + Again(port), Text,
                MessageBoxButtons.OK, MessageBoxIcon.Information);
        }

        async Task InstallModels()
        {
            var port = Current();
            if (port == null) return;
            if (engine.ReadState(port) == null || engine.Moved(port))
            {
                MessageBox.Show(this, Strings.Get("NeedMod"), Text, MessageBoxButtons.OK, MessageBoxIcon.Information);
                return;
            }
            string archive;
            using (var dialog = new OpenFileDialog { Title = Strings.Get("PickPack"), Filter = "Zip (*.zip)|*.zip" })
            {
                if (dialog.ShowDialog(this) != DialogResult.OK) return;
                archive = dialog.FileName;
            }

            Models.Plan plan = null;
            if (!await Run(() => { Report(Strings.Get("Checking"), 0); plan = Models.Inspect(archive, manifest); })) return;
            var missing = Models.Missing(plan, port);
            if (missing.Count > 0)
            {
                MessageBox.Show(this, Strings.Format("PackNeeds", string.Join(", ", missing)), Text, MessageBoxButtons.OK, MessageBoxIcon.Information);
                return;
            }
            if (plan.Known == null && !Confirm(Strings.Get("PackUnknown"))) return;

            var folder = Models.InstalledFolder(port) ?? Models.DefaultFolder(port);
            var above = Path.GetDirectoryName(folder);
            var picked = FolderPicker.Pick(this, Strings.Format("PickModelsFolder", Util.Size(plan.Needed)), Directory.Exists(folder) ? folder : above);
            if (picked == null) return;
            if (!string.Equals(picked, above, StringComparison.OrdinalIgnoreCase)) folder = picked;

            var done = await Run(() => Models.Install(plan, port, folder, Report));
            Refresh(false);
            if (done) MessageBox.Show(this, Strings.Get("ModelsOk"), Text, MessageBoxButtons.OK, MessageBoxIcon.Information);
        }

        async Task RestorePoint()
        {
            var port = Current();
            if (port == null) return;
            var points = engine.Restorable(port);
            if (points.Count == 0)
            {
                MessageBox.Show(this, Strings.Get("NoPoints"), Text, MessageBoxButtons.OK, MessageBoxIcon.Information);
                return;
            }
            RestorePoint point;
            using (var dialog = new PointDialog(points))
            {
                if (dialog.ShowDialog(this) != DialogResult.OK || dialog.Chosen == null) return;
                point = dialog.Chosen;
            }
            if (!Confirm(Strings.Get("ConfirmRestore"))) return;
            var done = await Run(() => engine.Restore(port, point, Report));
            Refresh(true);
            if (done) MessageBox.Show(this, Strings.Get("RestoredOk") + Again(port), Text, MessageBoxButtons.OK, MessageBoxIcon.Information);
        }

        async Task Uninstall()
        {
            var port = Current();
            if (port == null || !Confirm(Strings.Get("ConfirmUninstall"))) return;
            var size = Models.Size(port);
            var withCharacters = size >= 0
                && Confirm(Strings.Format("AlsoCharacters", Util.Size(size), Models.InstalledFolder(port) ?? ""));
            List<string> missing = null;
            var done = await Run(() =>
            {
                missing = engine.Uninstall(port, Report);
                if (withCharacters) Models.Remove(port, Report);
            });
            Refresh(true);
            if (done) MessageBox.Show(this, Strings.Get(missing.Count == 0 ? "UninstalledOk" : "UninstallMissing") + Again(port), Text,
                MessageBoxButtons.OK, MessageBoxIcon.Information);
        }

        void SaveDiagnostics()
        {
            var all = new List<PortInstall>();
            foreach (PortInstall port in ports.Items)
            {
                var now = Ports.At(port.Root);
                all.Add(now != null && string.Equals(now.Root, port.Root, StringComparison.OrdinalIgnoreCase) ? now : port);
            }
            string file;
            using (var dialog = new SaveFileDialog
            {
                FileName = "mod-report.txt", Filter = "Text (*.txt)|*.txt",
                InitialDirectory = Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments),
            })
            {
                if (dialog.ShowDialog(this) != DialogResult.OK) return;
                file = dialog.FileName;
            }
            try
            {
                File.WriteAllText(file, Diagnostics.Report(all, engine));
            }
            catch (Exception error)
            {
                MessageBox.Show(this, error.Message, Text, MessageBoxButtons.OK, MessageBoxIcon.Warning);
                return;
            }
            MessageBox.Show(this, Strings.Format("DiagnosticsSaved", file), Text, MessageBoxButtons.OK, MessageBoxIcon.Information);
        }

        public void Snapshot(string file, string portFolder)
        {
            manifest = Manifest.Load(source);
            engine = new Engine(manifest, cache);
            manual = true;
            StartPosition = FormStartPosition.Manual;
            Location = new Point(-4000, -4000);
            ShowInTaskbar = false;
            Show();
            var port = portFolder == null ? null : Ports.At(portFolder);
            if (port != null)
            {
                ports.Add(port);
                ports.SelectedIndex = 0;
                Take(LookAt(port));
                versions.Clear();
                foreach (var set in manifest.SetsFor(port.Kind.Id)) versions.Add(set);
                if (identity.Set != null) versions.SelectedItem = identity.Set;
            }
            modelsPage.Enabled = IsLink(manifest.ModelsPage);
            ShowState();
            Settle();
            using (var picture = new Bitmap(Width, Height))
            {
                DrawToBitmap(picture, new Rectangle(0, 0, Width, Height));
                picture.Save(file);
            }
            using (var splash = new Splash(MenuName))
            {
                splash.Location = new Point(-4000, -2000);
                splash.Show();
                Settle();
                Settle();
                using (var letters = splash.Render())
                using (var picture = new Bitmap(letters.Width, letters.Height))
                {
                    using (var g = Graphics.FromImage(picture))
                    {
                        g.Clear(Color.FromArgb(96, 104, 118));
                        g.DrawImageUnscaled(letters, 0, 0);
                    }
                    picture.Save(Path.ChangeExtension(file, null) + "-splash.png");
                }
            }
            using (var card = new ProfileCard(IsLink(manifest.SupportPage) ? manifest.SupportPage : null))
            {
                card.StartPosition = FormStartPosition.Manual;
                card.Location = new Point(-4000, -3000);
                card.Show();
                Settle();
                using (var picture = new Bitmap(card.Width, card.Height))
                {
                    card.DrawToBitmap(picture, new Rectangle(0, 0, card.Width, card.Height));
                    picture.Save(Path.ChangeExtension(file, null) + "-card.png");
                }
            }
        }

        static void Settle()
        {
            var watch = Stopwatch.StartNew();
            while (watch.ElapsedMilliseconds < 900)
            {
                Application.DoEvents();
                System.Threading.Thread.Sleep(10);
            }
        }
    }

    class PointDialog : Form
    {
        readonly ListBox list = new ListBox();

        public RestorePoint Chosen { get { return list.SelectedItem as RestorePoint; } }

        public PointDialog(List<RestorePoint> points)
        {
            Text = Strings.Get("Restore");
            Font = new Font("Segoe UI", 9f);
            ClientSize = new Size(440, 260);
            FormBorderStyle = FormBorderStyle.FixedDialog;
            MaximizeBox = MinimizeBox = false;
            StartPosition = FormStartPosition.CenterParent;

            var label = new Label { Text = Strings.Get("ChoosePoint"), Location = new Point(14, 12), AutoSize = true };
            list.SetBounds(14, 36, 412, 170);
            foreach (var point in points) list.Items.Add(point);
            list.SelectedIndex = 0;
            var ok = new Button { Text = Strings.Get("Ok"), DialogResult = DialogResult.OK };
            ok.SetBounds(236, 218, 90, 28);
            var cancel = new Button { Text = Strings.Get("Cancel"), DialogResult = DialogResult.Cancel };
            cancel.SetBounds(336, 218, 90, 28);
            Controls.AddRange(new Control[] { label, list, ok, cancel });
            AcceptButton = ok;
            CancelButton = cancel;
        }
    }
}
