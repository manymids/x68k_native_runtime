using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Security.Cryptography;
using System.Text;

namespace XnrWindow
{
    /// <summary>Where a game was left: files that `xnr play` writes and reads, a few for each game.</summary>
    sealed class States
    {
        public const int Places = 4;
        readonly string folder;

        public States(string all, Job job)
        {
            folder = Path.Combine(all, job.Name ?? Number(job.Arguments));
        }

        /// <summary>A name for something that is no game of the folder: the same drive and program have the same.</summary>
        static string Number(IEnumerable<string> arguments)
        {
            using (var sum = SHA256.Create())
            {
                byte[] bytes = sum.ComputeHash(Encoding.UTF8.GetBytes(string.Join("\n", arguments)));
                return "run-" + string.Concat(bytes.Take(8).Select(one => one.ToString("x2")));
            }
        }

        /// <summary>The file of a place, from 1 on.</summary>
        public string File(int place)
        {
            return Path.Combine(folder, place + ".xst");
        }

        /// <summary>The file to write, in a folder that is there.</summary>
        public string New(int place)
        {
            Directory.CreateDirectory(folder);
            return File(place);
        }

        public bool Has(int place)
        {
            return System.IO.File.Exists(File(place));
        }

        public string Name(int place)
        {
            return place + ": " + (Has(place) ? System.IO.File.GetLastWriteTime(File(place)).ToString("yyyy/MM/dd HH:mm:ss") : "空き");
        }

        /// <summary>What `xnr play` says of a state, for the player.</summary>
        public static string Words(string said)
        {
            if (said == "saved")
            {
                return "途中を保存しました";
            }
            if (said == "loaded")
            {
                return "途中から再開しました";
            }
            string[] parts = said.Split(new[] { ": " }, 3, StringSplitOptions.None);
            string what = parts[0] == "not saved" ? "途中を保存できません" : "途中から再開できません";
            string kind = parts.Length > 1 ? parts[1] : "", more = parts.Length > 2 ? parts[2] : "";
            switch (kind)
            {
                case "writing": return what + "：ゲームがファイルに書いている最中です。少し進めてからもう一度どうぞ";
                case "files": return what + "：ゲームが、あとで開き直せないファイルを開いています";
                case "damaged": return what + "：保存したファイルが壊れています";
                case "version": return what + "：別の版の XNR で保存したものです";
                case "other": return what + "：プログラム、メモリーの大きさ、フォント、ドライブのどれかが保存したときと違います";
                case "changed": return what + "：ゲームが開いていたファイルが、なくなったか変わりました";
                case "lost": return what + "：読み込みの途中で失敗したので止めました";
                default: return what + "：" + more;
            }
        }
    }
}
