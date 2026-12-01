// Unknown Menu Setup: puts Unknown Menu's xinput1_4.dll beside the victory.exe of any VIctory-family loader
// (VIctory, foxhound, cool_fox and their forks). victory.exe loads it from its own folder, and the menu comes in
// with it. Remove takes it out again and puts back what was there.
//
// Built by installer\build.ps1 with the .NET Framework 4 compiler that comes with Windows (C# 5): the DLL and
// make_pictures.py are embedded as resources. --shots <folder> saves a picture of each page (sample data, no
// paths of this PC) for the README; --install / --remove <folder> [picture.png] run the steps without clicks.
//
// GPL-3.0-or-later, as the rest of Unknown Menu.

using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Drawing.Text;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows.Forms;

[assembly: AssemblyTitle("Unknown Menu Setup")]
[assembly: AssemblyProduct("Unknown Menu")]
[assembly: AssemblyVersion("0.4.0.0")]
[assembly: AssemblyFileVersion("0.4.0.0")]
[assembly: AssemblyInformationalVersion("0.4.0-beta")]

namespace UnknownMenuSetup
{
    static class Info
    {
        public const string Version = "0.4.0 BETA";
        public const string Dll = "xinput1_4.dll";
        public const string DllBackup = "xinput1_4.dll.before-unknown-menu";
        public const string NewFile = "xinput1_4.dll.unknown-menu-new";
        // Left by Unknown Menu 0.2 (a whole victory.exe for foxhound 0.8.2).
        public const string OldVictoryBackup = "victory.exe.before-unknown-menu";
        public const string Repo = "https://github.com/fsiuhgshiqoih32/unknown-menu";
    }

    // The menu's Neon look (crates/victory-gpu/src/modmenu.rs).
    static class Neon
    {
        public static readonly Color Panel = Color.FromArgb(10, 8, 18);
        public static readonly Color Header = Color.FromArgb(13, 10, 23);
        public static readonly Color Edge = Color.FromArgb(58, 29, 79);
        public static readonly Color Accent = Color.FromArgb(255, 43, 214);
        public static readonly Color Picked = Color.FromArgb(44, 13, 45);
        public static readonly Color Glow = Color.FromArgb(120, 25, 104);
        public static readonly Color Text = Color.FromArgb(246, 234, 255);
        public static readonly Color Light = Color.FromArgb(216, 198, 239);
        public static readonly Color Muted = Color.FromArgb(155, 134, 184);
        public static readonly Color Dim = Color.FromArgb(91, 74, 115);
        public static readonly Color Warn = Color.FromArgb(255, 190, 80);
        public static readonly Color Card = Color.FromArgb(20, 15, 34);
        public static readonly Color Good = Color.FromArgb(43, 255, 210);

        public static float Scale = 1f;
        public static int S(float px) { return (int)Math.Round(px * Scale); }
        public static Font Mono(float px, bool bold) { return new Font("Consolas", px * Scale, bold ? FontStyle.Bold : FontStyle.Regular, GraphicsUnit.Pixel); }
        public static Font Icons(float px) { return new Font("Segoe MDL2 Assets", px * Scale, FontStyle.Regular, GraphicsUnit.Pixel); }
    }

    // A button drawn as the menu's keycaps: a square rim, capitals, the accent when it is the main one.
    class NeonButton : Control
    {
        bool hover;
        public bool Main;
        public NeonButton(string text, bool main)
        {
            Text = text.ToUpperInvariant();
            Main = main;
            SetStyle(ControlStyles.AllPaintingInWmPaint | ControlStyles.OptimizedDoubleBuffer | ControlStyles.UserPaint | ControlStyles.ResizeRedraw, true);
            Font = Neon.Mono(14, true);
            Cursor = Cursors.Hand;
            Size = new Size(Neon.S(Math.Max(110, 18 + 9 * text.Length)), Neon.S(34));
        }
        protected override void OnMouseEnter(EventArgs e) { hover = true; Invalidate(); base.OnMouseEnter(e); }
        protected override void OnMouseLeave(EventArgs e) { hover = false; Invalidate(); base.OnMouseLeave(e); }
        protected override void OnEnabledChanged(EventArgs e) { Invalidate(); base.OnEnabledChanged(e); }
        protected override void OnPaint(PaintEventArgs e)
        {
            Graphics g = e.Graphics;
            g.TextRenderingHint = TextRenderingHint.ClearTypeGridFit;
            Rectangle r = new Rectangle(0, 0, Width - 1, Height - 1);
            Color rim = !Enabled ? Neon.Edge : Main ? Neon.Accent : hover ? Neon.Light : Neon.Muted;
            Color fill = !Enabled ? Neon.Panel : Main ? (hover ? Neon.Accent : Neon.Picked) : (hover ? Neon.Picked : Neon.Panel);
            Color text = !Enabled ? Neon.Dim : Main && hover ? Neon.Panel : Neon.Text;
            using (SolidBrush b = new SolidBrush(fill)) g.FillRectangle(b, r);
            using (Pen p = new Pen(rim, Main ? 2 : 1)) g.DrawRectangle(p, Main ? new Rectangle(1, 1, Width - 2, Height - 2) : r);
            TextRenderer.DrawText(g, Text, Font, r, text, TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter | TextFormatFlags.SingleLine);
        }
    }

    // An on/off switch as the menu draws them: a square track, a cyan square knob when on.
    class NeonSwitch : Control
    {
        public bool On = true;
        public string Label = "", Note = "";
        public NeonSwitch()
        {
            SetStyle(ControlStyles.AllPaintingInWmPaint | ControlStyles.OptimizedDoubleBuffer | ControlStyles.UserPaint | ControlStyles.ResizeRedraw, true);
            Cursor = Cursors.Hand;
            Height = Neon.S(52);
        }
        protected override void OnClick(EventArgs e) { On = !On; Invalidate(); base.OnClick(e); }
        protected override void OnPaint(PaintEventArgs e)
        {
            Graphics g = e.Graphics;
            g.Clear(Neon.Panel);
            g.TextRenderingHint = TextRenderingHint.ClearTypeGridFit;
            Rectangle track = new Rectangle(Neon.S(4), Neon.S(6), Neon.S(40), Neon.S(20));
            using (SolidBrush b = new SolidBrush(On ? Neon.Picked : Neon.Card)) g.FillRectangle(b, track);
            using (Pen p = new Pen(On ? Neon.Accent : Neon.Muted, 1)) g.DrawRectangle(p, track);
            int k = Neon.S(12);
            Rectangle knob = new Rectangle(On ? track.Right - k - Neon.S(4) : track.Left + Neon.S(4), track.Top + Neon.S(4), k, k);
            using (SolidBrush b = new SolidBrush(On ? Neon.Good : Neon.Dim)) g.FillRectangle(b, knob);
            using (Font f = Neon.Mono(15, true))
                TextRenderer.DrawText(g, Label.ToUpperInvariant(), f, new Point(Neon.S(58), Neon.S(6)), Neon.Text, TextFormatFlags.NoPadding);
            using (Font f = Neon.Mono(13, false))
                TextRenderer.DrawText(g, Note, f, new Point(Neon.S(58), Neon.S(28)), Neon.Muted, TextFormatFlags.NoPadding);
        }
    }

    // Lines with a dot each: waiting (dim), working (magenta), done (cyan), a problem (amber).
    class StepList : Control
    {
        public enum State { Waiting, Working, Done, Problem }
        public class Step { public string Text; public State State; }
        public readonly List<Step> Steps = new List<Step>();
        public StepList()
        {
            SetStyle(ControlStyles.AllPaintingInWmPaint | ControlStyles.OptimizedDoubleBuffer | ControlStyles.UserPaint | ControlStyles.ResizeRedraw, true);
        }
        public Step Add(string text) { Step s = new Step { Text = text, State = State.Waiting }; Steps.Add(s); Invalidate(); return s; }
        protected override void OnPaint(PaintEventArgs e)
        {
            Graphics g = e.Graphics;
            g.Clear(Neon.Panel);
            g.SmoothingMode = SmoothingMode.AntiAlias;
            g.TextRenderingHint = TextRenderingHint.ClearTypeGridFit;
            using (Font f = Neon.Mono(14, false))
            {
                int y = 0;
                foreach (Step s in Steps)
                {
                    Color c = s.State == State.Done ? Neon.Good : s.State == State.Working ? Neon.Accent : s.State == State.Problem ? Neon.Warn : Neon.Dim;
                    int d = Neon.S(9);
                    using (SolidBrush b = new SolidBrush(c)) g.FillEllipse(b, Neon.S(4), y + Neon.S(6), d, d);
                    Color t = s.State == State.Waiting ? Neon.Muted : s.State == State.Problem ? Neon.Warn : Neon.Text;
                    Rectangle r = new Rectangle(Neon.S(24), y, Width - Neon.S(24), Neon.S(40));
                    TextRenderer.DrawText(g, s.Text, f, r, t, TextFormatFlags.WordBreak | TextFormatFlags.NoPadding);
                    Size need = TextRenderer.MeasureText(g, s.Text, f, new Size(r.Width, 1000), TextFormatFlags.WordBreak | TextFormatFlags.NoPadding);
                    y += Math.Max(Neon.S(26), need.Height + Neon.S(8));
                }
            }
        }
    }

    // What is in a loader's folder.
    class Folder
    {
        public string Path_;
        public bool HasVictory, HasFoxhound, VictoryHasMenu, HasOurDll, HasOtherDll, OldInstall;
        public string FoxhoundVersion = "";

        public static Folder Look(string path)
        {
            Folder f = new Folder { Path_ = path };
            if (string.IsNullOrEmpty(path) || !Directory.Exists(path)) return f;
            string victory = Path.Combine(path, "victory.exe");
            string launcher = Path.Combine(path, "Foxhound.exe");
            string dll = Path.Combine(path, Info.Dll);
            f.HasVictory = File.Exists(victory);
            f.HasFoxhound = File.Exists(launcher);
            if (f.HasFoxhound)
            {
                try { f.FoxhoundVersion = FileVersionInfo.GetVersionInfo(launcher).FileVersion ?? ""; }
                catch (Exception) { }
            }
            f.OldInstall = File.Exists(Path.Combine(path, Info.OldVictoryBackup));
            if (f.HasVictory) f.VictoryHasMenu = Setup.HasMarker(victory);
            if (File.Exists(dll))
            {
                f.HasOurDll = Setup.HasMarker(dll);
                f.HasOtherDll = !f.HasOurDll;
            }
            return f;
        }

        public bool Installed { get { return HasOurDll || OldInstall; } }
        // A victory.exe with the menu built in that is not Unknown Menu 0.2's (that one has its backup beside it).
        public bool BuiltIn { get { return VictoryHasMenu && !OldInstall; } }

        public string Loader
        {
            get
            {
                if (HasFoxhound) return "foxhound" + (FoxhoundVersion.Length > 0 ? " " + FoxhoundVersion.TrimEnd('0').TrimEnd('.') : "");
                return "a VIctory loader";
            }
        }
    }

    // Finding the folder, and the install and remove steps.
    static class Setup
    {
        public static Stream Resource(string name) { return Assembly.GetExecutingAssembly().GetManifestResourceStream(name); }

        public static bool HasResource(string name) { using (Stream s = Resource(name)) return s != null; }

        // Unknown Menu's builds (the DLL, and a victory.exe with it built in) carry its window title in UTF-16.
        public static bool HasMarker(string file)
        {
            byte[] marker = Encoding.Unicode.GetBytes("Unknown Menu");
            try
            {
                byte[] all = File.ReadAllBytes(file);
                for (int i = 0; i + marker.Length <= all.Length; i++)
                {
                    if (all[i] != marker[0]) continue;
                    int j = 1;
                    while (j < marker.Length && all[i + j] == marker[j]) j++;
                    if (j == marker.Length) return true;
                }
            }
            catch (Exception) { }
            return false;
        }

        // Where a loader probably is: beside this program, the desktop shortcut foxhound makes, the usual
        // unpack and clone folders.
        public static string Guess()
        {
            List<string> tries = new List<string>();
            tries.Add(AppDomain.CurrentDomain.BaseDirectory);
            foreach (Environment.SpecialFolder sf in new[] { Environment.SpecialFolder.DesktopDirectory, Environment.SpecialFolder.CommonDesktopDirectory })
            {
                try
                {
                    string target = Shortcut.Target(Path.Combine(Environment.GetFolderPath(sf), "Foxhound.lnk"));
                    if (!string.IsNullOrEmpty(target)) tries.Add(Path.GetDirectoryName(target));
                }
                catch (Exception) { }
            }
            string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
            foreach (string sub in new[] { "Downloads", "Desktop", "Documents", "" })
            {
                foreach (string name in new[] { "foxhound-windows-x64", "foxhound", "Foxhound", "VIctory", "victory", "cool_fox" })
                {
                    string p = Path.Combine(Path.Combine(home, sub), name);
                    tries.Add(p);
                    tries.Add(Path.Combine(p, "foxhound-windows-x64"));
                    tries.Add(Path.Combine(p, @"target\release"));
                }
            }
            foreach (string t in tries)
            {
                try { if (File.Exists(Path.Combine(t, "victory.exe"))) return Path.GetFullPath(t).TrimEnd('\\'); }
                catch (Exception) { }
            }
            return "";
        }

        public static string Running()
        {
            foreach (string name in new[] { "victory", "victory-diag", "Foxhound" })
                if (Process.GetProcessesByName(name).Length > 0) return name + ".exe";
            return null;
        }

        // foxhound's launcher settings (Unknown Menu 0.2 added MOD_MENU=1 there; the DLL needs nothing):
        // %LOCALAPPDATA%\foxhound\launcher.ini, key=value lines, a line break in a value written \n.
        static string Ini { get { return Path.Combine(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "foxhound"), "launcher.ini"); } }

        static string Unescape(string v)
        {
            StringBuilder b = new StringBuilder(v.Length);
            for (int i = 0; i < v.Length; i++)
            {
                if (v[i] == '\\' && i + 1 < v.Length) { i++; b.Append(v[i] == 'n' ? '\n' : v[i]); }
                else b.Append(v[i]);
            }
            return b.ToString();
        }

        static string Escape(string v) { return v.Replace("\r", "").Replace("\\", "\\\\").Replace("\n", "\\n"); }

        static bool IsMenuLine(string line)
        {
            string t = line.Trim();
            int eq = t.IndexOf('=');
            if (eq <= 0) return false;
            string key = t.Substring(0, eq).Trim().ToUpperInvariant();
            return key == "MOD_MENU" || key == "VICTORY_MOD_MENU";
        }

        // Takes MOD_MENU=... out of foxhound's Further switches; true if there was one.
        public static bool DropMenuSwitch()
        {
            if (!File.Exists(Ini)) return false;
            List<string> lines = new List<string>(File.ReadAllLines(Ini, Encoding.UTF8));
            int at = lines.FindIndex(l => l.StartsWith("extra="));
            if (at < 0) return false;
            List<string> parts = new List<string>();
            bool had = false;
            foreach (string l in Unescape(lines[at].Substring(6)).Split('\n'))
            {
                if (IsMenuLine(l)) { had = true; continue; }
                if (l.Trim().Length > 0) parts.Add(l.TrimEnd('\r'));
            }
            if (!had) return false;
            lines[at] = "extra=" + Escape(string.Join("\n", parts.ToArray()));
            File.WriteAllLines(Ini, lines.ToArray(), new UTF8Encoding(false));
            return true;
        }

        public static void Extract(string resource, string to)
        {
            using (Stream s = Resource(resource))
            using (FileStream f = File.Create(to))
                s.CopyTo(f);
        }
    }

    // Reads a .lnk's target with the shell's own IShellLink (no script host).
    static class Shortcut
    {
        [ComImport, Guid("00021401-0000-0000-C000-000000000046")] class ShellLink { }

        [ComImport, InterfaceType(ComInterfaceType.InterfaceIsIUnknown), Guid("000214F9-0000-0000-C000-000000000046")]
        interface IShellLinkW
        {
            void GetPath([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder file, int max, IntPtr data, uint flags);
        }

        public static string Target(string lnk)
        {
            if (!File.Exists(lnk)) return null;
            object link = new ShellLink();
            try
            {
                ((System.Runtime.InteropServices.ComTypes.IPersistFile)link).Load(lnk, 0);
                StringBuilder b = new StringBuilder(1024);
                ((IShellLinkW)link).GetPath(b, b.Capacity, IntPtr.Zero, 0);
                return b.ToString();
            }
            finally { Marshal.ReleaseComObject(link); }
        }
    }

    class SetupForm : Form
    {
        [DllImport("user32.dll")] static extern bool ReleaseCapture();
        [DllImport("user32.dll")] static extern IntPtr SendMessage(IntPtr h, int msg, IntPtr w, IntPtr l);

        enum Page { Welcome, Folder, Options, Work }
        Page page = Page.Welcome;
        readonly Panel body = new Panel();
        readonly NeonButton back = new NeonButton("Back", false);
        readonly NeonButton next = new NeonButton("Next", true);
        readonly NeonButton remove = new NeonButton("Remove", false);
        readonly NeonButton close = new NeonButton("Close", false);
        readonly TextBox pathBox = new TextBox();
        readonly NeonSwitch dataSwitch = new NeonSwitch();
        readonly NeonSwitch listSwitch = new NeonSwitch();
        readonly TextBox gameBox = new TextBox();
        Label gameStatus;
        readonly StepList steps = new StepList();
        string pageTitle = "";
        string status = "";
        bool statusGood = true;
        Folder folder = new Folder();
        bool working;
        public bool Shots;

        public SetupForm()
        {
            Text = "Unknown Menu Setup";
            FormBorderStyle = FormBorderStyle.None;
            StartPosition = FormStartPosition.CenterScreen;
            ClientSize = new Size(Neon.S(640), Neon.S(500));
            BackColor = Neon.Panel;
            DoubleBuffered = true;
            Font = Neon.Mono(14, false);
            try { Icon = Icon.ExtractAssociatedIcon(Application.ExecutablePath); } catch (Exception) { }

            body.Bounds = new Rectangle(Neon.S(28), Neon.S(150), ClientSize.Width - Neon.S(56), Neon.S(270));
            body.BackColor = Neon.Panel;
            Controls.Add(body);

            int by = ClientSize.Height - Neon.S(58);
            next.Location = new Point(ClientSize.Width - Neon.S(28) - next.Width, by);
            back.Location = new Point(next.Left - Neon.S(12) - back.Width, by);
            remove.Location = new Point(Neon.S(28), by);
            close.Location = next.Location;
            foreach (Control c in new Control[] { back, next, remove, close }) Controls.Add(c);
            back.Click += delegate { Go(page - 1); };
            next.Click += delegate { Next(); };
            remove.Click += delegate { Remove(); };
            close.Click += delegate { Close(); };

            pathBox.BackColor = Neon.Card;
            pathBox.ForeColor = Neon.Text;
            pathBox.BorderStyle = BorderStyle.FixedSingle;
            pathBox.Font = Neon.Mono(14, false);
            pathBox.TextChanged += delegate { LookAtFolder(); };

            dataSwitch.Label = "Make a mod-menu-data folder";
            dataSwitch.Note = "for your vehicle list and card pictures";
            listSwitch.Label = "Build the vehicle list";
            listSwitch.Note = "from your own copy of the game: a minute or two";
            listSwitch.Click += delegate { ShowGameStatus(); };
            gameBox.BackColor = Neon.Card;
            gameBox.ForeColor = Neon.Text;
            gameBox.BorderStyle = BorderStyle.FixedSingle;
            gameBox.Font = Neon.Mono(14, false);
            gameBox.TextChanged += delegate { ShowGameStatus(); };

            MouseDown += delegate(object s, MouseEventArgs e)
            {
                if (e.Button == MouseButtons.Left && e.Y < Neon.S(110) && !Shots) { ReleaseCapture(); SendMessage(Handle, 0xA1, (IntPtr)2, IntPtr.Zero); }
            };
            KeyPreview = true;
            KeyDown += delegate(object s, KeyEventArgs e) { if (e.KeyCode == Keys.Escape && !working) Close(); };
            Go(Page.Welcome);
        }

        // The panel: header with the badge and the page's name, magenta rim with a glow inside.
        protected override void OnPaint(PaintEventArgs e)
        {
            Graphics g = e.Graphics;
            g.SmoothingMode = SmoothingMode.None;
            g.TextRenderingHint = TextRenderingHint.ClearTypeGridFit;
            int w = ClientSize.Width, h = ClientSize.Height;
            using (SolidBrush b = new SolidBrush(Neon.Header)) g.FillRectangle(b, 0, 0, w, Neon.S(110));
            Color[] glow = { Neon.Accent, Neon.Glow, Color.FromArgb(70, 18, 66), Color.FromArgb(36, 13, 40) };
            for (int i = 0; i < glow.Length; i++)
                using (Pen p = new Pen(glow[i])) g.DrawRectangle(p, i, i, w - 1 - 2 * i, h - 1 - 2 * i);
            Rectangle badge = new Rectangle(Neon.S(28), Neon.S(28), Neon.S(54), Neon.S(54));
            using (Pen p = new Pen(Neon.Accent, 2)) g.DrawRectangle(p, badge);
            using (Font f = Neon.Icons(28))
                TextRenderer.DrawText(g, "\uE7FC", f, badge, Neon.Accent, TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter);
            using (Font f = Neon.Mono(30, true))
                TextRenderer.DrawText(g, "UNKNOWN MENU", f, new Point(Neon.S(98), Neon.S(26)), Neon.Text, TextFormatFlags.NoPadding);
            using (Font f = Neon.Mono(14, false))
                TextRenderer.DrawText(g, "SETUP " + Info.Version + "  \u00B7  ANY VICTORY LOADER", f, new Point(Neon.S(100), Neon.S(64)), Neon.Muted, TextFormatFlags.NoPadding);
            using (Pen p = new Pen(Neon.Edge)) g.DrawLine(p, Neon.S(28), Neon.S(110), w - Neon.S(28), Neon.S(110));
            using (Font f = Neon.Mono(19, true))
                TextRenderer.DrawText(g, pageTitle, f, new Point(Neon.S(28), Neon.S(118)), Neon.Text, TextFormatFlags.NoPadding);
            string count = ((int)page + 1) + " OF 4";
            using (Font f = Neon.Mono(13, false))
            {
                Size cs = TextRenderer.MeasureText(count, f);
                TextRenderer.DrawText(g, count, f, new Point(w - Neon.S(28) - cs.Width, Neon.S(122)), Neon.Dim, TextFormatFlags.NoPadding);
            }
            using (Pen p = new Pen(Neon.Edge)) g.DrawLine(p, Neon.S(28), h - Neon.S(74), w - Neon.S(28), h - Neon.S(74));
            if (status.Length > 0 && !remove.Visible)
            {
                int y = h - Neon.S(48);
                g.SmoothingMode = SmoothingMode.AntiAlias;
                using (SolidBrush b = new SolidBrush(statusGood ? Neon.Good : Neon.Warn)) g.FillEllipse(b, Neon.S(30), y + Neon.S(1), Neon.S(9), Neon.S(9));
                using (Font f = Neon.Mono(12, false))
                {
                    int left = Neon.S(46);
                    int limit = (back.Visible ? back.Left : close.Visible ? close.Left : next.Left) - Neon.S(12);
                    TextRenderer.DrawText(g, status, f, new Rectangle(left, y - Neon.S(4), limit - left, Neon.S(36)), statusGood ? Neon.Light : Neon.Warn, TextFormatFlags.WordBreak | TextFormatFlags.NoPadding);
                }
            }
        }

        Label Line(string text, int y, Color color, float size, bool bold)
        {
            Label l = new Label();
            l.Text = text;
            l.ForeColor = color;
            l.BackColor = Neon.Panel;
            l.Font = Neon.Mono(size, bold);
            l.Location = new Point(0, y);
            l.MaximumSize = new Size(body.Width, 0);
            l.AutoSize = true;
            body.Controls.Add(l);
            return l;
        }

        void Go(Page p)
        {
            if (p < Page.Welcome) p = Page.Welcome;
            page = p;
            body.Controls.Clear();
            back.Visible = p == Page.Folder || p == Page.Options;
            next.Visible = p != Page.Work;
            close.Visible = p == Page.Work;
            close.Enabled = !working;
            remove.Visible = false;
            next.Enabled = true;
            next.Text = p == Page.Options ? "INSTALL" : "NEXT";
            status = "";
            switch (p)
            {
                case Page.Welcome:
                    pageTitle = "ADD UNKNOWN MENU TO YOUR GAME";
                    int y = Neon.S(10);
                    y = Line("A single-player mod menu, in beta: godmode, spawn vehicle, wallhack, teleport, super jump and super run. Press F8 in the game.", y, Neon.Light, 14, false).Bottom + Neon.S(14);
                    y = Line("Works with any VIctory loader (VIctory, foxhound, cool_fox and their forks): it puts one file, xinput1_4.dll, beside victory.exe. Remove takes it out.", y, Neon.Light, 14, false).Bottom + Neon.S(18);
                    y = Line("YOU NEED", y, Neon.Muted, 13, true).Bottom + Neon.S(6);
                    y = Line("\u25A0  A VIctory loader that runs your game", y, Neon.Text, 14, false).Bottom + Neon.S(4);
                    Line("\u25A0  The game and its launcher closed while this runs", y, Neon.Text, 14, false);
                    status = "No game files are in here. Single player only.";
                    break;
                case Page.Folder:
                    pageTitle = "WHERE IS YOUR LOADER?";
                    Line("The folder with victory.exe in it (for foxhound: the one with Foxhound.exe).", Neon.S(10), Neon.Light, 14, false);
                    pathBox.Bounds = new Rectangle(0, Neon.S(48), body.Width - Neon.S(132), Neon.S(30));
                    body.Controls.Add(pathBox);
                    NeonButton browse = new NeonButton("Browse", false);
                    browse.Location = new Point(body.Width - browse.Width, Neon.S(46));
                    browse.Click += delegate { Browse(); };
                    body.Controls.Add(browse);
                    if (pathBox.Text.Length == 0 && !Shots) pathBox.Text = Setup.Guess();
                    pathBox.Select(pathBox.Text.Length, 0);
                    LookAtFolder();
                    next.Select();
                    break;
                case Page.Options:
                    pageTitle = "OPTIONS";
                    dataSwitch.Bounds = new Rectangle(0, Neon.S(4), body.Width, Neon.S(52));
                    listSwitch.Bounds = new Rectangle(0, Neon.S(58), body.Width, Neon.S(52));
                    body.Controls.Add(dataSwitch);
                    body.Controls.Add(listSwitch);
                    Line("GAME FOLDER", Neon.S(118), Neon.Muted, 12, true);
                    gameBox.Bounds = new Rectangle(0, Neon.S(136), body.Width - Neon.S(132), Neon.S(30));
                    body.Controls.Add(gameBox);
                    NeonButton browseGame = new NeonButton("Browse", false);
                    browseGame.Location = new Point(body.Width - browseGame.Width, Neon.S(134));
                    browseGame.Click += delegate { BrowseGame(); };
                    body.Controls.Add(browseGame);
                    if (gameBox.Text.Length == 0 && !Shots) gameBox.Text = VehicleList.GuessGame();
                    gameBox.Select(gameBox.Text.Length, 0);
                    ShowGameStatus();
                    int oy = Neon.S(204);
                    if (folder.HasOtherDll)
                        oy = Line("There is already an xinput1_4.dll (another mod?): kept as " + Info.DllBackup + ", back with Remove.", oy, Neon.Warn, 12, false).Bottom + Neon.S(6);
                    if (folder.OldInstall)
                        Line("Unknown Menu 0.2 is here: your own victory.exe goes back first.", oy, Neon.Light, 12, false);
                    status = "Installing to " + folder.Path_;
                    next.Select();
                    break;
                case Page.Work:
                    steps.Bounds = new Rectangle(0, Neon.S(10), body.Width, body.Height - Neon.S(10));
                    body.Controls.Add(steps);
                    break;
            }
            Invalidate();
        }

        void Browse()
        {
            using (FolderBrowserDialog d = new FolderBrowserDialog())
            {
                d.Description = "The folder with victory.exe in it";
                d.ShowNewFolderButton = false;
                if (Directory.Exists(pathBox.Text)) d.SelectedPath = pathBox.Text;
                if (d.ShowDialog(this) == DialogResult.OK) pathBox.Text = d.SelectedPath;
            }
        }

        void BrowseGame()
        {
            using (FolderBrowserDialog d = new FolderBrowserDialog())
            {
                d.Description = "Your game's folder (the one with packs.rpf and data.rpf)";
                d.ShowNewFolderButton = false;
                if (Directory.Exists(gameBox.Text)) d.SelectedPath = gameBox.Text;
                if (d.ShowDialog(this) == DialogResult.OK) gameBox.Text = d.SelectedPath;
            }
        }

        void ShowGameStatus()
        {
            if (page != Page.Options) return;
            if (gameStatus != null) body.Controls.Remove(gameStatus);
            bool found = VehicleList.GameFolder(gameBox.Text) != null;
            string text = !listSwitch.On ? "No vehicle list: Spawn vehicle stays empty until you make one."
                : found ? "Found packs.rpf and data.rpf: the list is built from them."
                : gameBox.Text.Trim().Length == 0 ? "Pick your game's folder (the one with packs.rpf and data.rpf)."
                : "No packs.rpf and data.rpf in this folder.";
            gameStatus = Line(text, Neon.S(174), !listSwitch.On ? Neon.Muted : found ? Neon.Good : Neon.Warn, 13, false);
        }

        void LookAtFolder()
        {
            if (page != Page.Folder) return;
            folder = Folder.Look(pathBox.Text.Trim().Trim('"'));
            remove.Visible = folder.Installed;
            next.Enabled = folder.HasVictory && !folder.BuiltIn;
            if (pathBox.Text.Trim().Length == 0) Say("Pick the folder your loader is in.", false);
            else if (!folder.HasVictory) Say("No victory.exe in this folder.", false);
            else if (folder.BuiltIn) Say("This victory.exe already has Unknown Menu built in: nothing to add.", true);
            else if (folder.Installed) Say("Found " + folder.Loader + " with Unknown Menu. Next installs it again, Remove takes it out.", true);
            else Say("Found " + folder.Loader + ".", true);
            Invalidate();
            ShowFolderStatus();
        }

        Label folderStatus;
        void ShowFolderStatus()
        {
            if (folderStatus != null) body.Controls.Remove(folderStatus);
            folderStatus = Line(status, Neon.S(98), statusGood ? Neon.Good : Neon.Warn, 14, false);
            status = "";
        }

        void Say(string text, bool good) { status = text; statusGood = good; Invalidate(); }

        void Next()
        {
            if (page == Page.Options) { Install(); return; }
            Go(page + 1);
        }

        StepList.Step Begin(string text) { StepList.Step s = steps.Add(text); s.State = StepList.State.Working; steps.Invalidate(); Application.DoEvents(); return s; }
        void Done(StepList.Step s, string text) { s.State = StepList.State.Done; if (text != null) s.Text = text; steps.Invalidate(); Application.DoEvents(); }

        void Fail(StepList.Step s, string text)
        {
            s.State = StepList.State.Problem;
            s.Text = text;
            working = false;
            close.Enabled = true;
            pageTitle = "STOPPED";
            Invalidate();
            steps.Invalidate();
        }

        void StartWork(string title)
        {
            Go(Page.Work);
            pageTitle = title;
            working = true;
            close.Enabled = false;
            Invalidate();
        }

        void Finish(string title, string last)
        {
            if (last != null) steps.Add(last).State = StepList.State.Done;
            working = false;
            pageTitle = title;
            close.Enabled = true;
            Invalidate();
            steps.Invalidate();
        }

        bool CheckClosed()
        {
            StepList.Step s = Begin("Checking that the game and its launcher are closed");
            string running = Setup.Running();
            if (running != null) { Fail(s, running + " is running: close it, then run this again."); return false; }
            Done(s, "The game and its launcher are closed");
            return true;
        }

        // Unknown Menu 0.2's leftovers: its whole victory.exe and foxhound's MOD_MENU=1.
        bool UndoOldInstall(string dir)
        {
            string victory = Path.Combine(dir, "victory.exe");
            string old = Path.Combine(dir, Info.OldVictoryBackup);
            if (File.Exists(old))
            {
                StepList.Step s = Begin("Putting back the victory.exe Unknown Menu 0.2 replaced");
                try
                {
                    if (File.Exists(victory) && Setup.HasMarker(victory)) File.Delete(victory);
                    if (!File.Exists(victory)) File.Move(old, victory); else File.Delete(old);
                    Done(s, "Your own victory.exe is back (Unknown Menu 0.2 is out)");
                }
                catch (Exception e) { Fail(s, "Could not put it back: " + e.Message); return false; }
            }
            try { if (Setup.DropMenuSwitch()) steps.Add("MOD_MENU=1 is out of foxhound's Further switches (not needed now)").State = StepList.State.Done; }
            catch (Exception) { }
            return true;
        }

        void Install()
        {
            StartWork("INSTALLING");
            string dir = folder.Path_;
            string dll = Path.Combine(dir, Info.Dll);
            string backup = Path.Combine(dir, Info.DllBackup);
            string fresh = Path.Combine(dir, Info.NewFile);
            if (!CheckClosed() || !UndoOldInstall(dir)) return;

            StepList.Step s = Begin("Unpacking Unknown Menu");
            try { Setup.Extract(Info.Dll, fresh); }
            catch (Exception e) { Fail(s, "Could not write into the folder: " + e.Message); return; }
            Done(s, "Unpacked Unknown Menu (" + Info.Dll + ")");

            if (File.Exists(dll))
            {
                s = Begin("Keeping the xinput1_4.dll that is there");
                try
                {
                    if (Setup.HasMarker(dll)) { File.Delete(dll); Done(s, "An older Unknown Menu DLL was there: replaced"); }
                    else
                    {
                        if (File.Exists(backup)) File.Delete(backup);
                        File.Move(dll, backup);
                        Done(s, "Kept the xinput1_4.dll that was there as " + Info.DllBackup);
                    }
                }
                catch (Exception e) { TryDelete(fresh); Fail(s, "Could not move it: " + e.Message); return; }
            }

            s = Begin("Putting Unknown Menu beside victory.exe");
            try { File.Move(fresh, dll); }
            catch (Exception e)
            {
                try { if (!File.Exists(dll) && File.Exists(backup)) File.Move(backup, dll); } catch (Exception) { }
                Fail(s, "Could not put it in place: " + e.Message);
                return;
            }
            Done(s, "Unknown Menu is beside victory.exe");

            string game = listSwitch.On ? VehicleList.GameFolder(gameBox.Text) : null;
            if (dataSwitch.On || game != null)
            {
                s = Begin("Making the mod-menu-data folder");
                try
                {
                    string data = Path.Combine(dir, "mod-menu-data");
                    Directory.CreateDirectory(Path.Combine(data, "pictures"));
                    if (Setup.HasResource("make_pictures.py")) Setup.Extract("make_pictures.py", Path.Combine(data, "make_pictures.py"));
                    string readme = Path.Combine(data, "README.txt");
                    if (!File.Exists(readme)) File.WriteAllText(readme, DataReadme, new UTF8Encoding(false));
                    Done(s, "Made mod-menu-data (your vehicle list goes in it; see README.txt there)");
                }
                catch (Exception e) { s.State = StepList.State.Problem; s.Text = "No mod-menu-data folder: " + e.Message; steps.Invalidate(); }
            }
            if (game != null) BuildList(game, Path.Combine(Path.Combine(dir, "mod-menu-data"), "mod-menu-list.txt"));
            else if (listSwitch.On) steps.Add("No vehicle list: the game folder was not found (Spawn vehicle stays empty)").State = StepList.State.Problem;
            Finish("DONE", "Start your game as always and press F8.");
        }

        void BuildList(string game, string list)
        {
            StepList.Step s = Begin("Building the vehicle list: reading data.rpf");
            try
            {
                Dictionary<uint, string> english = VehicleList.English(Path.Combine(game, "data.rpf"), delegate(double done)
                {
                    s.Text = string.Format("Building the vehicle list: reading data.rpf ({0:0}%)", done * 100);
                    steps.Invalidate();
                    Application.DoEvents();
                });
                if (english == null) { s.State = StepList.State.Problem; s.Text = "No vehicle list: no English text found in data.rpf"; steps.Invalidate(); return; }
                List<VehicleList.Vehicle> vehicles = VehicleList.Vehicles(Path.Combine(game, "packs.rpf"), english, delegate(double done)
                {
                    s.Text = string.Format("Building the vehicle list: reading packs.rpf ({0:0}%)", done * 100);
                    steps.Invalidate();
                    Application.DoEvents();
                });
                if (vehicles == null || vehicles.Count == 0) { s.State = StepList.State.Problem; s.Text = "No vehicle list: no vehicle table found in packs.rpf"; steps.Invalidate(); return; }
                string text = VehicleList.Text(vehicles);
                // A list that was there (made by hand?) is kept beside the new one.
                string kept = Path.Combine(Path.GetDirectoryName(list), "mod-menu-list.before-setup.txt");
                if (File.Exists(list) && File.ReadAllText(list) != text && !File.Exists(kept)) File.Move(list, kept);
                File.WriteAllText(list, text, new UTF8Encoding(false));
                Done(s, "Built the vehicle list: " + vehicles.Count + " vehicles");
            }
            catch (Exception e) { s.State = StepList.State.Problem; s.Text = "No vehicle list: " + e.Message; steps.Invalidate(); }
        }

        void Remove()
        {
            Folder f = folder;
            StartWork("REMOVING");
            string dll = Path.Combine(f.Path_, Info.Dll);
            string backup = Path.Combine(f.Path_, Info.DllBackup);
            if (!CheckClosed() || !UndoOldInstall(f.Path_)) return;
            if (f.HasOurDll || File.Exists(backup))
            {
                StepList.Step s = Begin("Taking Unknown Menu out");
                try
                {
                    if (File.Exists(dll) && Setup.HasMarker(dll)) File.Delete(dll);
                    if (File.Exists(backup) && !File.Exists(dll)) { File.Move(backup, dll); Done(s, "Unknown Menu is out; the xinput1_4.dll that was there is back"); }
                    else Done(s, "Unknown Menu is out of the folder");
                }
                catch (Exception e) { Fail(s, "Could not take it out: " + e.Message); return; }
            }
            Finish("REMOVED", "Kept: mod-menu-data, your saves and settings.");
        }

        static void TryDelete(string p) { try { if (File.Exists(p)) File.Delete(p); } catch (Exception) { } }

        const string DataReadme =
            "Unknown Menu's data folder\r\n" +
            "==========================\r\n\r\n" +
            "Spawn vehicle lists the vehicles of mod-menu-list.txt in this folder. Each vehicle needs the game's\r\n" +
            "64-bit model id, which comes from your own copy of the game, so none are shipped. Lines:\r\n\r\n" +
            "  section <heading>\r\n" +
            "  vehicle <model name> 0x<64-bit model id> [name to show]\r\n" +
            "  weapon <weapon name>\r\n\r\n" +
            "Card pictures: pictures\\<model>.bmp, made from your own screenshots with\r\n" +
            "  python make_pictures.py \"<folder of screenshots>\"   (needs Pillow)\r\n\r\n" +
            "More: " + Info.Repo + "\r\n";

        // --install <folder> / --remove <folder> [picture.png]: the same steps without clicks (for tests),
        // the last page saved as a picture when one is named. True when they all went through.
        public bool RunHeadless(bool install, string dir, string shot, string game)
        {
            gameBox.Text = game ?? "";
            StartPosition = FormStartPosition.Manual;
            Location = new Point(-5000, -5000);
            ShowInTaskbar = false;
            Show();
            pathBox.Text = dir;
            Go(Page.Folder);
            bool ok = false;
            if (install && next.Enabled)
            {
                Go(Page.Options);
                Install();
                ok = pageTitle == "DONE";
            }
            else if (!install && folder.Installed)
            {
                Remove();
                ok = pageTitle == "REMOVED";
            }
            if (shot != null) Save(Path.GetDirectoryName(Path.GetFullPath(shot)), Path.GetFileNameWithoutExtension(shot));
            return ok;
        }

        // --shots: each page with sample data, saved as PNG (for the README).
        public void SaveShots(string dir)
        {
            Directory.CreateDirectory(dir);
            StartPosition = FormStartPosition.Manual;
            Location = new Point(-5000, -5000);
            ShowInTaskbar = false;
            Show();
            Go(Page.Welcome); Save(dir, "1-welcome");
            pathBox.Text = @"C:\Games\foxhound-windows-x64";
            Go(Page.Folder);
            folder = new Folder { Path_ = pathBox.Text, HasVictory = true, HasFoxhound = true, FoxhoundVersion = "0.8.2.0" };
            remove.Visible = false;
            next.Enabled = true;
            Say("Found " + folder.Loader + ".", true);
            ShowFolderStatus();
            Save(dir, "2-folder");
            gameBox.Text = @"C:\Games\Title";
            Go(Page.Options);
            if (gameStatus != null) body.Controls.Remove(gameStatus);
            gameStatus = Line("Found packs.rpf and data.rpf: the list is built from them.", Neon.S(174), Neon.Good, 13, false);
            Save(dir, "3-options");
            Go(Page.Work);
            pageTitle = "DONE";
            foreach (string t in new[] { "The game and its launcher are closed", "Unpacked Unknown Menu (" + Info.Dll + ")", "Unknown Menu is beside victory.exe", "Made mod-menu-data (your vehicle list goes in it; see README.txt there)", "Built the vehicle list: 278 vehicles", "Start your game as always and press F8." })
                steps.Add(t).State = StepList.State.Done;
            close.Enabled = true;
            Save(dir, "4-done");
        }

        void Save(string dir, string name)
        {
            PerformLayout();
            Refresh();
            Application.DoEvents();
            using (Bitmap b = new Bitmap(ClientSize.Width, ClientSize.Height))
            {
                DrawToBitmap(b, new Rectangle(0, 0, b.Width, b.Height));
                b.Save(Path.Combine(dir, name + ".png"), ImageFormat.Png);
            }
        }
    }

    static class Program
    {
        [DllImport("user32.dll")] static extern bool SetProcessDPIAware();

        [STAThread]
        static int Main(string[] args)
        {
            // --vehicles <game folder> <list file>: builds the vehicle list only (for tests).
            if (args.Length == 3 && args[0] == "--vehicles")
            {
                string game = VehicleList.GameFolder(args[1]);
                if (game == null) return 3;
                DateTime began = DateTime.Now;
                Dictionary<uint, string> english = VehicleList.English(Path.Combine(game, "data.rpf"), null);
                if (english == null) return 4;
                TimeSpan text = DateTime.Now - began;
                List<VehicleList.Vehicle> vehicles = VehicleList.Vehicles(Path.Combine(game, "packs.rpf"), english, null);
                if (vehicles == null) return 5;
                File.WriteAllText(args[2], VehicleList.Text(vehicles), new UTF8Encoding(false));
                File.WriteAllText(args[2] + ".log", string.Format("{0} English texts ({1:0} s); {2} vehicles ({3:0} s in all)\r\n", english.Count, text.TotalSeconds, vehicles.Count, (DateTime.Now - began).TotalSeconds));
                return 0;
            }
            bool shots = args.Length == 2 && args[0] == "--shots";
            bool headless = args.Length >= 2 && (args[0] == "--install" || args[0] == "--remove");
            if (!shots && !headless)
            {
                try { SetProcessDPIAware(); } catch (Exception) { }
            }
            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            using (Graphics g = Graphics.FromHwnd(IntPtr.Zero)) Neon.Scale = shots || headless ? 1f : Math.Max(1f, g.DpiX / 96f);
            if (shots)
            {
                using (SetupForm f = new SetupForm { Shots = true }) f.SaveShots(args[1]);
                return 0;
            }
            if (!Setup.HasResource(Info.Dll))
            {
                if (!headless) MessageBox.Show("This build has no " + Info.Dll + " inside (installer\\build.ps1 embeds it).", "Unknown Menu Setup", MessageBoxButtons.OK, MessageBoxIcon.Error);
                return 2;
            }
            if (headless)
            {
                using (SetupForm f = new SetupForm())
                    return f.RunHeadless(args[0] == "--install", args[1], args.Length > 2 && args[2].Length > 0 ? args[2] : null, args.Length > 3 ? args[3] : null) ? 0 : 1;
            }
            Application.Run(new SetupForm());
            return 0;
        }
    }
}
