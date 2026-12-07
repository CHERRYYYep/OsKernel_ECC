/* /bin/2048 - Pixel-level graphical 2048 game for OsKernel_ECC.
 *
 * Uses pure standard Linux ABI:
 *   - /dev/fb0 (openat, ioctl FBIOGET_*SCREENINFO / FBIOPAN_DISPLAY, mmap MAP_SHARED)
 *   - /dev/tty raw mode (ioctl TCGETS / TCSETS) + ppoll for responsive WASD/Arrow keys
 *   - clock_gettime(CLOCK_MONOTONIC) for RNG seeding
 */

#include "include/oslib.h"

/* Compact 5x7 bitmap font (each byte is one row, bits 4..0 = left..right). */
struct glyph5x7 {
    char ch;
    uint8_t rows[7];
};

static const struct glyph5x7 FONT[] = {
    {'0', {0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E}},
    {'1', {0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E}},
    {'2', {0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F}},
    {'3', {0x1F, 0x02, 0x04, 0x06, 0x01, 0x11, 0x0E}},
    {'4', {0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02}},
    {'5', {0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E}},
    {'6', {0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E}},
    {'7', {0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08}},
    {'8', {0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E}},
    {'9', {0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C}},
    {'A', {0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11}},
    {'B', {0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E}},
    {'C', {0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E}},
    {'D', {0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C}},
    {'E', {0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F}},
    {'F', {0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10}},
    {'G', {0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F}},
    {'H', {0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11}},
    {'I', {0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E}},
    {'K', {0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11}},
    {'L', {0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F}},
    {'M', {0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11}},
    {'N', {0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11}},
    {'O', {0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E}},
    {'P', {0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10}},
    {'Q', {0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D}},
    {'R', {0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11}},
    {'S', {0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E}},
    {'T', {0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04}},
    {'U', {0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E}},
    {'V', {0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04}},
    {'W', {0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11}},
    {'X', {0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11}},
    {'Y', {0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04}},
    {'-', {0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00}},
    {'/', {0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10}},
    {':', {0x00, 0x04, 0x04, 0x00, 0x04, 0x04, 0x00}},
    {'!', {0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04}},
    {' ', {0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00}},
};

struct fb_ctx {
    int fd;
    uint32_t *buf;
    uint32_t xres;
    uint32_t yres;
    uint32_t stride_px;
    uint32_t smem_len;
    struct os_fb_var_screeninfo vinfo;
};

struct game_state {
    uint32_t board[4][4];
    uint32_t score;
    uint32_t best;
    uint32_t moves;
    int won;
    int over;
    uint64_t rng;
};

static uint32_t pack_rgb(const struct fb_ctx *fb, uint32_t rgb) {
    uint32_t r = (rgb >> 16) & 0xffu;
    uint32_t g = (rgb >> 8) & 0xffu;
    uint32_t b = rgb & 0xffu;
    return (r << fb->vinfo.red.offset) | (g << fb->vinfo.green.offset) |
           (b << fb->vinfo.blue.offset) | (0xffu << fb->vinfo.transp.offset);
}

static uint32_t blend_pixel(const struct fb_ctx *fb, uint32_t dst, uint32_t src_rgb, uint32_t alpha) {
    uint32_t dr = (dst >> fb->vinfo.red.offset) & 0xffu;
    uint32_t dg = (dst >> fb->vinfo.green.offset) & 0xffu;
    uint32_t db = (dst >> fb->vinfo.blue.offset) & 0xffu;
    uint32_t sr = (src_rgb >> 16) & 0xffu;
    uint32_t sg = (src_rgb >> 8) & 0xffu;
    uint32_t sb = src_rgb & 0xffu;
    uint32_t inv = 255u - alpha;
    uint32_t r = (sr * alpha + dr * inv) / 255u;
    uint32_t g = (sg * alpha + dg * inv) / 255u;
    uint32_t b = (sb * alpha + db * inv) / 255u;
    return (r << fb->vinfo.red.offset) | (g << fb->vinfo.green.offset) |
           (b << fb->vinfo.blue.offset) | (0xffu << fb->vinfo.transp.offset);
}

static void fill_rect(const struct fb_ctx *fb, int x0, int y0, int w, int h, uint32_t rgb) {
    uint32_t px = pack_rgb(fb, rgb);
    int x1 = x0 + w;
    int y1 = y0 + h;
    if (x0 < 0) x0 = 0;
    if (y0 < 0) y0 = 0;
    if (x1 > (int)fb->xres) x1 = (int)fb->xres;
    if (y1 > (int)fb->yres) y1 = (int)fb->yres;
    for (int y = y0; y < y1; y++) {
        uint32_t *row = fb->buf + (uint32_t)y * fb->stride_px;
        for (int x = x0; x < x1; x++) {
            row[x] = px;
        }
    }
}

static void fill_rounded_rect(const struct fb_ctx *fb, int x0, int y0, int w, int h, int r,
                              uint32_t rgb) {
    if (r < 0) r = 0;
    if (r * 2 > w) r = w / 2;
    if (r * 2 > h) r = h / 2;
    uint32_t px = pack_rgb(fb, rgb);
    int r2 = r * r;
    for (int dy = 0; dy < h; dy++) {
        int py = y0 + dy;
        if (py < 0 || py >= (int)fb->yres) continue;
        int cy = 0;
        if (dy < r) {
            cy = r - dy;
        } else if (dy >= h - r) {
            cy = dy - (h - r - 1);
        }
        uint32_t *row = fb->buf + (uint32_t)py * fb->stride_px;
        for (int dx = 0; dx < w; dx++) {
            int pxx = x0 + dx;
            if (pxx < 0 || pxx >= (int)fb->xres) continue;
            int cx = 0;
            if (dx < r) {
                cx = r - dx;
            } else if (dx >= w - r) {
                cx = dx - (w - r - 1);
            }
            if (cx == 0 || cy == 0 || (cx * cx + cy * cy) <= r2) {
                row[pxx] = px;
            }
        }
    }
}

static void blend_rounded_rect(const struct fb_ctx *fb, int x0, int y0, int w, int h, int r,
                               uint32_t rgb, uint32_t alpha) {
    if (r < 0) r = 0;
    if (r * 2 > w) r = w / 2;
    if (r * 2 > h) r = h / 2;
    int r2 = r * r;
    for (int dy = 0; dy < h; dy++) {
        int py = y0 + dy;
        if (py < 0 || py >= (int)fb->yres) continue;
        int cy = 0;
        if (dy < r) {
            cy = r - dy;
        } else if (dy >= h - r) {
            cy = dy - (h - r - 1);
        }
        uint32_t *row = fb->buf + (uint32_t)py * fb->stride_px;
        for (int dx = 0; dx < w; dx++) {
            int pxx = x0 + dx;
            if (pxx < 0 || pxx >= (int)fb->xres) continue;
            int cx = 0;
            if (dx < r) {
                cx = r - dx;
            } else if (dx >= w - r) {
                cx = dx - (w - r - 1);
            }
            if (cx == 0 || cy == 0 || (cx * cx + cy * cy) <= r2) {
                row[pxx] = blend_pixel(fb, row[pxx], rgb, alpha);
            }
        }
    }
}

static const uint8_t *lookup_glyph(char ch) {
    if (ch >= 'a' && ch <= 'z') ch = (char)(ch - 'a' + 'A');
    size_t count = sizeof(FONT) / sizeof(FONT[0]);
    for (size_t i = 0; i < count; i++) {
        if (FONT[i].ch == ch) return FONT[i].rows;
    }
    return FONT[count - 1].rows; /* space */
}

static void draw_text(const struct fb_ctx *fb, int x, int y, const char *s, int scale,
                      uint32_t rgb) {
    if (scale < 1) scale = 1;
    int cx = x;
    while (*s) {
        const uint8_t *rows = lookup_glyph(*s++);
        for (int r = 0; r < 7; r++) {
            uint8_t bits = rows[r];
            for (int c = 0; c < 5; c++) {
                if (bits & (1u << (4 - c))) {
                    fill_rect(fb, cx + c * scale, y + r * scale, scale, scale, rgb);
                }
            }
        }
        cx += 6 * scale;
    }
}

static void draw_text_centered(const struct fb_ctx *fb, int box_x, int box_y, int box_w, int box_h,
                               const char *s, int scale, uint32_t rgb) {
    int len = (int)os_strlen(s);
    if (len == 0) return;
    int text_w = (len * 6 - 1) * scale;
    int text_h = 7 * scale;
    int tx = box_x + (box_w - text_w) / 2;
    int ty = box_y + (box_h - text_h) / 2;
    draw_text(fb, tx, ty, s, scale, rgb);
}

static void u32_to_str(uint32_t v, char *out) {
    char tmp[16];
    int n = 0;
    if (v == 0) {
        out[0] = '0';
        out[1] = 0;
        return;
    }
    while (v > 0 && n < 15) {
        tmp[n++] = (char)('0' + (v % 10u));
        v /= 10u;
    }
    for (int i = 0; i < n; i++) {
        out[i] = tmp[n - 1 - i];
    }
    out[n] = 0;
}

static uint32_t tile_bg_color(uint32_t v) {
    switch (v) {
        case 0:    return 0xCDC1B4;
        case 2:    return 0xEEE4DA;
        case 4:    return 0xEDE0C8;
        case 8:    return 0xF2B179;
        case 16:   return 0xF59563;
        case 32:   return 0xF67C5F;
        case 64:   return 0xF65E3B;
        case 128:  return 0xEDCF72;
        case 256:  return 0xEDCC61;
        case 512:  return 0xEDC850;
        case 1024: return 0xEDC53F;
        case 2048: return 0xEDC22E;
        default:   return 0x3C3A32;
    }
}

static uint32_t tile_fg_color(uint32_t v) {
    return (v <= 4) ? 0x776E65 : 0xF9F6F2;
}

/* Game logic: xorshift64 RNG + standard 2048 slide/merge rules. */
static uint64_t rng_next(struct game_state *g) {
    uint64_t x = g->rng;
    if (x == 0) x = 0x9E3779B97F4A7C15ULL;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    g->rng = x;
    return x;
}

static int spawn_tile(struct game_state *g) {
    int empty_r[16];
    int empty_c[16];
    int n = 0;
    for (int r = 0; r < 4; r++) {
        for (int c = 0; c < 4; c++) {
            if (g->board[r][c] == 0) {
                empty_r[n] = r;
                empty_c[n] = c;
                n++;
            }
        }
    }
    if (n == 0) return 0;
    uint64_t rnd = rng_next(g);
    int idx = (int)(rnd % (uint64_t)n);
    g->board[empty_r[idx]][empty_c[idx]] = ((rnd >> 8) % 10u == 0u) ? 4u : 2u;
    return 1;
}

static int has_valid_move(const struct game_state *g) {
    for (int r = 0; r < 4; r++) {
        for (int c = 0; c < 4; c++) {
            uint32_t v = g->board[r][c];
            if (v == 0) return 1;
            if (c < 3 && g->board[r][c + 1] == v) return 1;
            if (r < 3 && g->board[r + 1][c] == v) return 1;
        }
    }
    return 0;
}

static void game_reset(struct game_state *g) {
    memset(g->board, 0, sizeof(g->board));
    g->score = 0;
    g->moves = 0;
    g->won = 0;
    g->over = 0;
    spawn_tile(g);
    spawn_tile(g);
}

static int compress_line(uint32_t line[4], uint32_t *score_add, int *won) {
    uint32_t orig[4];
    for (int i = 0; i < 4; i++) orig[i] = line[i];

    uint32_t compact[4] = {0, 0, 0, 0};
    int k = 0;
    for (int i = 0; i < 4; i++) {
        if (line[i] != 0) compact[k++] = line[i];
    }

    uint32_t merged[4] = {0, 0, 0, 0};
    int m = 0;
    for (int i = 0; i < k; i++) {
        if (i + 1 < k && compact[i] == compact[i + 1]) {
            uint32_t v = compact[i] * 2u;
            merged[m++] = v;
            *score_add += v;
            if (v >= 2048u) *won = 1;
            i++;
        } else {
            merged[m++] = compact[i];
        }
    }

    int changed = 0;
    for (int i = 0; i < 4; i++) {
        line[i] = merged[i];
        if (line[i] != orig[i]) changed = 1;
    }
    return changed;
}

/* dir: 0=left, 1=right, 2=up, 3=down */
static int game_move(struct game_state *g, int dir) {
    if (g->over) return 0;
    int changed = 0;
    uint32_t add = 0;
    for (int i = 0; i < 4; i++) {
        uint32_t line[4];
        for (int j = 0; j < 4; j++) {
            if (dir == 0) line[j] = g->board[i][j];
            else if (dir == 1) line[j] = g->board[i][3 - j];
            else if (dir == 2) line[j] = g->board[j][i];
            else line[j] = g->board[3 - j][i];
        }
        if (compress_line(line, &add, &g->won)) {
            changed = 1;
            for (int j = 0; j < 4; j++) {
                if (dir == 0) g->board[i][j] = line[j];
                else if (dir == 1) g->board[i][3 - j] = line[j];
                else if (dir == 2) g->board[j][i] = line[j];
                else g->board[3 - j][i] = line[j];
            }
        }
    }
    if (changed) {
        g->score += add;
        if (g->score > g->best) g->best = g->score;
        g->moves++;
        spawn_tile(g);
        if (!has_valid_move(g)) {
            g->over = 1;
        }
    }
    return changed;
}

static void render_game(struct fb_ctx *fb, const struct game_state *g) {
    int W = (int)fb->xres;
    int H = (int)fb->yres;

    /* Warm cream background */
    fill_rect(fb, 0, 0, W, H, 0xFAF8EF);

    /* Resolution-adaptive square board geometry */
    int header_h = (H >= 540) ? 110 : 94;
    int footer_h = 44;
    int avail_h = H - header_h - footer_h - 12;
    int avail_w = W - 48;
    int board_sz = (avail_w < avail_h) ? avail_w : avail_h;
    if (board_sz < 220) board_sz = 220;
    if (board_sz > 520) board_sz = 520;

    int gap = board_sz / 32;
    if (gap < 8) gap = 8;
    int cell = (board_sz - gap * 5) / 4;
    board_sz = cell * 4 + gap * 5;

    int board_x = (W - board_sz) / 2;
    int board_y = header_h + (avail_h - board_sz) / 2;
    int hdr_y = board_y - header_h + 12;
    if (hdr_y < 10) hdr_y = 10;

    /* Header: Title on left + SCORE & BEST cards on right */
    int title_scale = (board_sz >= 380) ? 5 : 4;
    draw_text(fb, board_x, hdr_y + 8, "2048", title_scale, 0x776E65);

    int card_w = (board_sz >= 400) ? 108 : 88;
    int card_h = 54;
    int card_gap = 10;
    int best_x = board_x + board_sz - card_w;
    int score_x = best_x - card_gap - card_w;
    int card_y = hdr_y;

    char numbuf[16];
    fill_rounded_rect(fb, score_x, card_y, card_w, card_h, 6, 0xBBADA0);
    draw_text_centered(fb, score_x, card_y + 6, card_w, 16, "SCORE", 2, 0xEEE4DA);
    u32_to_str(g->score, numbuf);
    draw_text_centered(fb, score_x, card_y + 24, card_w, 26, numbuf, 3, 0xFFFFFF);

    fill_rounded_rect(fb, best_x, card_y, card_w, card_h, 6, 0xBBADA0);
    draw_text_centered(fb, best_x, card_y + 6, card_w, 16, "BEST", 2, 0xEEE4DA);
    u32_to_str(g->best, numbuf);
    draw_text_centered(fb, best_x, card_y + 24, card_w, 26, numbuf, 3, 0xFFFFFF);

    /* Subtitle cleanly below both title and score cards (zero overlap on RV64 & LA64) */
    draw_text(fb, board_x, card_y + card_h + 12,
              "OSKERNEL-ECC  " OS_ARCH_NAME, 2, 0x8F7A66);

    /* Main 4x4 board container */
    fill_rounded_rect(fb, board_x, board_y, board_sz, board_sz, 10, 0xBBADA0);

    for (int r = 0; r < 4; r++) {
        for (int c = 0; c < 4; c++) {
            int cx = board_x + gap + c * (cell + gap);
            int cy = board_y + gap + r * (cell + gap);
            uint32_t v = g->board[r][c];
            fill_rounded_rect(fb, cx, cy, cell, cell, 8, tile_bg_color(v));
            if (v > 0) {
                u32_to_str(v, numbuf);
                int digits = (int)os_strlen(numbuf);
                int max_scale_w = (cell - 12) / (digits * 6 - 1);
                int max_scale_h = (cell - 18) / 7;
                int scale = (max_scale_w < max_scale_h) ? max_scale_w : max_scale_h;
                if (digits <= 2 && scale > 5) scale = 5;
                if (digits == 3 && scale > 4) scale = 4;
                if (digits >= 4 && scale > 3) scale = 3;
                if (scale < 1) scale = 1;
                draw_text_centered(fb, cx, cy, cell, cell, numbuf, scale, tile_fg_color(v));
            }
        }
    }

    /* Win banner (non-blocking) or Game Over overlay */
    if (g->over) {
        blend_rounded_rect(fb, board_x, board_y, board_sz, board_sz, 10, 0xFAF8EF, 185);
        int msg_w = board_sz - 40;
        int msg_h = 110;
        int msg_x = board_x + 20;
        int msg_y = board_y + (board_sz - msg_h) / 2;
        fill_rounded_rect(fb, msg_x, msg_y, msg_w, msg_h, 10, 0x8F7A66);
        draw_text_centered(fb, msg_x, msg_y + 14, msg_w, 42, "GAME OVER!", 4, 0xF9F6F2);
        draw_text_centered(fb, msg_x, msg_y + 64, msg_w, 30, "PRESS R TO RESTART  Q TO QUIT", 2,
                           0xEEE4DA);
    } else if (g->won) {
        int banner_y = board_y + board_sz + 8;
        draw_text_centered(fb, 0, banner_y, W, 24, "YOU REACHED 2048! KEEP GOING OR PRESS R",
                           2, 0xC9901A);
    }

    /* Footer key hint */
    int foot_y = H - footer_h + 12;
    if (foot_y < board_y + board_sz + (g->won ? 32 : 10)) {
        foot_y = board_y + board_sz + (g->won ? 32 : 10);
    }
    if (foot_y + 14 <= H) {
        draw_text_centered(fb, 0, foot_y, W, 20, "ARROWS / WASD: MOVE   R: RESTART   Q: QUIT",
                           2, 0x8F7A66);
    }

    os_ioctl(fb->fd, OS_FBIOPAN_DISPLAY, &fb->vinfo);
}

/* Read one decoded action from raw TTY using ppoll:
 *   0=left, 1=right, 2=up, 3=down, 4=restart, 5=quit, -1=ignore
 */
static int read_key_action(void) {
    struct os_pollfd pfd = {0, OS_POLLIN, 0};
    if (os_ppoll(&pfd, 1, 0) <= 0) {
        return -1;
    }
    char ch = 0;
    if (os_read(0, &ch, 1) != 1) {
        return -1;
    }
    if (ch == 'a' || ch == 'A' || ch == 'h' || ch == 'H') return 0;
    if (ch == 'd' || ch == 'D' || ch == 'l' || ch == 'L') return 1;
    if (ch == 'w' || ch == 'W' || ch == 'k' || ch == 'K') return 2;
    if (ch == 's' || ch == 'S' || ch == 'j' || ch == 'J') return 3;
    if (ch == 'r' || ch == 'R') return 4;
    if (ch == 'q' || ch == 'Q' || ch == 3 /* Ctrl-C */) return 5;
    if (ch == 27 /* ESC or ANSI arrow sequence */) {
        struct os_timespec ts = {0, 30 * 1000 * 1000}; /* 30 ms */
        struct os_pollfd esc_pfd = {0, OS_POLLIN, 0};
        if (os_ppoll(&esc_pfd, 1, &ts) <= 0) {
            return 5; /* Bare ESC quits */
        }
        char seq[2] = {0, 0};
        if (os_read(0, &seq[0], 1) != 1) return -1;
        if (seq[0] != '[') return -1;
        if (os_ppoll(&esc_pfd, 1, &ts) <= 0) return -1;
        if (os_read(0, &seq[1], 1) != 1) return -1;
        if (seq[1] == 'A') return 2; /* Up */
        if (seq[1] == 'B') return 3; /* Down */
        if (seq[1] == 'C') return 1; /* Right */
        if (seq[1] == 'D') return 0; /* Left */
    }
    return -1;
}

void _start(void) {
    long fd = os_openat(OS_AT_FDCWD, "/dev/fb0", OS_O_RDWR, 0);
    if (fd < 0) {
        os_puts("2048: /dev/fb0 unavailable (errno=");
        os_put_int(fd);
        os_puts("). Launch with `make demo-gui-rv` or `make demo-gui-la`.\n");
        os_exit(1);
    }

    struct os_fb_fix_screeninfo finfo;
    struct os_fb_var_screeninfo vinfo;
    memset(&finfo, 0, sizeof(finfo));
    memset(&vinfo, 0, sizeof(vinfo));
    if (os_ioctl((int)fd, OS_FBIOGET_FSCREENINFO, &finfo) != 0 ||
        os_ioctl((int)fd, OS_FBIOGET_VSCREENINFO, &vinfo) != 0 ||
        vinfo.bits_per_pixel != 32 || finfo.smem_len == 0) {
        os_puts("2048: failed to query /dev/fb0 screen info\n");
        os_close((int)fd);
        os_exit(1);
    }

    long addr = os_mmap(0, finfo.smem_len, OS_PROT_READ | OS_PROT_WRITE,
                        OS_MAP_SHARED, (int)fd, 0);
    if (addr <= 0) {
        os_puts("2048: mmap(/dev/fb0) failed\n");
        os_close((int)fd);
        os_exit(1);
    }

    struct fb_ctx fb;
    fb.fd = (int)fd;
    fb.buf = (uint32_t *)addr;
    fb.xres = vinfo.xres;
    fb.yres = vinfo.yres;
    fb.stride_px = finfo.line_length / 4;
    fb.smem_len = finfo.smem_len;
    fb.vinfo = vinfo;

    struct os_termios saved_tty;
    int tty_raw = (os_tty_enter_raw(&saved_tty) == 0);

    struct os_timespec ts = {0, 0};
    os_clock_gettime(1 /* CLOCK_MONOTONIC */, &ts);
    struct game_state game;
    memset(&game, 0, sizeof(game));
    game.rng = ((uint64_t)ts.tv_sec << 32) ^ (uint64_t)ts.tv_nsec ^ 0x517CC1B727220A95ULL;
    game_reset(&game);

    os_puts("\x1b[1;33m[2048 GUI]\x1b[0m Rendering to /dev/fb0 (");
    os_put_int(fb.xres);
    os_putc('x');
    os_put_int(fb.yres);
    os_puts("). Keep terminal focused for keys:\n");
    os_puts("  Arrows / WASD / HJKL : move tiles\n");
    os_puts("  R                    : restart\n");
    os_puts("  Q / ESC              : quit\n");

    render_game(&fb, &game);

    while (1) {
        int act = read_key_action();
        if (act < 0) continue;
        if (act == 5) break;
        if (act == 4) {
            game_reset(&game);
            render_game(&fb, &game);
            os_puts("\r  [2048] Restarted! score=0 best=");
            os_put_int(game.best);
            os_puts("          ");
            continue;
        }
        if (game_move(&game, act)) {
            render_game(&fb, &game);
            os_puts("\r  [2048] moves=");
            os_put_int(game.moves);
            os_puts("  score=");
            os_put_int(game.score);
            os_puts("  best=");
            os_put_int(game.best);
            if (game.over) os_puts("  [GAME OVER]");
            else if (game.won) os_puts("  [2048!]");
            os_puts("      ");
        }
    }

    if (tty_raw) {
        os_tty_restore(&saved_tty);
    }
    os_puts("\n[2048] Exit cleanly. Final score=");
    os_put_int(game.score);
    os_puts(" best=");
    os_put_int(game.best);
    os_puts(" moves=");
    os_put_int(game.moves);
    os_puts("\n");

    os_munmap(fb.buf, fb.smem_len);
    os_close(fb.fd);
    os_exit(0);
}
