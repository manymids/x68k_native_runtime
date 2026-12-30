package xnr.app;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.os.SystemClock;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.webkit.WebView;
import android.widget.ArrayAdapter;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.TextView;
import java.io.IOException;
import java.util.ArrayList;
import java.util.List;

/** The games on the device, one of which is played, and above them the size of the memory. */
public final class ChooseActivity extends Activity {
    @Override
    protected void onResume() {
        super.onResume();
        List<Game> games = Game.all(this);
        if (games.isEmpty()) {
            TextView note = new TextView(this);
            note.setGravity(Gravity.CENTER);
            note.setText("ゲームがありません。\n次の場所に置いてください。\n" + Game.folder(this));
            Button licenses = new Button(this);
            licenses.setText("ライセンス");
            licenses.setOnClickListener(view -> chooseLicense());
            LinearLayout both = new LinearLayout(this);
            both.setOrientation(LinearLayout.VERTICAL);
            both.setGravity(Gravity.CENTER);
            both.addView(note);
            both.addView(licenses, ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            setContentView(both);
            return;
        }
        ListView list = new ListView(this);
        View memory = getLayoutInflater().inflate(android.R.layout.simple_list_item_2, list, false);
        ((TextView) memory.findViewById(android.R.id.text1)).setText("メモリー: " + Memory.chosen(this) + " MB");
        ((TextView) memory.findViewById(android.R.id.text2)).setText("ここを押すと変えられます。次に始めるゲームから変わります。");
        list.addHeaderView(memory);
        TextView licenses = (TextView) getLayoutInflater().inflate(android.R.layout.simple_list_item_1, list, false);
        licenses.setText("ライセンス");
        list.addFooterView(licenses);
        list.setAdapter(new ArrayAdapter<Game>(this, android.R.layout.simple_list_item_2, android.R.id.text1, games) {
            @Override
            public View getView(int place, View old, ViewGroup parent) {
                View row = super.getView(place, old, parent);
                Title title = getItem(place).title;
                ((TextView) row.findViewById(android.R.id.text1)).setText(title.name);
                ((TextView) row.findViewById(android.R.id.text2)).setText(title.hint);
                return row;
            }
        });
        list.setOnItemClickListener((parent, view, place, id) -> {
            if (view == licenses) {
                chooseLicense();
                return;
            }
            Game game = (Game) parent.getItemAtPosition(place);
            if (game == null) {
                chooseMemory((TextView) memory.findViewById(android.R.id.text1));
                return;
            }
            startActivity(new Intent(this, PlayActivity.class).putExtra("game", game.name)
                    .putExtra("chosen", SystemClock.elapsedRealtime()));
        });
        setContentView(list);
    }

    private void chooseMemory(TextView shown) {
        String[] names = new String[Memory.SIZES.length];
        int now = -1;
        for (int at = 0; at < names.length; at++) {
            names[at] = Memory.SIZES[at] + " MB";
            if (Memory.SIZES[at] == Memory.chosen(this)) {
                now = at;
            }
        }
        new AlertDialog.Builder(this)
                .setTitle("X68000 のメモリー")
                .setSingleChoiceItems(names, now, (dialog, at) -> {
                    Memory.choose(this, Memory.SIZES[at]);
                    shown.setText("メモリー: " + names[at]);
                    dialog.dismiss();
                })
                .setNegativeButton("やめる", null)
                .show();
    }

    /** The texts that tools/dist.py puts into the app. One made for tests alone has none. */
    private void chooseLicense() {
        List<String> found = new ArrayList<>();
        try {
            find("licenses", found);
        } catch (IOException none) {
            found.clear();
        }
        String[] names = found.toArray(new String[0]);
        AlertDialog.Builder dialog = new AlertDialog.Builder(this).setTitle("ライセンス").setNegativeButton("閉じる", null);
        if (names.length == 0) {
            dialog.setMessage("試験用のアプリなので、許諾文が入っていません。").show();
            return;
        }
        dialog.setItems(names, (from, at) -> {
            WebView page = new WebView(this);
            page.getSettings().setDefaultTextEncodingName("utf-8");
            page.loadUrl("file:///android_asset/licenses/" + names[at]);
            new AlertDialog.Builder(this).setTitle(names[at]).setView(page).setNegativeButton("閉じる", null).show();
        }).show();
    }

    /** The files below a folder of the app, without the name of the first folder. */
    private void find(String folder, List<String> found) throws IOException {
        for (String name : getAssets().list(folder)) {
            String path = folder + "/" + name;
            if (getAssets().list(path).length > 0) {
                find(path, found);
            } else {
                found.add(path.substring("licenses/".length()));
            }
        }
    }
}
