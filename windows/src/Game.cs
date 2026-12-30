using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text;
using System.Threading;

namespace XnrWindow
{
    /// <summary>Something to run: how it is called, and the arguments of `xnr play`.</summary>
    sealed class Job
    {
        /// <summary>The folder of a game, or null for something else.</summary>
        public string Name;
        public string Title;
        public string Hint = "";
        public List<string> Arguments;
        /// <summary>Whether it is played with the stick at first, or else with keys and the mouse.</summary>
        public bool Stick;
    }

    /// <summary>
    /// A game that the user has put into the folder of games, as for the app of
    /// Android: the files of its disk in "disk", or an image of it as "disk.hdf",
    /// "disk.hds", "disk.xdf" or "disk.2hd", and "game.txt", which has an
    /// argument of `xnr play` on each line and the program on the last. "title.txt"
    /// may say how it is shown and how it begins.
    /// </summary>
    sealed class Game
    {
        readonly string given;
        public readonly string Name;
        public readonly string Title;
        public readonly string Hint = "";

        Game(string given)
        {
            this.given = given;
            Name = Title = Path.GetFileName(given);
            string title = Path.Combine(given, "title.txt");
            if (File.Exists(title))
            {
                string[] lines;
                try
                {
                    lines = File.ReadAllLines(title, Encoding.UTF8);
                }
                catch (IOException)
                {
                    // Another program holds it: the name of the folder will do.
                    return;
                }
                catch (UnauthorizedAccessException)
                {
                    return;
                }
                Title = lines.Length > 0 && lines[0].Trim().Length > 0 ? lines[0].Trim() : Name;
                Hint = lines.Length > 1 ? lines[1].Trim() : "";
            }
        }

        public static List<Game> All(string folder)
        {
            if (!Directory.Exists(folder))
            {
                return new List<Game>();
            }
            return Directory.GetDirectories(folder).Where(one => File.Exists(Path.Combine(one, "game.txt")))
                .Select(one => new Game(one)).OrderBy(game => game.Title, StringComparer.Ordinal).ToList();
        }

        /// <summary>
        /// The game runs on a copy of its disk in `saves`, which keeps what it
        /// saves. The files that were given stay as they are.
        /// </summary>
        public Job Job(string saves)
        {
            List<string> lines = File.ReadAllLines(Path.Combine(given, "game.txt"), Encoding.UTF8).Where(line => line.Length > 0).ToList();
            if (lines.Count == 0)
            {
                throw new IOException("game.txt にプログラムの名前がありません");
            }
            string program = lines[lines.Count - 1];
            lines.RemoveAt(lines.Count - 1);
            lines.AddRange(new[] { "--drive", Own(Disk(given), Path.Combine(saves, Name)), "--writable" });
            lines.AddRange(Font(Path.GetDirectoryName(given)));
            lines.Add(program);
            return new Job { Name = Name, Title = Title, Hint = Hint, Arguments = lines, Stick = true };
        }

        /// <summary>The user's own font when it is there, or else the one that comes with XNR.</summary>
        public static string[] Font(string games)
        {
            string font = Path.Combine(games, "cgrom.dat");
            return File.Exists(font) ? new[] { "--cgrom", font } : new[] { "--font", "compat" };
        }

        /// <summary>The folder with the disk of a game, or the image of it.</summary>
        internal static string Disk(string given)
        {
            string folder = Path.Combine(given, "disk");
            if (Directory.Exists(folder))
            {
                return folder;
            }
            string image = new[] { ".hdf", ".hds", ".xdf", ".2hd" }.Select(kind => folder + kind).FirstOrDefault(File.Exists);
            if (image == null)
            {
                throw new IOException("ゲームのフォルダーに disk も disk.hdf、disk.hds、disk.xdf、disk.2hd もありません");
            }
            return image;
        }

        /// <summary>A copy that was not finished has another name, so it is never played.</summary>
        internal static string Own(string given, string own)
        {
            string disk = Path.Combine(own, Path.GetFileName(given));
            // Another window may copy the same game.
            using (var one = new Mutex(false, "xnr-window-copy"))
            {
                try
                {
                    one.WaitOne();
                }
                catch (AbandonedMutexException)
                {
                    // That window is gone, and its copy is not finished.
                }
                try
                {
                    if (!Directory.Exists(disk) && !File.Exists(disk))
                    {
                        Directory.CreateDirectory(own);
                        string unfinished = Path.Combine(own, "unfinished");
                        if (Directory.Exists(unfinished))
                        {
                            Directory.Delete(unfinished, true);
                        }
                        File.Delete(unfinished);
                        if (File.Exists(given))
                        {
                            File.Copy(given, unfinished);
                            // Else nothing could be saved on it.
                            File.SetAttributes(unfinished, FileAttributes.Normal);
                            File.Move(unfinished, disk);
                        }
                        else
                        {
                            Copy(given, unfinished);
                            Directory.Move(unfinished, disk);
                        }
                    }
                }
                finally
                {
                    one.ReleaseMutex();
                }
            }
            return disk;
        }

        static void Copy(string from, string to)
        {
            Directory.CreateDirectory(to);
            foreach (string file in Directory.GetFiles(from))
            {
                File.Copy(file, Path.Combine(to, Path.GetFileName(file)));
            }
            foreach (string folder in Directory.GetDirectories(from))
            {
                Copy(folder, Path.Combine(to, Path.GetFileName(folder)));
            }
        }
    }
}
