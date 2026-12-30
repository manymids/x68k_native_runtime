package xnr.app;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.content.IntentFilter;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.graphics.Rect;
import android.hardware.input.InputManager;
import android.media.AudioManager;
import android.os.BatteryManager;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.util.Log;
import android.view.InputDevice;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.View;
import android.view.WindowManager;
import java.io.File;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.util.ArrayList;
import java.util.List;

/** Shows the picture of a game and has the pad. */
public final class PlayActivity extends Activity implements Runtime.Host, SurfaceHolder.Callback,
        InputManager.InputDeviceListener {
    private SurfaceView view;
    private Pad pad;
    /** Set and used by the main thread alone. */
    private Runtime runtime;
    private boolean paused;
    private boolean closed;
    private Speaker speaker;
    /** Null when there is none. */
    private Instrument instrument;
    private Record record;
    private String name;
    private AlertDialog asking;
    private States states;
    /** The player waits for the state to be written, and leaves then. */
    private boolean leaving;
    private final Handler minutes = new Handler(Looper.getMainLooper());

    private final Newest newest = new Newest();

    /** Guards the four below: the pictures are drawn on a thread of their own. */
    private final Object lock = new Object();
    private Bitmap picture;
    private boolean surface;
    private final Rect place = new Rect();
    private final Paint smooth = new Paint(Paint.FILTER_BITMAP_FLAG);

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        setVolumeControlStream(AudioManager.STREAM_MUSIC);
        pad = new Pad(line -> {
            if (runtime != null) {
                runtime.say(line);
            }
        });
        view = new SurfaceView(this);
        view.getHolder().addCallback(this);
        view.setOnTouchListener((touched, event) -> touch(event));
        setContentView(view);
        getSystemService(InputManager.class).registerInputDeviceListener(this, null);
        record = new Record(getExternalFilesDir(null));
        name = String.valueOf(getIntent().getStringExtra("game"));
        Game game = Game.named(this, name);
        if (game == null) {
            finish();
            return;
        }
        states = game.states();
        if (state != null) {
            // Android ended the app behind another one, and the game with it.
            told(name + " was lost behind another app");
            new AlertDialog.Builder(this)
                    .setMessage(game.title.name + " は、ほかのアプリを使っている間に Android が終わらせました。"
                            + (states.left.isFile() ? "" : "\nゲームの中でセーブしたデータは残っています。"))
                    .setPositiveButton(states.left.isFile() || states.kept.isFile() ? "続ける" : "最初から始める", (dialog, which) -> choose(game))
                    .setNegativeButton("一覧に戻る", (dialog, which) -> finish())
                    .setCancelable(false)
                    .show();
            return;
        }
        choose(game);
    }

    /** From where to play, when there is more than the start. */
    private void choose(Game game) {
        List<String> names = new ArrayList<>();
        List<File> from = new ArrayList<>();
        if (states.left.isFile()) {
            names.add("前に離れた所から（" + States.when(states.left) + "）");
            from.add(states.left);
        }
        if (states.kept.isFile()) {
            names.add("保存した途中から（" + States.when(states.kept) + "）");
            from.add(states.kept);
        }
        if (from.isEmpty()) {
            begin(game, null);
            return;
        }
        names.add("最初から");
        from.add(null);
        new AlertDialog.Builder(this)
                .setTitle(game.title.name)
                .setItems(names.toArray(new String[0]), (dialog, which) -> begin(game, from.get(which)))
                .setOnCancelListener(dialog -> finish())
                .show();
    }

    private void begin(Game game, File from) {
        speaker = new Speaker(this::told);
        instrument = Instrument.find(this, this::told);
        told(name + " begins, " + battery());
        new Thread(this::drawAll, "xnr-draw").start();
        new Thread(() -> start(game, from), "xnr-start").start();
    }

    /** The first start copies the disk, so this is not for the main thread. */
    private void start(Game game, File from) {
        try {
            List<String> command = game.command(this, from, instrument != null);
            runOnUiThread(() -> {
                if (closed) {
                    return;
                }
                try {
                    runtime = new Runtime(command, getFilesDir(), this);
                    if (paused) {
                        runtime.say("pause");
                    }
                } catch (IOException failed) {
                    ended(failed.toString());
                }
            });
        } catch (IOException failed) {
            ended(failed.toString());
        }
    }

    /** What the battery is like now. */
    private String battery() {
        Intent now = registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
        if (now == null) {
            return "no battery";
        }
        int level = now.getIntExtra(BatteryManager.EXTRA_LEVEL, 0) * 100 / now.getIntExtra(BatteryManager.EXTRA_SCALE, 100);
        return "battery " + level + " %, " + now.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, 0) / 10.0 + " degrees"
                + (now.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) == 0 ? "" : ", plugged in");
    }

    private void told(String line) {
        Log.i("xnr", line);
        record.add(line);
    }

    private void minute() {
        if (runtime != null) {
            told(name + " goes on, " + battery());
        }
        minutes.postDelayed(this::minute, 60_000);
    }

    @Override
    public void said(String line) {
        told(line);
    }

    /** The first press only asks: a finger comes there easily. The game waits meanwhile. */
    @Override
    public void onBackPressed() {
        if (runtime == null) {
            finish();
            return;
        }
        stopHands();
        asking = new AlertDialog.Builder(this)
                .setTitle("ゲームをやめますか？")
                .setItems(new String[] {"続ける", "途中を保存してやめる", "保存しないでやめる"}, (dialog, which) -> {
                    if (which == 1) {
                        leaving = true;
                        runtime.say("save " + states.kept.getPath());
                    } else if (which == 2) {
                        states.left.delete();
                        finish();
                    }
                })
                .setOnDismissListener(dialog -> {
                    asking = null;
                    goOn();
                })
                .show();
    }

    private void stopHands() {
        synchronized (lock) {
            pad.release();
        }
        if (runtime != null) {
            runtime.say("pause");
        }
        rest(true);
    }

    /** Unless something else still holds it. */
    private void goOn() {
        if (runtime != null && !paused && asking == null && !leaving && !isFinishing()) {
            runtime.say("resume");
            rest(false);
        }
    }

    private void rest(boolean rests) {
        if (instrument != null) {
            instrument.rest(rests);
        }
    }

    @Override
    public void kept(String said) {
        told("the state: " + said);
        runOnUiThread(() -> {
            if (closed || isFinishing()) {
                return;
            }
            boolean left = leaving;
            leaving = false;
            if (left && said.equals("saved")) {
                // Where the player left is what was kept.
                states.left.delete();
                finish();
            } else if (left || said.startsWith("not loaded")) {
                stopHands();
                asking = new AlertDialog.Builder(this)
                        .setMessage(States.words(said))
                        .setPositiveButton("続ける", null)
                        .setOnDismissListener(dialog -> {
                            asking = null;
                            goOn();
                        })
                        .show();
            }
        });
    }

    private boolean touch(MotionEvent event) {
        synchronized (lock) {
            if (pad.touch(event, view.getWidth())) {
                newest.again();
            }
        }
        return true;
    }

    /** A game pad, by cable or by radio. Its buttons would else be those of the system, BACK among them. */
    @Override
    public boolean dispatchKeyEvent(KeyEvent event) {
        boolean ofPad = event.isFromSource(InputDevice.SOURCE_GAMEPAD) || event.isFromSource(InputDevice.SOURCE_JOYSTICK);
        if (!ofPad || !listens() || event.getKeyCode() == KeyEvent.KEYCODE_BACK) {
            return super.dispatchKeyEvent(event);
        }
        synchronized (lock) {
            boolean known = pad.button(event.getDeviceId(), event.getKeyCode(), event.getAction() == KeyEvent.ACTION_DOWN);
            newest.again();
            return known || super.dispatchKeyEvent(event);
        }
    }

    @Override
    public boolean dispatchGenericMotionEvent(MotionEvent event) {
        if (!event.isFromSource(InputDevice.SOURCE_JOYSTICK) || event.getActionMasked() != MotionEvent.ACTION_MOVE || !listens()) {
            return super.dispatchGenericMotionEvent(event);
        }
        synchronized (lock) {
            pad.axes(event.getDeviceId(), event.getAxisValue(MotionEvent.AXIS_X), event.getAxisValue(MotionEvent.AXIS_Y),
                    event.getAxisValue(MotionEvent.AXIS_HAT_X), event.getAxisValue(MotionEvent.AXIS_HAT_Y),
                    Math.max(event.getAxisValue(MotionEvent.AXIS_LTRIGGER), event.getAxisValue(MotionEvent.AXIS_BRAKE)),
                    Math.max(event.getAxisValue(MotionEvent.AXIS_RTRIGGER), event.getAxisValue(MotionEvent.AXIS_GAS)));
            newest.again();
        }
        return true;
    }

    private boolean listens() {
        return runtime != null && !paused && asking == null && !leaving;
    }

    @Override
    public void onInputDeviceAdded(int device) {
    }

    @Override
    public void onInputDeviceChanged(int device) {
    }

    @Override
    public void onInputDeviceRemoved(int device) {
        synchronized (lock) {
            pad.gone(device);
            newest.again();
        }
    }

    @Override
    public void picture(int width, int height, ByteBuffer dots) {
        newest.put(width, height, dots);
    }

    private void drawAll() {
        long longest = 0;
        int drawn = 0;
        int alone = 0;
        boolean blank = true;
        try {
            for (Newest.Picture next = newest.take(); next != null; next = newest.take()) {
                if (next == Newest.SAME) {
                    synchronized (lock) {
                        draw();
                    }
                    alone++;
                    continue;
                }
                long began = System.nanoTime();
                synchronized (lock) {
                    if (picture == null || picture.getWidth() != next.width || picture.getHeight() != next.height) {
                        picture = Bitmap.createBitmap(next.width, next.height, Bitmap.Config.RGB_565);
                    }
                    picture.copyPixelsFromBuffer(next.dots);
                    draw();
                }
                longest = Math.max(longest, System.nanoTime() - began);
                drawn++;
                if (drawn == 1) {
                    told("the first picture" + sinceChosen());
                }
                if (blank && Newest.hasMore(next.dots)) {
                    blank = false;
                    told("the first picture of more than one colour" + sinceChosen());
                }
            }
        } catch (InterruptedException stopped) {
            Log.i("xnr", "the drawing was stopped");
        }
        told("drawing: " + drawn + " pictures, " + newest.skipped() + " passed over, the longest "
                + longest / 1_000_000 + " ms, the pad alone " + alone + " times");
    }

    /** How long it took from the list to here. */
    private String sinceChosen() {
        long chosen = getIntent().getLongExtra("chosen", 0);
        return chosen == 0 ? "" : ", " + (SystemClock.elapsedRealtime() - chosen) + " ms after it was chosen";
    }

    @Override
    public void sound(byte[] samples, int length) {
        speaker.sound(samples, length);
    }

    @Override
    public void midi(byte[] records, int length) {
        instrument.put(records, length);
    }

    /** With the lock held. */
    private void draw() {
        if (!surface) {
            return;
        }
        Canvas canvas = view.getHolder().lockHardwareCanvas();
        if (canvas == null) {
            return;
        }
        try {
            canvas.drawColor(Color.BLACK);
            if (picture != null) {
                canvas.drawBitmap(picture, null, place, smooth);
            }
            pad.draw(canvas);
        } finally {
            view.getHolder().unlockCanvasAndPost(canvas);
        }
    }

    @Override
    public void ended(String why) {
        told(name + " stopped: " + why);
        runOnUiThread(() -> {
            if (!closed && !isFinishing()) {
                if (asking != null) {
                    asking.dismiss();
                }
                new AlertDialog.Builder(this).setMessage(why).setOnDismissListener(dialog -> finish()).show();
            }
        });
    }

    @Override
    public void surfaceCreated(SurfaceHolder holder) {
    }

    @Override
    public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
        synchronized (lock) {
            // The screen of an X68000 is 4 by 3, whatever its dots are.
            int wide = Math.min(width, height * 4 / 3);
            int high = wide * 3 / 4;
            place.set((width - wide) / 2, (height - high) / 2, (width + wide) / 2, (height + high) / 2);
            pad.resize(width, height);
            surface = true;
            draw();
        }
    }

    @Override
    public void surfaceDestroyed(SurfaceHolder holder) {
        synchronized (lock) {
            surface = false;
        }
    }

    @Override
    public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (focused) {
            view.setSystemUiVisibility(View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY | View.SYSTEM_UI_FLAG_FULLSCREEN
                    | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                    | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
        }
    }

    @Override
    protected void onPause() {
        super.onPause();
        paused = true;
        minutes.removeCallbacksAndMessages(null);
        stopHands();
        if (runtime != null && !isFinishing()) {
            // Android may end the app from now on.
            runtime.say("save " + states.left.getPath());
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        paused = false;
        minutes.postDelayed(this::minute, 60_000);
        goOn();
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        closed = true;
        getSystemService(InputManager.class).unregisterInputDeviceListener(this);
        newest.close();
        if (speaker != null) {
            speaker.close();
            if (instrument != null) {
                instrument.close();
            }
            told(name + " ends, " + battery());
        }
        if (runtime != null) {
            runtime.stop();
        }
    }
}
