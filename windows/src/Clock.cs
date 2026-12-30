using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;

namespace XnrWindow
{
    /// <summary>The CPU clock of the guest in MHz (10..=100), persisted across runs.</summary>
    static class Clock
    {
        public const int Default = 10;
        public const int Min = 10;
        public const int Max = 100;
        /// <summary>Presets matching Goose's Clock menu up to 100 MHz.</summary>
        public static readonly int[] Presets = { 10, 16, 25, 33, 50, 66, 75, 100 };

        /// <summary>A frequency in MHz, or 0 when out of range.</summary>
        public static int Read(string text)
        {
            int mhz;
            return int.TryParse(text.Trim(), out mhz) && mhz >= Min && mhz <= Max ? mhz : 0;
        }

        /// <summary>The clock kept in a file, or 10 MHz when there is none.</summary>
        public static int Kept(string file)
        {
            int mhz = 0;
            try
            {
                mhz = Read(File.ReadAllText(file));
            }
            catch (IOException)
            {
            }
            catch (UnauthorizedAccessException)
            {
            }
            return mhz == 0 ? Default : mhz;
        }

        /// <summary>The arguments of `xnr play` with `--clock`, unless they already have one.</summary>
        public static IEnumerable<string> With(int mhz, IEnumerable<string> arguments)
        {
            List<string> list = arguments.ToList();
            return list.Contains("--clock") ? list : new[] { "--clock", mhz.ToString() }.Concat(list);
        }
    }
}
