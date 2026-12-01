// xprobe: how long until a region of an X window changes, read from the X server itself (MIT-SHM), so a viewer is
// timed by what it actually shows. Commands on stdin, one per line, answers on stdout:
//   win <id> <x> <y> <w> <h>   the region to watch (window coordinates)
//   base                       take the current picture as the baseline
//   wait <ms>                  poll (every ~1 ms) until the region differs from the baseline; prints "changed <us>"
//                              (microseconds since the command arrived) or "timeout"
//   frames <ms>                count distinct pictures over <ms>; prints "frames <n>"
//   bbox                       the box of what differs from the baseline now: "bbox <x> <y> <w> <h>" (region coords)
// Build: cc -O2 -o xprobe xprobe.c -lX11 -lXext
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/extensions/XShm.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ipc.h>
#include <sys/shm.h>
#include <time.h>
#include <unistd.h>

static double now_us(void) {
	struct timespec t;
	clock_gettime(CLOCK_MONOTONIC, &t);
	return t.tv_sec * 1e6 + t.tv_nsec / 1e3;
}

int main(void) {
	Display *d = XOpenDisplay(NULL);
	if (!d) { fprintf(stderr, "xprobe: no display\n"); return 1; }
	Window win = 0;
	int x = 0, y = 0, w = 0, h = 0;
	XImage *img = NULL;
	XShmSegmentInfo shm;
	uint8_t *base = NULL, *prev = NULL;
	size_t n = 0;
	char line[256];
	setvbuf(stdout, NULL, _IOLBF, 0);
	while (fgets(line, sizeof line, stdin)) {
		if (!strncmp(line, "win ", 4)) {
			unsigned long id;
			if (sscanf(line + 4, "%lx %d %d %d %d", &id, &x, &y, &w, &h) != 5) { puts("error"); continue; }
			win = id;
			if (img) { XShmDetach(d, &shm); XDestroyImage(img); shmdt(shm.shmaddr); }
			XWindowAttributes a;
			XGetWindowAttributes(d, win, &a);
			img = XShmCreateImage(d, a.visual, a.depth, ZPixmap, NULL, &shm, w, h);
			shm.shmid = shmget(IPC_PRIVATE, img->bytes_per_line * img->height, IPC_CREAT | 0600);
			shm.shmaddr = img->data = shmat(shm.shmid, NULL, 0);
			shm.readOnly = False;
			XShmAttach(d, &shm);
			shmctl(shm.shmid, IPC_RMID, NULL);
			n = (size_t)img->bytes_per_line * img->height;
			base = realloc(base, n);
			prev = realloc(prev, n);
			puts("ok");
		} else if (!strncmp(line, "base", 4) && img) {
			XShmGetImage(d, win, img, x, y, AllPlanes);
			memcpy(base, img->data, n);
			puts("ok");
		} else if (!strncmp(line, "wait ", 5) && img) {
			double t0 = now_us(), lim = atof(line + 5) * 1000;
			int found = 0;
			while (now_us() - t0 < lim) {
				XShmGetImage(d, win, img, x, y, AllPlanes);
				// changed: more than a few pixels differ (a cursor blink or dither won't count)
				size_t diff = 0;
				for (size_t i = 0; i < n; i += 4)
					if (abs((int)img->data[i] - base[i]) + abs((int)img->data[i + 1] - base[i + 1]) + abs((int)img->data[i + 2] - base[i + 2]) > 48) diff++;
				if (diff > 20) { printf("changed %.0f\n", now_us() - t0); found = 1; break; }
				usleep(500);
			}
			if (!found) puts("timeout");
		} else if (!strncmp(line, "frames ", 7) && img) {
			double t0 = now_us(), lim = atof(line + 7) * 1000;
			int frames = 0;
			XShmGetImage(d, win, img, x, y, AllPlanes);
			memcpy(prev, img->data, n);
			while (now_us() - t0 < lim) {
				XShmGetImage(d, win, img, x, y, AllPlanes);
				if (memcmp(prev, img->data, n)) { frames++; memcpy(prev, img->data, n); }
				usleep(1000);
			}
			printf("frames %d\n", frames);
		} else if (!strncmp(line, "bbox", 4) && img) {
			XShmGetImage(d, win, img, x, y, AllPlanes);
			int x0 = w, y0 = h, x1 = -1, y1 = -1;
			for (int yy = 0; yy < h; yy++)
				for (int xx = 0; xx < w; xx++) {
					size_t i = (size_t)yy * img->bytes_per_line + xx * 4;
					if (abs((int)img->data[i] - base[i]) + abs((int)img->data[i + 1] - base[i + 1]) + abs((int)img->data[i + 2] - base[i + 2]) > 48) {
						if (xx < x0) x0 = xx;
						if (yy < y0) y0 = yy;
						if (xx > x1) x1 = xx;
						if (yy > y1) y1 = yy;
					}
				}
			if (x1 < 0) puts("bbox none"); else printf("bbox %d %d %d %d\n", x0, y0, x1 - x0 + 1, y1 - y0 + 1);
		} else puts("error");
	}
	return 0;
}
