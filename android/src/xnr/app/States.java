package xnr.app;

import java.io.File;
import java.text.SimpleDateFormat;
import java.util.Date;
import java.util.Locale;

/** Where a game was left: two files that `xnr play` writes and reads. */
final class States {
    /** What the player kept. */
    final File kept;
    /** What was written when the player went to another app. */
    final File left;

    States(File folder) {
        kept = new File(folder, "kept.xst");
        left = new File(folder, "left.xst");
    }

    static String when(File state) {
        return new SimpleDateFormat("M月d日 H:mm", Locale.JAPAN).format(new Date(state.lastModified()));
    }

    /** What `xnr play` says of a state, for the player. */
    static String words(String said) {
        if (said.equals("saved")) {
            return "途中を保存しました";
        }
        if (said.equals("loaded")) {
            return "途中から始めました";
        }
        String[] parts = said.split(": ", 3);
        String what = parts[0].equals("not saved") ? "途中を保存できません。\n" : "途中から始められません。\n";
        switch (parts.length > 1 ? parts[1] : "") {
            case "writing":
                return what + "ゲームがファイルに書いている最中です。少し進めてからもう一度どうぞ。";
            case "files":
                return what + "ゲームが、あとで開き直せないファイルを開いています。";
            case "damaged":
                return what + "保存したファイルが壊れています。";
            case "version":
                return what + "別の版のアプリで保存したものです。";
            case "other":
                return what + "プログラム、メモリーの大きさ、フォントのどれかが保存したときと違います。";
            case "changed":
                return what + "ゲームが開いていたファイルが、なくなったか変わりました。";
            case "lost":
                return what + "読み込みの途中で失敗したので止めました。";
            default:
                return what + (parts.length > 2 ? parts[2] : "");
        }
    }
}
