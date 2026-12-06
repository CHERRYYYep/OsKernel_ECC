/* /bin/fbtest - Standard Linux /dev/fb0 graphics verification & FPS test.
 *
 * Uses pure Linux fbdev ABI (<linux/fb.h>):
 *   - openat("/dev/fb0", O_RDWR)
 *   - ioctl(FBIOGET_FSCREENINFO / FBIOGET_VSCREENINFO / FBIOPAN_DISPLAY)
 *   - zero-copy mmap(MAP_SHARED) on /dev/fb0
 *   - lseek + read verification against mapped framebuffer pixels
 *   - fsync(fd) + munmap + close
 */

#include "include/oslib.h"

static void put_hex32(uint32_t v) {
    static const char hex[] = "0123456789abcdef";
    os_puts("0x");
    for (int shift = 28; shift >= 0; shift -= 4) {
        os_putc(hex[(v >> shift) & 0xf]);
    }
}

static long now_us(void) {
    struct os_timespec ts = {0, 0};
    os_clock_gettime(1 /* CLOCK_MONOTONIC */, &ts);
    return ts.tv_sec * 1000000L + ts.tv_nsec / 1000L;
}

static uint32_t pack_rgb(const struct os_fb_var_screeninfo *v, uint32_t r, uint32_t g, uint32_t b) {
    return ((r & 0xffu) << v->red.offset) | ((g & 0xffu) << v->green.offset) |
           ((b & 0xffu) << v->blue.offset) | ((0xffu) << v->transp.offset);
}

static void fill_rect(uint32_t *fb, uint32_t stride_px, uint32_t xres, uint32_t yres,
                      uint32_t x0, uint32_t y0, uint32_t w, uint32_t h, uint32_t color) {
    uint32_t x1 = x0 + w;
    uint32_t y1 = y0 + h;
    if (x1 > xres) x1 = xres;
    if (y1 > yres) y1 = yres;
    for (uint32_t y = y0; y < y1; y++) {
        uint32_t *row = fb + y * stride_px;
        for (uint32_t x = x0; x < x1; x++) {
            row[x] = color;
        }
    }
}

static void draw_frame(uint32_t *fb, uint32_t stride_px, const struct os_fb_var_screeninfo *v,
                       uint32_t frame_idx) {
    uint32_t w = v->xres;
    uint32_t h = v->yres;
    uint32_t shift = (frame_idx * 6u) & 0xffu;

    /* Smooth diagonal gradient background */
    for (uint32_t y = 0; y < h; y++) {
        uint32_t *row = fb + y * stride_px;
        uint32_t g = (y * 200u) / (h ? h : 1u);
        for (uint32_t x = 0; x < w; x++) {
            uint32_t r = (x * 180u) / (w ? w : 1u);
            uint32_t b = ((x + y + shift * 2u) * 160u) / (w + h ? w + h : 1u);
            row[x] = pack_rgb(v, r, g, b);
        }
    }

    /* Deterministic 64x64 corner calibration patches */
    uint32_t patch = (w < 160 || h < 160) ? 32u : 64u;
    uint32_t col_red = pack_rgb(v, 255, 0, 0);
    uint32_t col_green = pack_rgb(v, 0, 255, 0);
    uint32_t col_blue = pack_rgb(v, 0, 0, 255);
    uint32_t col_yellow = pack_rgb(v, 255, 255, 0);
    uint32_t col_white = pack_rgb(v, 245, 245, 250);
    uint32_t col_panel = pack_rgb(v, 24, 30, 44);
    uint32_t col_accent = pack_rgb(v, 56, 189, 248);

    fill_rect(fb, stride_px, w, h, 0, 0, patch, patch, col_red);
    fill_rect(fb, stride_px, w, h, w - patch, 0, patch, patch, col_green);
    fill_rect(fb, stride_px, w, h, 0, h - patch, patch, patch, col_blue);
    fill_rect(fb, stride_px, w, h, w - patch, h - patch, patch, patch, col_yellow);

    /* Center dark card with white border + animated cyan progress bar */
    uint32_t card_w = w / 2;
    uint32_t card_h = h / 3;
    uint32_t card_x = (w - card_w) / 2;
    uint32_t card_y = (h - card_h) / 2;
    fill_rect(fb, stride_px, w, h, card_x - 3, card_y - 3, card_w + 6, card_h + 6, col_white);
    fill_rect(fb, stride_px, w, h, card_x, card_y, card_w, card_h, col_panel);

    uint32_t bar_w = card_w / 5;
    uint32_t bar_h = card_h / 3;
    uint32_t travel = (card_w > bar_w + 24) ? (card_w - bar_w - 24) : 1u;
    uint32_t bar_x = card_x + 12 + ((frame_idx * travel) / 29u);
    uint32_t bar_y = card_y + (card_h - bar_h) / 2;
    fill_rect(fb, stride_px, w, h, bar_x, bar_y, bar_w, bar_h, col_accent);
}

void _start(void) {
    os_puts("\x1b[1;36m--- OsKernel_ECC /dev/fb0 Test (" OS_ARCH_NAME ") ---\x1b[0m\n");
    long fd = os_openat(OS_AT_FDCWD, "/dev/fb0", OS_O_RDWR, 0);
    if (fd < 0) {
        os_puts("  /dev/fb0 unavailable (errno=");
        os_put_int(fd);
        os_puts("). Launch with `make demo-gui-rv` or `make demo-gui-la`.\n");
        os_exit(1);
    }

    struct os_fb_fix_screeninfo finfo;
    struct os_fb_var_screeninfo vinfo;
    memset(&finfo, 0, sizeof(finfo));
    memset(&vinfo, 0, sizeof(vinfo));

    if (os_ioctl((int)fd, OS_FBIOGET_FSCREENINFO, &finfo) != 0 ||
        os_ioctl((int)fd, OS_FBIOGET_VSCREENINFO, &vinfo) != 0) {
        os_puts("  ioctl FBIOGET_*SCREENINFO failed\n");
        os_close((int)fd);
        os_exit(1);
    }

    os_puts("  Driver     : ");
    os_puts(finfo.id);
    os_puts("\n  Resolution : ");
    os_put_int(vinfo.xres);
    os_putc('x');
    os_put_int(vinfo.yres);
    os_puts(" @ ");
    os_put_int(vinfo.bits_per_pixel);
    os_puts(" bpp  (stride=");
    os_put_int(finfo.line_length);
    os_puts(", smem=");
    os_put_int(finfo.smem_len / 1024);
    os_puts(" KiB)\n  Bitfields  : R=");
    os_put_int(vinfo.red.offset);
    os_putc('/');
    os_put_int(vinfo.red.length);
    os_puts(" G=");
    os_put_int(vinfo.green.offset);
    os_putc('/');
    os_put_int(vinfo.green.length);
    os_puts(" B=");
    os_put_int(vinfo.blue.offset);
    os_putc('/');
    os_put_int(vinfo.blue.length);
    os_puts("\n");

    if (vinfo.bits_per_pixel != 32 || finfo.smem_len == 0) {
        os_puts("  unsupported framebuffer geometry\n");
        os_close((int)fd);
        os_exit(1);
    }

    long addr = os_mmap(0, finfo.smem_len, OS_PROT_READ | OS_PROT_WRITE,
                        OS_MAP_SHARED, (int)fd, 0);
    if (addr <= 0) {
        os_puts("  mmap(/dev/fb0) failed (rc=");
        os_put_int(addr);
        os_puts(")\n");
        os_close((int)fd);
        os_exit(1);
    }

    uint32_t *fb = (uint32_t *)addr;
    uint32_t stride_px = finfo.line_length / 4;
    const uint32_t frames = 30;
    long t0 = now_us();
    for (uint32_t i = 0; i < frames; i++) {
        draw_frame(fb, stride_px, &vinfo, i);
        if (os_ioctl((int)fd, OS_FBIOPAN_DISPLAY, &vinfo) != 0) {
            os_puts("  ioctl FBIOPAN_DISPLAY failed\n");
            os_munmap(fb, finfo.smem_len);
            os_close((int)fd);
            os_exit(1);
        }
    }
    long dt = now_us() - t0;
    if (dt <= 0) dt = 1;
    long fps = (frames * 1000000L) / dt;

    /* Verify zero-copy mmap coherence via lseek + read + fsync */
    uint32_t readback_px = 0;
    os_lseek((int)fd, 0, 0);
    long rd = os_read((int)fd, &readback_px, 4);
    uint32_t expected_px = pack_rgb(&vinfo, 255, 0, 0);
    long sync_rc = os_fsync((int)fd);

    os_puts("  Render     : ");
    os_put_int(frames);
    os_puts(" frames in ");
    os_put_int(dt / 1000);
    os_putc('.');
    long frac = (dt % 1000) / 10;
    if (frac < 10) os_putc('0');
    os_put_int(frac);
    os_puts(" ms  (~");
    os_put_int(fps);
    os_puts(" FPS)\n  Readback   : ");
    if (rd == 4 && readback_px == expected_px && fb[0] == expected_px && sync_rc == 0) {
        os_puts("PASS (pixel[0,0]=");
        put_hex32(readback_px);
        os_puts(")\n");
    } else {
        os_puts("FAIL (rd=");
        os_put_int(rd);
        os_puts(" got=");
        put_hex32(readback_px);
        os_puts(" expected=");
        put_hex32(expected_px);
        os_puts(")\n");
        os_munmap(fb, finfo.smem_len);
        os_close((int)fd);
        os_exit(1);
    }

    os_munmap(fb, finfo.smem_len);
    os_close((int)fd);
    os_exit(0);
}
