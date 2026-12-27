using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Reflection;
using System.Windows.Forms;

namespace Naphtha.Installer
{
    static class Theme
    {
        public static readonly Color Back = Color.FromArgb(10, 10, 10);
        public static readonly Color Surface = Color.FromArgb(23, 23, 23);
        public static readonly Color Edge = Color.FromArgb(42, 42, 42);
        public static readonly Color Track = Color.FromArgb(14, 14, 14);
        public static readonly Color Raised = Color.FromArgb(44, 44, 44);
        public static readonly Color Ink = Color.FromArgb(245, 245, 245);
        public static readonly Color Soft = Color.FromArgb(150, 150, 150);
        public static readonly Color Faint = Color.FromArgb(88, 88, 88);
        public static readonly Color Spark = Color.FromArgb(125, 249, 255);
        public static readonly Color Good = Color.FromArgb(92, 214, 150);
        public static readonly Color Warn = Color.FromArgb(240, 180, 70);

        public static GraphicsPath Round(RectangleF box, float radius)
        {
            var d = Math.Min(radius * 2, Math.Min(box.Width, box.Height));
            var path = new GraphicsPath();
            path.AddArc(box.X, box.Y, d, d, 180, 90);
            path.AddArc(box.Right - d, box.Y, d, d, 270, 90);
            path.AddArc(box.Right - d, box.Bottom - d, d, d, 0, 90);
            path.AddArc(box.X, box.Bottom - d, d, d, 90, 90);
            path.CloseFigure();
            return path;
        }

        public static void Behind(Control control, Graphics g)
        {
            var parent = control.Parent as IBackdrop;
            if (parent == null)
            {
                g.Clear(control.Parent == null ? Back : control.Parent.BackColor);
                return;
            }
            var state = g.Save();
            g.TranslateTransform(-control.Left, -control.Top);
            parent.PaintBackdrop(g);
            g.Restore(state);
        }

        static Image photo;

        public static Image Photo
        {
            get
            {
                if (photo != null) return photo;
                var stream = Assembly.GetExecutingAssembly().GetManifestResourceStream("avatar.jpg");
                if (stream != null) photo = Image.FromStream(stream);
                return photo;
            }
        }

        public static void Portrait(Graphics g, RectangleF circle)
        {
            using (var path = new GraphicsPath())
            {
                path.AddEllipse(circle);
                var state = g.Save();
                g.SetClip(path, CombineMode.Intersect);
                if (Photo != null)
                {
                    g.InterpolationMode = InterpolationMode.HighQualityBicubic;
                    g.DrawImage(Photo, circle);
                }
                else using (var brush = new SolidBrush(Raised)) g.FillEllipse(brush, circle);
                g.Restore(state);
                using (var pen = new Pen(Color.FromArgb(60, 60, 60), 2f)) g.DrawEllipse(pen, circle);
            }
        }
    }

    interface IBackdrop
    {
        void PaintBackdrop(Graphics g);
    }

    static class Pulse
    {
        public const double Step = 1.0 / 60;
        public static event Action Tick;
        static Timer timer;

        public static void Start()
        {
            if (timer != null) return;
            timer = new Timer { Interval = 16 };
            timer.Tick += (s, e) => { var tick = Tick; if (tick != null) tick(); };
            timer.Start();
        }
    }

    class Spring
    {
        public double Value, Target, Speed;
        public double Stiffness = 260, Damping = 20;

        public bool Move()
        {
            if (Math.Abs(Target - Value) < 0.0005 && Math.Abs(Speed) < 0.0005)
            {
                Value = Target;
                Speed = 0;
                return false;
            }
            Speed += (Stiffness * (Target - Value) - Damping * Speed) * Pulse.Step;
            Value += Speed * Pulse.Step;
            return true;
        }
    }

    abstract class Animated : Control
    {
        protected Animated()
        {
            SetStyle(ControlStyles.UserPaint | ControlStyles.AllPaintingInWmPaint | ControlStyles.OptimizedDoubleBuffer | ControlStyles.ResizeRedraw, true);
            Pulse.Start();
            Pulse.Tick += Beat;
        }

        void Beat()
        {
            if (IsDisposed || !IsHandleCreated || !Visible) return;
            if (Advance()) Invalidate();
        }

        protected abstract bool Advance();

        protected override void Dispose(bool disposing)
        {
            if (disposing) Pulse.Tick -= Beat;
            base.Dispose(disposing);
        }

        protected Point Cursor0 { get { return PointToClient(Cursor.Position); } }
    }

    class Card : Panel, IBackdrop
    {
        Point light = new Point(-999, -999);
        bool lit;

        public Card()
        {
            SetStyle(ControlStyles.UserPaint | ControlStyles.AllPaintingInWmPaint | ControlStyles.OptimizedDoubleBuffer, true);
            BackColor = Theme.Surface;
            Pulse.Start();
            Pulse.Tick += Follow;
        }

        void Follow()
        {
            if (IsDisposed || !IsHandleCreated || !Visible) return;
            var at = PointToClient(Cursor.Position);
            var reach = new Rectangle(-70, -70, Width + 140, Height + 140).Contains(at);
            if (!reach && !lit) return;
            if (reach && at == light) return;
            lit = reach;
            light = reach ? at : new Point(-999, -999);
            Invalidate(true);
        }

        protected override void Dispose(bool disposing)
        {
            if (disposing) Pulse.Tick -= Follow;
            base.Dispose(disposing);
        }

        public void PaintBackdrop(Graphics g)
        {
            g.SmoothingMode = SmoothingMode.AntiAlias;
            Theme.Behind(this, g);
            var body = new RectangleF(7.5f, 2.5f, Width - 15, Height - 13);
            for (var i = 6; i >= 1; i--)
                using (var shade = Theme.Round(new RectangleF(body.X - i, body.Y - i + 5, body.Width + i * 2, body.Height + i * 2), 18 + i))
                using (var brush = new SolidBrush(Color.FromArgb(16, 0, 0, 0))) g.FillPath(brush, shade);

            using (var path = Theme.Round(body, 18))
            {
                using (var brush = new LinearGradientBrush(new RectangleF(0, 0, Width, Height), Color.FromArgb(196, 44, 44, 50), Color.FromArgb(206, 16, 16, 20), 90f))
                    g.FillPath(brush, path);
                var state = g.Save();
                g.SetClip(path, CombineMode.Intersect);
                using (var glow = new GraphicsPath())
                {
                    glow.AddEllipse(light.X - 260, light.Y - 260, 520, 520);
                    using (var brush = new PathGradientBrush(glow))
                    {
                        brush.CenterColor = Color.FromArgb(26, 190, 250, 255);
                        brush.SurroundColors = new[] { Color.FromArgb(0, 255, 255, 255) };
                        g.FillPath(brush, glow);
                    }
                }
                g.Restore(state);
                using (var edge = new LinearGradientBrush(new RectangleF(0, 0, Width, Height), Color.FromArgb(70, 255, 255, 255), Color.FromArgb(14, 255, 255, 255), 90f))
                using (var pen = new Pen(edge)) g.DrawPath(pen, path);

                if (!lit) return;
                using (var inner = Theme.Round(RectangleF.Inflate(body, -1.5f, -1.5f), 16.5f))
                using (var rim = new Region(path))
                using (var glow = new GraphicsPath())
                {
                    rim.Exclude(inner);
                    glow.AddEllipse(light.X - 170, light.Y - 170, 340, 340);
                    using (var brush = new PathGradientBrush(glow))
                    {
                        brush.CenterColor = Color.FromArgb(210, Theme.Spark);
                        brush.SurroundColors = new[] { Color.FromArgb(0, Theme.Spark) };
                        state = g.Save();
                        g.SetClip(rim, CombineMode.Intersect);
                        g.FillPath(brush, glow);
                        g.Restore(state);
                    }
                }
            }
        }

        protected override void OnPaint(PaintEventArgs e) { PaintBackdrop(e.Graphics); }
    }

    class Marquee : Animated
    {
        public string[] Items = new string[0];
        double offset;

        protected override bool Advance()
        {
            offset += 34 * Pulse.Step;
            return true;
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            var g = e.Graphics;
            Theme.Behind(this, g);
            if (Items.Length == 0) return;
            g.TextRenderingHint = System.Drawing.Text.TextRenderingHint.AntiAlias;
            g.SmoothingMode = SmoothingMode.AntiAlias;
            var widths = new float[Items.Length];
            var lap = 0f;
            for (var i = 0; i < Items.Length; i++)
            {
                widths[i] = g.MeasureString(Items[i], Font).Width + 54;
                lap += widths[i];
            }
            var x = -(float)(offset % lap);
            for (var n = 0; x < Width; n++)
            {
                var i = n % Items.Length;
                var middle = x + widths[i] / 2;
                var side = Math.Min(middle, Width - middle);
                var alpha = (int)(Math.Max(0, Math.Min(1, side / 150)) * 150);
                if (alpha > 4)
                {
                    using (var brush = new SolidBrush(Color.FromArgb(alpha, 235, 240, 245))) g.DrawString(Items[i], Font, brush, x + 22, (Height - Font.Height) / 2f);
                    using (var brush = new SolidBrush(Color.FromArgb(alpha, Theme.Spark))) g.FillEllipse(brush, x + 4, Height / 2f - 2.5f, 5, 5);
                }
                x += widths[i];
            }
        }
    }

    class Segments : Animated
    {
        public readonly List<object> Items = new List<object>();
        public Func<object, string> Label;
        public string Placeholder = "";
        public event EventHandler SelectedIndexChanged;

        readonly Spring slide = new Spring();
        int selected = -1, over = -1;

        public Segments() { Cursor = Cursors.Hand; }

        public int SelectedIndex
        {
            get { return selected; }
            set
            {
                if (value == selected || value >= Items.Count) return;
                if (selected < 0) slide.Value = value;
                selected = value;
                if (value >= 0) slide.Target = value;
                Invalidate();
                var changed = SelectedIndexChanged;
                if (changed != null) changed(this, EventArgs.Empty);
            }
        }

        public object SelectedItem
        {
            get { return selected >= 0 && selected < Items.Count ? Items[selected] : null; }
            set { SelectedIndex = Items.IndexOf(value); }
        }

        public void Add(object item)
        {
            Items.Add(item);
            Invalidate();
        }

        public void Clear()
        {
            Items.Clear();
            selected = -1;
            Invalidate();
        }

        float Slot { get { return Items.Count == 0 ? 0 : (Width - 6f) / Items.Count; } }

        protected override bool Advance() { return slide.Move(); }

        protected override void OnMouseMove(MouseEventArgs e)
        {
            var now = Items.Count == 0 ? -1 : Math.Max(0, Math.Min(Items.Count - 1, (int)((e.X - 3) / Slot)));
            if (now != over) { over = now; Invalidate(); }
            base.OnMouseMove(e);
        }

        protected override void OnMouseLeave(EventArgs e) { over = -1; Invalidate(); base.OnMouseLeave(e); }
        protected override void OnEnabledChanged(EventArgs e) { Invalidate(); base.OnEnabledChanged(e); }

        protected override void OnMouseDown(MouseEventArgs e)
        {
            if (over >= 0) SelectedIndex = over;
            base.OnMouseDown(e);
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            var g = e.Graphics;
            g.SmoothingMode = SmoothingMode.AntiAlias;
            Theme.Behind(this, g);
            using (var track = Theme.Round(new RectangleF(0.5f, 0.5f, Width - 1, Height - 1), 12))
            {
                using (var brush = new LinearGradientBrush(new RectangleF(0, 0, Width, Height), Color.FromArgb(6, 6, 7), Color.FromArgb(17, 17, 19), 90f)) g.FillPath(brush, track);
                using (var edge = new LinearGradientBrush(new RectangleF(0, 0, Width, Height), Color.FromArgb(10, 255, 255, 255), Color.FromArgb(46, 255, 255, 255), 90f))
                using (var pen = new Pen(edge)) g.DrawPath(pen, track);
            }
            var whole = new Rectangle(0, 0, Width, Height);
            const TextFormatFlags centre = TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter | TextFormatFlags.EndEllipsis | TextFormatFlags.NoPrefix;
            if (Items.Count == 0)
            {
                TextRenderer.DrawText(g, Placeholder, Font, whole, Theme.Faint, centre);
                return;
            }
            if (selected >= 0)
            {
                var pill = new RectangleF(3 + (float)slide.Value * Slot, 3, Slot, Height - 6);
                using (var shade = Theme.Round(new RectangleF(pill.X, pill.Y + 2, pill.Width, pill.Height), 9))
                using (var brush = new SolidBrush(Color.FromArgb(90, 0, 0, 0))) g.FillPath(brush, shade);
                using (var path = Theme.Round(pill, 9))
                {
                    using (var brush = new LinearGradientBrush(new RectangleF(0, 0, Width, Height),
                        Enabled ? Color.FromArgb(70, 70, 74) : Color.FromArgb(34, 34, 36), Enabled ? Color.FromArgb(40, 40, 43) : Color.FromArgb(28, 28, 30), 90f))
                        g.FillPath(brush, path);
                    using (var edge = new LinearGradientBrush(new RectangleF(0, 0, Width, Height), Color.FromArgb(80, 255, 255, 255), Color.FromArgb(8, 255, 255, 255), 90f))
                    using (var pen = new Pen(edge)) g.DrawPath(pen, path);
                }
            }
            for (var i = 0; i < Items.Count; i++)
            {
                var text = Label == null ? Convert.ToString(Items[i]) : Label(Items[i]);
                var box = new Rectangle((int)(3 + i * Slot) + 6, 0, (int)Slot - 12, Height);
                var ink = !Enabled ? Theme.Faint : i == selected ? Theme.Ink : i == over ? Color.FromArgb(205, 205, 205) : Theme.Soft;
                TextRenderer.DrawText(g, text, Font, box, ink, centre);
            }
        }
    }

    class Pill : Animated
    {
        public bool Primary;
        public Action<Graphics, RectangleF> Icon;
        public event EventHandler Pressed;
        readonly Spring press = new Spring { Stiffness = 520, Damping = 26 };
        bool over, near;

        public Pill() { Cursor = Cursors.Hand; }

        protected override bool Advance()
        {
            var at = Cursor0;
            var reach = new Rectangle(-110, -110, Width + 220, Height + 220).Contains(at) && Enabled;
            var again = reach || near;
            near = reach;
            return press.Move() || again;
        }

        protected override void OnMouseEnter(EventArgs e) { over = true; Invalidate(); base.OnMouseEnter(e); }
        protected override void OnMouseLeave(EventArgs e) { over = false; press.Target = 0; Invalidate(); base.OnMouseLeave(e); }
        protected override void OnEnabledChanged(EventArgs e) { Invalidate(); base.OnEnabledChanged(e); }
        protected override void OnTextChanged(EventArgs e) { Invalidate(); base.OnTextChanged(e); }
        protected override void OnMouseDown(MouseEventArgs e) { press.Target = 1; base.OnMouseDown(e); }

        protected override void OnMouseUp(MouseEventArgs e)
        {
            press.Target = 0;
            base.OnMouseUp(e);
            if (!Enabled || e.Button != MouseButtons.Left || !ClientRectangle.Contains(e.Location)) return;
            var pressed = Pressed;
            if (pressed != null) pressed(this, EventArgs.Empty);
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            var g = e.Graphics;
            g.SmoothingMode = SmoothingMode.AntiAlias;
            Theme.Behind(this, g);
            var squeeze = (float)(press.Value * 1.5);
            var box = new RectangleF(1.5f + squeeze, 0.5f + squeeze, Width - 3 - squeeze * 2, Height - 5 - squeeze * 2);
            var radius = Math.Min(13f, box.Height / 2);
            if (Enabled)
                for (var i = 3; i >= 1; i--)
                    using (var shade = Theme.Round(new RectangleF(box.X, box.Y + i * (1 - (float)press.Value * 0.7f), box.Width, box.Height), radius))
                    using (var brush = new SolidBrush(Color.FromArgb(Primary ? 38 : 55, Primary ? Theme.Spark : Color.Black))) g.FillPath(brush, shade);
            Color top, bottom, ink;
            if (!Enabled) { top = bottom = Color.FromArgb(26, 26, 26); ink = Theme.Faint; }
            else if (Primary) { top = over ? Color.White : Color.FromArgb(246, 246, 246); bottom = over ? Color.FromArgb(222, 232, 236) : Color.FromArgb(196, 206, 212); ink = Color.FromArgb(12, 12, 12); }
            else { top = over ? Color.FromArgb(72, 72, 78) : Color.FromArgb(58, 58, 63); bottom = over ? Color.FromArgb(34, 34, 38) : Color.FromArgb(24, 24, 27); ink = Theme.Ink; }

            using (var path = Theme.Round(box, radius))
            {
                using (var brush = new LinearGradientBrush(new RectangleF(0, 0, Width, Height), top, bottom, 90f)) g.FillPath(brush, path);
                using (var edge = new LinearGradientBrush(new RectangleF(0, 0, Width, Height), Color.FromArgb(Enabled ? 96 : 20, 255, 255, 255), Color.FromArgb(Enabled ? 10 : 6, 255, 255, 255), 90f))
                using (var pen = new Pen(edge)) g.DrawPath(pen, path);
                if (near)
                {
                    var at = Cursor0;
                    using (var inner = Theme.Round(RectangleF.Inflate(box, -1.6f, -1.6f), radius - 1.6f))
                    using (var rim = new Region(path))
                    using (var glow = new GraphicsPath())
                    {
                        rim.Exclude(inner);
                        glow.AddEllipse(at.X - 95, at.Y - 95, 190, 190);
                        using (var light = new PathGradientBrush(glow))
                        {
                            light.CenterColor = Color.FromArgb(Primary ? 150 : 235, Primary ? Theme.Spark : Color.White);
                            light.SurroundColors = new[] { Color.FromArgb(0, 255, 255, 255) };
                            var state = g.Save();
                            g.SetClip(rim, CombineMode.Intersect);
                            g.FillPath(light, glow);
                            g.Restore(state);
                        }
                    }
                }
            }
            if (Icon == null)
            {
                TextRenderer.DrawText(g, Text, Font, Rectangle.Round(box), ink,
                    TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter | TextFormatFlags.EndEllipsis | TextFormatFlags.NoPrefix);
                return;
            }
            var words = TextRenderer.MeasureText(g, Text, Font, Size.Empty, TextFormatFlags.NoPadding | TextFormatFlags.NoPrefix);
            var left = box.X + (box.Width - (22 + 10 + words.Width)) / 2;
            Icon(g, new RectangleF(left, box.Y + (box.Height - 22) / 2, 22, 22));
            TextRenderer.DrawText(g, Text, Font, new Point((int)(left + 32), (int)(box.Y + (box.Height - words.Height) / 2)), ink, TextFormatFlags.NoPadding | TextFormatFlags.NoPrefix);
        }
    }

    class WindowButton : Animated
    {
        public bool Closes;
        public event EventHandler Pressed;
        readonly Spring glow = new Spring { Stiffness = 320, Damping = 24 };

        public WindowButton() { Cursor = Cursors.Hand; }

        protected override bool Advance() { return glow.Move(); }
        protected override void OnMouseEnter(EventArgs e) { glow.Target = 1; base.OnMouseEnter(e); }
        protected override void OnMouseLeave(EventArgs e) { glow.Target = 0; base.OnMouseLeave(e); }

        protected override void OnMouseUp(MouseEventArgs e)
        {
            base.OnMouseUp(e);
            var pressed = Pressed;
            if (e.Button == MouseButtons.Left && ClientRectangle.Contains(e.Location) && pressed != null) pressed(this, EventArgs.Empty);
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            var g = e.Graphics;
            g.SmoothingMode = SmoothingMode.AntiAlias;
            Theme.Behind(this, g);
            var lit = (float)Math.Max(0, Math.Min(1, glow.Value));
            var disc = new RectangleF(1.5f, 1.5f, Width - 3, Height - 3);
            var hot = Closes ? Color.FromArgb(232, 72, 85) : Color.FromArgb(96, 96, 104);
            using (var brush = new SolidBrush(Color.FromArgb((int)(60 + 180 * lit), Mix(Color.FromArgb(52, 52, 58), hot, lit)))) g.FillEllipse(brush, disc);
            using (var edge = new LinearGradientBrush(new RectangleF(0, 0, Width, Height), Color.FromArgb(90, 255, 255, 255), Color.FromArgb(12, 255, 255, 255), 90f))
            using (var pen = new Pen(edge)) g.DrawEllipse(pen, disc);
            var cx = Width / 2f;
            var cy = Height / 2f;
            using (var pen = new Pen(Color.FromArgb((int)(170 + 85 * lit), 255, 255, 255), 1.6f) { StartCap = LineCap.Round, EndCap = LineCap.Round })
            {
                if (!Closes) { g.DrawLine(pen, cx - 4.5f, cy, cx + 4.5f, cy); return; }
                g.DrawLine(pen, cx - 4, cy - 4, cx + 4, cy + 4);
                g.DrawLine(pen, cx + 4, cy - 4, cx - 4, cy + 4);
            }
        }

        static Color Mix(Color a, Color b, float t)
        {
            return Color.FromArgb((int)(a.R + (b.R - a.R) * t), (int)(a.G + (b.G - a.G) * t), (int)(a.B + (b.B - a.B) * t));
        }
    }

    static class Icons
    {
        public static void Cup(Graphics g, RectangleF box)
        {
            var dark = Color.FromArgb(28, 28, 32);
            using (var pen = new Pen(dark, 2.2f)) g.DrawEllipse(pen, box.X + 12.5f, box.Y + 7, 7.5f, 7.5f);
            using (var body = Theme.Round(new RectangleF(box.X + 1, box.Y + 4.5f, 15.5f, 13), 4.5f))
            using (var brush = new SolidBrush(dark)) g.FillPath(brush, body);
            using (var heart = new GraphicsPath())
            {
                var x = box.X + 8.7f;
                var y = box.Y + 9.2f;
                heart.AddBezier(x, y + 5.6f, x - 6.2f, y + 1.2f, x - 2.6f, y - 3.2f, x, y);
                heart.AddBezier(x, y, x + 2.6f, y - 3.2f, x + 6.2f, y + 1.2f, x, y + 5.6f);
                using (var brush = new SolidBrush(Color.FromArgb(255, 94, 91))) g.FillPath(brush, heart);
            }
        }

        public static void Cross(Graphics g, RectangleF box)
        {
            using (var pen = new Pen(Color.White, 2.6f) { StartCap = LineCap.Flat, EndCap = LineCap.Flat })
            {
                g.DrawLine(pen, box.X + 4, box.Y + 4, box.Right - 4, box.Bottom - 4);
                pen.Width = 1.5f;
                g.DrawLine(pen, box.Right - 4.5f, box.Y + 4, box.X + 4.5f, box.Bottom - 4);
            }
        }

        public static void Play(Graphics g, RectangleF box)
        {
            using (var body = Theme.Round(new RectangleF(box.X, box.Y + 3.5f, 22, 15), 4.5f))
            using (var brush = new SolidBrush(Color.FromArgb(255, 0, 51))) g.FillPath(brush, body);
            g.FillPolygon(Brushes.White, new[] { new PointF(box.X + 8.6f, box.Y + 7.2f), new PointF(box.X + 8.6f, box.Y + 14.8f), new PointF(box.X + 15, box.Y + 11) });
        }

        public static void Chat(Graphics g, RectangleF box)
        {
            using (var head = new GraphicsPath())
            {
                float x = box.X, y = box.Y;
                head.AddBezier(x + 4.5f, y + 5, x + 8, y + 3.4f, x + 14, y + 3.4f, x + 17.5f, y + 5);
                head.AddBezier(x + 17.5f, y + 5, x + 21, y + 9.5f, x + 21.5f, y + 14, x + 21, y + 16.5f);
                head.AddBezier(x + 21, y + 16.5f, x + 18.5f, y + 18.4f, x + 16.5f, y + 19, x + 15, y + 19);
                head.AddLine(x + 15, y + 19, x + 13.8f, y + 17);
                head.AddLine(x + 13.8f, y + 17, x + 8.2f, y + 17);
                head.AddLine(x + 8.2f, y + 17, x + 7, y + 19);
                head.AddBezier(x + 7, y + 19, x + 5.5f, y + 19, x + 3.5f, y + 18.4f, x + 1, y + 16.5f);
                head.AddBezier(x + 1, y + 16.5f, x + 0.5f, y + 14, x + 1, y + 9.5f, x + 4.5f, y + 5);
                head.CloseFigure();
                head.AddEllipse(x + 6.2f, y + 9.2f, 3.6f, 4.4f);
                head.AddEllipse(x + 12.2f, y + 9.2f, 3.6f, 4.4f);
                using (var brush = new SolidBrush(Color.FromArgb(88, 101, 242))) g.FillPath(brush, head);
            }
        }
    }

    class Check : Animated
    {
        readonly Spring fill = new Spring { Stiffness = 300, Damping = 15 };
        Color tone = Theme.Faint;

        public void Set(bool done, Color tone)
        {
            this.tone = tone;
            fill.Target = done ? 1 : 0;
            Invalidate();
        }

        protected override bool Advance() { return fill.Move(); }

        protected override void OnPaint(PaintEventArgs e)
        {
            var g = e.Graphics;
            g.SmoothingMode = SmoothingMode.AntiAlias;
            Theme.Behind(this, g);
            var size = Math.Min(Width, Height) - 4f;
            var box = new RectangleF((Width - size) / 2, (Height - size) / 2, size, size);
            using (var path = Theme.Round(box, 6))
            using (var pen = new Pen(tone, 1.6f)) g.DrawPath(pen, path);

            var amount = (float)fill.Value;
            if (amount <= 0.01f) return;
            var grown = RectangleF.Inflate(box, 1, 1);
            var shrink = grown.Width * (1 - amount) / 2;
            grown.Inflate(-shrink, -shrink);
            if (grown.Width < 2) return;
            using (var path = Theme.Round(grown, 6 * Math.Min(1.2f, amount)))
            using (var brush = new SolidBrush(Theme.Good)) g.FillPath(brush, path);

            var drawn = Math.Max(0f, Math.Min(1f, (amount - 0.35f) / 0.65f));
            if (drawn <= 0) return;
            var a = new PointF(box.X + size * 0.27f, box.Y + size * 0.53f);
            var b = new PointF(box.X + size * 0.44f, box.Y + size * 0.69f);
            var c = new PointF(box.X + size * 0.74f, box.Y + size * 0.34f);
            using (var pen = new Pen(Color.FromArgb(12, 12, 12), 2.2f) { StartCap = LineCap.Round, EndCap = LineCap.Round, LineJoin = LineJoin.Round })
            {
                var first = Math.Min(1f, drawn / 0.4f);
                var mid = new PointF(a.X + (b.X - a.X) * first, a.Y + (b.Y - a.Y) * first);
                if (drawn <= 0.4f) { g.DrawLine(pen, a, mid); return; }
                var second = (drawn - 0.4f) / 0.6f;
                g.DrawLines(pen, new[] { a, b, new PointF(b.X + (c.X - b.X) * second, b.Y + (c.Y - b.Y) * second) });
            }
        }
    }

    class Meter : Control
    {
        int value;

        public Meter()
        {
            SetStyle(ControlStyles.UserPaint | ControlStyles.AllPaintingInWmPaint | ControlStyles.OptimizedDoubleBuffer, true);
        }

        public int Value
        {
            get { return value; }
            set { this.value = Math.Max(0, Math.Min(1000, value)); Invalidate(); }
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            var g = e.Graphics;
            g.SmoothingMode = SmoothingMode.AntiAlias;
            Theme.Behind(this, g);
            using (var path = Theme.Round(new RectangleF(0, 0, Width, Height), Height / 2f))
            using (var brush = new SolidBrush(Color.FromArgb(150, 30, 30, 34))) g.FillPath(brush, path);
            var width = Width * value / 1000f;
            if (width < Height) return;
            using (var path = Theme.Round(new RectangleF(0, 0, width, Height), Height / 2f))
            using (var brush = new LinearGradientBrush(new Rectangle(0, 0, Width, Height), Color.White, Theme.Spark, 0f)) g.FillPath(brush, path);
        }
    }

    class Portrait : Animated
    {
        public event EventHandler Pressed;
        readonly Spring grow = new Spring { Stiffness = 320, Damping = 16 };
        readonly Random chance = new Random();
        double time;

        public Portrait() { Cursor = Cursors.Hand; }

        protected override bool Advance()
        {
            time += Pulse.Step;
            grow.Move();
            return true;
        }

        bool Inside(Point at)
        {
            var dx = at.X - Width / 2.0;
            var dy = at.Y - Height / 2.0;
            var reach = Math.Min(Width, Height) * 0.36;
            return dx * dx + dy * dy <= reach * reach;
        }

        protected override void OnMouseMove(MouseEventArgs e) { grow.Target = Inside(e.Location) ? 1 : 0; base.OnMouseMove(e); }
        protected override void OnMouseLeave(EventArgs e) { grow.Target = 0; base.OnMouseLeave(e); }

        protected override void OnMouseUp(MouseEventArgs e)
        {
            base.OnMouseUp(e);
            var pressed = Pressed;
            if (e.Button == MouseButtons.Left && Inside(e.Location) && pressed != null) pressed(this, EventArgs.Empty);
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            var g = e.Graphics;
            g.SmoothingMode = SmoothingMode.AntiAlias;
            Theme.Behind(this, g);
            var cx = Width / 2f;
            var cy = Height / 2f;
            var radius = Math.Min(Width, Height) * 0.33f * (1 + 0.09f * (float)grow.Value);
            Theme.Portrait(g, new RectangleF(cx - radius, cy - radius, radius * 2, radius * 2));

            const int count = 96;
            var ring = new PointF[count];
            for (var i = 0; i < count; i++)
            {
                var angle = i * Math.PI * 2 / count;
                var wave = Math.Sin(angle * 7 + time * 5.5) * 1.3 + Math.Sin(angle * 13 - time * 8.5) * 0.9 + Math.Sin(angle * 29 + time * 13) * 0.55;
                var jolt = (chance.NextDouble() - 0.5) * 1.9;
                var reach = radius + 6 + wave + jolt;
                ring[i] = new PointF(cx + (float)(Math.Cos(angle) * reach), cy + (float)(Math.Sin(angle) * reach));
            }
            foreach (var layer in new[] { new[] { 8f, 20f }, new[] { 4.4f, 46f }, new[] { 2.1f, 122f } })
                using (var pen = new Pen(Color.FromArgb((int)layer[1], Theme.Spark), layer[0]) { LineJoin = LineJoin.Round })
                    g.DrawPolygon(pen, ring);
            using (var pen = new Pen(Color.FromArgb(200, 232, 253, 255), 1.05f) { LineJoin = LineJoin.Round }) g.DrawPolygon(pen, ring);

            var spark = (int)(chance.NextDouble() * count);
            if (chance.NextDouble() < 0.14)
            {
                var from = ring[spark];
                var away = new PointF(from.X + (from.X - cx) * 0.16f + (float)(chance.NextDouble() - 0.5) * 8, from.Y + (from.Y - cy) * 0.16f + (float)(chance.NextDouble() - 0.5) * 8);
                using (var pen = new Pen(Color.FromArgb(200, Theme.Spark), 1.2f)) g.DrawLine(pen, from, away);
            }
        }
    }

    class ProfileCard : Form, IBackdrop
    {
        Point light = new Point(-999, -999);
        readonly string tip;

        public ProfileCard(string tip)
        {
            this.tip = tip;
            FormBorderStyle = FormBorderStyle.None;
            ShowInTaskbar = false;
            StartPosition = FormStartPosition.CenterParent;
            Font = new Font("Segoe UI", 9.5f);
            BackColor = Theme.Surface;
            ClientSize = new Size(330, tip == null ? 348 : 398);
            SetStyle(ControlStyles.UserPaint | ControlStyles.AllPaintingInWmPaint | ControlStyles.OptimizedDoubleBuffer, true);
            using (var shape = Theme.Round(new RectangleF(0, 0, Width, Height), 26)) Region = new Region(shape);
            KeyPreview = true;
            KeyDown += (s, e) => { if (e.KeyCode == Keys.Escape) Close(); };
            Deactivate += (s, e) => Close();

            var close = new Pill { Text = "\u2715", Bounds = new Rectangle(Width - 58, 24, 34, 34) };
            close.Pressed += (s, e) => Close();
            Controls.Add(close);

            var top = 164;
            if (tip != null) top = Row(Strings.Get("Tip"), top, true, Icons.Cup, () => Process.Start(tip));
            top = Row("X  \u00B7  @Rizeeep", top, false, Icons.Cross, () => Process.Start("https://x.com/Rizeeep"));
            top = Row("YouTube  \u00B7  @Aszuura", top, false, Icons.Play, () => Process.Start("https://www.youtube.com/@Aszuura"));
            Pill discord = null;
            Row("Discord  \u00B7  sxvj", top, false, Icons.Chat, () =>
            {
                Clipboard.SetText("sxvj");
                discord.Text = Strings.Get("Copied");
            });
            discord = (Pill)Controls[Controls.Count - 1];

            Pulse.Start();
            Pulse.Tick += Follow;
        }

        int Row(string text, int top, bool primary, Action<Graphics, RectangleF> icon, Action action)
        {
            var row = new Pill { Text = text, Primary = primary, Icon = icon, Bounds = new Rectangle(24, top, Width - 48, 40), Font = new Font("Segoe UI Semibold", 9.5f) };
            row.Pressed += (s, e) => action();
            Controls.Add(row);
            return top + 50;
        }

        void Follow()
        {
            if (IsDisposed || !Visible) return;
            var at = PointToClient(Cursor.Position);
            if (at == light) return;
            light = at;
            Invalidate(true);
        }

        protected override void Dispose(bool disposing)
        {
            if (disposing) Pulse.Tick -= Follow;
            base.Dispose(disposing);
        }

        public void PaintBackdrop(Graphics g)
        {
            g.SmoothingMode = SmoothingMode.AntiAlias;
            g.Clear(Theme.Surface);
            using (var glow = new GraphicsPath())
            {
                glow.AddEllipse(light.X - 230, light.Y - 230, 460, 460);
                using (var brush = new PathGradientBrush(glow))
                {
                    brush.CenterColor = Color.FromArgb(46, 255, 255, 255);
                    brush.SurroundColors = new[] { Color.FromArgb(0, 255, 255, 255) };
                    g.FillPath(brush, glow);
                }
            }
            using (var path = Theme.Round(new RectangleF(1, 1, Width - 2, Height - 2), 25))
            using (var pen = new Pen(Color.FromArgb(70, 70, 70), 1.5f)) g.DrawPath(pen, path);
            Theme.Portrait(g, new RectangleF(24, 24, 60, 60));
            using (var name = new Font("Segoe UI Semibold", 17f))
                TextRenderer.DrawText(g, "Rize", name, new Point(20, 92), Theme.Ink, TextFormatFlags.NoPadding);
            TextRenderer.DrawText(g, Strings.Get("ProfileRole"), Font, new Point(24, 128), Theme.Soft, TextFormatFlags.NoPadding);
        }

        protected override void OnPaint(PaintEventArgs e) { PaintBackdrop(e.Graphics); }
    }
}
