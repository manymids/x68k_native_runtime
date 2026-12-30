using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;

namespace XnrWindow
{
    /// <summary>The main memory of the guest in MB, which the user has chosen for all runs to come.</summary>
    static class Memory
    {
        public const int Most = 12;
        /// <summary>What the menu offers. `--memory` takes the ones between, too.</summary>
        public static readonly int[] Sizes = { 1, 2, 4, 6, 8, 10, 12 };

        /// <summary>A size, or 0 for what is none.</summary>
        public static int Read(string text)
        {
            int size;
            return int.TryParse(text.Trim(), out size) && size >= 1 && size <= Most ? size : 0;
        }

        /// <summary>The size kept in a file, or the most when there is none.</summary>
        public static int Kept(string file)
        {
            int size = 0;
            try
            {
                size = Read(File.ReadAllText(file));
            }
            catch (IOException)
            {
                // Nobody has chosen yet.
            }
            catch (UnauthorizedAccessException)
            {
            }
            return size == 0 ? Most : size;
        }

        /// <summary>The arguments of `xnr play` with the size, unless they have one of their own.</summary>
        public static IEnumerable<string> With(int size, List<string> arguments)
        {
            return arguments.Contains("--memory") ? arguments : new[] { "--memory", size.ToString() }.Concat(arguments);
        }
    }
}
