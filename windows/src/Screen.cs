using System;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Windows.Forms;

namespace XnrWindow
{
    /// <summary>The screen of the X68000, 4 by 3 whatever its dots are, and the mouse on it.</summary>
    sealed class Screen68 : Control
    {
        readonly object newest = new object();
        byte[] dots;
        int width, height;
        bool fresh, asked;
        readonly Scaler scaler = new Scaler();
        /// <summary>The picture that is on the window, or null.</summary>
        ushort[] picture;
        Size size;
        string words = "";
        bool caught;
        double restX, restY;

        /// <summary>Lines of an input log from the mouse.</summary>
        public event Action<string> Mouse68;

        /// <summary>The mouse was caught or let go.</summary>
        public event Action Caught;

        /// <summary>Whether a click catches the mouse for the guest.</summary>
        public bool Catches { get; set; }

        public int Drawn { get; private set; }
        public double Longest { get; private set; }

        public Screen68()
        {
            SetStyle(ControlStyles.UserPaint | ControlStyles.AllPaintingInWmPaint | ControlStyles.Opaque | ControlStyles.ResizeRedraw, true);
            SetStyle(ControlStyles.Selectable, false);
            BackColor = Color.Black;
            ImeMode = ImeMode.Disable;
        }

        /// <summary>From any thread. A picture that is not drawn yet gives way to the newer one.</summary>
        public void Show68(int width, int height, byte[] dots)
        {
            lock (newest)
            {
                this.width = width;
                this.height = height;
                this.dots = dots;
                fresh = true;
                if (asked)
                {
                    return;
                }
                asked = true;
            }
            try
            {
                BeginInvoke((Action)Invalidate);
            }
            catch (InvalidOperationException)
            {
                // The window is gone.
            }
        }

        /// <summary>Begins again without a picture.</summary>
        public void Clear()
        {
            lock (newest)
            {
                dots = null;
                fresh = false;
            }
            picture = null;
            Drawn = 0;
            Longest = 0;
            Words = "";
        }

        /// <summary>What stands over the picture, such as why the program ended.</summary>
        public string Words
        {
            get { return words; }
            set
            {
                words = value;
                Invalidate();
            }
        }

        /// <summary>The picture as the guest has it, dot by dot, or null.</summary>
        public Bitmap Copy()
        {
            Take();
            if (picture == null)
            {
                return null;
            }
            var copy = new Bitmap(size.Width, size.Height, PixelFormat.Format32bppRgb);
            BitmapData data = copy.LockBits(new Rectangle(Point.Empty, size), ImageLockMode.WriteOnly, copy.PixelFormat);
            Marshal.Copy(new Scaler().Make(picture, size.Width, size.Height, size.Width, size.Height), 0, data.Scan0, size.Width * size.Height);
            copy.UnlockBits(data);
            return copy;
        }

        Rectangle Place
        {
            get
            {
                int wide = Math.Max(1, Math.Min(ClientSize.Width, ClientSize.Height * 4 / 3)), high = Math.Max(1, wide * 3 / 4);
                return new Rectangle((ClientSize.Width - wide) / 2, (ClientSize.Height - high) / 2, wide, high);
            }
        }

        void Take()
        {
            lock (newest)
            {
                asked = false;
                if (!fresh)
                {
                    return;
                }
                fresh = false;
                if (picture == null || picture.Length != width * height)
                {
                    picture = new ushort[width * height];
                }
                size = new Size(width, height);
                Buffer.BlockCopy(dots, 0, picture, 0, width * height * 2);
            }
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            var clock = Stopwatch.StartNew();
            Take();
            Graphics to = e.Graphics;
            Rectangle place = Place;
            if (picture == null)
            {
                to.Clear(Color.Black);
            }
            else
            {
                using (var around = new Region(ClientRectangle))
                {
                    around.Exclude(place);
                    to.FillRegion(Brushes.Black, around);
                }
                IntPtr window = to.GetHdc();
                scaler.Draw(window, picture, size.Width, size.Height, place.X, place.Y, place.Width, place.Height);
                to.ReleaseHdc(window);
                Drawn++;
            }
            if (words.Length > 0)
            {
                const TextFormatFlags flags = TextFormatFlags.WordBreak | TextFormatFlags.HorizontalCenter | TextFormatFlags.NoPrefix;
                var room = new Size(Math.Max(1, ClientSize.Width * 9 / 10), int.MaxValue);
                Size needed = TextRenderer.MeasureText(words, Font, room, flags);
                var box = new Rectangle((ClientSize.Width - needed.Width) / 2 - 12, (ClientSize.Height - needed.Height) / 2 - 12, needed.Width + 24, needed.Height + 24);
                using (var back = new SolidBrush(Color.FromArgb(225, 20, 20, 30)))
                {
                    to.FillRectangle(back, box);
                }
                box.Inflate(-12, -12);
                TextRenderer.DrawText(to, words, Font, box, Color.White, flags);
            }
            Longest = Math.Max(Longest, clock.Elapsed.TotalMilliseconds);
        }

        public bool HasMouse
        {
            get { return caught; }
        }

        Point Middle
        {
            get { return new Point(ClientSize.Width / 2, ClientSize.Height / 2); }
        }

        /// <summary>The pointer of Windows goes away and moves that of the guest.</summary>
        void Catch()
        {
            caught = true;
            restX = restY = 0;
            Capture = true;
            Cursor.Hide();
            Cursor.Position = PointToScreen(Middle);
            Caught();
        }

        public void LetGo()
        {
            if (caught)
            {
                caught = false;
                Mouse68("release-button left");
                Mouse68("release-button right");
                Capture = false;
                Cursor.Show();
                Caught();
            }
        }

        static string Button(MouseButtons button)
        {
            return button == MouseButtons.Left ? "left" : button == MouseButtons.Right ? "right" : null;
        }

        protected override void OnMouseDown(MouseEventArgs e)
        {
            if (!caught)
            {
                if (Catches && e.Button == MouseButtons.Left && Place.Contains(e.Location))
                {
                    Catch();
                }
            }
            else if (e.Button == MouseButtons.Middle)
            {
                LetGo();
            }
            else if (Button(e.Button) != null)
            {
                Mouse68("press-button " + Button(e.Button));
            }
        }

        protected override void OnMouseUp(MouseEventArgs e)
        {
            if (caught)
            {
                if (Button(e.Button) != null)
                {
                    Mouse68("release-button " + Button(e.Button));
                }
                // Windows lets go of it with the button.
                Capture = true;
            }
        }

        protected override void OnMouseMove(MouseEventArgs e)
        {
            Point middle = Middle;
            if (!caught || e.Location == middle || picture == null)
            {
                return;
            }
            // As many dots as the hand went over, and what is less than one later.
            restX += (double)(e.X - middle.X) * size.Width / Place.Width;
            restY += (double)(e.Y - middle.Y) * size.Height / Place.Height;
            int across = (int)restX, down = (int)restY;
            restX -= across;
            restY -= down;
            Cursor.Position = PointToScreen(middle);
            if (across != 0 || down != 0)
            {
                Mouse68("move " + across + " " + down);
            }
        }
    }
}
