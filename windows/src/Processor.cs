using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;

namespace XnrWindow
{
    /// <summary>The processor of the guest and what is added to the machine (the engines of X68030 Serenity and the Mercury Unit), which the user has chosen for all runs to come.</summary>
    static class Processor
    {
        public const string Default = "68000";
        /// <summary>What `--cpu` has.</summary>
        public static readonly string[] Models = { "68000", "68ec030", "68ec030+fpu", "68030", "68040", "68060", "060turbo" };
        /// <summary>What `--ext` has.</summary>
        public static readonly string[] Engines = { "sylvia", "olivia", "mercury" };

        /// <summary>A model, or null for what is none.</summary>
        public static string Read(string text)
        {
            return Models.FirstOrDefault(one => string.Equals(one, text.Trim(), StringComparison.OrdinalIgnoreCase));
        }

        /// <summary>The engines named, apart by commas, or null when a name is none of them. "" is none.</summary>
        public static string ReadEngines(string text)
        {
            List<string> names = text.Split(',').Select(one => one.Trim().ToLowerInvariant()).Where(one => one.Length > 0).ToList();
            return names.All(Engines.Contains) ? string.Join(",", Engines.Where(names.Contains)) : null;
        }

        /// <summary>The engines with one of them switched on or off.</summary>
        public static string Switch(string engines, string name, bool on)
        {
            return string.Join(",", Engines.Where(one => one == name ? on : engines.Split(',').Contains(one)));
        }

        /// <summary>The model kept in a file, or the 68000 when there is none.</summary>
        public static string Kept(string file)
        {
            return Read(Text(file)) ?? Default;
        }

        /// <summary>The engines kept in a file, or none.</summary>
        public static string KeptEngines(string file)
        {
            return ReadEngines(Text(file)) ?? "";
        }

        static string Text(string file)
        {
            try
            {
                return File.ReadAllText(file);
            }
            catch (IOException)
            {
                // Nobody has chosen yet.
                return "";
            }
            catch (UnauthorizedAccessException)
            {
                return "";
            }
        }

        /// <summary>The arguments of `xnr play` with the processor and the engines, unless they have their own.</summary>
        public static IEnumerable<string> With(string model, string engines, IEnumerable<string> arguments)
        {
            List<string> list = arguments.ToList();
            var first = new List<string>();
            if (model != Default && !list.Contains("--cpu"))
            {
                first.AddRange(new[] { "--cpu", model });
            }
            if (engines.Length > 0 && !list.Contains("--ext"))
            {
                first.AddRange(new[] { "--ext", engines });
            }
            return first.Concat(list);
        }
    }
}
