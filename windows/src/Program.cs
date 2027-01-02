using System;
using System.IO;
using System.Linq;
using System.Runtime.Versioning;
using System.Windows.Forms;

// Without this Windows takes it for an old program, whose menus a screen reader does not see.
[assembly: TargetFramework(".NETFramework,Version=v4.8")]

namespace XnrWindow
{
    static class Program
    {
        const string Usage = "xnr-window.exe [--games FOLDER] [--volume 0-100] [--memory 1-12] [--clock 10-100] [--cpu 68000|68ec030|68ec030+fpu|68030|68040|68060|060turbo] [--ext sylvia,olivia,mercury] [--midi NAME|none] [--record FILE.wav] [--play GAME | --run ARGUMENTS OF xnr play...]";

        [STAThread]
        static int Main(string[] words)
        {
            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            Options options = Read(words);
            if (options == null)
            {
                MessageBox.Show(Usage, "XNR");
                return 2;
            }
            Application.Run(new Window(options));
            return 0;
        }

        internal static Options Read(string[] words)
        {
            var options = new Options { Games = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "games") };
            for (int at = 0; at < words.Length; at += 2)
            {
                if (words[at] == "--run" && at + 1 < words.Length)
                {
                    options.Run = words.Skip(at + 1).ToList();
                    return options;
                }
                string value = at + 1 < words.Length ? words[at + 1] : null;
                if (value == null)
                {
                    return null;
                }
                switch (words[at])
                {
                    case "--games":
                        options.Games = Path.GetFullPath(value);
                        break;
                    case "--record":
                        options.Record = Path.GetFullPath(value);
                        break;
                    case "--play":
                        options.Play = value;
                        break;
                    case "--midi":
                        options.Midi = value;
                        break;
                    case "--volume":
                        if (!int.TryParse(value, out options.Volume) || options.Volume < 0 || options.Volume > 100)
                        {
                            return null;
                        }
                        break;
                    case "--memory":
                        options.Memory = Memory.Read(value);
                        if (options.Memory == 0)
                        {
                            return null;
                        }
                        break;
                    case "--cpu":
                        options.Cpu = Processor.Read(value);
                        if (options.Cpu == null)
                        {
                            return null;
                        }
                        break;
                    case "--ext":
                        options.Ext = Processor.ReadEngines(value);
                        if (options.Ext == null)
                        {
                            return null;
                        }
                        break;
                    case "--clock":
                        options.Clock = Clock.Read(value);
                        if (options.Clock == 0)
                        {
                            return null;
                        }
                        break;
                    default:
                        return null;
                }
            }
            return options;
        }
    }
}
