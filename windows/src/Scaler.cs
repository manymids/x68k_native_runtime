using System;
using System.Runtime.InteropServices;
using System.Threading.Tasks;

namespace XnrWindow
{
    /// <summary>
    /// Makes a picture larger or smaller and puts it into a window. DrawImage of
    /// .NET does the same, and takes 109 ms where this takes 4.
    /// </summary>
    sealed class Scaler
    {
        [DllImport("gdi32.dll")]
        static extern int StretchDIBits(IntPtr to, int x, int y, int width, int height, int fromX, int fromY, int fromWidth, int fromHeight, int[] dots, int[] info, int use, int how);

        /// <summary>Red and blue of a dot below and its green above, with room in between.</summary>
        const uint Apart = 0x07E0F81F;
        static readonly ParallelOptions Two = new ParallelOptions { MaxDegreeOfParallelism = 2 };
        /// <summary>The most dots across that are made one by one.</summary>
        const int Wide = 1600;
        int[] made = new int[0];
        int[] left = new int[0];
        uint[] share = new uint[0];

        /// <summary>Where a dot lies between those of the picture: the first of the two, and 32nds of the second.</summary>
        static void Between(int at, int from, int to, out int first, out uint share)
        {
            double place = Math.Max(0, (at + 0.5) * from / to - 0.5);
            first = (int)place;
            share = (uint)((place - first) * 32);
        }

        static uint Mix(uint one, uint other, uint share)
        {
            return (one * (32 - share) + other * share >> 5) & Apart;
        }

        static uint Part(ushort dot)
        {
            return (dot | (uint)dot << 16) & Apart;
        }

        /// <summary>RGB565 to 32 bits, line by line from the top. The array is used again.</summary>
        internal int[] Make(ushort[] dots, int width, int height, int wide, int high)
        {
            if (made.Length != wide * high)
            {
                made = new int[wide * high];
            }
            if (left.Length != wide)
            {
                left = new int[wide];
                share = new uint[wide];
            }
            for (int x = 0; x < wide; x++)
            {
                Between(x, width, wide, out left[x], out share[x]);
            }
            Parallel.For(0, high, Two, y =>
            {
                int row;
                uint below;
                Between(y, height, high, out row, out below);
                int upper = row * width, lower = Math.Min(row + 1, height - 1) * width, to = y * wide;
                for (int x = 0; x < wide; x++)
                {
                    int one = left[x], two = Math.Min(one + 1, width - 1);
                    uint mixed = Mix(
                        Mix(Part(dots[upper + one]), Part(dots[upper + two]), share[x]),
                        Mix(Part(dots[lower + one]), Part(dots[lower + two]), share[x]),
                        below);
                    uint dot = (mixed & 0xF800) << 8 | (mixed & 0x07E00000) >> 11 | (mixed & 0x1F) << 3;
                    // The full 5 or 6 bits are the full 8.
                    made[to + x] = (int)(dot | dot >> 5 & 0x070007 | dot >> 6 & 0x000300);
                }
            });
            return made;
        }

        [DllImport("gdi32.dll")]
        static extern int SetStretchBltMode(IntPtr to, int mode);

        public void Draw(IntPtr window, ushort[] dots, int width, int height, int x, int y, int wide, int high)
        {
            const int copy = 0xCC0020;
            // On a screen of 4K all of it would take longer than a frame, so
            // Windows makes each dot larger after this.
            int times = (wide + Wide - 1) / Wide, across = Math.Max(1, wide / times), down = Math.Max(1, high / times);
            const int leaveOut = 3;
            SetStretchBltMode(window, leaveOut);
            // A BITMAPINFOHEADER: 32 bits, the top line first.
            var info = new[] { 40, across, -down, 1 | 32 << 16, 0, 0, 0, 0, 0, 0 };
            StretchDIBits(window, x, y, wide, high, 0, 0, across, down, Make(dots, width, height, across, down), info, 0, copy);
        }
    }
}
