using System;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;

namespace Naphtha.Installer
{
    class Prism
    {
        const double Height = 3.5, Half = 2.75, Scale = 3.6, Frequency = 1, Saturation = 1.5, TimeScale = 0.5, Intro = 1.4, Dim = 0.36;
        static readonly Color[] Stops = { Color.FromArgb(125, 249, 255), Color.FromArgb(124, 92, 255), Color.FromArgb(255, 106, 213), Color.FromArgb(255, 190, 110) };

        readonly int width, height;
        readonly double[] palette = new double[64 * 3];
        readonly Thread worker;
        int[] ready;
        volatile bool stop;

        public Prism(int width, int height)
        {
            this.width = width;
            this.height = height;
            for (var i = 0; i < 64; i++)
            {
                var position = i / 64.0 * Stops.Length;
                var index = (int)position;
                var a = Stops[index % Stops.Length];
                var b = Stops[(index + 1) % Stops.Length];
                var t = position - index;
                var k = t * t * (3 - 2 * t);
                palette[i * 3] = (a.R + (b.R - a.R) * k) / 255;
                palette[i * 3 + 1] = (a.G + (b.G - a.G) * k) / 255;
                palette[i * 3 + 2] = (a.B + (b.B - a.B) * k) / 255;
            }
            worker = new Thread(Loop) { IsBackground = true, Priority = ThreadPriority.BelowNormal };
            worker.Start();
        }

        public void Stop() { stop = true; }

        public bool Take(Bitmap target)
        {
            var frame = Interlocked.Exchange(ref ready, null);
            if (frame == null) return false;
            var bits = target.LockBits(new Rectangle(0, 0, width, height), ImageLockMode.WriteOnly, PixelFormat.Format32bppRgb);
            Marshal.Copy(frame, 0, bits.Scan0, frame.Length);
            target.UnlockBits(bits);
            return true;
        }

        void Loop()
        {
            var clock = System.Diagnostics.Stopwatch.StartNew();
            while (!stop)
            {
                var began = clock.Elapsed.TotalSeconds;
                Interlocked.Exchange(ref ready, Render(began));
                var spent = clock.Elapsed.TotalSeconds - began;
                Thread.Sleep(Math.Max(10, (int)((0.075 - spent) * 1000)));
            }
        }

        int[] Render(double time)
        {
            var frame = new int[width * height];
            var t = time * TimeScale;
            double c0 = Math.Cos(t), c1 = Math.Cos(t + 33), c2 = Math.Cos(t + 11);
            var ignite = Math.Min(1, time / Intro);
            ignite = ignite * ignite * (3 - 2 * ignite);
            var glow = ignite * ignite;
            var pixel = 1 / (height * 0.1 * Scale);
            double invHalf = 1 / Half, invHeight = 1 / Height, minAxis = Math.Min(Half, Height), shift = Height * 0.25;

            Parallel.For(0, height, row =>
            {
                var fy = (height - 1 - row + 0.5 - 0.5 * height) * pixel;
                for (var column = 0; column < width; column++)
                {
                    var fx = (column + 0.5 - 0.5 * width) * pixel;
                    double ox = c0 * fx, oy = fy, oz = c2 * fx;
                    double z = 5, r = 0, g = 0, b = 0, a = 0;
                    for (var i = 0; i < 100; i++)
                    {
                        double px = ox + c1 * z, py = oy, pz = oz + c0 * z;
                        var qy = py + shift;
                        var solid = Math.Max((Math.Abs(px) * invHalf + Math.Abs(qy) * invHeight + Math.Abs(pz) * invHalf - 1) * minAxis * 0.5773502691896258, -qy);
                        var d = 0.1 + 0.2 * Math.Abs(solid);
                        z -= d;
                        var phase = (py + z) * Frequency;
                        var turn = phase * 0.15915494309189535;
                        turn = (turn - Math.Floor(turn)) * 64;
                        var at = (int)turn;
                        var mix = turn - at;
                        int here = (at & 63) * 3, next = ((at + 1) & 63) * 3;
                        var inverse = 2 / d;
                        r += (palette[here] + (palette[next] - palette[here]) * mix) * inverse;
                        g += (palette[here + 1] + (palette[next + 1] - palette[here + 1]) * mix) * inverse;
                        b += (palette[here + 2] + (palette[next + 2] - palette[here + 2]) * mix) * inverse;
                        a += (Math.Sin(phase) * -0.9899924966004454 + Math.Cos(phase) * 0.1411200080598672 + 1) / d;
                    }
                    var gain = glow / 1e5;
                    r = Math.Tanh(r * r * gain);
                    g = Math.Tanh(g * g * gain);
                    b = Math.Tanh(b * b * gain);
                    a = Math.Tanh(a * a * gain);
                    var luma = r * 0.2126 + g * 0.7152 + b * 0.0722;
                    r = Clamp(luma + (r - luma) * Saturation) * a * Dim;
                    g = Clamp(luma + (g - luma) * Saturation) * a * Dim;
                    b = Clamp(luma + (b - luma) * Saturation) * a * Dim;
                    var rest = 1 - a * Dim;
                    frame[row * width + column] = (255 << 24)
                        | ((int)(Clamp(r + 7 / 255.0 * rest) * 255) << 16) | ((int)(Clamp(g + 7 / 255.0 * rest) * 255) << 8) | (int)(Clamp(b + 9 / 255.0 * rest) * 255);
                }
            });
            return frame;
        }

        static double Clamp(double value) { return value < 0 ? 0 : value > 1 ? 1 : value; }
    }

    class StatusMark : Animated
    {
        public enum State { Idle, Busy, Done }

        State mode;
        double angle, since;
        readonly Spring done = new Spring { Stiffness = 220, Damping = 17 };

        public State Mode
        {
            get { return mode; }
            set
            {
                if (value == mode) return;
                mode = value;
                since = 0;
                done.Target = value == State.Done ? 1 : 0;
                if (value != State.Done) done.Value = 0;
                Invalidate();
            }
        }

        protected override bool Advance()
        {
            if (mode == State.Idle) return false;
            since += Pulse.Step;
            if (mode == State.Busy) angle += 150 * Pulse.Step;
            else if (since > 2.6) Mode = State.Idle;
            done.Move();
            return true;
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            var g = e.Graphics;
            g.SmoothingMode = SmoothingMode.AntiAlias;
            Theme.Behind(this, g);
            if (mode == State.Idle) return;
            var size = Math.Min(Width, Height) - 4f;
            var box = new RectangleF((Width - size) / 2, (Height - size) / 2, size, size);
            if (mode == State.Busy)
            {
                var state = g.Save();
                g.TranslateTransform(Width / 2f, Height / 2f);
                g.RotateTransform((float)angle);
                g.TranslateTransform(-Width / 2f, -Height / 2f);
                using (var pen = new Pen(Theme.Soft, 1.7f) { DashStyle = DashStyle.Custom, DashPattern = new[] { 1.9f, 1.75f }, DashCap = DashCap.Round }) g.DrawEllipse(pen, box);
                g.Restore(state);
                return;
            }
            var amount = (float)Math.Max(0, Math.Min(1.15, done.Value));
            using (var pen = new Pen(Theme.Good, 1.9f) { StartCap = LineCap.Round, EndCap = LineCap.Round, LineJoin = LineJoin.Round })
            {
                g.DrawArc(pen, box, -90, 360 * Math.Min(1f, amount * 1.4f));
                var drawn = Math.Max(0f, Math.Min(1f, (amount - 0.3f) / 0.7f));
                if (drawn <= 0) return;
                var a = new PointF(box.X + size * 0.29f, box.Y + size * 0.52f);
                var b = new PointF(box.X + size * 0.44f, box.Y + size * 0.66f);
                var c = new PointF(box.X + size * 0.72f, box.Y + size * 0.36f);
                var first = Math.Min(1f, drawn / 0.4f);
                if (drawn <= 0.4f) { g.DrawLine(pen, a, new PointF(a.X + (b.X - a.X) * first, a.Y + (b.Y - a.Y) * first)); return; }
                var second = (drawn - 0.4f) / 0.6f;
                g.DrawLines(pen, new[] { a, b, new PointF(b.X + (c.X - b.X) * second, b.Y + (c.Y - b.Y) * second) });
            }
        }
    }

    class Splash : Form
    {
        class Letter
        {
            public GraphicsPath Shape;
            public RectangleF Box;
            public double Born;
            public bool Over;
            public readonly Spring Size = new Spring { Stiffness = 210, Damping = 11 };
            public readonly Spring Squash = new Spring { Stiffness = 190, Damping = 7.5 };
        }

        [StructLayout(LayoutKind.Sequential)]
        struct Blend { public byte Op, Flags, Alpha, Format; }

        [DllImport("user32.dll")] static extern IntPtr GetDC(IntPtr window);
        [DllImport("user32.dll")] static extern int ReleaseDC(IntPtr window, IntPtr dc);
        [DllImport("gdi32.dll")] static extern IntPtr CreateCompatibleDC(IntPtr dc);
        [DllImport("gdi32.dll")] static extern bool DeleteDC(IntPtr dc);
        [DllImport("gdi32.dll")] static extern IntPtr SelectObject(IntPtr dc, IntPtr item);
        [DllImport("gdi32.dll")] static extern bool DeleteObject(IntPtr item);
        [DllImport("user32.dll")] static extern bool UpdateLayeredWindow(IntPtr window, IntPtr screen, ref Point place, ref Size size, IntPtr source, ref Point from, int key, ref Blend blend, int flags);

        readonly Letter[] letters;
        double time, leave, fade = 1;
        bool closing;

        protected override CreateParams CreateParams
        {
            get
            {
                var style = base.CreateParams;
                style.ExStyle |= 0x80000;
                return style;
            }
        }

        public Splash(string name)
        {
            FormBorderStyle = FormBorderStyle.None;
            StartPosition = FormStartPosition.Manual;
            ShowInTaskbar = true;
            Text = name;
            ClientSize = new Size(780, 300);
            var screen = Screen.PrimaryScreen.WorkingArea;
            Location = new Point(screen.X + (screen.Width - Width) / 2, screen.Y + (screen.Height - Height) / 2);
            Cursor = Cursors.Hand;

            letters = new Letter[name.Length];
            FontFamily family;
            try { family = new FontFamily("Segoe UI Black"); }
            catch (ArgumentException) { family = new FontFamily("Arial Black"); }
            const float size = 132;
            using (family)
            using (var whole = new GraphicsPath())
            {
                var x = 0f;
                for (var i = 0; i < name.Length; i++)
                {
                    var shape = new GraphicsPath();
                    shape.AddString(name.Substring(i, 1), family, (int)FontStyle.Regular, size, new PointF(x, 0), StringFormat.GenericTypographic);
                    using (var upTo = new GraphicsPath())
                    using (var dot = new GraphicsPath())
                    {
                        upTo.AddString(name.Substring(0, i + 1) + ".", family, (int)FontStyle.Regular, size, PointF.Empty, StringFormat.GenericTypographic);
                        dot.AddString(".", family, (int)FontStyle.Regular, size, PointF.Empty, StringFormat.GenericTypographic);
                        x = upTo.GetBounds().Right - dot.GetBounds().Right + 5 * (i + 1);
                    }
                    whole.AddPath(shape, false);
                    letters[i] = new Letter { Shape = shape, Born = 0.08 + i * 0.06 };
                }
                var all = whole.GetBounds();
                using (var centre = new Matrix())
                {
                    centre.Translate((Width - all.Width) / 2 - all.X - 5, (Height - all.Height) / 2 - all.Y - 8);
                    foreach (var letter in letters)
                    {
                        letter.Shape.Transform(centre);
                        letter.Box = letter.Shape.GetBounds();
                    }
                }
            }
            leave = letters[letters.Length - 1].Born + 0.85;

            KeyPreview = true;
            KeyDown += (s, e) => leave = 0;
            Pulse.Start();
            Pulse.Tick += Beat;
        }

        void Beat()
        {
            if (IsDisposed || !Visible) return;
            time += Pulse.Step;
            foreach (var letter in letters)
            {
                if (time < letter.Born) continue;
                if (letter.Size.Target == 0)
                {
                    letter.Size.Target = 1;
                    letter.Squash.Speed = -4.5;
                }
                letter.Size.Move();
                letter.Squash.Move();
            }
            if (time > leave)
            {
                closing = true;
                fade = Math.Max(0, fade - 0.16);
                if (fade <= 0.02) { Close(); return; }
            }
            Present();
        }

        void Poke(Point at, double force, bool entering)
        {
            if (closing) return;
            for (var i = 0; i < letters.Length; i++)
            {
                var letter = letters[i];
                var inside = RectangleF.Inflate(letter.Box, 6, 10).Contains(at);
                if (inside && (!entering || !letter.Over))
                {
                    letter.Squash.Speed += force;
                    if (i > 0) letters[i - 1].Squash.Speed += force * 0.35;
                    if (i < letters.Length - 1) letters[i + 1].Squash.Speed += force * 0.35;
                    leave = Math.Max(leave, time + 0.7);
                }
                letter.Over = inside;
            }
        }

        protected override void OnMouseMove(MouseEventArgs e) { Poke(e.Location, 2.2, true); base.OnMouseMove(e); }

        protected override void OnMouseDown(MouseEventArgs e)
        {
            foreach (var letter in letters) letter.Over = false;
            Poke(e.Location, 9, false);
            base.OnMouseDown(e);
        }

        protected override void Dispose(bool disposing)
        {
            if (disposing) Pulse.Tick -= Beat;
            base.Dispose(disposing);
        }

        protected override void OnPaintBackground(PaintEventArgs e) { }
        protected override void OnShown(EventArgs e) { base.OnShown(e); Present(); }

        void Present()
        {
            if (!IsHandleCreated) return;
            using (var picture = Render())
            {
                var screen = GetDC(IntPtr.Zero);
                var memory = CreateCompatibleDC(screen);
                var handle = picture.GetHbitmap(Color.FromArgb(0));
                var before = SelectObject(memory, handle);
                var size = picture.Size;
                var from = Point.Empty;
                var place = Location;
                var blend = new Blend { Alpha = (byte)(255 * fade), Format = 1 };
                UpdateLayeredWindow(Handle, screen, ref place, ref size, memory, ref from, 0, ref blend, 2);
                SelectObject(memory, before);
                DeleteObject(handle);
                DeleteDC(memory);
                ReleaseDC(IntPtr.Zero, screen);
            }
        }

        public Bitmap Render()
        {
            var picture = new Bitmap(Width, Height, PixelFormat.Format32bppPArgb);
            using (var g = Graphics.FromImage(picture))
            {
                g.SmoothingMode = SmoothingMode.AntiAlias;
                g.PixelOffsetMode = PixelOffsetMode.HighQuality;
                foreach (var pass in new[] { 0, 1 })
                    foreach (var letter in letters)
                    {
                        var size = (float)letter.Size.Value;
                        if (size <= 0.02f) continue;
                        var squash = (float)Math.Max(-0.45, Math.Min(0.45, letter.Squash.Value * 0.9));
                        var foot = new PointF(letter.Box.X + letter.Box.Width / 2, letter.Box.Bottom);
                        using (var shape = (GraphicsPath)letter.Shape.Clone())
                        using (var pose = new Matrix())
                        {
                            pose.Translate(foot.X, foot.Y);
                            pose.Scale(size * (1 + squash), size * (1 - squash));
                            pose.Translate(-foot.X, -foot.Y);
                            shape.Transform(pose);
                            if (pass == 0) Side(g, shape);
                            else Face(g, shape);
                        }
                    }
            }
            return picture;
        }

        static void Side(Graphics g, GraphicsPath shape)
        {
            using (var black = new SolidBrush(Color.FromArgb(10, 10, 12)))
            using (var rim = new Pen(Color.FromArgb(10, 10, 12), 5f) { LineJoin = LineJoin.Round })
                for (var i = 11; i >= 0; i--)
                {
                    var state = g.Save();
                    g.TranslateTransform(i * 0.75f, i);
                    g.DrawPath(rim, shape);
                    g.FillPath(black, shape);
                    g.Restore(state);
                }
        }

        static void Face(Graphics g, GraphicsPath shape)
        {
            var box = shape.GetBounds();
            if (box.Height < 2) return;
            box.Inflate(2, 2);
            using (var brush = new LinearGradientBrush(box, Color.White, Color.FromArgb(226, 229, 236), 90f)) g.FillPath(brush, shape);
        }
    }
}
