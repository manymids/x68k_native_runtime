/*
 * 自己診断。数で確かめられるものを調べて、画面を1枚出してから結果を表示する。
 * 画面: 3D の箱(緑)と同じ位置のビルボード(赤)が、3 か所で重なる
 */
#include <stdio.h>
#include <x68k/iocs.h>
#include "../serenity.h"

static int failed, tested;
static char names[20][40];

static void expect(const char *name, long got, long want)
{
    tested++;
    if (got == want) return;
    if (failed < 20) sprintf(names[failed], "%.18s: %ld, not %ld", name, got, want);
    failed++;
}

static void near(const char *name, long got, long want, long within)
{
    expect(name, got - want <= within && want - got <= within ? want : got, want);
}

static unsigned short red[16 * 16];

static void frame(void)
{
    sr_begin();
    sr_camera(0, 0, 0, 0, 0, 0);
}

int main(void)
{
    int i, a;
    struct sr_object o = { 0 };

    if (sr_open(100) != SR_BAD) return 2;
    if ((i = sr_open(512)) != SR_OK) {
        printf("OPEN %d\n", i);
        return 1;
    }
    expect("open twice", sr_open(512), SR_BUSY);

    near("sin 30", sr_sin(SR_DEG(30)), 8192, 90);
    near("cos 180", sr_cos(SR_DEG(180)), -16384, 2);
    for (a = 0; a < 65536; a += 4099) {
        int back = sr_angle(sr_sin(a) * 9, sr_cos(a) * 9) - a;
        near("angle", (short)back, 0, 130);
    }
    for (i = a = 0; i < 1000; i++) {
        int n = sr_random(10);
        if (n < 0 || n > 9) a++;
    }
    expect("random", a, 0);

    /* 立体の誤りを断る */
    expect("too many", sr_model_begin(1025, 1), SR_BAD);
    sr_model_begin(8, 6);
    sr_box(-10, -10, -10, 10, 10, 10, SR_RGB(0, 31, 0), SR_RGB(0, 31, 0));
    expect("box", sr_model_end(0, 0), SR_OK);
    sr_model_begin(8, 5); /* 面が足りない */
    sr_box(0, 0, 0, 1, 1, 1, 0, 0);
    expect("short of faces", sr_model_end(1, 0), SR_BAD);
    sr_model_begin(100, 200); /* 余らせてもよい */
    sr_ball(0, 0, 0, 30, 8, SR_RGB(31, 31, 31), SR_RGB(9, 9, 9));
    expect("spare room", sr_model_end(1, 0), SR_OK);
    expect("bad id", sr_draw(2, 0, 0, SR_FIX(100), 0), SR_BAD);
    expect("bad model id", sr_model_end(128, 0), SR_BAD);

    /* 視野の外を省く。far の外も省く */
    frame();
    sr_draw(0, 0, 0, SR_FIX(200), 0);
    sr_draw(0, 0, 0, SR_FIX(-200), 0);
    sr_draw(0, SR_FIX(600), 0, SR_FIX(200), 0);
    sr_draw(0, 0, SR_FIX(-600), SR_FIX(200), 0);
    sr_end();
    expect("drawn", sr_stats.models, 1);
    expect("culled", sr_stats.culled, 3);
    sr_fog(0, 100, 500);
    frame();
    sr_draw(0, 0, 0, SR_FIX(600), 0);
    sr_end();
    expect("beyond fog", sr_stats.culled, 1);
    sr_fog(0, 0, 0);
    frame();
    for (i = 0; i < 256; i++) sr_draw(0, 0, 0, SR_FIX(200), 0);
    expect("257th object", sr_draw(0, 0, 0, SR_FIX(200), 0), SR_FULL);
    sr_end();

    /* 多角形の数。箱は正面だけが見える。次のコマで数が出る */
    frame();
    sr_draw(0, 0, 0, SR_FIX(200), 0);
    sr_end();
    frame();
    sr_end();
    expect("front face only", sr_stats.polygons, 1);
    frame();
    o.z = SR_FIX(200);
    o.pitch = SR_DEG(45); /* 行列の道 */
    sr_draw_object(0, &o);
    sr_end();
    frame();
    sr_end();
    expect("tilted", sr_stats.polygons, 2);

    /* 点の変換。中央、右上、視点の後ろ。遠い原点でも同じ */
    {
        struct sr_point p[3] = { { 0, 0, SR_FIX(384) }, { SR_FIX(100), SR_FIX(-50), SR_FIX(384) }, { 0, 0, SR_FIX(-9) } };
        struct sr_dot d[3];
        static const short box_x[4] = { 10, 20, 20, 10 }, box_y[4] = { 10, 10, 20, 20 };
        long m[3][3];

        frame();
        sr_project(p, d, 3);
        near("project x", d[0].x, 256, 1);
        near("project right", d[1].x, 356, 1);
        near("project up", d[1].y, 206, 1);
        near("project depth", d[0].depth, 4 * 65536L / 384, 2);
        expect("project behind", d[2].depth, 0);
        o.pitch = 0;
        near("visible", sr_visible(0, &o), 200, 1);
        o.z = SR_FIX(-200);
        expect("hidden", sr_visible(0, &o), SR_HIDDEN);
        sr_rotation(m, SR_DEG(90), 0, 0); /* 右を向くと、前は +X */
        near("rotation", m[0][2], 16384, 2);
        for (i = 0; i < 16; i++) sr_shape(box_x, box_y, 1, 255, 0);
        expect("17th back shape", sr_shape(box_x, box_y, 1, 255, 0), SR_FULL);
        expect("front shape", sr_shape(box_x, box_y, 1, 99, 500), SR_OK);
        sr_end();
        frame();
        sr_end();
        expect("shapes", sr_stats.polygons, 17);
    }

    /* スプライトは 256 枚まで。あふれた分は数える。画面の外は数えない */
    for (i = 0; i < 256; i++) red[i] = SR_RGB(31, 0, 0);
    expect("font id", sr_image(40, 16, 16, red), SR_BAD);
    expect("image", sr_image(1, 16, 16, red), SR_OK);
    expect("no image", sr_sprite(2, 0, 0), SR_BAD);
    expect("glow", sr_image_glow(2, 32, SR_RGB(31, 31, 31)), SR_OK);
    frame();
    sr_sprite(1, -500, 0);
    for (i = 0; i < 256; i++) sr_sprite(1, 100, 100);
    expect("257th sprite", sr_sprite(1, 100, 100), SR_FULL);
    sr_end();
    expect("sprites", sr_stats.sprites, 256);
    expect("dropped", sr_stats.dropped, 1);

    /* まとめて描く。2枚は画面の外で、絵のない番号は飛ばす */
    {
        static struct sr_item many[300];
        for (i = 0; i < 300; i++) many[i].x = many[i].y = i % 200, many[i].image = 1;
        many[0].x = -500, many[1].y = 900, many[2].image = 9, many[3].x = -5;
        frame();
        expect("batch", sr_sprites(many, 20, 0), 17);
        expect("batch full", sr_sprites(many + 4, 290, 0), 256 - 17);
        sr_end();
        expect("batch sprites", sr_stats.sprites, 256);
        expect("batch dropped", sr_stats.dropped, 290 - (256 - 17));
    }

    /* 球の後ろだけを隠す */
    frame();
    sr_hide_behind(0, 0, SR_FIX(200), 30);
    sr_billboard(1, 0, 0, SR_FIX(300), SR_FIX(5), 255, 0);          /* 隠れる */
    sr_billboard(1, 0, 0, SR_FIX(100), SR_FIX(5), 255, 0);          /* 手前 */
    sr_billboard(1, SR_FIX(100), 0, SR_FIX(300), SR_FIX(5), 255, 0); /* 横 */
    sr_billboard(1, 0, 0, SR_FIX(-50), SR_FIX(5), 255, 0);          /* 後ろ */
    sr_end();
    expect("hide", sr_stats.sprites, 2);

    /* 遠い世界でもあふれないことも兼ねて、原点から離れた所で重ねる */
    for (i = 0; i < 90; i++) {
        long far = SR_FIX(25000);
        sr_begin();
        sr_camera(far, 0, far, SR_DEG(30), SR_DEG(10), SR_DEG(20));
        for (a = -1; a <= 1; a++) {
            long x = far + SR_FIX(100 + a * 45), y = SR_FIX(-35), z = far + SR_FIX(173 - a * 26);
            sr_draw(0, x, y, z, SR_DEG(30));
            sr_billboard(1, x, y, z, SR_FIX(8), 255, 0);
        }
        sr_end();
    }
    sr_close();
    expect("closed", sr_open(256), SR_OK); /* もう一度開ける */
    sr_close();
    expect("sprites only", sr_open_sprites(256), SR_OK);
    sr_model_begin(8, 6);
    sr_box(0, 0, 0, 1, 1, 1, 0, 0);
    expect("no solids", sr_model_end(0, 0), SR_BAD);
    expect("image again", sr_image(1, 16, 16, red), SR_OK);
    sr_begin();
    expect("sprite only", sr_sprite(1, 50, 50), SR_OK);
    sr_end();
    sr_close();

    for (i = 0; i < failed && i < 20; i++) printf("NG %s\n", names[i]);
    printf("CHECK %d OF %d PASSED\n", tested - failed, tested);
    return failed != 0;
}
