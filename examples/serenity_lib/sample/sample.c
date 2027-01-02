/*
 * ライブラリのサンプル: 灯台のある島と、まわりを飛ぶ光
 *   左右: 視点を回す   上下: 高さ   ESC: 終了
 */
#include <stdio.h>
#include <x68k/iocs.h>
#include "../serenity.h"

enum { SEA, ISLAND, TOWER, BOAT, CLOUD };
enum { WARM = 1, COOL };
#define HAZE SR_RGB(23, 22, 25)

static void make_models(void)
{
    static const short island[][5] = {
        /* z, x, y, 横, 縦 */
        { -120, 0, 12, 30, 12 }, { -70, 0, 10, 95, 30 }, { 0, 0, 8, 130, 44 }, { 70, 0, 10, 90, 28 }, { 125, 0, 12, 25, 10 } };
    static const short hull[][5] = {
        { -34, 0, -2, 8, 7 }, { -10, 0, -2, 11, 8 }, { 18, 0, -3, 9, 9 }, { 40, 0, -6, 1, 3 } };
    int i;

    sr_model_begin(17 * 17, 16 * 16);
    sr_floor(1600, 16, SR_RGB(3, 10, 17), SR_RGB(4, 12, 19));
    sr_model_end(SEA, 0);

    sr_model_begin(200, 200);
    sr_loft(island, 5, 12, SR_RGB(10, 17, 6), SR_RGB(20, 17, 11));
    for (i = 0; i < 5; i++) /* 小屋 */
        sr_box(-80 + i * 32, -50, 18 + i % 2 * 14, -62 + i * 32, -20, 36 + i % 2 * 14,
               SR_RGB(26, 25, 22), SR_RGB(20, 8, 6));
    sr_model_end(ISLAND, 0);

    sr_model_begin(120, 80);
    for (i = 0; i < 6; i++) /* 赤と白のしま */
        sr_box(-13 + i, -16 * i - 50, -13 + i, 13 - i, -16 * i - 32, 13 - i,
               i & 1 ? SR_RGB(27, 6, 5) : SR_RGB(30, 30, 28), SR_RGB(20, 20, 20));
    sr_box(-9, -154, -9, 9, -146, 9, SR_RGB(8, 8, 10), SR_RGB(25, 6, 5));
    sr_model_end(TOWER, 0);

    sr_model_begin(64, 60);
    sr_loft(hull, 4, 8, SR_RGB(25, 20, 13), SR_RGB(12, 6, 4));
    sr_box(-5, -24, -20, 5, -8, 0, SR_RGB(29, 29, 27), SR_RGB(8, 14, 22));
    sr_model_end(BOAT, 0);

    sr_model_begin(200, 200);
    sr_ball(0, 0, 0, 40, 10, SR_RGB(31, 31, 31), SR_RGB(31, 31, 31));
    sr_ball(44, 8, 6, 28, 10, SR_RGB(31, 31, 31), SR_RGB(31, 31, 31));
    sr_model_end(CLOUD, 0);

    sr_image_glow(WARM, 32, SR_RGB(31, 22, 8));
    sr_image_glow(COOL, 32, SR_RGB(8, 20, 31));
}

int main(void)
{
    int t, i, yaw = 0, pitch = SR_DEG(-10);
    int result = sr_open(512);

    if (result != SR_OK) {
        printf("serenity: %s\n", result == SR_NO_ENGINE ? "--ext sylvia,olivia is needed" : "cannot start");
        return 1;
    }
    make_models();
    sr_background(HAZE);
    sr_fog(HAZE, 350, 1100);
    sr_sun(SR_DEG(-60), SR_DEG(50), 130);

    for (t = 0; !(_iocs_bitsns(0) & 0x02); t++) {
        int keys = _iocs_bitsns(7);
        char line[48];

        yaw += keys & 0x08 ? -300 : keys & 0x20 ? 300 : 40;
        if (keys & 0x10 && pitch < SR_DEG(-3)) pitch += 60;
        if (keys & 0x40 && pitch > SR_DEG(-60)) pitch -= 60;

        sr_begin();
        sr_camera_behind(0, SR_FIX(-50), 0, yaw, pitch, 0, 420, 0);
        sr_sky(HAZE, SR_RGB(12, 17, 27), SR_RGB(4, 7, 19));
        sr_draw(SEA, 0, 0, 0, 0);
        sr_draw(ISLAND, 0, 0, 0, 0);
        sr_draw(TOWER, 0, 0, SR_FIX(-20), 0);
        for (i = 0; i < 3; i++) { /* 波に揺れる船 */
            int a = t * 30 + i * 21845;
            struct sr_object boat = { sr_sin(a) * 180 * 4, sr_sin(t * 400 + i * 9000) * 8, sr_cos(a) * 180 * 4,
                                      a + 16384, sr_sin(t * 350 + i * 7000) >> 5, sr_sin(t * 500) >> 4 };
            sr_draw_object(BOAT, &boat);
        }
        for (i = 0; i < 7; i++) { /* 半透明の雲 */
            int a = t * 6 + i * 9362;
            struct sr_object cloud = { sr_sin(a) * 480 * 4, SR_FIX(-190 - i % 3 * 30), sr_cos(a) * 480 * 4,
                                       a, 0, 0, 300, 0, 150 };
            sr_draw_object(CLOUD, &cloud);
        }
        /* 光: 灯台の明かりと、島を回る粒。島の後ろに入ると隠れる */
        sr_hide_behind(0, SR_FIX(30), 0, 84);
        sr_billboard(WARM, 0, SR_FIX(-141), SR_FIX(-20), SR_FIX(90 + (sr_sin(t * 700) >> 10)), 230, 1);
        for (i = 0; i < 90; i++) {
            int a = i * 728 + t * 90;
            sr_billboard(i & 1 ? WARM : COOL, sr_sin(a) * (150 + i % 5 * 8) * 4,
                         SR_FIX(-40) + sr_sin(a * 3 + t * 200) * 30 * 4,
                         sr_cos(a) * (150 + i % 5 * 8) * 4, SR_FIX(12), 255, 1);
        }
        sprintf(line, "%2d.%d FPS %4d POLY %3d SPRITES", sr_stats.fps10 / 10, sr_stats.fps10 % 10,
                sr_stats.polygons, sr_stats.sprites);
        sr_text(8, 8, SR_RGB(31, 31, 31), line);
        sr_end();
    }
    sr_close();
    printf("%d FRAMES, %lu LATE\n", t, sr_stats.late);
    return 0;
}
